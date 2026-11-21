//! Agents: the agent profiles the daemon's configuration holds. The page lists them and edits a
//! profile's roles, model, instructions and tools. Saves publish the agents part of the
//! revisioned configuration, as the web does.

mod editor;
#[cfg(test)]
mod tests;

use super::layout::{
    add_button, card, outline_button, primary_button, row, row_text, run, segment, segments,
    switch, tall_box,
};
use super::{
    catalog::Page,
    detail::{self, Trail, TrailEvent},
    models::{read_catalogs, retry_read, watch_model_changes},
};
use crate::avatar::editor as avatar_editor;
use crate::composer::input::{InputEvent, TextInput};
use crate::icons;
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, ClickEvent, Context, Div, Entity, Render, Subscription, Task, Window};
use kanto_client::configuration::ConfigurationConnection;
use kanto_client::providers::pools::PoolsConnection;
use kanto_client::tasks::TaskControlConnection;
use kanto_contracts::configuration::{Configuration, StoredAgent, TailFile};
use kanto_contracts::providers::catalog::AccountCatalog;
use kanto_contracts::providers::inventory::find_provider;
use kanto_contracts::providers::pools::{ListPools, ModelSelection, PoolView};
use kanto_frontend_shared::presentation::agents as rules;
use std::collections::HashMap;

/// An agent being edited: the inputs that hold its text until a save.
struct AgentEditor {
    id: String,
    name: Entity<TextInput>,
    description: Entity<TextInput>,
    prompt: Entity<TextInput>,
    tail_path: Entity<TextInput>,
    tail_every: Entity<TextInput>,
    tab: &'static str,
    model_search: Entity<TextInput>,
    choosing_model: bool,
    picture_busy: bool,
    picture_error: bool,
    /// Removing waits for a second click.
    confirming_delete: bool,
    _changes: Vec<Subscription>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AddAction {
    New,
    Duplicate,
}

/// The Agents page: the saved profiles, and the editor for one of them.
pub struct AgentsPage {
    session: Session,
    /// The configuration as saved. Its revision is the one a save must name.
    saved: Option<Configuration>,
    /// The working list of profiles. Changes stay here until a save or a discard.
    agents: Vec<StoredAgent>,
    editor: Option<AgentEditor>,
    trail: Entity<Trail>,
    _trail_changes: Subscription,
    busy: bool,
    message: Option<(bool, String)>,
    add_error: Option<AddAction>,
    watch: Option<Task<()>>,
    catalogs: Vec<AccountCatalog>,
    catalogs_loading: bool,
    pools: Vec<PoolView>,
    pool_labels: HashMap<(String, String), String>,
}

impl AgentsPage {
    pub(super) const ADD_LABEL: &'static str = "Add agent";
    const ADD_ERROR: &'static str = "Couldn't add the agent. Try again.";
    const SAVE_ERROR: &'static str = "Couldn't save the agent. Try again.";

    /// Reads the page's daemon data again. The settings window calls this each time the page opens.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        if self.watch.is_none() {
            self.watch = Some(watch_model_changes(&self.session, Self::refresh, cx));
        }
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
        self.reload_catalogs(cx);
    }

    pub fn new(session: Session, trail: Entity<Trail>, cx: &mut Context<Self>) -> Self {
        let changes = cx.subscribe(&trail, |page, _, event: &TrailEvent, cx| {
            if matches!(
                event,
                TrailEvent::Close {
                    page: Page::Agents,
                    ..
                }
            ) {
                page.flush_editor(cx);
                page.editor = None;
                page.message = None;
                page.add_error = None;
                cx.notify();
            }
        });
        Self {
            session,
            saved: None,
            agents: Vec::new(),
            editor: None,
            trail,
            _trail_changes: changes,
            busy: false,
            message: None,
            add_error: None,
            watch: None,
            catalogs: Vec::new(),
            catalogs_loading: false,
            pools: Vec::new(),
            pool_labels: HashMap::new(),
        }
    }

    /// Reads the configuration, and with it the profiles and the computer's name.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                retry_read(|| connection.load_configuration())
                    .await
                    .map_err(|_| String::new())
            },
            Self::finish_reload,
        );
    }

    fn finish_reload(&mut self, result: Result<Configuration, String>, cx: &mut Context<Self>) {
        if let Ok(configuration) = result {
            self.show(configuration, cx);
            cx.notify();
        }
    }

    fn show(&mut self, configuration: Configuration, cx: &mut Context<Self>) {
        // A dirty draft keeps the revision it was edited against.
        if let Some(saved) = &self.saved {
            if self.busy
                || saved.revision >= configuration.revision
                || self.working_list_edited()
                || self.editor_has_edits(cx)
            {
                return;
            }
        } else {
            let drafts = std::mem::take(&mut self.agents);
            self.agents = configuration.agents.clone();
            self.agents.extend(drafts);
            self.saved = Some(configuration);
            return;
        }
        let editor_changed = self.editor.as_ref().is_some_and(|editor| {
            self.agents.iter().find(|agent| agent.id == editor.id)
                != configuration
                    .agents
                    .iter()
                    .find(|agent| agent.id == editor.id)
        });
        self.agents = configuration.agents.clone();
        self.saved = Some(configuration);
        if editor_changed {
            if let Some(editor) = self.editor.take() {
                self.open(&editor.id, cx);
            }
        }
    }

    /// Whether the working list of profiles has changes that the saved configuration does not have.
    fn working_list_edited(&self) -> bool {
        self.saved
            .as_ref()
            .is_some_and(|saved| self.agents != saved.agents)
    }

    /// Whether the open profile's inputs differ from its copy in the working list.
    fn editor_has_edits(&self, cx: &Context<Self>) -> bool {
        let Some(editor) = &self.editor else {
            return false;
        };
        let Some(agent) = self.agents.iter().find(|agent| agent.id == editor.id) else {
            return false;
        };
        editor.name.read(cx).text() != agent.name
            || editor.description.read(cx).text() != agent.description
            || editor.prompt.read(cx).text() != agent.prompt
            || agent.tail.as_ref().is_some_and(|tail| {
                editor.tail_path.read(cx).text() != tail.path
                    || editor.tail_every.read(cx).text() != tail.every_turns.to_string()
            })
    }

    fn flush_editor(&mut self, cx: &Context<Self>) {
        if let Some(editor) = &self.editor {
            if let Some(agent) = self.agents.iter_mut().find(|agent| agent.id == editor.id) {
                agent.name = editor.name.read(cx).text().to_owned();
                agent.description = editor.description.read(cx).text().to_owned();
                agent.prompt = editor.prompt.read(cx).text().to_owned();
                if let Some(tail) = &mut agent.tail {
                    tail.path = editor.tail_path.read(cx).text().to_owned();
                    // Keep invalid input in the editor; save validates it before publication.
                    if let Ok(every) = editor.tail_every.read(cx).text().parse() {
                        tail.every_turns = every;
                    }
                }
            }
        }
    }

    /// Opens the editor on one profile in the working list.
    fn open(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Err(message) = self.validate_tail(cx) {
            self.note(false, message, cx);
            return;
        }
        self.flush_editor(cx);
        let Some(agent) = self.agents.iter().find(|agent| agent.id == id).cloned() else {
            self.editor = None;
            cx.notify();
            return;
        };
        let name = cx.new(|cx| TextInput::new(cx, "Name", false, false));
        let description = cx.new(|cx| TextInput::new(cx, "", true, false));
        let prompt = cx.new(|cx| TextInput::new(cx, "Instructions", true, false));
        name.update(cx, |input, cx| input.set_text(&agent.name, cx));
        description.update(cx, |input, cx| input.set_text(&agent.description, cx));
        prompt.update(cx, |input, cx| input.set_text(&agent.prompt, cx));
        let tail_path = cx.new(|cx| TextInput::new(cx, "tail.md", false, false));
        let tail_every = cx.new(|cx| TextInput::new(cx, "10", false, false));
        let tail = agent.tail.clone().unwrap_or_default();
        tail_path.update(cx, |input, cx| input.set_text(&tail.path, cx));
        tail_every.update(cx, |input, cx| {
            input.set_text(&tail.every_turns.to_string(), cx)
        });
        let model_search = cx.new(|cx| TextInput::new(cx, "Search models", false, false));
        let changes = [
            name.clone(),
            description.clone(),
            prompt.clone(),
            tail_path.clone(),
            tail_every.clone(),
            model_search.clone(),
        ]
        .into_iter()
        .map(|input| {
            cx.subscribe(&input, |_: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Changed) {
                    cx.notify();
                }
            })
        })
        .collect();
        self.trail.update(cx, |trail, cx| {
            if trail.on(Page::Agents).next().is_some() {
                trail.rename(agent.name.clone(), cx);
            } else {
                trail.open(Page::Agents, agent.name.clone(), cx);
            }
        });
        self.editor = Some(AgentEditor {
            id: agent.id,
            name,
            description,
            prompt,
            tail_path,
            tail_every,
            tab: "General",
            model_search,
            choosing_model: false,
            picture_busy: false,
            picture_error: false,
            confirming_delete: false,
            _changes: changes,
        });
        self.message = None;
        self.add_error = None;
        cx.notify();
    }

    /// Changes the profile the editor shows, in the working list.
    fn with_selected(&mut self, change: impl FnOnce(&mut StoredAgent), cx: &mut Context<Self>) {
        if let Some(id) = self.editor.as_ref().map(|editor| editor.id.clone()) {
            if let Some(agent) = self.agents.iter_mut().find(|agent| agent.id == id) {
                change(agent);
            }
        }
        self.message = None;
        cx.notify();
    }

    fn note(&mut self, ok: bool, text: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.message = Some((ok, text));
        cx.notify();
    }

    /// Copies the typed name, description and instructions into the working list, then saves the
    /// agents part of the configuration under its revision.
    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy
            || self
                .editor
                .as_ref()
                .is_some_and(|editor| editor.picture_busy)
        {
            return;
        }
        self.add_error = None;
        if let Err(message) = self.validate_tail(cx) {
            self.note(false, message, cx);
            return;
        }
        self.flush_editor(cx);
        // The open profile's typed text goes into the working list first, if one is open.
        let typed = self.editor.as_ref().map(|editor| {
            (
                editor.id.clone(),
                editor.name.read(cx).text().trim().to_owned(),
                editor.description.read(cx).text().trim().to_owned(),
                editor.prompt.read(cx).text().to_owned(),
            )
        });
        if let Some((id, name, description, prompt)) = typed {
            if name.is_empty() {
                self.note(false, "Give the agent a name.".to_owned(), cx);
                return;
            }
            if let Some(agent) = self.agents.iter_mut().find(|agent| agent.id == id) {
                agent.name = name;
                agent.description = description;
                agent.prompt = prompt;
            }
        }
        let Some(saved) = self.saved.clone() else {
            return;
        };
        let configuration = Configuration {
            agents: self.agents.clone(),
            ..saved
        };
        let submitted = self.agents.clone();
        self.busy = true;
        self.message = None;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                if super::capture_settings_failures() {
                    return Err(String::new());
                }
                connection
                    .save_configuration(configuration)
                    .await
                    .map_err(|_| String::new())
            },
            move |page, result, cx| page.finish_save(result, &submitted, cx),
        );
        cx.notify();
    }

    fn finish_save(
        &mut self,
        result: Result<Configuration, String>,
        submitted: &[StoredAgent],
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(updated) => self.on_saved(updated, submitted, cx),
            Err(_) => self.note(false, Self::SAVE_ERROR.to_owned(), cx),
        }
    }

    fn on_saved(
        &mut self,
        updated: Configuration,
        submitted: &[StoredAgent],
        cx: &mut Context<Self>,
    ) {
        self.flush_editor(cx);
        if self.agents == submitted {
            self.agents = updated.agents.clone();
        }
        self.saved = Some(updated);
        let message = if self.working_list_edited() {
            "Agents saved. Newer edits are not saved yet."
        } else {
            "Agents saved."
        };
        self.note(true, message.to_owned(), cx);
    }

    /// Drops the changes that were not saved.
    fn discard(&mut self, cx: &mut Context<Self>) {
        let Some(saved) = self.saved.as_ref() else {
            return;
        };
        self.agents = saved.agents.clone();
        if let Some(id) = self.editor.as_ref().map(|editor| editor.id.clone()) {
            self.editor = None;
            self.open(&id, cx);
            if self.editor.is_none() {
                self.trail.update(cx, |trail, cx| trail.close(cx));
            }
        }
        self.reload(cx);
        self.message = Some((true, "Discarded the unsaved changes.".to_owned()));
        cx.notify();
    }

    /// Adds a new profile with the defaults the web uses, and opens it.
    fn create(&mut self, cx: &mut Context<Self>) {
        self.add(None, cx);
    }

    /// Adds a copy of the open profile, and opens the copy.
    fn duplicate(&mut self, cx: &mut Context<Self>) {
        if let Err(message) = self.validate_tail(cx) {
            self.note(false, message, cx);
            return;
        }
        self.flush_editor(cx);
        let source = self.editor.as_ref().and_then(|editor| {
            self.agents
                .iter()
                .find(|agent| agent.id == editor.id)
                .cloned()
        });
        self.add(source, cx);
    }

    /// Asks the daemon for an id, then adds the profile under it.
    fn add(&mut self, source: Option<StoredAgent>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.message = None;
        self.add_error = None;
        let action = if source.is_some() {
            AddAction::Duplicate
        } else {
            AddAction::New
        };
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                if super::capture_settings_failures() {
                    return Err(String::new());
                }
                connection
                    .task_operation_id()
                    .await
                    .map_err(|_| String::new())
            },
            move |page, result, cx| match result {
                Ok(allocated) => {
                    let id = rules::new_agent_id(&allocated);
                    let profile = match source {
                        Some(mut copy) => {
                            copy.id = id.clone();
                            copy.name = format!("{} copy", copy.name);
                            copy
                        }
                        None => StoredAgent {
                            id: id.clone(),
                            name: "New agent".to_owned(),
                            is_main_agent: true,
                            is_subagent: false,
                            description: String::new(),
                            icon: "agent".to_owned(),
                            provider: String::new(),
                            model: String::new(),
                            default_thinking_variant: "Default".to_owned(),
                            prompt: String::new(),
                            tools: None,
                            tail: None,
                            model_selection: None,
                        },
                    };
                    page.agents.push(profile);
                    page.busy = false;
                    page.open(&id, cx);
                    page.note(true, "Added. Save to keep it.".to_owned(), cx);
                }
                Err(_) => {
                    page.busy = false;
                    page.add_error = Some(action);
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    /// Removes the open profile from the working list. The first click asks for a second one.
    fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if !editor.confirming_delete {
            editor.confirming_delete = true;
            cx.notify();
            return;
        }
        let id = editor.id.clone();
        let last = rules::is_last_subagent(
            self.agents
                .iter()
                .map(|agent| (agent.id.as_str(), agent.is_subagent)),
            &id,
        );
        if last {
            self.note(
                false,
                "Keep at least one agent available for delegation.".to_owned(),
                cx,
            );
            return;
        }
        self.agents.retain(|agent| agent.id != id);
        self.editor = None;
        self.trail.update(cx, |trail, cx| trail.close(cx));
        self.message = Some((true, "Removed. Save to keep this change.".to_owned()));
        cx.notify();
    }

    pub(super) fn dismiss_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(editor) = &mut self.editor {
            if editor.choosing_model {
                editor.choosing_model = false;
                cx.notify();
                return true;
            }
        }
        if self.editor.is_none() {
            return false;
        }
        self.close(cx);
        true
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(editor) = self.editor.take() {
            if let Some(saved) = self
                .saved
                .as_ref()
                .and_then(|c| c.agents.iter().find(|agent| agent.id == editor.id))
            {
                if let Some(draft) = self.agents.iter_mut().find(|agent| agent.id == editor.id) {
                    *draft = saved.clone();
                }
            } else {
                self.agents.retain(|agent| agent.id != editor.id);
            }
            self.trail.update(cx, |trail, cx| trail.close(cx));
            self.message = None;
            self.add_error = None;
            cx.notify();
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if let Err(message) = self.validate_tail(cx) {
            self.note(false, message, cx);
            return;
        }
        self.flush_editor(cx);
        self.editor = None;
        self.trail.update(cx, |trail, cx| trail.close(cx));
        self.message = None;
        self.add_error = None;
        cx.notify();
    }
}

impl Render for AgentsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let save_label = if self.busy { "Saving…" } else { "Save" };
        let dirty = self.working_list_edited() || self.editor_has_edits(cx);
        if let Some(editor) = &self.editor {
            let footer =
                self.editor_footer(editor, dirty && !editor.picture_busy, save_label, theme, cx);
            return detail::view(
                self.editor_tabs(editor, theme, cx),
                Some(footer.into_any_element()),
                theme,
            )
            .into_any_element();
        }
        let mut page = div().flex().flex_col().gap(px(8.)).child(
            div()
                .min_h(px(32.))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(theme.muted)
                        .child("Agents"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .when(self.add_error == Some(AddAction::New), |actions| {
                            actions.child(note_line(Self::ADD_ERROR, theme.danger))
                        })
                        .child(
                            add_button("new-agent", Self::ADD_LABEL, true, theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.create(cx)),
                            ),
                        ),
                ),
        );
        let footer = div().flex().justify_end().gap(px(8.)).when(dirty, |s| {
            s.child(
                outline_button("agent-discard-all", "Discard", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.discard(cx))),
            )
            .child(
                primary_button("agent-save-all", save_label, theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx))),
            )
        });
        page = page.child(self.agent_list(theme, cx));
        if dirty {
            if let Some((false, message)) = &self.message {
                page = page.child(note_line(message, theme.danger));
            }
            page = page.child(footer);
        }
        page.into_any_element()
    }
}

impl AgentsPage {
    /// One row per profile; a click opens it.
    fn agent_list(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = card(theme);
        if self.saved.is_none() && self.agents.is_empty() {
            return div();
        }
        if self.agents.is_empty() {
            return list.child(note_line(
                "No agents yet. Make one with New agent.",
                theme.muted,
            ));
        }
        for (index, agent) in self.agents.iter().enumerate() {
            list = list.child(self.agent_row(index, agent, theme, cx));
        }
        list
    }

    fn agent_row(
        &self,
        index: usize,
        agent: &StoredAgent,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = agent.id.clone();
        let meta = self.agent_meta(agent);
        row(theme, index + 1 == self.agents.len())
            .id(("agent-row", index))
            .cursor_pointer()
            .hover(move |style| style.bg(theme.hover))
            .active(move |style| style.bg(theme.hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open(&id, cx)))
            .child(avatar_editor::portrait(
                &agent.icon,
                &agent.name,
                false,
                theme,
            ))
            .child(row_text(agent.name.clone(), meta, theme))
            .child(icons::icon(icons::CHEVRON_RIGHT, px(14.), theme.secondary))
    }

    fn agent_meta(&self, agent: &StoredAgent) -> String {
        let default = self
            .saved
            .as_ref()
            .and_then(|configuration| configuration.default_runtime.as_ref())
            .map(|selection| selection.agent_id.as_str())
            .filter(|id| !id.is_empty())
            .or_else(|| {
                kanto_contracts::configuration::default_main_agent_id(
                    self.agents
                        .iter()
                        .map(|agent| (agent.id.as_str(), agent.is_main_agent)),
                )
            });
        if default == Some(agent.id.as_str()) {
            "Default".to_owned()
        } else {
            let mut roles = Vec::new();
            if agent.is_main_agent {
                roles.push("Chats".to_owned());
            }
            if agent.is_subagent {
                roles.push("Subagent".to_owned());
            }
            let model = match &agent.model_selection {
                Some(ModelSelection::PoolAlias { pool_id, .. }) => self
                    .pools
                    .iter()
                    .find(|pool| &pool.id == pool_id)
                    .map(|pool| pool.configuration.label.as_str())
                    .unwrap_or(&agent.model),
                _ => &agent.model,
            };
            if agent.is_subagent && !model.is_empty() {
                roles.push(model.to_owned());
            }
            if roles.is_empty() {
                "Not in use".to_owned()
            } else {
                roles.join(" · ")
            }
        }
    }

    fn general_panel(
        &self,
        editor: &AgentEditor,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(agent) = self.agents.iter().find(|agent| agent.id == editor.id) else {
            return div();
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div().flex().justify_center().pt(px(4.)).pb(px(24.)).child(
                    avatar_editor::Controls {
                        has_picture: kanto_contracts::avatars::raster(&agent.icon),
                        busy: editor.picture_busy,
                        saving: self.busy,
                        rejected: editor.picture_error,
                        upload: Self::choose_picture,
                        remove: Self::remove_picture,
                        shuffle: None,
                    }
                    .render(
                        avatar_editor::portrait(
                            &agent.icon,
                            editor.name.read(cx).text(),
                            true,
                            theme,
                        ),
                        theme,
                        cx,
                    ),
                ),
            )
            .child(field_row(
                "Name",
                input_box(editor.name.clone(), theme),
                theme,
            ))
            .child(
                div()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child("Use in chats")
                    .child(
                        self.toggle(("in-chat", 0), agent.is_main_agent, theme, cx, |agent| {
                            agent.is_main_agent = !agent.is_main_agent;
                        }),
                    ),
            )
            .child(
                div()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child("Use as a subagent")
                    .child(
                        switch(("delegation", 0_usize), agent.is_subagent, theme).on_click(
                            cx.listener(|page, _: &ClickEvent, _, cx| page.toggle_subagent(cx)),
                        ),
                    ),
            )
            .when_some(
                Self::description_input(editor, agent),
                |panel, description| {
                    panel.child(field_row(
                        "When to use it",
                        tall_box(description, theme).min_h(px(72.)).h(px(72.)),
                        theme,
                    ))
                },
            )
    }

    fn description_input(editor: &AgentEditor, agent: &StoredAgent) -> Option<Entity<TextInput>> {
        agent.is_subagent.then(|| editor.description.clone())
    }

    fn toggle_subagent(&mut self, cx: &mut Context<Self>) {
        self.with_selected(|agent| agent.is_subagent = !agent.is_subagent, cx);
    }

    fn choose_picture(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if self.busy || editor.picture_busy {
            return;
        }
        let opened = editor.name.clone();
        editor.picture_busy = true;
        editor.picture_error = false;
        cx.notify();
        avatar_editor::choose(cx, move |page, result, cx| {
            let Some(editor) = page.editor.as_mut().filter(|editor| editor.name == opened) else {
                return;
            };
            editor.picture_busy = false;
            match result {
                Some(Ok(icon)) => page.with_selected(|agent| agent.icon = icon, cx),
                Some(Err(())) => editor.picture_error = true,
                None => (),
            }
            cx.notify();
        });
    }

    fn remove_picture(&mut self, cx: &mut Context<Self>) {
        self.with_selected(|agent| agent.icon = "agent".into(), cx);
    }

    /// An on/off choice for one flag of the open profile.
    fn toggle(
        &self,
        id: (&'static str, usize),
        on: bool,
        theme: Theme,
        cx: &mut Context<Self>,
        flip: fn(&mut StoredAgent),
    ) -> impl IntoElement {
        div().flex().flex_row().gap(px(6.)).child(
            switch(id, on, theme).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| this.with_selected(flip, cx)),
            ),
        )
    }
}

/// The model a profile uses, as the profile names it: its provider and model, or none.
fn model_label(agent: &StoredAgent) -> String {
    if agent.model.is_empty() {
        return "No model selected".to_owned();
    }
    let provider =
        find_provider(&agent.provider).map_or(agent.provider.as_str(), |found| found.label);
    format!("{provider} / {}", agent.model)
}

/// A single-line field inside a border.
fn input_box(input: Entity<TextInput>, theme: Theme) -> Div {
    div()
        .h(px(32.))
        .px(px(10.))
        .flex()
        .items_center()
        .border_1()
        .border_color(theme.line)
        .rounded(px(6.))
        .child(input)
}

/// A label above its control.
fn field_row(label: &'static str, control: impl IntoElement, theme: Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme.muted)
                .child(label),
        )
        .child(control)
}

/// A line of small text in the given colour.
fn note_line(text: &str, ink: gpui::Hsla) -> Div {
    div()
        .text_size(px(12.))
        .text_color(ink)
        .child(text.to_owned())
}
