//! Feature-owned hook settings. No composer/editor state writes, backend imports or effects from refresh.
mod desktop;
mod form;
use crate::{
    features::{draft::Edit, run_view},
    models::AppState,
    primitives::controls::{Button, Div, Input, Section, Textarea},
};
use dioxus::prelude::*;
pub(crate) use form::{join_command, split_command};
use kanto_client::hooks::HooksConnection;
use kanto_contracts::hooks::*;

#[derive(Clone, Default)]
struct Panel {
    rows: Option<Vec<HookDefinition>>,
    error: Option<String>,
    busy: bool,
    query: String,
    editor: Option<form::Editor>,
    inspection: Option<HookDefinition>,
    import_text: String,
    import_preview: Option<Vec<HookDraft>>,
    import_request: Option<HookImportRequest>,
    duplicate_request: Option<HookDuplicateRequest>,
    import_open: bool,
    generation: Edit,
    uncertain_tests: std::collections::BTreeMap<String, String>,
    inspection_generation: Edit,
}
impl Panel {
    fn test_uncertain(&self) -> bool {
        self.inspection
            .as_ref()
            .is_some_and(|hook| self.uncertain_tests.contains_key(&hook.id))
    }
}
/// The panel's state and actions, handed to the wide layout.
#[derive(Clone, Copy, PartialEq)]
struct Ctl {
    state: Signal<Panel>,
    confirmation: Signal<Option<Confirmation>>,
    preview: Signal<Option<HookTestPreview>>,
    activity: Signal<Option<HookActivityPage>>,
    test_result: Signal<Option<HookGateView>>,
    source: Signal<run_view::Source>,
    reload: Callback<()>,
    create: Callback<Option<usize>>,
    inspect: Callback<HookDefinition>,
    toggle: Callback<HookDefinition>,
    reorder: Callback<(HookDefinition, i32)>,
    begin_test: Callback<()>,
    import: Callback<()>,
}
#[derive(Clone, PartialEq)]
enum Confirmation {
    Delete(HookDefinition),
    Test(HookTestPreview, String),
}
#[component]
pub(crate) fn HooksSettingsPanel(
    app: Signal<AppState>,
    #[props(default = true)] active: bool,
    #[props(default = true)] compact: bool,
) -> Element {
    let source = use_hook(move || run_view::capture(app));
    let source = use_signal(move || source);
    let mut state = use_signal(Panel::default);
    let mut confirmation = use_signal(|| None::<Confirmation>);
    let mut preview = use_signal(|| None::<HookTestPreview>);
    let mut activity = use_signal(|| None::<HookActivityPage>);
    let mut test_result = use_signal(|| None::<HookGateView>);
    let reload = use_callback(move |()| {
        let captured = source();
        if !captured.runtime_current() || state().busy {
            return;
        }
        state.write().busy = true;
        let generation = state().generation;
        captured.clone().spawn(async move {
            let result = match captured.connection.endpoint.as_ref() {
                Ok(endpoint) => endpoint.hooks().await,
                Err(error) => Err(error.clone()),
            };
            if !captured.runtime_current() {
                return;
            }
            let Ok(mut s) = state.try_write() else {
                return;
            };
            if s.generation != generation {
                return;
            }
            s.busy = false;
            match result {
                Ok(rows) => {
                    s.rows = Some(rows);
                    s.error = None;
                }
                Err(error) => s.error = Some(error.to_string()),
            }
        });
    });
    use_effect(use_reactive!(|(active)| {
        if active && state.peek().rows.is_none() && state.peek().error.is_none() {
            reload.call(());
        }
    }));
    let _scope = {
        let s = app.read();
        (
            s.auth.selection_epoch.clone(),
            s.runtime.selection_epoch.clone(),
            s.auth.binding.clone(),
        )
    };
    let stale = !source().runtime_current();
    let (projects, bots) = {
        let s = app.read();
        (
            s.projects
                .registered
                .iter()
                .map(|project| {
                    let label = if project.label.is_empty() {
                        project.path.clone()
                    } else {
                        project.label.clone()
                    };
                    (project.id.clone(), label)
                })
                .collect::<Vec<_>>(),
            s.bots
                .items
                .iter()
                .map(|bot| (bot.id.clone(), bot.name.clone()))
                .collect::<Vec<_>>(),
        )
    };
    let enabled = active && !stale && !state().busy;
    crate::features::back::use_back_handler(move || {
        if !active {
            return false;
        }
        if confirmation.peek().is_some() {
            confirmation.set(None);
            return true;
        }
        if state.peek().inspection.is_some() {
            state.write().inspection = None;
            return true;
        }
        if state.peek().import_open {
            state.write().import_open = false;
            return true;
        }
        // Editor owns its own Back/discard confirmation; never discard a draft here.
        false
    });
    let create = use_callback(move |template: Option<usize>| {
        if !enabled || state().editor.is_some() {
            return;
        }
        let captured = source();
        let project = app.peek().projects.selected_id.clone();
        state.write().busy = true;
        captured.clone().spawn(async move {
            let result = match captured.connection.endpoint.as_ref() {
                Ok(endpoint) => endpoint.hook_identity().await,
                Err(e) => Err(e.clone()),
            };
            if !captured.runtime_current() {
                return;
            }
            let Ok(mut s) = state.try_write() else {
                return;
            };
            s.busy = false;
            match result {
                Ok(id) => s.editor = Some(form::template_editor(id, project, template)),
                Err(e) => s.error = Some(e.to_string()),
            }
        });
    });
    let inspect = use_callback(move |definition: HookDefinition| {
        if !enabled {
            return;
        }
        let generation = Edit::default();
        {
            let mut s = state.write();
            s.inspection = Some(definition.clone());
            s.inspection_generation = generation.clone();
        }
        preview.set(None);
        activity.set(None);
        test_result.set(None);
        let captured = source();
        let id = definition.id.clone();
        let revision = definition.revision;
        let preview_generation = generation.clone();
        captured.clone().spawn(async move {
            let result = match captured.connection.endpoint.as_ref() {
                Ok(endpoint) => endpoint.preview_hook_test(id.clone(), revision).await,
                Err(e) => Err(e.clone()),
            };
            if !captured.runtime_current()
                || !state.try_peek().is_ok_and(|s| {
                    s.inspection_generation == preview_generation
                        && s.inspection
                            .as_ref()
                            .is_some_and(|v| v.id == id && v.revision == revision)
                })
            {
                return;
            }
            match result {
                Ok(value) => preview.set(Some(value)),
                Err(e) => state.write().error = Some(e.to_string()),
            }
        });
        let captured = source();
        let id = definition.id;
        captured.clone().spawn(async move {
            let result = match captured.connection.endpoint.as_ref() {
                Ok(endpoint) => {
                    endpoint
                        .hook_activity(HookActivityRequest {
                            hook_id: Some(id.clone()),
                            before_sequence: None,
                            limit: 50,
                        })
                        .await
                }
                Err(e) => Err(e.clone()),
            };
            if !captured.runtime_current()
                || !state.try_peek().is_ok_and(|s| {
                    s.inspection_generation == generation
                        && s.inspection
                            .as_ref()
                            .is_some_and(|v| v.id == id && v.revision == revision)
                })
            {
                return;
            }
            match result {
                Ok(page) => {
                    // An empty page is NOT evidence that an unacknowledged test never
                    // started. Clear uncertainty only after observing recorded facts.
                    if page.invocations.iter().any(|v| {
                        Some(&v.event_id) == state.peek().uncertain_tests.get(&id)
                            && !matches!(
                                v.state,
                                HookInvocationState::Pending
                                    | HookInvocationState::Running
                                    | HookInvocationState::Unknown
                            )
                    }) {
                        let mut s = state.write();
                        s.uncertain_tests.remove(&id);
                    }
                    activity.set(Some(page));
                }
                Err(e) => state.write().error = Some(e.to_string()),
            }
        });
    });
    let mutate_enable = use_callback(move |definition: HookDefinition| {
        if !enabled {
            return;
        }
        state.write().busy = true;
        let captured = source();
        captured.clone().spawn(async move {
            let result = async {
                let endpoint = captured
                    .connection
                    .endpoint
                    .as_ref()
                    .map_err(Clone::clone)?;
                let mutation_id = endpoint.hook_identity().await?;
                endpoint
                    .enable_hook(HookEnableRequest {
                        id: definition.id,
                        expected_revision: definition.revision,
                        mutation_id,
                        enabled: !definition.enabled,
                    })
                    .await
            }
            .await;
            if !captured.runtime_current() {
                return;
            }
            let Ok(mut s) = state.try_write() else {
                return;
            };
            s.busy = false;
            match result {
                Ok(value) => replace(&mut s.rows, value),
                Err(e) => {
                    s.error = Some(format!(
                        "{} Inspect current support/activity before a new action.",
                        e
                    ))
                }
            }
        });
    });
    let reorder = use_callback(move |(definition, order): (HookDefinition, i32)| {
        if !enabled {
            return;
        }
        state.write().busy = true;
        let captured = source();
        captured.clone().spawn(async move {
            let result = async {
                let endpoint = captured
                    .connection
                    .endpoint
                    .as_ref()
                    .map_err(Clone::clone)?;
                let mutation_id = endpoint.hook_identity().await?;
                let mut draft = definition.draft;
                draft.order = order;
                endpoint
                    .save_hook(HookSaveRequest {
                        id: definition.id,
                        expected_revision: definition.revision,
                        mutation_id,
                        draft,
                    })
                    .await
            }
            .await;
            if !captured.runtime_current() {
                return;
            }
            let Ok(mut s) = state.try_write() else {
                return;
            };
            s.busy = false;
            match result {
                Ok(value) => replace(&mut s.rows, value),
                Err(e) => {
                    s.error = Some(format!(
                        "Couldn't confirm the order change: {e}. Refresh before trying again."
                    ))
                }
            }
        });
    });
    let duplicate = use_callback(move |definition: HookDefinition| {
        if !enabled {
            return;
        }
        state.write().busy = true;
        let captured = source();
        captured.clone().spawn(async move {
            let result = async {
                let endpoint = captured
                    .connection
                    .endpoint
                    .as_ref()
                    .map_err(Clone::clone)?;
                let retained = state.peek().duplicate_request.clone();
                let request = if let Some(request) = retained {
                    if request.source_id != definition.id {
                        return Err(kanto_client::connection::ClientError::InvalidRequest);
                    }
                    request
                } else {
                    let id = endpoint.hook_identity().await?;
                    let request = HookDuplicateRequest {
                        source_id: definition.id,
                        expected_revision: definition.revision,
                        new_id: id.clone(),
                        mutation_id: id,
                    };
                    state.write().duplicate_request = Some(request.clone());
                    request
                };
                endpoint.duplicate_hook(request).await
            }
            .await;
            if !captured.runtime_current() {
                return;
            }
            let Ok(mut s) = state.try_write() else {
                return;
            };
            s.busy = false;
            match result {
                Ok(value) => {
                    s.duplicate_request = None;
                    replace(&mut s.rows, value.clone());
                    s.editor = Some(form::Editor::new(value.id, value.revision, value.draft));
                }
                Err(e) => s.error = Some(e.to_string()),
            }
        });
    });
    let confirm = use_callback(move |()| {
        if !enabled {
            return;
        }
        let Some(action) = confirmation() else {
            return;
        };
        if let Confirmation::Test(preview, id) = &action {
            state
                .write()
                .uncertain_tests
                .insert(preview.definition.id.clone(), id.clone());
        }
        confirmation.set(None);
        state.write().busy = true;
        let captured = source();
        captured.clone().spawn(async move {
            let endpoint = captured.connection.endpoint.as_ref().map_err(Clone::clone);
            let result = match action {
                Confirmation::Delete(definition) => {
                    let id = definition.id.clone();
                    let result = async {
                        let endpoint = endpoint?;
                        let mutation_id = endpoint.hook_identity().await?;
                        endpoint
                            .delete_hook(HookDeleteRequest {
                                id: id.clone(),
                                expected_revision: definition.revision,
                                mutation_id,
                                confirmed: true,
                            })
                            .await
                    }
                    .await;
                    if !captured.runtime_current() || state.try_peek().is_err() {
                        return;
                    }
                    if result.is_ok() {
                        if let Some(rows) = state.write().rows.as_mut() {
                            rows.retain(|r| r.id != id);
                        }
                    }
                    result
                }
                Confirmation::Test(preview, operation_id) => {
                    let hook_id = preview.definition.id.clone();
                    let result = async {
                        let endpoint = endpoint?;
                        endpoint
                            .test_hook(HookTestRequest {
                                id: preview.definition.id,
                                expected_revision: preview.definition.revision,
                                operation_id,
                                confirmed_effects: true,
                            })
                            .await
                    }
                    .await;
                    if !captured.runtime_current() || state.try_peek().is_err() {
                        return;
                    }
                    match result {
                        Ok(value) => {
                            {
                                let mut s = state.write();
                                let uncertain = value.invocations.iter().any(|v| {
                                    matches!(
                                        v.state,
                                        HookInvocationState::Unknown
                                            | HookInvocationState::Pending
                                            | HookInvocationState::Running
                                    )
                                });
                                if !uncertain {
                                    s.uncertain_tests.remove(&hook_id);
                                }
                            }
                            test_result.set(Some(value));
                            Ok(())
                        }
                        Err(error) => {
                            if crate::features::settings_services::write_settled::<()>(&Err(
                                error.clone()
                            )) {
                                state.write().uncertain_tests.remove(&hook_id);
                            }
                            Err(error)
                        }
                    }
                }
            };
            let Ok(mut s) = state.try_write() else {
                return;
            };
            s.busy = false;
            if let Err(error) = result {
                s.error = Some(format!(
                    "{} Outcome may be unknown; inspect activity. No automatic effect retry.",
                    error
                ));
            }
        });
    });
    let begin_test = use_callback(move |()| {
        if !enabled
            || state().test_uncertain()
            || activity().as_ref().is_none_or(|p| {
                p.invocations.iter().any(|v| {
                    matches!(
                        v.state,
                        HookInvocationState::Pending
                            | HookInvocationState::Running
                            | HookInvocationState::Unknown
                    )
                })
            })
        {
            return;
        }
        let Some(value) = preview().filter(|v| v.support.available) else {
            return;
        };
        let captured = source();
        let definition = value.definition.clone();
        let generation = state().inspection_generation;
        captured.clone().spawn(async move {
            let result = match captured.connection.endpoint.as_ref() {
                Ok(endpoint) => endpoint.hook_identity().await,
                Err(e) => Err(e.clone()),
            };
            if !captured.runtime_current()
                || !state.try_peek().is_ok_and(|s| {
                    s.inspection_generation == generation
                        && s.inspection.as_ref().is_some_and(|v| {
                            v.id == definition.id && v.revision == definition.revision
                        })
                })
            {
                return;
            }
            match result {
                Ok(id) => confirmation.set(Some(Confirmation::Test(value, id))),
                Err(error) => state.write().error = Some(error.to_string()),
            }
        });
    });
    let imported = use_callback(move |()| {
        if !enabled {
            return;
        }
        let Some(definitions) = state().import_preview else {
            return;
        };
        state.write().busy = true;
        let captured = source();
        let generation = state().generation;
        captured.clone().spawn(async move {
            let result = async {
                let endpoint = captured
                    .connection
                    .endpoint
                    .as_ref()
                    .map_err(Clone::clone)?;
                let retained = state.peek().import_request.clone();
                let request = if let Some(request) = retained {
                    request
                } else {
                    let mut requests = Vec::new();
                    for draft in definitions {
                        let id = endpoint.hook_identity().await?;
                        requests.push(HookSaveRequest {
                            id: id.clone(),
                            expected_revision: 0,
                            mutation_id: id,
                            draft,
                        });
                    }
                    let request = HookImportRequest {
                        definitions: requests,
                    };
                    state.write().import_request = Some(request.clone());
                    request
                };
                endpoint.import_hooks(request).await
            }
            .await;
            if !captured.runtime_current()
                || !state.try_peek().is_ok_and(|s| s.generation == generation)
            {
                return;
            }
            let Ok(mut s) = state.try_write() else {
                return;
            };
            s.busy = false;
            match result {
                Ok(rows) => {
                    for row in rows {
                        replace(&mut s.rows, row);
                    }
                    s.import_request = None;
                    s.import_preview = None;
                    s.import_open = false;
                }
                Err(e) => s.error = Some(e.to_string()),
            }
        });
    });
    let dialogs = rsx! {
            crate::primitives::motion::Presented { open: active && confirmation().is_some(),
            if active { if let Some(action) = confirmation() {
                crate::features::dialogs::ConfirmSettingsActionDialog {
                    title: match &action { Confirmation::Delete(_) => "Remove hook?".to_owned(), Confirmation::Test(_, _) => "Run an explicit hook test?".to_owned() },
                    description: match &action { Confirmation::Delete(h) => format!("Remove {}? It stops running; its history is kept.", h.draft.name), Confirmation::Test(p, _) => p.consequence.clone() },
                    action: match action { Confirmation::Delete(_) => "Remove hook".to_owned(), Confirmation::Test(_, _) => "Run test action".to_owned() },
                    on_cancel: move |_| confirmation.set(None), on_confirm: move |_| confirm.call(())
                }
            } }
            }
    };
    if !compact {
        let ctl = Ctl {
            state,
            confirmation,
            preview,
            activity,
            test_result,
            source,
            reload,
            create,
            inspect,
            toggle: mutate_enable,
            reorder,
            begin_test,
            import: imported,
        };
        return rsx! { desktop::HooksPage { ctl, active, stale, enabled, projects, bots, dialogs } };
    }
    let content = state();
    let test_uncertain = content.test_uncertain();
    rsx! {
        style { {include_str!("hooks/hooks.css")} }
        Section { class: "hooks-settings", inert: (!active).then_some("true"), aria_hidden: !active,
            if stale { p { role: "alert", "The machine or session changed. Your edits weren't applied." } }
            if let Some(error) = content.error { p { role: "alert", "{error}" } }
            if let Some(editor) = content.editor {
                HookEditor { key: "{editor.id}", initial: editor, source, active: active && !stale, compact,
                    projects: projects.clone(), bots: bots.clone(),
                    on_back: move |_| state.write().editor = None,
                    on_saved: move |definition: HookDefinition| replace(&mut state.write().rows, definition) }
            } else if content.import_open {
                { let body = rsx! {
                h3 { "Review import" }
                p { class: "text-sm text-kanto-muted", "Paste a JSON list of hooks. Imported hooks start off." }
                Textarea { class: "hooks-control min-h-40 font-mono", value: content.import_text, disabled: !enabled || content.import_request.is_some(), spellcheck: "false",
                    oninput: move |e: FormEvent| { let mut s = state.write(); s.import_text = e.value(); s.import_preview = None; s.generation = Edit::default(); } }
                Button { disabled: !enabled, onclick: move |_| {
                    let result = serde_json::from_str::<Vec<HookDraft>>(&state().import_text);
                    let mut s = state.write(); match result { Ok(drafts) if !drafts.is_empty() && drafts.len() <= 32 => s.import_preview = Some(drafts), _ => s.error = Some("Paste a JSON array of 1–32 hooks.".into()) }
                }, "Preview definitions" }
                if let Some(drafts) = content.import_preview { for draft in drafts { details { summary { "{draft.name} · {draft.event.label()} · {draft.action.label()} · disabled after import" }
                        pre { class: "whitespace-pre-wrap break-words text-xs", {serde_json::to_string_pretty(&draft).unwrap_or_else(|_| "Preview unavailable; do not import.".into())} }
                    } }
                    Button { disabled: !enabled, onclick: move |_| imported.call(()), "Import disabled hooks" }
                }
                Button { disabled: !enabled, onclick: move |_| state.write().import_open = false, "Back — keep import text" }
                };
                if compact { body } else { rsx! {
                    crate::features::dialogs::SettingsDialog { title: "Import hooks", subtitle: "Imported hooks start off", desktop: true, large: true, blocked: content.import_request.is_some(), on_close: move |_| state.write().import_open = false, {body} }
                } }
                }
            } else if let Some(definition) = content.inspection {
                Div { class: "flex flex-wrap items-center gap-3", Button { onclick: move |_| state.write().inspection = None, "Back" }, h3 { "{definition.draft.name}" } }
                if let Some(preview) = preview() { p { "{preview.support.reason}" } p { class: "text-sm text-kanto-muted", "{preview.consequence}" }
                    Button { disabled: !enabled || !preview.support.available || test_uncertain || activity().as_ref().is_none_or(|p| p.invocations.iter().any(|v| matches!(v.state, HookInvocationState::Pending | HookInvocationState::Running | HookInvocationState::Unknown))), onclick: move |_| begin_test.call(()), "Test saved action…" }
                    if test_uncertain { p { role: "status", "Couldn't get the test result. Check Activity before testing again." } }
                }
                if let Some(result) = test_result() { p { role: "status", "{result.explanation}" } for invocation in result.invocations { p { "{invocation.state.label()} · {invocation.summary}" } } }
                Button { disabled: !enabled, onclick: move |_| inspect.call(definition.clone()), "Refresh activity and support" }
                if let Some(page) = activity() {
                    if page.invocations.is_empty() { p { "No recorded invocations in this page." } }
                    for invocation in page.invocations {
                        Div { class: "border-b border-kanto-border py-3", p { "{invocation.event.label()} · {invocation.state.label()}" }
                            p { class: "text-sm", "{invocation.summary}" }
                            p { class: "text-xs text-kanto-muted", "Ran at {invocation.started_at} · version {invocation.definition_revision}" }
                            if let Some(ms) = invocation.duration_ms { p { class: "text-xs", "{ms} ms" } }
                            if invocation.output_withheld { p { class: "text-xs text-kanto-muted", "Output is hidden because scripts can print secrets." } }
                        }
                    }
                    if let Some(before) = page.next_before {
                        Button { disabled: !enabled, onclick: move |_| {
                            let captured = source(); let id = state().inspection.map(|v| v.id); let generation = state().inspection_generation; captured.clone().spawn(async move {
                                let result = match captured.connection.endpoint.as_ref() { Ok(endpoint) => endpoint.hook_activity(HookActivityRequest { hook_id: id.clone(), before_sequence: Some(before), limit: 50 }).await, Err(e) => Err(e.clone()) };
                                if !captured.runtime_current() || !state.try_peek().is_ok_and(|s| s.inspection_generation == generation && s.inspection.as_ref().map(|v| v.id.clone()) == id) { return; }
                                match result { Ok(page) => activity.set(Some(page)), Err(e) => state.write().error = Some(e.to_string()) }
                            });
                        }, "Older activity" }
                    }
                }
            } else {
                Div { class: "settings-hooks-toolbar mb-6 flex flex-wrap items-center gap-2",
                    Input { class: "hooks-control flex-1", aria_label: "Search hooks", placeholder: "Search hooks", value: content.query.clone(),
                        oninput: move |e: FormEvent| state.write().query = e.value() }
                    Button { disabled: !enabled, onclick: move |_| state.write().import_open = true, "Import" }
                    Button { disabled: !enabled, onclick: move |_| create.call(None), if !compact { crate::components::shared::icons::IconPlus {} } else { "+ " } "New hook" }
                }
                if let Some(rows) = content.rows {
                    if rows.is_empty() { Div { class: "rounded-xl border border-kanto-border bg-kanto-panel p-8 text-center text-xs text-kanto-muted", "No hooks yet" } }
                    for (index, row) in rows.iter().enumerate().filter(|(_, r)| format!("{} {} {}", r.draft.name, r.draft.event.label(), r.draft.action.label()).to_lowercase().contains(&content.query.to_lowercase())) {
                        HookRow { key: "{row.id}", definition: row.clone(), enabled,
                            up: index.checked_sub(1).and_then(|i| rows[i].draft.order.checked_sub(1)),
                            down: rows.get(index + 1).and_then(|r| r.draft.order.checked_add(1)),
                            on_move: move |r| reorder.call(r),
                            on_edit: move |r: HookDefinition| state.write().editor = Some(form::Editor::new(r.id, r.revision, r.draft)),
                            on_inspect: move |r| inspect.call(r), on_enable: move |r| mutate_enable.call(r),
                            on_duplicate: move |r| duplicate.call(r), on_remove: move |r| confirmation.set(Some(Confirmation::Delete(r))) }
                    }
                } else if !content.busy { p { role: "status", "Couldn't load hooks. Refresh to try again." } }
                Div { class: "settings-hooks-templates mt-7",
                    h2 { class: "mb-3 text-[13px] font-medium text-kanto-muted", "Add from a template" }
                    Div { class: "settings-hook-template-grid grid gap-2 md:grid-cols-3",
                        for (index, (name, detail, icon)) in form::TEMPLATES.iter().enumerate() {
                            Button { class: "grid gap-2 rounded-xl border border-kanto-border bg-kanto-panel p-3 text-left", disabled: !enabled,
                                onclick: move |_| create.call(Some(index)),
                                crate::features::settings_controls::SettingsMenuIcon { name: *icon }
                                span { class: "text-[13px] font-medium", "{name}" }
                                small { class: "text-xs text-kanto-muted", "{detail}" }
                            }
                        }
                    }
                }
                details { class: "settings-release-more mt-4", summary { "Hook permissions" }
                    p { class: "text-xs text-kanto-muted", "Checks and actions that run when something happens. Hooks don't run in bot or connector chats unless the bot allows it." }
                    Button { disabled: !enabled, onclick: move |_| reload.call(()), "Refresh" }
                }
            }
            {dialogs}
        }
    }
}
fn replace(rows: &mut Option<Vec<HookDefinition>>, value: HookDefinition) {
    let Some(rows) = rows.as_mut() else {
        return;
    }; // One ACK is not a complete list snapshot.
    if let Some(row) = rows.iter_mut().find(|r| r.id == value.id) {
        if row.revision <= value.revision {
            *row = value;
        }
    } else {
        rows.push(value);
    }
    rows.sort_by(|a, b| (a.draft.order, &a.id).cmp(&(b.draft.order, &b.id)));
}
#[component]
fn HookRow(
    definition: HookDefinition,
    enabled: bool,
    up: Option<i32>,
    down: Option<i32>,
    on_move: EventHandler<(HookDefinition, i32)>,
    on_edit: EventHandler<HookDefinition>,
    on_inspect: EventHandler<HookDefinition>,
    on_enable: EventHandler<HookDefinition>,
    on_duplicate: EventHandler<HookDefinition>,
    on_remove: EventHandler<HookDefinition>,
) -> Element {
    let edit = definition.clone();
    let inspect = definition.clone();
    let switch = definition.clone();
    let duplicate = definition.clone();
    let remove = definition.clone();
    let move_up = definition.clone();
    let move_down = definition.clone();
    rsx! { Div { class: "mb-2 rounded-xl border border-kanto-border bg-kanto-panel",
        Div { class: "settings-tool-row flex items-center gap-3",
            span { class: "grid size-7 shrink-0 place-items-center rounded-md bg-kanto-raised", crate::features::settings_controls::SettingsMenuIcon { name: "hooks" } }
            Button { class: "min-w-0 flex-1 bg-transparent text-left", disabled: !enabled, onclick: move |_| on_edit.call(edit.clone()),
                span { class: "block text-[13px] font-medium", "{definition.draft.name}" }
                small { class: "block text-xs text-kanto-muted", "{definition.draft.event.label()} · {definition.draft.action.label()}" }
            }
            Button { class: "bg-transparent text-kanto-muted", aria_label: "Move hook up", disabled: !enabled || up.is_none(), onclick: move |_| { if let Some(order) = up { on_move.call((move_up.clone(), order)); } }, "↑" }
            Button { class: "bg-transparent text-kanto-muted", aria_label: "Move hook down", disabled: !enabled || down.is_none(), onclick: move |_| { if let Some(order) = down { on_move.call((move_down.clone(), order)); } }, "↓" }
            Input { class: "settings-tool-switch", r#type: "checkbox", role: "switch", aria_label: format!("Enable {}", definition.draft.name), checked: definition.enabled, disabled: !enabled, onchange: move |_| on_enable.call(switch.clone()) }
        }
        details { class: "px-3", summary { class: "cursor-pointer text-xs text-kanto-muted", "More actions" }
        Div { class: "flex flex-wrap gap-2 py-2", Button { disabled: !enabled, onclick: move |_| on_inspect.call(inspect.clone()), "Activity & test" }
            Button { disabled: !enabled, onclick: move |_| on_duplicate.call(duplicate.clone()), "Duplicate disabled" }
            Button { disabled: !enabled, onclick: move |_| on_remove.call(remove.clone()), "Remove…" }
        }
        }
    } }
}
#[component]
fn HookEditor(
    initial: form::Editor,
    source: Signal<run_view::Source>,
    active: bool,
    compact: bool,
    projects: Vec<(String, String)>,
    bots: Vec<(String, String)>,
    /// Wide layout: the Activity tab's content, for a saved hook.
    #[props(default)]
    activity: Option<Element>,
    /// Wide layout: Remove in the page footer, for a saved hook.
    #[props(default)]
    on_remove: Option<EventHandler<()>>,
    on_back: EventHandler<()>,
    on_saved: EventHandler<HookDefinition>,
) -> Element {
    let mut editor = use_signal(move || initial);
    let mut discard = use_signal(|| false);
    let mut comparison = use_signal(|| None::<HookDefinition>);
    let compare = use_callback(move |()| {
        if !active || editor.peek().pending || editor.peek().activity.composing {
            return;
        }
        let captured = source();
        if !captured.runtime_current() {
            return;
        }
        let id = editor.peek().id.clone();
        editor.write().pending = true;
        captured.clone().spawn(async move {
            let result = match captured.connection.endpoint.as_ref() {
                Ok(endpoint) => endpoint.hooks().await,
                Err(error) => Err(error.clone()),
            };
            if !captured.runtime_current() {
                return;
            }
            editor.write().pending = false;
            match result {
                Ok(rows) => match rows.into_iter().find(|row| row.id == id) {
                    Some(latest) => comparison.set(Some(latest)),
                    None => {
                        editor.write().error =
                            Some("This hook no longer exists. Your edits are kept.".into())
                    }
                },
                Err(error) => editor.write().error = Some(error.to_string()),
            }
        });
    });
    let back = use_callback(move |()| {
        if editor().pending || editor().activity.composing {
            return;
        }
        // The wide page closes without asking, as the design does.
        if editor().dirty() && compact {
            discard.set(true);
        } else {
            on_back.call(());
        }
    });
    crate::features::back::use_back_handler(move || {
        if !active {
            return false;
        }
        if discard() {
            discard.set(false);
        } else {
            back.call(());
        }
        true
    });
    let save = use_callback(move |()| {
        if !active || !source().runtime_current() || editor().pending || editor().activity.composing
        {
            return;
        }
        let draft = match editor().value() {
            Ok(draft) => draft,
            Err(error) => {
                editor.write().error = Some(error);
                return;
            }
        };
        let captured = source();
        let id = editor().id;
        let expected_revision = editor().expected_revision;
        let edit = editor().activity.edit;
        editor.write().pending = true;
        captured.clone().spawn(async move {
            let result = async {
                let endpoint = captured
                    .connection
                    .endpoint
                    .as_ref()
                    .map_err(Clone::clone)?;
                let mutation_id = endpoint.hook_identity().await?;
                if !captured.runtime_current() {
                    return Err(kanto_client::connection::ClientError::StaleContext);
                }
                let request = HookSaveRequest {
                    id,
                    expected_revision,
                    mutation_id,
                    draft,
                };
                if let Ok(mut e) = editor.try_write() {
                    e.uncertain = Some(request.clone());
                }
                endpoint.save_hook(request).await
            }
            .await;
            if !captured.runtime_current() {
                return;
            }
            let Ok(mut e) = editor.try_write() else {
                return;
            };
            e.pending = false;
            // A definite rejection means nothing was saved, so Save is available again.
            // A lost response stays uncertain until the saved state is checked.
            let settled = crate::features::settings_services::write_settled(&result);
            match result {
                Ok(definition) => {
                    e.expected_revision = definition.revision;
                    e.baseline = definition.draft.clone();
                    e.uncertain = None;
                    if e.accepts(&edit) {
                        e.error = None;
                    } else {
                        e.error = Some("Saved. Edits made since then were kept.".into());
                    }
                    drop(e);
                    on_saved.call(definition);
                }
                Err(error) => {
                    // A definite refusal changed nothing, so the save is no longer uncertain.
                    if settled {
                        e.uncertain = None;
                    }
                    e.error = Some(error.to_string());
                }
            }
        });
    });
    let compare_dialog = rsx! {
        if active { if let Some(latest) = comparison() {
            crate::features::dialogs::ConfirmSettingsActionDialog {
                title: "Compare hook changes",
                description: format!("Saved version {}:\n{}\n\nYour fields:\n{}", latest.revision, serde_json::to_string_pretty(&latest.draft).unwrap_or_default(), editor().value().and_then(|v| serde_json::to_string_pretty(&v).map_err(|e| e.to_string())).unwrap_or_else(|e| e)),
                action: "Keep my fields on this saved version",
                on_cancel: move |_| comparison.set(None),
                on_confirm: move |_| {
                    let Some(latest) = comparison.take() else { return; };
                    let mut e = editor.write();
                    e.expected_revision = latest.revision;
                    e.baseline = latest.draft;
                    e.uncertain = None;
                    e.activity.edited();
                    e.error = None;
                },
            }
        } }
    };
    if !compact {
        return rsx! {
            desktop::HookPage { editor, active, projects, bots, activity, on_remove,
                on_save: move |_| save.call(()), on_close: move |_| back.call(()), on_compare: move |_| compare.call(()) }
            {compare_dialog}
        };
    }
    let footer = rsx! { form::HookActions { editor, active, compact, on_save: move |_| save.call(()), on_back: move |_| back.call(()) } };
    let content = rsx! { form::HookForm { editor, active, compact, projects, bots, on_back: move |_| back.call(()) }
        if editor().expected_revision > 0 {
            Button { disabled: !active || editor().pending || editor().activity.composing, onclick: move |_| compare.call(()), "Read and compare saved hook" }
        }
        {compare_dialog}
        crate::primitives::motion::Presented { open: active && discard(),
        if active && discard() { crate::features::dialogs::ConfirmSettingsActionDialog { title: "Discard hook edits?", description: "Discard your changes to this hook?", action: "Discard and return", on_cancel: move |_| discard.set(false), on_confirm: move |_| { discard.set(false); on_back.call(()); } } }
        }
    };
    if compact {
        rsx! { {content} {footer} }
    } else {
        rsx! { crate::features::dialogs::SettingsDialog {
            title: editor().name, desktop: true, blocked: editor().pending || editor().activity.composing,
            on_close: move |_| back.call(()), footer: Some(footer),
            {content}
        } }
    }
}
