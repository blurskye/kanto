//! Schedule drafts keep their saved revision and only close after a confirmed save.
use super::super::layout::{input_box, note, outline_button, tall_box};
use crate::{
    composer::input::TextInput,
    dropdown, icons, net,
    session::Session,
    theme::{px, Theme},
};
use gpui::{
    div, prelude::*, AnyElement, ClickEvent, Context, Entity, EventEmitter, Focusable,
    KeyDownEvent, MouseButton, Render, Window,
};
use kanto_client::{
    projects::ProjectConnection,
    providers::{pools::PoolsConnection, ProviderAccountsConnection, ProviderCatalogConnection},
    schedules::SchedulesConnection,
};
use kanto_contracts::{runs::access::AccessScope, schedules::*, tasks::TaskLimits};

pub enum EditorEvent {
    Close,
    Run,
    OpenChat(i64),
}
pub struct ScheduleEditor {
    session: Session,
    baseline: Option<ScheduleView>,
    request: Option<SaveSchedule>,
    id: Option<String>,
    definition: ScheduleDefinition,
    name: Entity<TextInput>,
    prompt: Entity<TextInput>,
    time: Entity<TextInput>,
    zone: Entity<TextInput>,
    date: Entity<TextInput>,
    limits: [Entity<TextInput>; 4],
    choices: Vec<(String, Vec<(String, String)>)>,
    models: Vec<(String, ScheduleSelection)>,
    menu: Option<String>,
    tab: &'static str,
    busy: bool,
    run_busy: bool,
    retry_run: bool,
    message: Option<String>,
    confirming: Option<&'static str>,
    activity: Vec<OccurrenceView>,
    older: Option<i64>,
    activity_loaded: bool,
    opened: bool,
}
impl EventEmitter<EditorEvent> for ScheduleEditor {}
fn field(cx: &mut Context<ScheduleEditor>, value: &str, multiline: bool) -> Entity<TextInput> {
    cx.new(|cx| {
        let mut input = TextInput::new(cx, "", multiline, false);
        input.set_text(value, cx);
        input
    })
}
impl ScheduleEditor {
    pub fn new(session: Session, baseline: Option<ScheduleView>, cx: &mut Context<Self>) -> Self {
        let definition =
            baseline
                .as_ref()
                .map(|v| v.definition.clone())
                .unwrap_or(ScheduleDefinition {
                    name: String::new(),
                    prompt: String::new(),
                    project_directory_id: None,
                    bot_id: None,
                    agent_id: None,
                    selection: ScheduleSelection::Direct {
                        provider_id: String::new(),
                        account_id: String::new(),
                        model_id: String::new(),
                    },
                    access_scope: AccessScope::ReadOnly,
                    timing: ScheduleTiming::Daily {
                        timezone: "UTC".into(),
                        hour: 9,
                        minute: 0,
                        ambiguous: AmbiguousTime::Earlier,
                        gap: GapTime::Skip,
                    },
                    overlap: OverlapPolicy::SkipWhileActive,
                    missed: MissedPolicy::Skip { grace_seconds: 60 },
                    limits: TaskLimits {
                        model_attempts: 8,
                        tool_calls: 16,
                        parallel_workers: 2,
                        elapsed_seconds: 300,
                    },
                    paused: true,
                    workflow: None,
                });
        let (time, zone) = match &definition.timing {
            ScheduleTiming::Daily {
                hour,
                minute,
                timezone,
                ..
            } => (format!("{hour:02}:{minute:02}"), timezone.clone()),
            ScheduleTiming::Once { timezone, .. } => ("09:00".into(), timezone.clone()),
            _ => ("09:00".into(), "UTC".into()),
        };
        let name = field(cx, &definition.name, false);
        let prompt = field(cx, &definition.prompt, true);
        let time = field(cx, &time, false);
        let zone = field(cx, &zone, false);
        let date = field(cx, "", false);
        let limits = [
            definition.limits.model_attempts.to_string(),
            definition.limits.tool_calls.to_string(),
            definition.limits.parallel_workers.to_string(),
            definition.limits.elapsed_seconds.to_string(),
        ]
        .map(|s| field(cx, &s, false));
        let id = baseline.as_ref().map(|v| v.id.clone());
        let mut editor = Self {
            session,
            baseline,
            request: None,
            id,
            definition,
            name,
            prompt,
            time,
            zone,
            date,
            limits,
            choices: Vec::new(),
            models: Vec::new(),
            menu: None,
            tab: "Task",
            busy: false,
            run_busy: false,
            retry_run: false,
            message: None,
            confirming: None,
            activity: Vec::new(),
            older: None,
            activity_loaded: false,
            opened: true,
        };
        editor.load_choices(cx);
        editor
    }
    fn load_choices(&mut self, cx: &mut Context<Self>) {
        let c = self.session.connection.clone();
        net::run(
            cx,
            async move {
                use kanto_client::bots::BotConnection;
                let projects = c.projects().await.map_err(|e| e.to_string())?;
                let bots = c.bots().await.map_err(|e| e.to_string())?;
                let agents = c.list_agents().await.map_err(|e| e.to_string())?;
                let mut models = Vec::new();
                for provider in kanto_contracts::providers::inventory::all_providers() {
                    let accounts = c
                        .list_provider_accounts(provider.id.into())
                        .await
                        .map_err(|e| e.to_string())?;
                    for account in accounts {
                        if let Ok(catalog) = c
                            .list_provider_models(provider.id.into(), account.id.clone())
                            .await
                        {
                            for model in catalog.models.into_iter().filter(|m| m.is_conversation())
                            {
                                models.push((
                                    format!("{} · {} / {}", model.label, provider.id, account.id),
                                    ScheduleSelection::Direct {
                                        provider_id: provider.id.into(),
                                        account_id: account.id.clone(),
                                        model_id: model.id,
                                    },
                                ));
                            }
                        }
                    }
                }
                let mut after = None;
                loop {
                    let page = c
                        .list_pools(kanto_contracts::providers::pools::ListPools {
                            after,
                            limit: 50,
                        })
                        .await
                        .map_err(|e| e.to_string())?;
                    for pool in page.pools {
                        if pool.retired || pool.configuration.paused {
                            continue;
                        }
                        for alias in pool.configuration.aliases {
                            if let Some(alias_id) = alias.id {
                                models.push((
                                    format!(
                                        "{} / {} · Pools",
                                        pool.configuration.label, alias.label
                                    ),
                                    ScheduleSelection::Pool {
                                        pool_id: pool.id.clone(),
                                        alias_id,
                                        revision: pool.revision,
                                    },
                                ));
                            }
                        }
                    }
                    after = page.next_after;
                    if after.is_none() {
                        break;
                    }
                }
                Ok::<_, String>((
                    vec![
                        (
                            "Project".into(),
                            std::iter::once((String::new(), "No project".into()))
                                .chain(projects.into_iter().map(|p| (p.id, p.label)))
                                .collect(),
                        ),
                        (
                            "Bot".into(),
                            std::iter::once((String::new(), "Default bot".into()))
                                .chain(bots.into_iter().map(|b| (b.id, b.name)))
                                .collect(),
                        ),
                        (
                            "Agent".into(),
                            std::iter::once((String::new(), "Default agent".into()))
                                .chain(
                                    agents
                                        .into_iter()
                                        .filter(|a| a.is_main_agent)
                                        .map(|a| (a.id, a.name)),
                                )
                                .collect(),
                        ),
                    ],
                    models,
                ))
            },
            |this, result, cx| {
                match result {
                    Ok((choices, models)) => {
                        this.choices = choices;
                        this.models = models;
                    }
                    Err(e) => this.message = Some(format!("Couldn't load choices: {e}")),
                }
                cx.notify();
            },
        );
    }
    fn draft(&self, cx: &gpui::App) -> Result<ScheduleDefinition, String> {
        let mut d = self.definition.clone();
        d.name = self.name.read(cx).text().to_owned();
        d.prompt = self.prompt.read(cx).text().to_owned();
        if d.name.trim().is_empty() {
            return Err("Enter a name.".into());
        }
        if d.prompt.trim().is_empty() {
            return Err("Enter a prompt.".into());
        }
        if matches!(d.timing, ScheduleTiming::Once { at: 0, .. }) {
            return Err("Choose a day and time, then use this date and time.".into());
        }
        if matches!(&d.selection, ScheduleSelection::Direct { model_id, .. } if model_id.is_empty())
        {
            return Err("Choose a model.".into());
        }
        let numbers = self
            .limits
            .iter()
            .map(|i| {
                i.read(cx)
                    .text()
                    .parse::<u32>()
                    .map_err(|_| "Enter each limit as a whole number.".to_owned())
            })
            .collect::<Result<Vec<_>, _>>()?;
        if numbers[0] == 0 || numbers[3] == 0 {
            return Err("Model calls and seconds must be greater than zero.".into());
        }
        d.limits = TaskLimits {
            model_attempts: numbers[0],
            tool_calls: numbers[1],
            parallel_workers: numbers[2]
                .try_into()
                .map_err(|_| "Agents at once must be at most 65535.".to_owned())?,
            elapsed_seconds: numbers[3],
        };
        if let ScheduleTiming::Daily {
            hour,
            minute,
            timezone,
            ..
        } = &mut d.timing
        {
            let (h, m) = parse_time(self.time.read(cx).text())?;
            *hour = h;
            *minute = m;
            *timezone = self.zone.read(cx).text().to_owned();
        }
        Ok(d)
    }
    fn close(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let unchanged = self
            .baseline
            .as_ref()
            .is_some_and(|b| self.draft(cx).as_ref() == Ok(&b.definition));
        if unchanged || self.confirming == Some("Discard schedule edits?") {
            cx.emit(EditorEvent::Close);
        } else {
            self.confirming = Some("Discard schedule edits?");
            cx.notify();
        }
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.run_busy || self.retry_run {
            return;
        }
        let definition = match self.draft(cx) {
            Ok(d) => d,
            Err(e) => {
                self.message = Some(e);
                cx.notify();
                return;
            }
        };
        let id = self.id.clone();
        let request = self.request.clone();
        let revision = self.baseline.as_ref().map_or(0, |v| v.revision);
        let c = self.session.connection.clone();
        self.busy = true;
        // Obtain the stable ID before sending any write. Retry retains this exact request.
        net::run(
            cx,
            async move {
                let id = match id {
                    Some(id) => id,
                    None => c.schedule_operation_id().await.map_err(|e| e.to_string())?,
                };
                Ok::<_, String>(request.unwrap_or(SaveSchedule {
                    id,
                    expected_revision: revision,
                    definition,
                }))
            },
            |this, result, cx| {
                let request = match result {
                    Ok(r) => r,
                    Err(e) => {
                        this.busy = false;
                        this.message = Some(e);
                        cx.notify();
                        return;
                    }
                };
                this.id = Some(request.id.clone());
                this.request = Some(request.clone());
                let c = this.session.connection.clone();
                net::run(
                    cx,
                    async move { Ok::<_, String>(c.save_schedule(request).await) },
                    |this, result, cx| {
                        this.busy = false;
                        match result {
                            Ok(Ok(view)) => {
                                this.request = None;
                                let unchanged = this.draft(cx).as_ref() == Ok(&view.definition);
                                this.baseline = Some(view);
                                if unchanged {
                                    cx.emit(EditorEvent::Close);
                                }
                            }
                            Ok(Err(kanto_client::connection::ClientError::Conflict)) => {
                                this.request = None;
                                this.message = Some("Schedule changed elsewhere. Your edits were kept. Reopen the schedule to compare the saved version.".into());
                            }
                            Ok(Err(
                                e @ (kanto_client::connection::ClientError::InvalidRequest
                                | kanto_client::connection::ClientError::Forbidden
                                | kanto_client::connection::ClientError::Unauthorized),
                            )) => {
                                this.request = None;
                                this.message = Some(format!("Couldn't save: {e}"));
                            }
                            Ok(Err(_)) | Err(_) => {
                                this.message = Some("Couldn't save. Try again.".into());
                            }
                        }
                        cx.notify();
                    },
                );
            },
        );
    }
    fn ask_run(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.run_busy || self.retry_run {
            if self.retry_run && !self.run_busy {
                self.run_busy = true;
                cx.emit(EditorEvent::Run);
            }
            return;
        }
        if !self
            .baseline
            .as_ref()
            .is_some_and(|view| !view.retired && self.draft(cx).as_ref() == Ok(&view.definition))
        {
            self.message = Some("Save your changes before running this schedule.".into());
        } else {
            self.confirming = Some("Run this saved schedule now?");
        }
        cx.notify();
    }

    pub(super) fn run_finished(
        &mut self,
        message: Option<String>,
        retry: bool,
        cx: &mut Context<Self>,
    ) {
        self.run_busy = false;
        self.retry_run = retry;
        self.message = message;
        if !retry {
            self.activity(false, cx);
        }
        cx.notify();
    }

    fn activity(&mut self, append: bool, cx: &mut Context<Self>) {
        let Some(id) = self.id.clone() else {
            return;
        };
        let c = self.session.connection.clone();
        let before = if append { self.older } else { None };
        net::run(
            cx,
            async move {
                c.schedule_activity(id, before)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |this, result, cx| {
                match result {
                    Ok(page) => {
                        if !append {
                            this.activity.clear();
                        }
                        this.activity.extend(page.occurrences);
                        this.older = page.next_before;
                        this.activity_loaded = true;
                    }
                    Err(e) => this.message = Some(format!("Couldn't load runs: {e}")),
                }
                cx.notify();
            },
        );
    }
    fn remove(&mut self, cx: &mut Context<Self>) {
        if self.run_busy || self.retry_run {
            return;
        }
        let Some(view) = &self.baseline else {
            return;
        };
        if self.confirming != Some("Remove schedule?") {
            self.confirming = Some("Remove schedule?");
            cx.notify();
            return;
        }
        let target = ScheduleMutation {
            id: view.id.clone(),
            expected_revision: view.revision,
        };
        let c = self.session.connection.clone();
        self.busy = true;
        net::run(
            cx,
            async move { c.retire_schedule(target).await.map_err(|e| e.to_string()) },
            |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(_) => cx.emit(EditorEvent::Close),
                    Err(e) => this.message = Some(format!("Couldn't remove schedule: {e}")),
                }
                cx.notify();
            },
        );
    }
    fn select(&mut self, field: &str, value: String) {
        let optional = || {
            if value.is_empty() {
                None
            } else {
                Some(value.clone())
            }
        };
        match field {
            "Project" => self.definition.project_directory_id = optional(),
            "Bot" => self.definition.bot_id = optional(),
            "Agent" => self.definition.agent_id = optional(),
            "Model" => {
                if let Ok(i) = value.parse::<usize>() {
                    if let Some((_, model)) = self.models.get(i) {
                        self.definition.selection = model.clone();
                    }
                }
            }
            "Repeat" => {
                self.definition.timing = if value == "Once" {
                    ScheduleTiming::Once {
                        at: 0,
                        timezone: "UTC".into(),
                    }
                } else {
                    ScheduleTiming::Daily {
                        timezone: "UTC".into(),
                        hour: 9,
                        minute: 0,
                        ambiguous: AmbiguousTime::Earlier,
                        gap: GapTime::Skip,
                    }
                }
            }
            "If the last run is still going" => {
                self.definition.overlap = if value == "Skip this run" {
                    OverlapPolicy::SkipWhileActive
                } else {
                    OverlapPolicy::QueueOne
                }
            }
            "If the machine was off" => {
                self.definition.missed = if value == "Skip it" {
                    MissedPolicy::Skip { grace_seconds: 60 }
                } else {
                    MissedPolicy::Latest { within_seconds: 60 }
                }
            }
            "Access" => {
                self.definition.access_scope = match value.as_str() {
                    "Workspace write" => AccessScope::WorkspaceWrite,
                    "Auto-review" => AccessScope::AutoReview,
                    "Full access" => AccessScope::FullAccess,
                    _ => AccessScope::ReadOnly,
                }
            }
            _ => {}
        }
        self.menu = None;
    }
    fn choice(
        &self,
        name: &'static str,
        selected: String,
        options: Vec<(String, String)>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = options
            .iter()
            .find(|(v, _)| v == &selected)
            .map(|(_, l)| l.clone())
            .unwrap_or(selected);
        let trigger = outline_button(name, &label, theme)
            .justify_between()
            .w_full()
            .child(icons::icon(icons::CHEVRON_DOWN, px(14.), theme.muted))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.menu = Some(name.into());
                cx.notify();
            }));
        let menu = (self.menu.as_deref() == Some(name)).then(|| {
            let mut rows = dropdown::surface(theme)
                .w(px(300.))
                .id(gpui::SharedString::from(format!("schedule-options-{name}")))
                .max_h(px(250.))
                .overflow_y_scroll();
            for (index, (value, label)) in options.into_iter().enumerate() {
                rows = rows.child(
                    div()
                        .id(("schedule-choice", index))
                        .px(px(8.))
                        .py(px(7.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.hover))
                        .child(label)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.select(name, value.clone());
                            cx.notify();
                        })),
                );
            }
            rows.into_any_element()
        });
        labelled(
            name,
            dropdown::floating(
                trigger,
                menu,
                dropdown::Placement::Below { end: false },
                px(4.),
                cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }),
            ),
            theme,
        )
        .into_any_element()
    }
}
fn occurrence_label(row: &OccurrenceView) -> &'static str {
    use kanto_contracts::tasks::TaskExecutionStatus as Status;
    match row.execution_status {
        Some(Status::Queued) => "Queued",
        Some(Status::Running) => "Running",
        Some(Status::Cancelling) => "Stopping",
        Some(Status::Completed) => "Completed",
        Some(Status::Failed) => "Failed",
        Some(Status::Cancelled) => "Cancelled",
        Some(Status::Interrupted) => "Interrupted",
        None => match row.state {
            OccurrenceState::Queued => "Queued",
            OccurrenceState::Admitting | OccurrenceState::CheckingAdmission => "Starting",
            OccurrenceState::Submitted => "Started",
            OccurrenceState::Skipped => "Skipped",
            OccurrenceState::Blocked => "Blocked",
        },
    }
}

fn labelled(label: &'static str, control: impl IntoElement, theme: Theme) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme.secondary)
                .child(label),
        )
        .child(control)
}
fn options(values: &[&str]) -> Vec<(String, String)> {
    values
        .iter()
        .map(|v| (v.to_string(), v.to_string()))
        .collect()
}
fn parse_time(value: &str) -> Result<(u8, u8), String> {
    let invalid = || "Enter a time as HH:MM.".to_owned();
    let (h, m) = value.split_once(':').ok_or_else(invalid)?;
    let h: u8 = h.parse().map_err(|_| invalid())?;
    let m: u8 = m.parse().map_err(|_| invalid())?;
    if h > 23 || m > 59 {
        return Err(invalid());
    }
    Ok((h, m))
}
impl Render for ScheduleEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.opened) {
            window.focus(&self.name.read(cx).focus_handle(cx));
        }
        let mut body = div()
            .id("schedule-form")
            .min_h(px(270.))
            .max_h(px(480.))
            .overflow_y_scroll()
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(16.));
        match self.tab {
            "Task" => {
                body = body
                    .child(labelled("Name", input_box(self.name.clone(), theme), theme))
                    .child(labelled(
                        "Prompt",
                        tall_box(self.prompt.clone(), theme),
                        theme,
                    ));
                for name in ["Project", "Bot", "Agent"] {
                    let current = match name {
                        "Project" => &self.definition.project_directory_id,
                        "Bot" => &self.definition.bot_id,
                        _ => &self.definition.agent_id,
                    }
                    .clone()
                    .unwrap_or_default();
                    let choices = self
                        .choices
                        .iter()
                        .find(|(n, _)| n == name)
                        .map(|(_, c)| c.clone())
                        .unwrap_or_default();
                    body = body.child(self.choice(name, current, choices, theme, cx));
                }
                let selected = self
                    .models
                    .iter()
                    .position(|(_, m)| m == &self.definition.selection)
                    .map(|i| i.to_string())
                    .unwrap_or("Choose a model".into());
                body = body.child(
                    self.choice(
                        "Model",
                        selected,
                        self.models
                            .iter()
                            .enumerate()
                            .map(|(i, (l, _))| (i.to_string(), l.clone()))
                            .collect(),
                        theme,
                        cx,
                    ),
                );
            }
            "When" => {
                let daily = matches!(self.definition.timing, ScheduleTiming::Daily { .. });
                body = body.child(self.choice(
                    "Repeat",
                    if daily { "Every day" } else { "Once" }.into(),
                    options(&["Every day", "Once"]),
                    theme,
                    cx,
                ));
                if !daily {
                    body = body
                        .child(labelled("Day", input_box(self.date.clone(), theme), theme))
                        .child(note("YYYY-MM-DD", theme));
                }
                body = body
                    .child(labelled("Time", input_box(self.time.clone(), theme), theme))
                    .child(labelled(
                        "Timezone",
                        input_box(self.zone.clone(), theme),
                        theme,
                    ));
                if !daily {
                    body = body.child(outline_button("schedule-convert", "Use this date and time", theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let c = this.session.connection.clone();
                        let request = ResolveScheduleTime { local_datetime: format!("{}T{}", this.date.read(cx).text(), this.time.read(cx).text()), timezone: this.zone.read(cx).text().into(), ambiguous: AmbiguousTime::Earlier, gap: GapTime::Skip };
                        net::run(cx, async move { c.resolve_schedule_time(request).await.map_err(|e| e.to_string()) }, |this, result, cx| {
                            match result { Ok(r) => if let Some(at) = r.at { this.definition.timing = ScheduleTiming::Once { at, timezone: r.request.timezone }; this.message = Some("Date and time selected.".into()); } else { this.message = Some("That time doesn't exist in this timezone. Choose another.".into()); }, Err(e) => this.message = Some(e.to_string()) }
                            cx.notify();
                        });
                    })));
                }
                body = body
                    .child(
                        self.choice(
                            "If the last run is still going",
                            if self.definition.overlap == OverlapPolicy::SkipWhileActive {
                                "Skip this run"
                            } else {
                                "Run once it finishes"
                            }
                            .into(),
                            options(&["Skip this run", "Run once it finishes"]),
                            theme,
                            cx,
                        ),
                    )
                    .child(
                        self.choice(
                            "If the machine was off",
                            if matches!(self.definition.missed, MissedPolicy::Skip { .. }) {
                                "Skip it"
                            } else {
                                "Run the latest one"
                            }
                            .into(),
                            options(&["Skip it", "Run the latest one"]),
                            theme,
                            cx,
                        ),
                    )
                    .child(
                        outline_button(
                            "schedule-enabled",
                            if self.definition.paused {
                                "On: off"
                            } else {
                                "On"
                            },
                            theme,
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.definition.paused = !this.definition.paused;
                                cx.notify();
                            },
                        )),
                    );
            }
            "Limits" => {
                body = body.child(
                    self.choice(
                        "Access",
                        match self.definition.access_scope {
                            AccessScope::ReadOnly => "Read only",
                            AccessScope::WorkspaceWrite => "Workspace write",
                            AccessScope::AutoReview => "Auto-review",
                            AccessScope::FullAccess => "Full access",
                        }
                        .into(),
                        vec![
                            ("Read only".into(), "Read only".into()),
                            ("Workspace write".into(), "Workspace write".into()),
                            ("Auto-review".into(), "Auto-review".into()),
                            ("Full access".into(), "Full access".into()),
                        ],
                        theme,
                        cx,
                    ),
                );
                for (label, input) in ["Model calls", "Tool calls", "Agents at once", "Seconds"]
                    .into_iter()
                    .zip(self.limits.iter())
                {
                    body = body.child(labelled(label, input_box(input.clone(), theme), theme));
                }
            }
            _ => {
                if self.activity.is_empty() {
                    body = body.child(note(
                        if self.activity_loaded {
                            "Hasn't run yet"
                        } else {
                            "Loading…"
                        },
                        theme,
                    ));
                }
                for row in &self.activity {
                    let mut end = div().flex().items_center().gap(px(8.));
                    end = end.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.secondary)
                            .child(occurrence_label(row)),
                    );
                    if let Some(work) = &row.work {
                        let chat_id = work.chat_id;
                        end = end.child(
                            outline_button(
                                gpui::SharedString::from(format!("open-{}", row.id)),
                                "Open",
                                theme,
                            )
                            .on_click(cx.listener(
                                move |_, _: &ClickEvent, _, cx| {
                                    cx.emit(EditorEvent::OpenChat(chat_id));
                                },
                            )),
                        );
                    }
                    body = body.child(
                        div()
                            .py(px(10.))
                            .border_b_1()
                            .border_color(theme.line)
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .child(super::format_time(row.due_at))
                                    .when_some(row.reason.clone(), |d, r| d.child(note(r, theme))),
                            )
                            .child(end),
                    );
                }
                if self.older.is_some() {
                    body = body.child(
                        outline_button("schedule-older", "Show older", theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.activity(true, cx)),
                        ),
                    );
                }
            }
        }
        if let Some(message) = &self.message {
            body = body.child(note(message.clone(), theme));
        }
        if let Some(question) = self.confirming {
            body = body.child(
                div()
                    .child(question)
                    .child(note(
                        if question == "Remove schedule?" {
                            "Upcoming runs stop. Past runs are kept."
                        } else if question == "Run this saved schedule now?" {
                            "Runs on the selected machine with this schedule's saved access and limits."
                        } else {
                            "Your changes to this schedule are lost."
                        },
                        theme,
                    ))
                    .child(
                        outline_button(
                            "schedule-confirm",
                            if question == "Remove schedule?" {
                                "Remove"
                            } else if question == "Run this saved schedule now?" {
                                "Run"
                            } else {
                                "Discard"
                            },
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                if question == "Remove schedule?" {
                                    this.remove(cx);
                                } else if question == "Run this saved schedule now?" {
                                    if this.baseline.as_ref().is_some_and(|view| {
                                        this.draft(cx).as_ref() == Ok(&view.definition)
                                    }) && !this.run_busy {
                                        this.run_busy = true;
                                        this.confirming = None;
                                        cx.emit(EditorEvent::Run);
                                        cx.notify();
                                    } else {
                                        this.confirming = None;
                                        this.message = Some("Schedule changed. Your edits were kept.".into());
                                        cx.notify();
                                    }
                                } else {
                                    this.close(cx);
                                }
                            },
                        )),
                    )
                    .child(
                        outline_button("schedule-keep", "Keep editing", theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.confirming = None;
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        let mut tabs = div()
            .flex()
            .px(px(18.))
            .border_b_1()
            .border_color(theme.line)
            .gap(px(16.));
        for tab in ["Task", "When", "Limits", "Runs"] {
            if tab == "Runs" && self.baseline.is_none() {
                continue;
            }
            tabs = tabs.child(
                div()
                    .id(tab)
                    .py(px(10.))
                    .text_color(if self.tab == tab {
                        theme.text
                    } else {
                        theme.muted
                    })
                    .when(self.tab == tab, |d| d.border_b_1().border_color(theme.text))
                    .cursor_pointer()
                    .child(tab)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.tab = tab;
                        if tab == "Runs" {
                            this.activity(false, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        let mut footer = div()
            .flex()
            .gap(px(8.))
            .p(px(18.))
            .border_t_1()
            .border_color(theme.line);
        if self.baseline.is_some() {
            footer = footer
                .child(
                    outline_button("schedule-remove", "Remove", theme)
                        .text_color(theme.danger)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.remove(cx))),
                )
                .child(
                    outline_button(
                        "schedule-run-now",
                        if self.run_busy {
                            "Starting…"
                        } else if self.retry_run {
                            "Check Run now status"
                        } else {
                            "Run now"
                        },
                        theme,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.ask_run(cx))),
                );
        }
        footer = footer
            .child(div().flex_1())
            .child(
                outline_button("schedule-cancel", "Cancel", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
            )
            .child(
                outline_button(
                    "schedule-save",
                    if self.busy {
                        "Saving…"
                    } else if self.request.is_some() {
                        "Retry save"
                    } else if self.baseline.is_some() {
                        "Save"
                    } else {
                        "Create"
                    },
                    theme,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx))),
            );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x00000080))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close(cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .w(px(820.))
                    .rounded(px(14.))
                    .bg(theme.content)
                    .border_1()
                    .border_color(theme.line)
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px(px(18.))
                            .py(px(14.))
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(self.name.read(cx).text().to_owned())
                                    .when(self.name.read(cx).text().is_empty(), |d| {
                                        d.child("New schedule")
                                    }),
                            )
                            .child(outline_button("schedule-close", "×", theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx)),
                            )),
                    )
                    .child(tabs)
                    .child(body)
                    .child(footer),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn editing_a_schedule_keeps_its_exact_route_and_revision(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
            std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
        cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
        let session = Session {
            connection: kanto_client::http::HttpConnection::new("http://localhost:9", "test-token")
                .unwrap()
                .into(),
            runtime_id: "test-runtime".into(),
        };
        let view = cx.new(|cx| ScheduleEditor::new(session, None, cx));
        view.update(cx, |editor, cx| {
            editor
                .name
                .update(cx, |input, cx| input.set_text("Review", cx));
            editor
                .prompt
                .update(cx, |input, cx| input.set_text("Read the research", cx));
            let selection = ScheduleSelection::Pool {
                pool_id: "pool".into(),
                alias_id: "alias".into(),
                revision: 17,
            };
            editor.definition.selection = selection.clone();
            editor.definition.project_directory_id = Some("project-id".into());
            let definition = editor.draft(cx).unwrap();
            editor.baseline = Some(ScheduleView {
                id: "schedule-id".into(),
                revision: 8,
                definition: definition.clone(),
                retired: false,
                next_at: None,
                last: None,
                support_reason: None,
            });
            editor.ask_run(cx);
            assert_eq!(editor.confirming, Some("Run this saved schedule now?"));
            assert!(!editor.run_busy);
            editor.confirming = None;
            editor.prompt.update(cx, |input, cx| {
                input.set_text("Read the updated research", cx)
            });
            editor.ask_run(cx);
            assert_eq!(editor.confirming, None);
            assert_eq!(
                editor.message.as_deref(),
                Some("Save your changes before running this schedule.")
            );
            let changed = editor.draft(cx).unwrap();
            assert_eq!(changed.selection, selection);
            assert_eq!(changed.project_directory_id.as_deref(), Some("project-id"));
            assert_eq!(changed.prompt, "Read the updated research");
            assert_eq!(editor.baseline.as_ref().unwrap().revision, 8);
            editor.limits[2].update(cx, |input, cx| input.set_text("65536", cx));
            assert_eq!(
                editor.draft(cx).unwrap_err(),
                "Agents at once must be at most 65535."
            );
        });
    }

    #[test]
    fn time_requires_valid_hours_and_minutes() {
        assert_eq!(parse_time("09:05"), Ok((9, 5)));
        for invalid in ["24:00", "12:60", "-1:00", "9", "abc:12"] {
            assert!(parse_time(invalid).is_err(), "{invalid}");
        }
    }
}
