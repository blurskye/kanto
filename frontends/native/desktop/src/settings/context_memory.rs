//! Common instructions and memory settings, saved against the revisions they loaded.

mod browser;
#[cfg(test)]
mod tests;
use browser::{BrowserEvent, MemoryBrowser};

use super::layout::{
    alert, card, fact_row, input_at, note, outline_button, primary_button, row, row_text, run,
    section, switch, tall_box,
};
use super::{
    modal,
    models::{retry_read, watch_model_changes},
};
use crate::composer::input::{InputEvent, TextInput};
use crate::icons;
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{
    div, prelude::*, ClickEvent, Context, Div, Entity, Focusable, Render, Subscription, Task,
    Window,
};
use kanto_client::configuration::ConfigurationConnection;
use kanto_client::connection::ClientError;
use kanto_client::context_memory::original::{reference, MemoryOperationsConnection};
use kanto_contracts::configuration::Configuration;
use kanto_contracts::memory::operations::{
    MemoryOperationIntent, MemoryOperationOutcome, MemoryOperationReference, MemoryOperationStatus,
    SaveMemorySettings, SubmitMemoryOperation,
};
use kanto_contracts::memory::{MemoryMode, MemorySettingsSnapshot};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Row {
    Instructions,
    Compaction,
    Goal,
    Mode,
    Budget,
}

impl Row {
    const CONTEXT: [Self; 3] = [Self::Instructions, Self::Compaction, Self::Goal];

    fn save_error(self) -> &'static str {
        match self {
            Self::Instructions => "Couldn't save instructions. Try again.",
            Self::Compaction => "Couldn't save compaction. Try again.",
            Self::Goal => "Couldn't save the goal turn limit. Try again.",
            Self::Mode => "Couldn't save memory. Try again.",
            Self::Budget => "Couldn't save tokens per lookup. Try again.",
        }
    }

    fn value(self, configuration: &Configuration) -> String {
        let preferences = &configuration.preferences;
        match self {
            Self::Instructions => preferences.custom_instructions.clone(),
            Self::Compaction => preferences.context.compaction_trigger_percent.to_string(),
            Self::Goal => preferences.context.goal_turn_limit.to_string(),
            _ => unreachable!(),
        }
    }

    fn apply(self, value: &str, configuration: &mut Configuration) -> Result<(), &'static str> {
        let preferences = &mut configuration.preferences;
        match self {
            Self::Instructions => preferences.custom_instructions = value.into(),
            Self::Compaction => {
                preferences.context.compaction_trigger_percent =
                    whole_number(value, 50, 95).ok_or("Enter a whole number from 50 to 95.")? as u8;
            }
            Self::Goal => {
                preferences.context.goal_turn_limit =
                    whole_number(value, 1, 10000).ok_or("Enter a whole number from 1 to 10000.")?;
            }
            _ => unreachable!(),
        }
        Ok(())
    }
}

fn whole_number(text: &str, min: u32, max: u32) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|value| (min..=max).contains(value))
}

const UNCONFIRMED: &str = "Couldn't confirm the save.";

/// The context settings page. The inputs hold the common instructions, the compaction trigger and
/// the goal turn limit until a save.
pub struct ContextMemoryPage {
    session: Session,
    /// The configuration as saved. Its revision is the one a save must name.
    saved: Option<Configuration>,
    memory: Option<MemorySettingsSnapshot>,
    memory_mode: MemoryMode,
    memory_budget: Entity<TextInput>,
    memory_busy: bool,
    memory_pending: Option<MemoryOperationReference>,
    memory_row: Row,
    submitted_budget: Option<String>,
    queued_budget: Option<String>,
    _input_changes: Vec<Subscription>,
    input_blurs: Vec<Subscription>,
    instructions: Entity<TextInput>,
    compaction: Entity<TextInput>,
    goal_turns: Entity<TextInput>,
    watch: Option<Task<()>>,
    saving: Option<(Row, String)>,
    queued: Vec<(Row, String)>,
    errors: [Option<&'static str>; 5],
    editing_instructions: bool,
    chat_id: Option<i64>,
    browsing: bool,
    memories: Entity<MemoryBrowser>,
    _browser_events: Subscription,
}

impl ContextMemoryPage {
    /// Reads the page's daemon data again. The settings window calls this each time the page opens.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        if self.watch.is_none() {
            self.watch = Some(watch_model_changes(&self.session, Self::reload, cx));
        }
        self.reload(cx);
    }

    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let instructions =
            cx.new(|cx| TextInput::new(cx, "Instructions", true, false).submit_on_enter());
        let compaction = cx.new(|cx| TextInput::new(cx, "50–95", false, false));
        let goal_turns = cx.new(|cx| TextInput::new(cx, "1–10000", false, false));
        let memory_budget = cx.new(|cx| TextInput::new(cx, "256–8192", false, false));
        let changes = [Row::Instructions, Row::Compaction, Row::Goal, Row::Budget]
            .into_iter()
            .zip([&instructions, &compaction, &goal_turns, &memory_budget])
            .map(|(row, input)| {
                cx.subscribe(
                    input,
                    move |this: &mut Self, _, event: &InputEvent, cx| match event {
                        InputEvent::Submit => this.commit(row, cx),
                        InputEvent::Changed => cx.notify(),
                        _ => {}
                    },
                )
            })
            .collect();
        let memories = cx.new(|cx| MemoryBrowser::new(session.clone(), cx));
        let browser_events =
            cx.subscribe(&memories, |this: &mut Self, _, event: &BrowserEvent, cx| {
                if matches!(event, BrowserEvent::Close) {
                    this.browsing = false;
                    cx.notify();
                }
            });
        Self {
            session,
            saved: None,
            memory: None,
            memory_mode: MemoryMode::Off,
            memory_budget,
            memory_busy: false,
            memory_pending: None,
            memory_row: Row::Mode,
            submitted_budget: None,
            queued_budget: None,
            _input_changes: changes,
            input_blurs: Vec::new(),
            instructions,
            compaction,
            goal_turns,
            watch: None,
            saving: None,
            queued: Vec::new(),
            errors: [None; 5],
            editing_instructions: false,
            chat_id: None,
            browsing: false,
            memories,
            _browser_events: browser_events,
        }
    }

    pub(super) fn set_chat_context(&mut self, chat_id: Option<i64>) {
        self.chat_id = chat_id;
    }

    fn close_memories(&mut self, cx: &mut Context<Self>) {
        self.memories
            .update(cx, |browser, cx| browser.request_close(cx));
    }

    /// Reads the saved configuration and the memory settings, and shows them.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                let (configuration, memory) = futures_util::join!(
                    retry_read(|| connection.load_configuration()),
                    retry_read(|| connection.context_memory_settings())
                );
                Ok((configuration.ok(), memory.ok()))
            },
            |page, result, cx| {
                let (configuration, memory) = result.unwrap_or_default();
                page.apply_reads(configuration, memory, cx);
            },
        );
        if self.memory_pending.is_some() {
            self.check_memory(cx);
        }
        if self.browsing {
            self.memories.update(cx, |browser, cx| browser.check(cx));
        }
    }

    fn apply_reads(
        &mut self,
        configuration: Option<Configuration>,
        memory: Option<MemorySettingsSnapshot>,
        cx: &mut Context<Self>,
    ) {
        if let Some(configuration) = configuration {
            self.show(configuration, cx);
        }
        if let Some(memory) = memory {
            self.show_memory(memory, cx);
        }
        cx.notify();
    }

    /// Shows a configuration's context settings unless the inputs hold unsaved edits. Then the edits
    /// and their original saved revision stay together.
    fn show(&mut self, configuration: Configuration, cx: &mut Context<Self>) {
        let edited = match &self.saved {
            Some(saved) => !self.matches_saved(saved, cx),
            None => false,
        };
        if !edited
            && self.saving.is_none()
            && self
                .saved
                .as_ref()
                .is_none_or(|saved| saved.revision <= configuration.revision)
        {
            self.show_saved(configuration, cx);
        }
    }

    /// Whether the inputs still show the saved configuration, with no unsaved edits.
    fn matches_saved(&self, saved: &Configuration, cx: &Context<Self>) -> bool {
        let preferences = &saved.preferences;
        self.instructions.read(cx).text() == preferences.custom_instructions
            && self.compaction.read(cx).text()
                == preferences.context.compaction_trigger_percent.to_string()
            && self.goal_turns.read(cx).text() == preferences.context.goal_turn_limit.to_string()
    }

    /// Puts a configuration's context settings into the inputs, and keeps it as the saved one.
    fn show_saved(&mut self, configuration: Configuration, cx: &mut Context<Self>) {
        let instructions = configuration.preferences.custom_instructions.clone();
        let compaction = configuration
            .preferences
            .context
            .compaction_trigger_percent
            .to_string();
        let goal_turns = configuration
            .preferences
            .context
            .goal_turn_limit
            .to_string();
        self.instructions
            .update(cx, |input, cx| input.set_text(&instructions, cx));
        self.compaction
            .update(cx, |input, cx| input.set_text(&compaction, cx));
        self.goal_turns
            .update(cx, |input, cx| input.set_text(&goal_turns, cx));
        self.saved = Some(configuration);
    }

    fn input(&self, row: Row) -> &Entity<TextInput> {
        match row {
            Row::Instructions => &self.instructions,
            Row::Compaction => &self.compaction,
            Row::Goal => &self.goal_turns,
            Row::Budget => &self.memory_budget,
            Row::Mode => unreachable!(),
        }
    }

    fn commit(&mut self, row: Row, cx: &mut Context<Self>) {
        let value = self.input(row).read(cx).text().to_owned();
        if row == Row::Budget {
            self.queued_budget = (self.submitted_budget.as_ref() != Some(&value)).then_some(value);
            self.save_queued_budget(cx);
            return;
        }
        self.queued.retain(|(queued, _)| *queued != row);
        if !self
            .saving
            .as_ref()
            .is_some_and(|(active, text)| *active == row && *text == value)
        {
            self.queued.push((row, value));
        }
        self.save_next(cx);
    }

    fn save_next(&mut self, cx: &mut Context<Self>) {
        while self.saving.is_none() && !self.queued.is_empty() {
            let (row, value) = self.queued.remove(0);
            let Some(mut submitted) = self.saved.clone() else {
                return;
            };
            self.errors[row as usize] = None;
            if value == row.value(&submitted) {
                continue;
            }
            if let Err(message) = row.apply(&value, &mut submitted) {
                self.errors[row as usize] = Some(message);
                continue;
            }
            self.saving = Some((row, value.clone()));
            let connection = self.session.connection.clone();
            run(
                cx,
                async move {
                    if super::capture_settings_failures() {
                        return Err(String::new());
                    }
                    connection
                        .save_configuration(submitted)
                        .await
                        .map_err(|_| String::new())
                },
                move |page, result, cx| page.finish_save(result, row, &value, cx),
            );
        }
        cx.notify();
    }

    fn finish_save(
        &mut self,
        result: Result<Configuration, String>,
        row: Row,
        submitted: &str,
        cx: &mut Context<Self>,
    ) {
        self.saving = None;
        match result {
            Ok(updated) => {
                let input = self.input(row);
                if input.read(cx).text() == submitted {
                    input.update(cx, |input, cx| input.set_text(&row.value(&updated), cx));
                }
                self.saved = Some(updated);
            }
            Err(_) => self.errors[row as usize] = Some(row.save_error()),
        }
        self.save_next(cx);
    }

    fn memory_dirty(&self, cx: &Context<Self>) -> bool {
        self.memory.as_ref().is_some_and(|saved| {
            self.memory_mode != saved.settings.mode
                || self.memory_budget.read(cx).text()
                    != saved.settings.context_budget_tokens.to_string()
        })
    }

    fn show_memory(&mut self, saved: MemorySettingsSnapshot, cx: &mut Context<Self>) {
        if self.memory_dirty(cx)
            || self.memory_busy
            || self.memory_pending.is_some()
            || self
                .memory
                .as_ref()
                .is_some_and(|current| current.revision > saved.revision)
        {
            return;
        }
        self.reset_memory(saved, cx);
    }

    fn reset_memory(&mut self, saved: MemorySettingsSnapshot, cx: &mut Context<Self>) {
        self.memory_mode = saved.settings.mode;
        self.memory_budget.update(cx, |input, cx| {
            input.set_text(&saved.settings.context_budget_tokens.to_string(), cx);
        });
        self.memory = Some(saved);
    }

    fn save_queued_budget(&mut self, cx: &mut Context<Self>) {
        if !self.memory_busy && self.memory_pending.is_none() {
            if let Some(value) = self.queued_budget.take() {
                self.save_memory(Row::Budget, &value, cx);
            }
        }
    }

    fn save_memory(&mut self, row: Row, budget: &str, cx: &mut Context<Self>) {
        if self.memory_pending.is_some() || self.memory_busy {
            return;
        }
        let Some(mut value) = self.memory.clone() else {
            return;
        };
        self.errors[Row::Mode as usize] = None;
        self.errors[Row::Budget as usize] = None;
        let changed = match row {
            Row::Mode => {
                let changed = value.settings.mode != self.memory_mode;
                value.settings.mode = self.memory_mode;
                changed
            }
            Row::Budget => {
                let Some(budget) = whole_number(budget, 256, 8192) else {
                    self.errors[row as usize] =
                        Some("Memory size must be between 256 and 8192 tokens.");
                    cx.notify();
                    return;
                };
                let changed = value.settings.context_budget_tokens != budget;
                value.settings.context_budget_tokens = budget;
                changed
            }
            _ => unreachable!(),
        };
        if !changed {
            cx.notify();
            return;
        }
        let operation_id = kanto_frontend_shared::presentation::provider_accounts::operation_id(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_nanos()),
        );
        let intent = MemoryOperationIntent::Settings(SaveMemorySettings {
            operation_id,
            value,
        });
        let reference = match reference(self.session.runtime_id.clone(), &intent) {
            Ok(reference) => reference,
            Err(_) => {
                self.errors[row as usize] = Some(row.save_error());
                cx.notify();
                return;
            }
        };
        self.memory_row = row;
        self.submitted_budget = (row == Row::Budget).then(|| budget.to_owned());
        self.memory_pending = Some(reference.clone());
        self.memory_busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                if super::capture_settings_failures() {
                    return Ok(Err(ClientError::InvalidRequest));
                }
                Ok(connection
                    .submit_memory_operation(SubmitMemoryOperation { reference, intent })
                    .await)
            },
            |page, result, cx| page.memory_saved(result.unwrap_or(Err(ClientError::Offline)), cx),
        );
    }

    fn check_memory(&mut self, cx: &mut Context<Self>) {
        if self.memory_busy {
            return;
        }
        let Some(reference) = self.memory_pending.clone() else {
            return;
        };
        self.memory_busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                Ok(retry_read(|| connection.memory_operation_status(reference.clone())).await)
            },
            |page, result, cx| {
                // A failed check says nothing about the original write.
                if let Ok(Ok(status)) = result {
                    page.memory_saved(Ok(status), cx);
                } else {
                    page.memory_busy = false;
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    fn memory_saved(
        &mut self,
        result: Result<MemoryOperationStatus, ClientError>,
        cx: &mut Context<Self>,
    ) {
        self.memory_busy = false;
        let outcome = match result {
            Ok(status) if self.memory_pending.as_ref() == Some(&status.reference) => {
                Some(status.outcome)
            }
            Err(error) if error.definitely_rejected() => Some(MemoryOperationOutcome::Refused(
                kanto_contracts::memory::operations::MemoryOperationRefusal::InvalidIntent,
            )),
            _ => None,
        };
        match outcome {
            Some(MemoryOperationOutcome::ConfirmedSettings(saved)) => {
                self.memory_pending = None;
                self.memory = Some(saved);
                self.errors[self.memory_row as usize] = None;
            }
            Some(MemoryOperationOutcome::Refused(_)) => {
                self.memory_pending = None;
                self.errors[self.memory_row as usize] = Some(self.memory_row.save_error());
            }
            _ => {
                self.errors[self.memory_row as usize] = Some(UNCONFIRMED);
            }
        }
        if self.memory_pending.is_none() {
            self.submitted_budget = None;
        }
        self.save_queued_budget(cx);
        cx.notify();
    }

    pub fn dismiss_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        if self.browsing {
            self.close_memories(cx);
            return true;
        }
        if self.editing_instructions {
            self.editing_instructions = false;
            cx.notify();
            true
        } else {
            false
        }
    }

    fn watch_blurs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_blurs.is_empty() {
            return;
        }
        for row in Row::CONTEXT.into_iter().chain([Row::Budget]) {
            let focus = self.input(row).focus_handle(cx);
            self.input_blurs
                .push(cx.on_blur(&focus, window, move |this, _, cx| {
                    this.commit(row, cx);
                }));
        }
    }

    fn close_instructions(&mut self, window: &Window, cx: &mut Context<Self>) {
        for row in Row::CONTEXT {
            if self.input(row).focus_handle(cx).is_focused(window) {
                self.commit(row, cx);
            }
        }
        self.dismiss_dialog(cx);
    }

    fn feedback(&self, row: Row, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        self.errors[row as usize].map(|message| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(alert(message.into(), theme))
                .when(
                    self.memory_pending.is_some() && self.memory_row == row,
                    |line| {
                        line.child(outline_button("memory-check", "Check", theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.check_memory(cx)),
                        ))
                    },
                )
        })
    }
}

impl Render for ContextMemoryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let page = div().mt(-px(24.)).flex().flex_col();
        if self.saved.is_none() && self.memory.is_none() {
            return page;
        }
        self.watch_blurs(window, cx);
        let summary = self
            .instructions
            .read(cx)
            .text()
            .trim()
            .lines()
            .next()
            .unwrap_or("None")
            .to_owned();
        let mut page = page
            .when(self.saved.is_some(), |page| {
                page.child(section(
                    "Instructions",
                    card(theme)
                        .child(
                            row(theme, true)
                                .id("context-common-instructions")
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.hover))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.editing_instructions = true;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .size(px(30.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(8.))
                                        .bg(theme.raised)
                                        .child(icons::icon(icons::SET_CHAT, px(18.), theme.text)),
                                )
                                .child(row_text("For every agent", summary, theme))
                                .child(icons::icon(icons::CHEVRON_RIGHT, px(14.), theme.muted)),
                        )
                        .when(!self.editing_instructions, |mut card| {
                            for row in Row::CONTEXT {
                                card = card
                                    .when_some(self.feedback(row, theme, cx), |card, line| {
                                        card.child(line.mx(px(12.)).mb(px(8.)))
                                    });
                            }
                            card
                        }),
                ))
            })
            .when(self.memory.is_some(), |page| {
                page.child(section("Memory", self.memory_rows(theme, cx)))
            });
        if self.editing_instructions {
            let body = div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(tall_box(self.instructions.clone(), theme))
                .children(self.feedback(Row::Instructions, theme, cx))
                .child(fact_row(
                    "Compact at (% of context)",
                    "From 50 to 95.",
                    input_at(self.compaction.clone(), theme, 120.),
                    theme,
                ))
                .children(self.feedback(Row::Compaction, theme, cx))
                .child(fact_row(
                    "Goal turn limit",
                    "From 1 to 10000 turns.",
                    input_at(self.goal_turns.clone(), theme, 120.),
                    theme,
                ))
                .children(self.feedback(Row::Goal, theme, cx));
            let footer = div().flex().justify_end().child(
                primary_button("context-instructions-done", "Done", theme).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| this.close_instructions(window, cx),
                )),
            );
            page = page.child(modal::render(
                "Instructions for every agent",
                body,
                footer,
                theme,
                window,
                cx,
                |this, cx| {
                    this.editing_instructions = false;
                    cx.notify();
                },
            ));
        }
        if self.browsing {
            page = page.child(modal::body_only(
                "Saved memories",
                self.memories.clone(),
                theme,
                window,
                cx,
                Self::close_memories,
            ));
        }
        page
    }
}

impl ContextMemoryPage {
    fn memory_rows(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let enabled = self.memory_mode.enabled();
        let editable = !self.memory_busy && self.memory_pending.is_none();
        card(theme)
            .child(
                row(theme, false)
                    .child(
                        div()
                            .size(px(30.))
                            .rounded(px(8.))
                            .bg(theme.raised)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icons::icon(icons::SET_MEMORY, px(18.), theme.text)),
                    )
                    .child(row_text("Memory", "", theme))
                    .child(
                        switch("memory-enabled", enabled, theme)
                            .when(!editable, |s| s.opacity(0.5))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if editable {
                                    this.memory_mode = if enabled {
                                        MemoryMode::Off
                                    } else {
                                        this.memory
                                            .as_ref()
                                            .map(|saved| saved.settings.mode)
                                            .filter(|mode| mode.enabled())
                                            .unwrap_or(MemoryMode::Direct)
                                    };
                                    this.save_memory(Row::Mode, "", cx);
                                }
                            })),
                    ),
            )
            .children(
                self.feedback(Row::Mode, theme, cx)
                    .map(|line| line.px(px(12.)).py(px(4.))),
            )
            .child(
                row(theme, false)
                    .child(row_text("Tokens per lookup", "", theme))
                    .child(input_at(self.memory_budget.clone(), theme, 120.)),
            )
            .children(
                self.feedback(Row::Budget, theme, cx)
                    .map(|line| line.px(px(12.)).py(px(4.))),
            )
            .child(
                row(theme, true)
                    .id("saved-memories")
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.hover))
                    .child(
                        div()
                            .size(px(30.))
                            .rounded(px(8.))
                            .bg(theme.raised)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icons::icon(icons::SET_DATA, px(18.), theme.text)),
                    )
                    .child(row_text("Saved memories", "", theme))
                    .child(icons::icon(icons::CHEVRON_RIGHT, px(14.), theme.muted))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.browsing = true;
                        let chat_id = this.chat_id;
                        this.memories
                            .update(cx, |browser, cx| browser.open(chat_id, cx));
                        cx.notify();
                    })),
            )
    }
}
