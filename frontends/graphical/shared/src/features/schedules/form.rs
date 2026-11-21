//! Mounted editor with typed saves, explicit budgets and field-level CAS resolution.
use super::state::{display_text, with_outcome, Conflict, Draft, PROJECT_WORK_OUTCOMES};
use super::*;
use crate::primitives::controls::{Fieldset, Input, Select, Textarea};
use kanto_client::providers::pools::PoolsConnection;

fn occurrence_notice(view: &OccurrenceView) -> String {
    let label = match view.state {
        OccurrenceState::Queued => "Run queued",
        OccurrenceState::Skipped => "Run skipped",
        OccurrenceState::Blocked => "Run blocked",
        OccurrenceState::Admitting | OccurrenceState::CheckingAdmission => "Run is being checked",
        OccurrenceState::Submitted => "Run submitted",
    };
    match view.reason.as_deref() {
        Some(reason) => format!("{label}: {reason}"),
        None => format!("{label}."),
    }
}

#[component]
pub(super) fn ScheduleEditor(
    app: Signal<AppState>,
    editor: Rc<OpenEditor>,
    choices: Rc<Choices>,
    active: bool,
    #[props(default)] desktop: bool,
    on_back: EventHandler<()>,
    on_saved: EventHandler<ScheduleView>,
    on_revalidated: EventHandler<run_view::Source>,
) -> Element {
    let initial = editor.clone();
    let mut draft = use_signal(move || Draft::new(initial.id.clone(), initial.view.clone()));
    let captured = editor.source.clone();
    let mut owner_scope = use_signal(move || ScheduleScope {
        source: captured,
        generation: Default::default(),
    });
    let mut revalidating = use_signal(|| false);
    let mut confirm_remove = use_signal(|| false);
    let mut confirm_discard = use_signal(|| false);
    let mut confirm_run = use_signal(|| false);
    let mut tab = use_signal(|| 0_usize);
    let mut once_local = use_signal(String::new);
    let initial_zone = editor
        .view
        .as_ref()
        .and_then(|view| match &view.definition.timing {
            ScheduleTiming::Once { timezone, .. } | ScheduleTiming::Daily { timezone, .. } => {
                Some(timezone.clone())
            }
            ScheduleTiming::AfterProjectWork { .. } => None,
        })
        .unwrap_or("UTC".into());
    let mut once_zone = use_signal(move || initial_zone);
    let mut converting = use_signal(|| false);
    let mut pool_choices = use_signal(Vec::<PoolChoice>::new);
    let mut pool_after = use_signal(|| None::<String>);
    let mut pool_source = use_signal(|| None::<run_view::Source>);
    let mut pool_loading = use_signal(|| false);
    let mut pool_read_scope = use_signal(|| None::<run_view::Source>);
    use_effect(move || {
        let s = app.read();
        let _ = (&s.runtime.selection_epoch, &s.auth.selection_epoch);
        if pool_loading()
            && pool_read_scope
                .peek()
                .as_ref()
                .is_some_and(|s| !s.runtime_current())
        {
            pool_loading.set(false);
        }
    });
    let load_pools = use_callback(move |append: bool| {
        if !active || pool_loading() {
            return;
        }
        let source = run_view::capture(app);
        let after = if append
            && pool_source
                .peek()
                .as_ref()
                .is_some_and(run_view::Source::runtime_current)
        {
            pool_after()
        } else {
            None
        };
        pool_read_scope.set(Some(source.clone()));
        pool_loading.set(true);
        source.clone().spawn(async move {
            let result = match endpoint(&source) {
                Ok(c) => {
                    c.list_pools(kanto_contracts::providers::pools::ListPools {
                        after: after.clone(),
                        limit: 50,
                    })
                    .await
                }
                Err(e) => Err(e),
            };
            if !source.runtime_current() {
                return;
            }
            pool_loading.set(false);
            match result {
                Ok(page) => {
                    let choices = page
                        .pools
                        .into_iter()
                        .filter(|p| !p.retired && !p.configuration.paused)
                        .flat_map(|p| {
                            p.configuration.aliases.into_iter().filter_map(move |a| {
                                a.id.map(|id| PoolChoice {
                                    pool_id: p.id.clone(),
                                    alias_id: id,
                                    revision: p.revision,
                                    label: format!("{} / {}", p.configuration.label, a.label),
                                })
                            })
                        })
                        .collect::<Vec<_>>();
                    if after.is_none() {
                        pool_choices.set(choices);
                    } else {
                        pool_choices.write().extend(choices);
                    }
                    pool_after.set(page.next_after);
                    pool_source.set(Some(source));
                }
                Err(e) => draft.write().notice = Some(format!("Couldn't load pools: {e}")),
            }
        });
    });
    let _scope = {
        let s = app.read();
        (
            s.auth.binding.clone(),
            s.auth.selection_epoch.clone(),
            s.runtime.selection_epoch.clone(),
        )
    };
    let source = owner_scope().source;
    let stale = !source.runtime_current();
    let original_owner = app
        .peek()
        .auth
        .binding
        .as_ref()
        .filter(|b| b.is_valid())
        .is_some_and(|b| {
            editor.owner.as_ref() == Some(&(b.runtime_id.clone(), b.principal_id.clone()))
        });
    let revalidate = use_callback(move |()| {
        if !active || !original_owner || !stale || revalidating() || draft.peek().activity.composing
        {
            return;
        }
        let fresh = run_view::capture(app);
        let id = draft.peek().id.clone();
        let revision = draft.peek().revision();
        revalidating.set(true);
        fresh.clone().spawn(async move {
            let result=async {
                let c=endpoint(&fresh)?;c.schedule_support().await?;
                if revision==0 {Ok(None)} else {c.load_schedule(id).await.map(Some)}
            }.await;
            if !fresh.runtime_current() {return;}
            revalidating.set(false);
            match result {
                Ok(latest)=>{
                    let mut d=draft.write();d.pending=false;
                    if let (Some(base),Some(latest))=(d.baseline.clone(),latest) {
                        if base.revision!=latest.revision || base.retired!=latest.retired {
                            if latest.retired {d.baseline=Some(latest);d.notice=Some("This schedule was removed. Only its activity can be viewed.".into());}
                            else if let Ok(local)=d.request() {d.conflict=Some(Conflict::new(&base.definition,local.definition,latest));}
                            else {d.notice=Some("This schedule changed elsewhere. Fill in the limits and time, then compare before saving.".into());}
                        }
                    }
                    on_revalidated.call(fresh.clone());
                    owner_scope.set(ScheduleScope {source:fresh,generation:Default::default()});
                },Err(error)=>draft.write().notice=Some(format!("Couldn't check your sign-in: {error}")),
            }
        });
    });
    let current = draft();
    let retired = current.baseline.as_ref().is_some_and(|v| v.retired);
    let unavailable = current
        .baseline
        .as_ref()
        .and_then(|v| v.support_reason.clone());
    let can_action =
        active && !stale && !current.pending && !current.activity.composing && !retired;
    let back = use_callback(move |()| {
        if !active {
            return false;
        }
        if draft.peek().activity.composing {
            return true;
        }
        if draft.peek().conflict.is_some() {
            draft.write().conflict = None;
        } else if *confirm_discard.peek() {
            confirm_discard.set(false);
        } else if *confirm_remove.peek() {
            confirm_remove.set(false);
        } else if *confirm_run.peek() {
            confirm_run.set(false);
        } else {
            on_back.call(());
        }
        true
    });
    crate::features::back::use_back_handler(move || back.call(()));
    let save_source = source.clone();
    let save = use_callback(move |()| {
        if !can_action {
            return;
        }
        let retained = draft.peek().unconfirmed_save.clone();
        let submitted = if let Some(request) = retained {
            Ok(request)
        } else {
            draft.peek().request()
        };
        let request = match submitted {
            Ok(r) => r,
            Err(error) => {
                draft.write().notice = Some(error);
                return;
            }
        };
        let source = save_source.clone();
        {
            let mut d = draft.write();
            d.pending = true;
            d.unconfirmed_save = Some(request.clone());
        }
        source.clone().spawn(async move {
            let result=match endpoint(&source) {Ok(c)=>c.save_schedule(request.clone()).await,Err(e)=>Err(e)};
            if !source.runtime_current() {return;}
            // A typed refusal saved nothing, so the request is no longer unconfirmed.
            let settled = crate::features::settings_services::write_settled(&result);
            if settled { draft.write().unconfirmed_save = None; }
            match result {
                Ok(view)=>{draft.write().accepted(view.clone());on_saved.call(view);if desktop {on_back.call(());}},
                Err(ClientError::Conflict)=>{
                    let latest=match endpoint(&source) {Ok(c)=>c.load_schedule(request.id).await,Err(e)=>Err(e)};
                    if !source.runtime_current() {return;}
                    let mut d=draft.write();d.pending=false;
                    if let Ok(latest)=latest {
                        if let Some(base)=d.baseline.clone() {
                            if let Ok(local)=d.request() {d.conflict=Some(Conflict::new(&base.definition,local.definition,latest));}
                            else {d.notice=Some("This schedule changed elsewhere. Fill in the limits and time, then compare again.".into());}
                        }
                        else if let Ok(local)=d.request() {d.conflict=Some(Conflict::without_baseline(local.definition,latest));}
                        else {d.notice=Some("This schedule was created elsewhere. Fill in the fields to compare.".into());}
                    } else {d.notice=Some("This schedule changed elsewhere, but couldn't be loaded.".into());}
                },Err(e @ (ClientError::InvalidRequest | ClientError::Forbidden | ClientError::Unauthorized))=>{let mut d=draft.write();d.pending=false;d.unconfirmed_save=None;d.notice=Some(format!("Couldn't save: {e}"));},
                Err(e)=>{let mut d=draft.write();d.pending=false;d.notice=Some(format!("Couldn't confirm the save: {e}. Saving again won't create a duplicate."));},
            }
        });
    });
    let conversion_source = source.clone();
    let convert = use_callback(move |()| {
        if !can_action || converting() {
            return;
        }
        let request = ResolveScheduleTime {
            local_datetime: once_local(),
            timezone: once_zone(),
            ambiguous: AmbiguousTime::Earlier,
            gap: GapTime::Skip,
        };
        let token = draft.peek().activity.edit.clone();
        let source = conversion_source.clone();
        converting.set(true);
        source.clone().spawn(async move {
            let result = match endpoint(&source) {
                Ok(c) => c.resolve_schedule_time(request.clone()).await,
                Err(e) => Err(e),
            };
            if !source.runtime_current() {
                return;
            }
            converting.set(false);
            if !draft.peek().activity.accepts(&token) {
                return;
            }
            let mut d = draft.write();
            match result {
                Ok(result) => {
                    if let Some(at) = result.at {
                        d.once = at.to_string();
                        d.definition.timing = ScheduleTiming::Once {
                            at,
                            timezone: request.timezone.clone(),
                        };
                        d.changed();
                        d.notice = Some(format!(
                            "Selected {} in {}. UTC timestamp {at}.",
                            request.local_datetime, request.timezone
                        ));
                    } else {
                        d.notice = Some(
                            "This time is skipped by daylight saving. Choose another time.".into(),
                        );
                    }
                }
                Err(e) => d.notice = Some(e.to_string()),
            }
        });
    });
    let pause_source = source.clone();
    let toggle_pause = use_callback(move |()| {
        if !can_action || draft.peek().dirty() {
            return;
        }
        let target = ScheduleMutation {
            id: draft.peek().id.clone(),
            expected_revision: draft.peek().revision(),
        };
        let paused = !draft.peek().definition.paused;
        let source = pause_source.clone();
        draft.write().pending = true;
        source.clone().spawn(async move {
            let result = match endpoint(&source) {
                Ok(c) => c.pause_schedule(PauseSchedule { target, paused }).await,
                Err(e) => Err(e),
            };
            if !source.runtime_current() {
                return;
            }
            let mut d = draft.write();
            d.pending = false;
            match result {
                Ok(view) => {
                    d.definition.paused = view.definition.paused;
                    d.accepted(view.clone());
                    on_saved.call(view);
                }
                Err(e) => d.notice = Some(e.to_string()),
            }
        });
    });
    let run_source = source.clone();
    let run = use_callback(move |()| {
        if !can_action || draft.peek().dirty() || draft.peek().revision() == 0 {
            return;
        }
        let source = run_source.clone();
        draft.write().pending = true;
        source.clone().spawn(async move {
            let result = async {
                let c = endpoint(&source)?;
                let retained = draft.peek().manual.clone();
                let request = if let Some(request) = retained {
                    request
                } else {
                    let operation_id = c.schedule_operation_id().await?;
                    if !source.runtime_current() {
                        return Err(ClientError::StaleContext);
                    }
                    let request = RunScheduleNow {
                        target: ScheduleMutation {
                            id: draft.peek().id.clone(),
                            expected_revision: draft.peek().revision(),
                        },
                        operation_id,
                    };
                    draft.write().manual = Some(request.clone());
                    request
                };
                c.run_schedule_now(request).await
            }
            .await;
            if !source.runtime_current() {
                return;
            }
            let settled = crate::features::settings_services::write_settled(&result);
            let mut d = draft.write();
            d.pending = false;
            if settled { d.manual = None; }
            match result {
                Ok(view) => {
                    d.manual = None;
                    d.notice = Some(occurrence_notice(&view));
                }
                Err(e) => {
                    d.notice = Some(if settled {
                        format!("Run now was refused: {e}. Review the saved schedule before trying again.")
                    } else {
                        format!("Couldn't confirm Run now: {e}. Trying again won't start a second run.")
                    })
                }
            }
        });
    });
    let remove_source = source.clone();
    let remove = use_callback(move |()| {
        if !can_action {
            return;
        }
        confirm_remove.set(false);
        let source = remove_source.clone();
        let target = ScheduleMutation {
            id: draft.peek().id.clone(),
            expected_revision: draft.peek().revision(),
        };
        draft.write().pending = true;
        source.clone().spawn(async move {
            let result = match endpoint(&source) {
                Ok(c) => c.retire_schedule(target).await,
                Err(e) => Err(e),
            };
            if !source.runtime_current() {
                return;
            }
            let mut d = draft.write();
            d.pending = false;
            match result {
                Ok(view) => {
                    d.accepted(view.clone());
                    on_saved.call(view);
                }
                Err(e) => d.notice = Some(format!("Couldn't confirm the removal: {e}")),
            }
        });
    });
    let model_choices = {
        let s = app.read();
        let accounts = &s.auth.accounts;
        s.account_catalogs
            .iter()
            .flat_map(|((provider, account), catalog)| {
                catalog
                    .models
                    .iter()
                    .filter(|model| model.is_conversation())
                    .map(move |model| {
                        let account_label = accounts
                            .iter()
                            .find(|a| &a.provider_id == provider && &a.id == account)
                            .map_or(account.as_str(), |a| a.label.as_str());
                        (
                            format!("{} · {account_label}", model.label),
                            ScheduleSelection::Direct {
                                provider_id: provider.clone(),
                                account_id: account.clone(),
                                model_id: model.id.clone(),
                            },
                        )
                    })
            })
            .collect::<Vec<_>>()
    };
    let model_value = model_choices
        .iter()
        .position(|(_, selection)| selection == &current.definition.selection)
        .map(|n| n.to_string())
        .unwrap_or("saved".into());
    let models = Rc::new(model_choices);
    let pools = if pool_source
        .read()
        .as_ref()
        .is_some_and(run_view::Source::runtime_current)
    {
        pool_choices()
    } else {
        Vec::new()
    };
    let pool_value = pools
        .iter()
        .position(|p| {
            current.definition.selection
                == ScheduleSelection::Pool {
                    pool_id: p.pool_id.clone(),
                    alias_id: p.alias_id.clone(),
                    revision: p.revision,
                }
        })
        .map(|n| n.to_string())
        .unwrap_or("saved".into());
    let pools = Rc::new(pools);
    let agents = {
        let s = app.read();
        s.agents
            .items
            .iter()
            .filter(|a| a.is_main_agent)
            .map(|a| (a.id.clone(), a.name.clone()))
            .collect::<Vec<_>>()
    };
    let daily = match &current.definition.timing {
        ScheduleTiming::Daily {
            timezone,
            hour,
            minute,
            ambiguous,
            gap,
        } => Some((timezone.clone(), *hour, *minute, *ambiguous, *gap)),
        _ => None,
    };
    let once_timing = matches!(current.definition.timing, ScheduleTiming::Once { .. });
    let project_work = matches!(
        current.definition.timing,
        ScheduleTiming::AfterProjectWork { .. }
    );
    let timing_value = if daily.is_some() {
        "daily"
    } else if project_work {
        "project_work"
    } else {
        "once"
    };
    let project_outcomes = match &current.definition.timing {
        ScheduleTiming::AfterProjectWork { outcomes } => outcomes.clone(),
        _ => Vec::new(),
    };
    let workflow_pinned = current.definition.workflow.is_some();
    rsx! {
        if desktop {
            Button { class: "desktop-schedule-scrim", tabindex: "-1", aria_label: "Close schedule editor", disabled: current.activity.composing, onclick: move |_| { back.call(()); } }
        }
        Section {class:if desktop {"desktop-schedule-editor"} else {"space-y-4"},inert:(!active).then_some("true"),aria_label:"Schedule editor",role:desktop.then_some("dialog"),aria_modal:desktop.then_some("true"),
            onkeydown:move |event:KeyboardEvent|if event.key()==Key::Escape && !event.is_composing() && back.call(()) {event.prevent_default();event.stop_propagation();},
            if desktop {
                Div { class: "desktop-schedule-head",
                    h2 { if current.definition.name.is_empty() { "New schedule" } else { "{current.definition.name}" } }
                    Button { class: "desktop-sidebar-tool", aria_label: "Close schedule editor", disabled: current.activity.composing, onclick: move |_| { back.call(()); }, crate::components::shared::icons::IconClose {} }
                }
                EditorTabs { tab, editor_key: editor.key, saved: current.revision() > 0, disabled: current.activity.composing }
            } else {
                Button {class:"kanto-button",disabled:current.activity.composing,onclick:move |_|on_back.call(()),"Back to schedules"}
            }
            if stale {
                p {role:"status","This form is from an earlier session and can't be saved."}
                if original_owner {Button {class:"kanto-button",disabled:revalidating() || current.activity.composing,onclick:move |_|revalidate.call(()),"Check session again"}}
                if let Some(notice)=current.notice.clone() {p {role:"status","{notice}"}}
            }
            Div {class:if desktop {"desktop-schedule-content"} else {"contents"},hidden:stale,inert:stale.then_some("true"),
            Div {class:if desktop {"desktop-schedule-body"} else {"contents"},
                if retired {p {role:"status","Schedule removed."}}
                Fieldset {class:"space-y-3 border-0 p-0",disabled:retired,
                    oncompositionstart:move |_|draft.write().activity.composition(true),oncompositionend:move |_|draft.write().activity.composition(false),
                    EditorPage { desktop, shown: tab() == 0, name: "Task",
                    label {class:"block","Name",Input {class:"kanto-field w-full",value:current.definition.name.clone(),oninput:move |e:FormEvent|{let mut d=draft.write();d.definition.name=e.value();d.changed();}}}
                    label {class:"block","Prompt",Textarea {class:"kanto-field min-h-36 w-full",placeholder:if desktop {"What should run?"} else {""},value:display_text(&current.definition.prompt),
                        oninput:move |e:FormEvent|draft.write().observe_prompt(e.value())}}
                    ResourceSelect {label:"Project".to_owned(),value:current.definition.project_directory_id.clone(),choices:choices.projects.clone(),on_change:move |id|{let mut d=draft.write();d.definition.project_directory_id=id;d.changed();}}
                    ResourceSelect {label:if desktop {"Bot".to_owned()} else {"Bot identity".to_owned()},value:current.definition.bot_id.clone(),choices:choices.bots.clone(),on_change:move |id|{let mut d=draft.write();d.definition.bot_id=id;d.changed();}}
                    ResourceSelect {label:if desktop {"Agent".to_owned()} else {"Agent profile".to_owned()},value:current.definition.agent_id.clone(),choices:agents,on_change:move |id|{let mut d=draft.write();d.definition.agent_id=id;d.changed();}}
                    label {class:"block","Model",Select {class:"kanto-field w-full",value:if matches!(current.definition.selection,ScheduleSelection::Direct {..}) {"direct"} else {"pool"},
                        onchange:move |e:FormEvent|{let mut d=draft.write();d.definition.selection=if e.value()=="direct" {ScheduleSelection::Direct {provider_id:String::new(),account_id:String::new(),model_id:String::new()}} else {ScheduleSelection::Pool {pool_id:String::new(),alias_id:String::new(),revision:1}};d.changed();},
                        option {value:"direct","Specific account and model"} option {value:"pool","Pool alias"}
                    }}
                    if matches!(current.definition.selection,ScheduleSelection::Direct {..}) {
                        label {class:"block","Account and model",Select {class:"kanto-field w-full",value:model_value,
                            onchange:{let models=models.clone();move |e:FormEvent|if let Ok(index)=e.value().parse::<usize>() {if let Some((_,selection))=models.get(index) {let mut d=draft.write();d.definition.selection=selection.clone();d.changed();}}},
                            option {value:"saved",disabled:true,"Choose a model, or keep the saved one"}
                            for (index,(label,_)) in models.iter().enumerate() {option {value:"{index}","{label}"}}
                        }}
                        if models.is_empty() {p {role:"status","No model lists are loaded. Open Providers & accounts and refresh."}}
                    } else {
                        label {class:"block","Pool alias",Select {class:"kanto-field w-full",value:pool_value,
                            onchange:{let pools=pools.clone();move |e:FormEvent|if let Ok(index)=e.value().parse::<usize>() {if let Some(p)=pools.get(index) {let mut d=draft.write();d.definition.selection=ScheduleSelection::Pool {pool_id:p.pool_id.clone(),alias_id:p.alias_id.clone(),revision:p.revision};d.changed();}}},
                            option {value:"saved",disabled:true,"Choose a pool alias, or keep the saved one"}
                            for (index,pool) in pools.iter().enumerate() {option {value:"{index}","{pool.label}"}}
                        }}
                        Button { class:"kanto-button", disabled: !can_action || pool_loading(), onclick: move |_| load_pools.call(false), "Load pool aliases" }
                        if pool_after.read().is_some() { Button { class:"kanto-button", disabled: !can_action || pool_loading(), onclick: move |_| load_pools.call(true), "More pool aliases" } }
                        p {role:"status","Uses this saved pool version."}
                    }
                    }
                    EditorPage { desktop, shown: tab() == 1, name: "When",
                    label {class:"block","Timing",Select {class:"kanto-field w-full",value:timing_value,
                        onchange:move |e:FormEvent|{let mut d=draft.write();d.definition.timing=match e.value().as_str() {"daily"=>ScheduleTiming::Daily {timezone:"UTC".into(),hour:9,minute:0,ambiguous:AmbiguousTime::Earlier,gap:GapTime::Skip},"project_work"=>ScheduleTiming::AfterProjectWork {outcomes:Vec::new()},_=>ScheduleTiming::Once {at:0,timezone:once_zone()}};d.changed();},
                        option {value:"daily","Every day"} option {value:"once","Once"}
                        if workflow_pinned {option {value:"project_work","After project work finishes"}}
                    }}
                    if let Some((timezone,hour,minute,ambiguous,gap))=daily {
                        label {class:"block","Timezone",Input {class:"kanto-field w-full",value:timezone,
                            oninput:move |e:FormEvent|{let mut d=draft.write();if let ScheduleTiming::Daily {timezone,..}=&mut d.definition.timing {*timezone=e.value();}d.changed();}}}
                        p {class:"text-kanto-muted","Use a timezone such as Europe/London or UTC+02:00."}
                        if desktop {
                            label { class: "block", "Time", Input { class: "kanto-field w-full", r#type: "time", value: format!("{hour:02}:{minute:02}"),
                                oninput: move |event: FormEvent| {
                                    let value = event.value();
                                    if let Some((hour, minute)) = value.split_once(':').and_then(|(hour, minute)| Some((hour.parse::<u8>().ok()?, minute.parse::<u8>().ok()?))) {
                                        let mut d = draft.write();
                                        if let ScheduleTiming::Daily { hour: h, minute: m, .. } = &mut d.definition.timing { *h = hour; *m = minute; }
                                        d.changed();
                                    }
                                }
                            } }
                        } else {
                        Div {class:"flex flex-wrap gap-3",
                            label {"Hour (0–23)",Input {class:"kanto-field",r#type:"number",min:"0",max:"23",value:"{hour}",oninput:move |e:FormEvent|if let Ok(n)=e.value().parse::<u8>() {let mut d=draft.write();if let ScheduleTiming::Daily {hour,..}=&mut d.definition.timing {*hour=n;}d.changed();}}}
                            label {"Minute (0–59)",Input {class:"kanto-field",r#type:"number",min:"0",max:"59",value:"{minute}",oninput:move |e:FormEvent|if let Ok(n)=e.value().parse::<u8>() {let mut d=draft.write();if let ScheduleTiming::Daily {minute,..}=&mut d.definition.timing {*minute=n;}d.changed();}}}
                        }
                        }
                        label {class:"block","When clocks go back",Select {class:"kanto-field w-full",value:if ambiguous==AmbiguousTime::Earlier {"earlier"} else {"later"},onchange:move |e:FormEvent|{let mut d=draft.write();if let ScheduleTiming::Daily {ambiguous,..}=&mut d.definition.timing {*ambiguous=if e.value()=="earlier" {AmbiguousTime::Earlier} else {AmbiguousTime::Later};}d.changed();},option {value:"earlier","Run at the first time"}option {value:"later","Run at the second time"}}}
                        label {class:"block","When clocks go forward",Select {class:"kanto-field w-full",value:if gap==GapTime::Skip {"skip"} else {"next"},onchange:move |e:FormEvent|{let mut d=draft.write();if let ScheduleTiming::Daily {gap,..}=&mut d.definition.timing {*gap=if e.value()=="skip" {GapTime::Skip} else {GapTime::NextValid};}d.changed();},option {value:"skip","Skip that day"}option {value:"next","Run at the next valid time"}}}
                    }
                    if once_timing {
                        label {class:"block","Date and time",Input {class:"kanto-field w-full",r#type:"datetime-local",value:once_local(),oninput:move |e:FormEvent|{once_local.set(e.value());let mut d=draft.write();d.once.clear();d.changed();}}}
                        label {class:"block","Timezone",Input {class:"kanto-field w-full",value:once_zone(),oninput:move |e:FormEvent|{once_zone.set(e.value());let mut d=draft.write();d.once.clear();d.changed();}}}
                        Button {class:"kanto-button",disabled:!can_action || converting() || once_local().is_empty(),onclick:move |_|convert.call(()),"Use this date/time"}
                        if !current.once.is_empty() {p {class:"text-kanto-muted","Saved time (UTC): {current.once}"}}
                        p {class:"text-kanto-muted","Times use the selected timezone on the machine, not this device's timezone."}
                    }
                    if project_work {
                        Div {class:"space-y-2",
                            p {class:"text-kanto-muted","Runs after main project work finishes, not after subagent or background work."}
                            for (outcome,label) in PROJECT_WORK_OUTCOMES {
                                label {class:"flex min-h-11 items-center gap-2",Input {r#type:"checkbox",checked:project_outcomes.contains(&outcome),onchange:move |e:FormEvent|{let mut d=draft.write();if let ScheduleTiming::AfterProjectWork {outcomes}=&mut d.definition.timing {*outcomes=with_outcome(outcomes.as_slice(),outcome,e.checked());}d.changed();}},"{label}"}
                            }
                            p {class:"text-kanto-muted","Choose at least one outcome."}
                        }
                    }
                    label {class:"block","If the last run is still going",Select {class:"kanto-field w-full",value:if current.definition.overlap==OverlapPolicy::QueueOne {"queue"} else {"skip"},onchange:move |e:FormEvent|{let mut d=draft.write();d.definition.overlap=if e.value()=="queue" {OverlapPolicy::QueueOne} else {OverlapPolicy::SkipWhileActive};d.changed();},option {value:"skip","Skip this run"}option {value:"queue","Run it after; skip any more"}}}
                    MissedEditor {draft}
                    if desktop { label {class:"flex min-h-11 items-center gap-2",Input {r#type:"checkbox",role:"switch",checked:!current.definition.paused,aria_label:"Schedule on",onchange:move |e:FormEvent|{let mut d=draft.write();d.definition.paused=!e.checked();d.changed();}},"On"} }
                    }
                    EditorPage { desktop, shown: tab() == 2, name: "Limits",
                    label {class:"block","Access",Select {class:"kanto-field w-full",value:current.definition.access_scope.as_str(),onchange:move |e:FormEvent|{let mut d=draft.write();d.definition.access_scope=match e.value().as_str() {"auto_review"=>AccessScope::AutoReview,"full_access"=>AccessScope::FullAccess,"workspace_write"=>AccessScope::WorkspaceWrite,_=>AccessScope::ReadOnly};d.changed();},option {value:"read_only","Read only"}option {value:"workspace_write","Workspace write"}option {value:"auto_review","Auto-review"}option {value:"full_access","Full access"}}}
                    p {class:"text-kanto-muted","Limits apply to each run and its workers."}
                    Div {class:"grid grid-cols-2 gap-3",
                        for (index,label) in ["Model attempts","Tool operations","Parallel workers","Elapsed seconds"].iter().enumerate() {
                            label {"{label}",Input {class:"kanto-field w-full",inputmode:"numeric",value:current.numbers[index].clone(),oninput:move |e:FormEvent|{let mut d=draft.write();d.numbers[index]=e.value();d.changed();}}}
                        }
                    }
                    }
                    if !desktop { label {class:"flex min-h-11 items-center gap-2",Input {r#type:"checkbox",checked:current.definition.paused,onchange:move |e:FormEvent|{let mut d=draft.write();d.definition.paused=e.checked();d.changed();}},"Save paused"} }
                }
                if desktop {
                    EditorPage { desktop, shown: tab() == 3, name: "Runs",
                        if current.baseline.is_some() {Activity {app,scope:Rc::new(owner_scope()),id:current.id.clone(),active:active && !stale && tab() == 3}}
                    }
                }
                if let Some(reason)=current.baseline.as_ref().and_then(|v|v.support_reason.clone()) {p {role:"status","{reason}"}}
                if let Some(notice)=current.notice.clone() {p {role:"status","{notice}"}}
            }
                Div {class:if desktop {"desktop-schedule-foot"} else {"flex flex-wrap items-center gap-2"},
                    if !desktop { Button {class:"kanto-button",disabled:!can_action || !current.dirty(),onclick:move |_|confirm_discard.set(true),"Discard changes"} }
                    Button {class:if desktop {"kanto-button desktop-schedule-save"} else {"kanto-button"},disabled:!can_action || (!current.dirty() && current.unconfirmed_save.is_none()) || current.conflict.is_some(),onclick:move |_|save.call(()),if current.unconfirmed_save.is_some() {"Check if it saved"} else if desktop {if current.revision() > 0 {"Save"} else {"Create"}} else {"Save schedule"}}
                    if current.revision()>0 {
                        if !desktop { Button {class:"kanto-button",disabled:!can_action || current.dirty() || (current.definition.paused && unavailable.is_some()),title:unavailable.clone().unwrap_or_default(),onclick:move |_|toggle_pause.call(()),if current.definition.paused {"Resume"} else {"Pause"}} }
                        Button {class:if desktop {"kanto-button desktop-schedule-run"} else {"kanto-button"},disabled:!can_action || current.dirty() || unavailable.is_some(),title:unavailable.clone().unwrap_or_default(),onclick:move |_|confirm_run.set(true),if current.manual.is_some() {"Check Run now status"} else {"Run now"}}
                        Button {class:if desktop {"kanto-button text-kanto-danger desktop-schedule-remove"} else {"kanto-button text-kanto-danger"},disabled:!can_action,onclick:move |_|confirm_remove.set(true),if desktop {"Remove"} else {"Remove schedule"}}
                    }
                    if desktop { Button { class: "kanto-button desktop-schedule-cancel", disabled: current.activity.composing, onclick: move |_| { back.call(()); }, "Cancel" } }
                }
                if !desktop {
                    if current.baseline.is_some() {Activity {app,scope:Rc::new(owner_scope()),id:current.id.clone(),active:active && !stale}}
                }
                crate::primitives::motion::Presented { open: active && !stale && confirm_run(),
                if active && !stale && confirm_run() {
                    crate::features::dialogs::ConfirmSettingsActionDialog { title: "Run this saved schedule now?".to_owned(),
                        description: format!("Run {} on the selected machine with {} access, up to {} model attempts, {} tool actions and {} seconds?", current.definition.name, current.definition.access_scope.as_str(), current.definition.limits.model_attempts, current.definition.limits.tool_calls, current.definition.limits.elapsed_seconds),
                        action: "Run now".to_owned(), on_cancel: move |_| confirm_run.set(false), on_confirm: move |_| { confirm_run.set(false); run.call(()); }
                    }
                }
                }
                crate::primitives::motion::Presented { open: active && !stale && confirm_remove(),
                if active && !stale && confirm_remove() {
                    crate::features::dialogs::ConfirmSettingsActionDialog {title:"Remove schedule?".to_owned(),description:"Upcoming runs stop. Run history is kept.".to_owned(),action:"Remove".to_owned(),on_cancel:move |_|confirm_remove.set(false),on_confirm:move |_|remove.call(())}
                }
                }
                crate::primitives::motion::Presented { open: active && !stale && confirm_discard(),
                if active && !stale && confirm_discard() {
                    crate::features::dialogs::ConfirmSettingsActionDialog {title:"Discard schedule edits?".to_owned(),description:"Discard your changes to this schedule?".to_owned(),action:"Discard edits".to_owned(),on_cancel:move |_|confirm_discard.set(false),on_confirm:move |_| {
                        if draft.peek().activity.composing {return;}
                        let old=draft.peek().clone();let mut restored=Draft::new(old.id,old.baseline);restored.manual=old.manual;restored.unconfirmed_save=old.unconfirmed_save;
                        draft.set(restored);confirm_discard.set(false);
                    }}
                }
                }
                crate::primitives::motion::Presented { open: active && !stale && current.conflict.is_some(),
                if active && !stale && current.conflict.is_some() {ConflictDialog {draft}}
                }
            }
        }
    }
}
#[component]
fn EditorPage(desktop: bool, shown: bool, name: String, children: Element) -> Element {
    if !desktop {
        return children;
    }
    rsx! { Div { class: "desktop-schedule-fields", hidden: !shown, inert: (!shown).then_some(""), role: "tabpanel", aria_label: name, {children} } }
}

#[component]
fn EditorTabs(mut tab: Signal<usize>, editor_key: usize, saved: bool, disabled: bool) -> Element {
    let count = if saved { 4 } else { 3 };
    rsx! {
        Div { class: "desktop-schedule-tabs", role: "tablist", aria_label: "Schedule",
            for (index, label) in ["Task", "When", "Limits", "Runs"].into_iter().enumerate().take(count) {
                Button { id: "schedule-{editor_key}-tab-{index}", role: "tab", aria_selected: tab() == index,
                    tabindex: if tab() == index { "0" } else { "-1" }, disabled,
                    onclick: move |_| tab.set(index),
                    onkeydown: move |event: KeyboardEvent| {
                        let next = match event.key() {
                            Key::ArrowRight => (index + 1) % count,
                            Key::ArrowLeft => (index + count - 1) % count,
                            Key::Home => 0,
                            Key::End => count - 1,
                            _ => return,
                        };
                        event.prevent_default(); event.stop_propagation();
                        tab.set(next);
                        crate::primitives::focus::request(&format!("schedule-{editor_key}-tab-{next}"));
                    }, "{label}"
                }
            }
        }
    }
}

#[cfg(test)]
mod desktop_tests {
    use super::*;

    #[test]
    fn new_schedule_tabs_do_not_offer_runs_before_save() {
        fn fixture() -> Element {
            let tab = use_signal(|| 0);
            rsx! { EditorTabs { tab, editor_key: 7, saved: false, disabled: false } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert_eq!(html.matches("role=\"tab\"").count(), 3);
        assert!(html.contains(">Task</button>"));
        assert!(html.contains(">When</button>"));
        assert!(html.contains(">Limits</button>"));
        assert!(!html.contains(">Runs</button>"));
        assert_eq!(html.matches("tabindex=\"0\"").count(), 1);
    }

    #[test]
    fn saved_schedule_exposes_runs_and_the_selected_tab() {
        fn fixture() -> Element {
            let tab = use_signal(|| 3);
            rsx! { EditorTabs { tab, editor_key: 8, saved: true, disabled: false } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert_eq!(html.matches("role=\"tab\"").count(), 4);
        let runs = html
            .split("<button")
            .find(|tag| tag.contains("id=\"schedule-8-tab-3\""))
            .unwrap();
        let attributes = runs.split('>').next().unwrap();
        assert!(attributes.contains("aria-selected=true"), "{attributes}");
        assert!(runs.contains(">Runs</button>"));
    }
}

#[component]
fn ResourceSelect(
    label: String,
    value: Option<String>,
    choices: Vec<(String, String)>,
    on_change: EventHandler<Option<String>>,
) -> Element {
    let saved = value
        .clone()
        .filter(|id| !choices.iter().any(|(i, _)| i == id));
    rsx! {label {class:"block","{label}",Select {class:"kanto-field w-full",value:value.unwrap_or_default(),onchange:move |e:FormEvent|on_change.call((!e.value().is_empty()).then(||e.value())),
        option {value:"","None (use machine defaults)"}
        if let Some(saved)=saved {option {value:saved.clone(),"Saved: {saved} (unavailable)"}}
        for (id,label) in choices {option {value:id,"{label}"}}
    }}}
}
#[component]
fn MissedEditor(mut draft: Signal<Draft>) -> Element {
    let policy = draft().definition.missed;
    let (latest, tolerance) = match policy {
        MissedPolicy::Skip { grace_seconds } => (false, grace_seconds),
        MissedPolicy::Latest { within_seconds } => (true, within_seconds),
    };
    rsx! {
        label {class:"block","If the machine was off",Select {class:"kanto-field w-full",value:if latest {"latest"} else {"skip"},onchange:move |e:FormEvent|{let mut d=draft.write();d.definition.missed=if e.value()=="latest" {MissedPolicy::Latest {within_seconds:tolerance}} else {MissedPolicy::Skip {grace_seconds:tolerance}};d.changed();},option {value:"skip","Skip missed runs"}option {value:"latest","Run the last missed one if it isn't too late"}}}
        label {class:"block","Too late after (seconds, up to 7 days)",Input {class:"kanto-field w-full",inputmode:"numeric",value:"{tolerance}",oninput:move |e:FormEvent|if let Ok(n)=e.value().parse::<u32>() {let mut d=draft.write();d.definition.missed=if latest {MissedPolicy::Latest {within_seconds:n}} else {MissedPolicy::Skip {grace_seconds:n}};d.changed();}}}
    }
}
#[component]
fn ConflictDialog(mut draft: Signal<Draft>) -> Element {
    // Resolving clears the conflict; keep it on screen while the dialog leaves.
    let Some(conflict) = crate::primitives::motion::use_retained(draft().conflict) else {
        return rsx! {};
    };
    rsx! {
        Div {class:"fixed inset-0 z-[5000] grid place-items-center bg-[var(--kanto-scrim)] p-4",role:"presentation",
            onclick:move |_|if !draft.peek().activity.composing {draft.write().conflict=None;},
            onkeydown:move |event:KeyboardEvent|if event.key()==Key::Escape && !event.is_composing() && !draft.peek().activity.composing {event.prevent_default();event.stop_propagation();draft.write().conflict=None;},
            Section {class:"kanto-dialog max-h-[85vh] overflow-auto",role:"dialog",aria_modal:"true",aria_label:"Resolve schedule conflict",onclick:move |event:MouseEvent|event.stop_propagation(),
                h3 {"Schedule changed"}p {"Changes that don't overlap were merged. Review the rest, then save."}
                details {summary {"Your prompt"}pre {class:"whitespace-pre-wrap","{conflict.local.prompt}"}}
                details {summary {"Saved prompt"}pre {class:"whitespace-pre-wrap","{conflict.latest.definition.prompt}"}}
                for field in conflict.fields.clone() {
                    Div {class:"flex min-h-11 flex-wrap items-center gap-2",span {"{field}"}
                        pre {class:"w-full whitespace-pre-wrap",{format!("Your field: {}\nSaved field: {}",serde_json::to_value(&conflict.local).ok().and_then(|v|v.get(field).cloned()).unwrap_or_default(),serde_json::to_value(&conflict.latest.definition).ok().and_then(|v|v.get(field).cloned()).unwrap_or_default())}}
                        Button {class:"kanto-button",onclick:move |_|if let Some(c)=draft.write().conflict.as_mut() {c.choose(field,true);},"Keep my field"}
                        Button {class:"kanto-button",onclick:move |_|if let Some(c)=draft.write().conflict.as_mut() {c.choose(field,false);},"Use saved field"}
                    }
                }
                Div {class:"mt-4 flex gap-2",
                    Button {class:"kanto-button",autofocus:true,onclick:move |_|draft.write().conflict=None,"Keep my edits"}
                    Button {class:"kanto-button",disabled:!conflict.fields.is_empty() || draft().activity.composing,onclick:move |_| {
                        let Some(c)=draft.peek().conflict.clone() else {return;};if !c.fields.is_empty() {return;}
                        let mut next=Draft::new(c.latest.id.clone(),Some(c.latest));next.definition=c.merged;
                        next.numbers=[next.definition.limits.model_attempts.to_string(),next.definition.limits.tool_calls.to_string(),next.definition.limits.parallel_workers.to_string(),next.definition.limits.elapsed_seconds.to_string()];
                        if let ScheduleTiming::Once {at,..}=next.definition.timing {next.once=at.to_string();}
                        next.prompt_variants.insert(display_text(&next.definition.prompt),next.definition.prompt.clone());
                        next.manual=draft.peek().manual.clone();next.changed();draft.set(next);
                    },"Apply resolved fields to this draft"}
                }
            }
        }
    }
}
