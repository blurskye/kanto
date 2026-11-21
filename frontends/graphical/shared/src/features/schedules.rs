//! Feature-owned schedule list/edit/activity. Settings only composes this panel.
mod form;
mod state;
use crate::{
    features::{run_view, session::Endpoint},
    models::AppState,
    primitives::controls::{Button, Div, Section},
};
use dioxus::prelude::*;
use kanto_client::{
    bots::BotConnection, connection::ClientError, projects::ProjectConnection,
    schedules::SchedulesConnection,
};
use kanto_contracts::{
    runs::access::AccessScope,
    schedules::*,
    tasks::{TaskHandle, TaskLimits},
};
use std::rc::Rc;

#[derive(Clone, PartialEq)]
pub(crate) struct PoolChoice {
    pub pool_id: String,
    pub alias_id: String,
    pub revision: i64,
    pub label: String,
}
/// Optional safe assembly vocabulary. The editor also loads current authorized
/// choices through the normal typed client; display labels confer no authority.
#[derive(Clone, Default)]
pub(crate) struct SchedulePoolChoices(pub Vec<PoolChoice>);
#[derive(Clone, Default, PartialEq)]
struct Choices {
    projects: Vec<(String, String)>,
    bots: Vec<(String, String)>,
}
#[derive(Clone)]
struct OpenEditor {
    key: usize,
    id: String,
    source: run_view::Source,
    view: Option<ScheduleView>,
    owner: Option<(String, String)>,
}
impl PartialEq for OpenEditor {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}
#[derive(Clone)]
struct ScheduleScope {
    source: run_view::Source,
    generation: crate::features::draft::Edit,
}
impl PartialEq for ScheduleScope {
    fn eq(&self, other: &Self) -> bool {
        self.generation == other.generation
    }
}
#[derive(Clone, Default)]
struct Panel {
    source: Option<run_view::Source>,
    rows: Option<Vec<ScheduleView>>,
    next: Option<String>,
    support: Option<ScheduleSupport>,
    notice: Option<String>,
    pending: bool,
    choices: Choices,
    editors: Vec<OpenEditor>,
    selected: Option<usize>,
    generation: usize,
}
fn endpoint(source: &run_view::Source) -> Result<&Endpoint, ClientError> {
    if !source.runtime_current() {
        return Err(ClientError::StaleContext);
    }
    source.connection.endpoint.as_ref().map_err(Clone::clone)
}
fn observe(app: Signal<AppState>, mut panel: Signal<Panel>, append: bool) {
    if panel.peek().pending {
        return;
    }
    let source = run_view::capture(app);
    let after = if append {
        panel.peek().next.clone()
    } else {
        None
    };
    let generation = {
        let mut state = panel.write();
        state.pending = true;
        state.generation += 1;
        state.generation
    };
    source.clone().spawn(async move {
        let result = async {
            let c = endpoint(&source)?;
            let (page, support, projects, bots) = futures_util::try_join!(
                c.list_schedules(after),
                c.schedule_support(),
                c.projects(),
                c.bots()
            )?;
            Ok::<_, ClientError>((
                page,
                support,
                Choices {
                    projects: projects.into_iter().map(|p| (p.id, p.label)).collect(),
                    bots: bots.into_iter().map(|b| (b.id, b.name)).collect(),
                },
            ))
        }
        .await;
        if !source.runtime_current() || panel.peek().generation != generation {
            return;
        }
        let mut state = panel.write();
        state.pending = false;
        match result {
            Ok((page, support, choices)) => {
                if append {
                    if let Some(rows) = &mut state.rows {
                        for row in page.schedules {
                            if !rows.iter().any(|r| r.id == row.id) {
                                rows.push(row);
                            }
                        }
                    }
                } else {
                    state.rows = Some(page.schedules);
                }
                state.source = Some(source);
                state.next = page.next_after;
                state.support = Some(support);
                state.choices = choices;
                state.notice = None;
            }
            Err(error) => state.notice = Some(error.to_string()),
        }
    });
}
fn open(
    mut panel: Signal<Panel>,
    source: run_view::Source,
    id: String,
    view: Option<ScheduleView>,
) {
    let mut state = panel.write();
    if let Some(editor) = state
        .editors
        .iter()
        .find(|e| e.id == id && e.source.runtime_current())
    {
        let key = editor.key;
        state.selected = Some(key);
        return;
    }
    let owner = source
        .app
        .peek()
        .auth
        .owner_identity()
        .map(|b| (b.runtime_id.clone(), b.principal_id.clone()));
    let key = state.editors.len();
    state.editors.push(OpenEditor {
        key,
        id,
        source,
        view,
        owner,
    });
    state.selected = Some(key);
}
fn create(app: Signal<AppState>, mut panel: Signal<Panel>) {
    if panel.peek().pending {
        return;
    }
    let source = run_view::capture(app);
    panel.write().pending = true;
    source.clone().spawn(async move {
        let result = match endpoint(&source) {
            Ok(c) => c.schedule_operation_id().await,
            Err(e) => Err(e),
        };
        if !source.runtime_current() {
            return;
        }
        panel.write().pending = false;
        match result {
            Ok(id) => open(panel, source, id, None),
            Err(e) => panel.write().notice = Some(e.to_string()),
        }
    });
}
#[component]
pub(crate) fn SchedulesSettingsPanel(
    app: Signal<AppState>,
    #[props(default = true)] active: bool,
    #[props(default)] desktop: bool,
) -> Element {
    let mut panel = use_signal(Panel::default);
    let scope = use_memo(move || {
        let state = app.read();
        (
            state.auth.owner_identity(),
            state.auth.selection_epoch.clone(),
            state.runtime.selection_epoch.clone(),
        )
    });
    use_effect(use_reactive!(|active| {
        let _ = scope();
        if active
            && panel
                .peek()
                .source
                .as_ref()
                .is_none_or(|s| !s.runtime_current())
        {
            panel.write().pending = false;
            observe(app, panel, false);
        }
    }));
    let snapshot = panel();
    let current = snapshot
        .source
        .as_ref()
        .is_some_and(run_view::Source::runtime_current);
    let mut rows = if current { snapshot.rows.clone() } else { None };
    if desktop {
        if let Some(rows) = &mut rows {
            rows.retain(|row| !row.retired && row.definition.workflow.is_none());
            rows.sort_by_key(|row| (row.definition.paused, row.next_at.unwrap_or(i64::MAX)));
        }
    }
    let editors = snapshot.editors.clone();
    rsx! {
        Section {class:if desktop {"desktop-scheduled-view text-[13px] text-kanto-primary"} else {"space-y-4 text-[13px] text-kanto-primary"},inert:(!active).then_some("true"),aria_label:"Scheduled prompts",
            if desktop {
                Div { class: "desktop-scheduled-header",
                    Button { class: "desktop-sidebar-tool", aria_label: if app.read().ui.desktop_sidebar_collapsed { "Show sidebar" } else { "Hide sidebar" },
                        onclick: move |_| { let collapsed = app.peek().ui.desktop_sidebar_collapsed; app.write().ui.desktop_sidebar_collapsed = !collapsed; },
                        svg { view_box:"0 0 24 24", rect { x:"3", y:"4", width:"18", height:"16", rx:"2" } path { d:"M9 4v16" } }
                    }
                    h1 { "Scheduled" }
                    Button {class:"kanto-button",disabled:snapshot.pending,onclick:move |_|create(app,panel), crate::components::shared::icons::IconPlus {} "New schedule"}
                }
            } else {
                Div {class:"flex flex-wrap items-center gap-2",
                    Button {class:"kanto-button",disabled:snapshot.pending,onclick:move |_|create(app,panel),"New schedule"}
                    Button {class:"kanto-button",disabled:snapshot.pending,onclick:move |_|observe(app,panel,false),"Refresh activity"}
                }
            }
            Div { class: if desktop {"desktop-scheduled-scroll"} else {"contents"},
            Div { class: if desktop {"desktop-scheduled-inner"} else {"contents"},
            if let Some(notice)=snapshot.notice {
                Div { class: "desktop-scheduled-status", role: "alert",
                    p { "{notice}" }
                    Button {class:"kanto-button",disabled:snapshot.pending,onclick:move |_|observe(app,panel,false),"Retry"}
                }
            }
            if let Some(support)=snapshot.support.filter(|_| !desktop) {
                details {summary {"How schedules run"}
                    if let Some(reason)=support.iana_reason {p {"{reason}"}}
                    if let Some(reason)=support.pool_reason {p {"{reason}"}}
                }
            }
            if desktop || snapshot.selected.is_none() {
                if let Some(rows)=rows {
                    if rows.is_empty() {p {class:if desktop {"desktop-scheduled-empty"} else {""}, if desktop {"Nothing scheduled"} else {"No schedules yet."}}}
                    if desktop {
                        Div { class: "desktop-scheduled-list",
                            for row in rows.iter().filter(|row| !row.retired).cloned() {
                                DesktopScheduleRow { app, panel, choices: snapshot.choices.clone(), row, pending: snapshot.pending }
                            }
                        }
                    }
                    for row in rows.into_iter().filter(|_| !desktop) {
                        Div {key:"{row.id}",class:"border-b border-kanto-border py-3",
                            Button {class:"min-h-11 w-full text-left",onclick:{let row=row.clone();move |_|open(panel,run_view::capture(app),row.id.clone(),Some(row.clone()))},
                                span {class:"font-medium","{row.definition.name}"}
                                span {class:"ml-2 text-kanto-muted",if row.retired {"Removed"} else if row.definition.paused {"Paused"} else {"Scheduled"}}
                            }
                            if let Some(at)=row.next_at {p {class:"text-kanto-muted","Next: UTC Unix seconds {at}"}} else {p {class:"text-kanto-muted","No future occurrence calculated."}}
                            if let Some(last)=row.last {p {class:"text-kanto-muted","Last: {last.due_at} · {last.state:?} · {last.execution_status:?}"}}
                            if let Some(reason)=row.support_reason {p {role:"status","{reason}"}}
                        }
                    }
                    if snapshot.next.is_some() {Button {class:"kanto-button",disabled:snapshot.pending,onclick:move |_|observe(app,panel,true),"More schedules"}}
                } else if !snapshot.pending {p {role:"status","Couldn't load schedules. Refresh to try again."}}
            }
            if snapshot.selected.is_none() && !editors.is_empty() {
                details {summary {"Unsaved schedule forms"}
                    for editor in editors.iter().filter(|e|app.peek().auth.owner_identity().is_some_and(|b|e.owner.as_ref()==Some(&(b.runtime_id.clone(),b.principal_id.clone())))) {
                        Button {class:"block min-h-11 px-3",onclick:{let key=editor.key;move |_|panel.write().selected=Some(key)},
                            {editor.view.as_ref().map(|v|v.definition.name.clone()).unwrap_or_else(||"New schedule draft".into())}
                        }
                    }
                }
            }
            // Each visited editor stays mounted, including stale owners. No list
            // refresh or navigation writes its value/Undo/IME state.
            for editor in editors {
                Div {key:"schedule-editor-{editor.key}",class:if desktop {"desktop-schedule-overlay"} else {"contents"},hidden:snapshot.selected!=Some(editor.key),inert:(snapshot.selected!=Some(editor.key) || !active).then_some("true"),
                    form::ScheduleEditor {app,desktop,editor:Rc::new(editor.clone()),choices:Rc::new(snapshot.choices.clone()),active:active && snapshot.selected==Some(editor.key),
                        on_back:move |_|panel.write().selected=None,
                        on_revalidated:{let key=editor.key;move |source:run_view::Source|panel.with_mut(|p|if let Some(e)=p.editors.iter_mut().find(|e|e.key==key) {e.source=source;})},
                        on_saved:move |view:ScheduleView|panel.with_mut(|p|{if let Some(rows)=&mut p.rows {if let Some(row)=rows.iter_mut().find(|r|r.id==view.id) {*row=view;} else {rows.push(view);}}}),
                    }
                }
            }
            }
            }
        }
    }
}

#[component]
fn DesktopScheduleRow(
    app: Signal<AppState>,
    mut panel: Signal<Panel>,
    choices: Choices,
    row: ScheduleView,
    pending: bool,
) -> Element {
    let project = row
        .definition
        .project_directory_id
        .as_ref()
        .and_then(|id| choices.projects.iter().find(|p| &p.0 == id))
        .map(|p| p.1.as_str());
    let timing = timing_label(&row.definition.timing);
    let meta = project
        .map(|project| format!("{timing} · {project}"))
        .unwrap_or(timing);
    let next = row.next_at.map(utc_label);
    let paused = row.definition.paused;
    let toggle_row = row.clone();
    let open_row = row.clone();
    rsx! {
        Div { class: "desktop-scheduled-row",
            Button { class: "desktop-scheduled-open", onclick: move |_| open(panel, run_view::capture(app), open_row.id.clone(), Some(open_row.clone())),
                span { "{row.definition.name}" }
                span { class: "desktop-scheduled-meta", "{meta}" }
            }
            span { class: "desktop-scheduled-by",
                if let Some(bot) = row.definition.bot_id.as_ref().and_then(|id| choices.bots.iter().find(|bot| &bot.0 == id)) { "Bot: {bot.1}" }
                else { "New chat each run" }
            }
            Div { class: "desktop-scheduled-end",
                if paused { span { "Paused" } }
                if let Some(next) = next { time { "Next {next}" } }
                crate::primitives::controls::Input { r#type: "checkbox", role: "switch", checked: !paused, disabled: pending,
                    aria_label: "Turn {row.definition.name} on or off",
                    onchange: move |event: FormEvent| {
                        if panel.peek().pending { return; }
                        let source = run_view::capture(app);
                        let request = PauseSchedule { target: ScheduleMutation { id: toggle_row.id.clone(), expected_revision: toggle_row.revision }, paused: !event.checked() };
                        panel.write().pending = true;
                        source.clone().spawn(async move {
                            let result = match endpoint(&source) { Ok(c) => c.pause_schedule(request).await, Err(e) => Err(e) };
                            if !source.runtime_current() { return; }
                            panel.write().pending = false;
                            match result {
                                Ok(view) => panel.with_mut(|p| { if let Some(row) = p.rows.as_mut().and_then(|rows| rows.iter_mut().find(|r| r.id == view.id)) { *row = view; } p.notice = None; }),
                                Err(error) => panel.write().notice = Some(error.to_string()),
                            }
                        });
                    }
                }
            }
            if let Some(reason) = row.support_reason { p { class: "desktop-scheduled-meta", role: "status", "{reason}" } }
        }
    }
}

fn timing_label(timing: &ScheduleTiming) -> String {
    match timing {
        ScheduleTiming::Daily {
            timezone,
            hour,
            minute,
            ..
        } => format!("Every day {hour:02}:{minute:02} {timezone}"),
        ScheduleTiming::Once { at, .. } => utc_label(*at),
        ScheduleTiming::AfterProjectWork { .. } => "After project work".into(),
    }
}

fn utc_label(seconds: i64) -> String {
    // Civil date from days since the Unix epoch; the schedule API uses seconds.
    let days = seconds.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let day = days - era * 146_097;
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let ordinal = day - (365 * year + year / 4 - year / 100);
    let month = (5 * ordinal + 2) / 153;
    let date = ordinal - (153 * month + 2) / 5 + 1;
    let month = month + if month < 10 { 3 } else { -9 };
    let year = year + era * 400 + i64::from(month <= 2);
    let time = seconds.rem_euclid(86_400);
    format!(
        "{year:04}-{month:02}-{date:02} {:02}:{:02} UTC",
        time / 3_600,
        time % 3_600 / 60
    )
}

#[cfg(test)]
mod desktop_tests {
    use super::*;

    #[test]
    fn schedule_times_use_readable_utc_dates() {
        assert_eq!(utc_label(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc_label(-1), "1969-12-31 23:59 UTC");
        assert_eq!(utc_label(951_782_400), "2000-02-29 00:00 UTC");
        assert_eq!(utc_label(1_704_067_200), "2024-01-01 00:00 UTC");
    }

    #[test]
    fn daily_timing_keeps_the_saved_timezone() {
        assert_eq!(
            timing_label(&ScheduleTiming::Daily {
                timezone: "Europe/Paris".into(),
                hour: 9,
                minute: 5,
                ambiguous: AmbiguousTime::Earlier,
                gap: GapTime::Skip,
            }),
            "Every day 09:05 Europe/Paris"
        );
        assert_eq!(
            timing_label(&ScheduleTiming::AfterProjectWork { outcomes: vec![] }),
            "After project work"
        );
    }
}

#[component]
fn Activity(
    app: Signal<AppState>,
    scope: Rc<ScheduleScope>,
    id: String,
    #[props(default = true)] active: bool,
) -> Element {
    let source = Rc::new(scope.source.clone());
    let mut page = use_signal(|| None::<OccurrencePage>);
    let mut error = use_signal(|| None::<String>);
    let mut pending = use_signal(|| false);
    let mut read_ticket = use_signal(|| 0_u64);
    let navigator = use_navigator();
    let source_load = source.clone();
    let id_load = id.clone();
    let load = use_callback(move |before: Option<i64>| {
        if *pending.peek() || !active || !source_load.runtime_current() {
            return;
        }
        let serial = *read_ticket.peek() + 1;
        read_ticket.set(serial);
        pending.set(true);
        let source = source_load.clone();
        let id = id_load.clone();
        source.clone().spawn(async move {
            let result = match endpoint(&source) {
                Ok(c) => c.schedule_activity(id, before).await,
                Err(e) => Err(e),
            };
            if !source.runtime_current() || *read_ticket.peek() != serial {
                return;
            }
            pending.set(false);
            match result {
                Ok(mut next) => {
                    if before.is_some() {
                        if let Some(old) = page.peek().as_ref() {
                            let mut rows = old.occurrences.clone();
                            rows.append(&mut next.occurrences);
                            next.occurrences = rows;
                        }
                    }
                    page.set(Some(next));
                    error.set(None);
                }
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    });
    use_effect(use_reactive!(|(active, scope)| {
        let _ = scope;
        if active {
            pending.set(false);
            load.call(None);
        }
    }));
    rsx! {
        Section {class:"mt-4 space-y-2",aria_label:"Schedule activity",
            h3 {class:"font-medium","Activity"}
            Button {class:"kanto-button",disabled:pending(),onclick:move |_|load.call(None),"Refresh occurrences"}
            if let Some(error)=error() {p {role:"alert","{error}"}}
            if let Some(page)=page() {
                if page.occurrences.is_empty() {p {"No occurrence has been accepted yet."}}
                for occurrence in page.occurrences {
                    Div {key:"{occurrence.id}",class:"border-t border-kanto-border py-2",
                        p {"UTC {occurrence.due_at} · {occurrence.state:?}"}
                        if occurrence.omitted>0 {p {"{occurrence.omitted} earlier civil days coalesced/omitted by policy."}}
                        if let Some(reason)=occurrence.reason {p {"{reason}"}}
                        if let Some(status)=occurrence.execution_status {p {"Actual execution: {status:?}"}}
                        if let Some(source_run)=occurrence.source_run_id {p {"Triggered by project work in run {source_run}."}}
                        if let Some(work)=occurrence.work {
                            Button {class:"min-h-11 px-2 underline",onclick:{let source=source.clone();move |_| {
                                if !source.runtime_current() {return;}
                                if let Ok(chat)=usize::try_from(work.chat_id) {
                                    crate::features::conversations::load_chat_by_id(app,chat);
                                    if app.peek().chat.selected_chat==chat {navigator.push(crate::routes::AppRoute::Chat {});}
                                }
                            }},"Open run {work.run_id}"}
                        }
                        if let Some(through)=occurrence.result_through_message_id {p {"Result saved (through message {through}). Open the run to see it."}}
                    }
                }
                if let Some(before)=page.next_before {Button {class:"kanto-button",disabled:pending(),onclick:move |_|load.call(Some(before)),"Earlier activity"}}
            } else {p {role:"status","Couldn't load this run's activity."}}

        }
    }
}
