//! The identity draft owns its opened revision and every field not rendered yet.
use super::*;
use crate::avatar::editor as avatar_editor;
use crate::composer::input::{InputEvent, TextInput};
use gpui::{App, Div, FocusHandle, Focusable, FontWeight};
use kanto_contracts::bots::{NewBot, UpdateBot};
use kanto_contracts::configuration::default_main_agent_id;

#[path = "engine.rs"]
mod engine;

#[path = "grants.rs"]
mod grants;

pub(super) struct Editor {
    original: Option<(String, i64)>,
    baseline: NewBot,
    pub(super) draft: NewBot,
    pub(super) model_menu: Option<&'static str>,
    chosen_projects: Vec<kanto_contracts::bots::ProjectGrant>,
    all_projects_copy: bool,
    grant_highlight: usize,
    look: avatar::Look,
    picture_busy: bool,
    picture_error: bool,
    name: Entity<TextInput>,
    instructions: Entity<TextInput>,
    _changes: Vec<Subscription>,
    engine_fields: Vec<(&'static str, Entity<TextInput>)>,
    engine_changes: Vec<Subscription>,
    focus: FocusHandle,
    confirming: bool,
    error: Option<String>,
}

impl Editor {
    pub(super) fn request(&self, cx: &App) -> NewBot {
        NewBot {
            name: self.name.read(cx).text().to_owned(),
            instructions: self.instructions.read(cx).text().to_owned(),
            ..self.draft.clone()
        }
    }

    pub(super) fn can_save(&self, busy: bool, cx: &App) -> bool {
        let draft = self.request(cx);
        !busy
            && !self.picture_busy
            && !draft.name.trim().is_empty()
            && engine::valid_engine(&draft.engine)
            && draft != self.baseline
    }

    pub(super) fn update_request(&self, cx: &App) -> Option<UpdateBot> {
        let (id, revision) = self.original.as_ref()?;
        Some(UpdateBot {
            id: id.clone(),
            expected_revision: *revision,
            draft: self.request(cx),
        })
    }
}

fn from_bot(bot: &Bot) -> NewBot {
    NewBot {
        name: bot.name.clone(),
        icon: bot.icon.clone(),
        avatar_seed: bot.avatar_seed.clone(),
        instructions: bot.instructions.clone(),
        agent_id: bot.agent_id.clone(),
        model_selection: bot.model_selection.clone(),
        provider: bot.provider.clone(),
        model: bot.model.clone(),
        thinking_variant: bot.thinking_variant.clone(),
        engine: bot.engine.clone(),
        ask_first: bot.ask_first.clone(),
        projects: bot.projects.clone(),
        secrets: bot.secrets.clone(),
    }
}

fn new_draft(configuration: Option<&Configuration>) -> NewBot {
    use std::hash::{BuildHasher, Hasher};
    let mut draft = NewBot {
        icon: "agent".into(),
        avatar_seed: kanto_frontend_shared::presentation::bot_face::new_seed("", || {
            std::collections::hash_map::RandomState::new()
                .build_hasher()
                .finish()
        }),
        ..Default::default()
    };
    if let Some(configuration) = configuration {
        let selected = configuration.default_runtime.as_ref();
        let id = selected.map(|s| s.agent_id.as_str()).or_else(|| {
            default_main_agent_id(
                configuration
                    .agents
                    .iter()
                    .map(|a| (a.id.as_str(), a.is_main_agent)),
            )
        });
        if let Some(agent) = configuration
            .agents
            .iter()
            .find(|a| Some(a.id.as_str()) == id)
        {
            draft.agent_id = agent.id.clone();
            draft.provider = agent.provider.clone();
            draft.model = agent.model.clone();
            draft.thinking_variant = agent.default_thinking_variant.clone();
            if draft.provider.is_empty() && draft.model.is_empty() {
                if let Some(selected) = selected {
                    draft.provider = selected.provider_id.clone();
                    draft.model = selected.model_id.clone();
                    draft.thinking_variant = if selected.thinking_variant
                        == kanto_contracts::providers::ThinkingVariant::Default
                    {
                        String::new()
                    } else {
                        selected.thinking_variant.label().to_owned()
                    };
                }
            }
        }
    }
    draft
}

impl BotsPage {
    pub(super) fn seed_new(&mut self) {
        if let Some(editor) = &mut self.editor {
            if editor.original.is_none() && editor.baseline.agent_id.is_empty() {
                let seed = new_draft(self.configuration.as_ref());
                editor.baseline.agent_id = seed.agent_id;
                editor.baseline.provider = seed.provider;
                editor.baseline.model = seed.model;
                editor.baseline.thinking_variant = seed.thinking_variant;
                editor.draft.agent_id = editor.baseline.agent_id.clone();
                editor.draft.provider = editor.baseline.provider.clone();
                editor.draft.model = editor.baseline.model.clone();
                editor.draft.model_selection = editor.baseline.model_selection.clone();
                editor.draft.thinking_variant = editor.baseline.thinking_variant.clone();
            }
        }
    }

    pub(crate) fn request_new(&mut self, cx: &mut Context<Self>) {
        self.pending_new = true;
        cx.notify();
    }

    pub(crate) fn request_edit(&mut self, id: String, cx: &mut Context<Self>) {
        self.pending_edit = Some(id);
        cx.notify();
    }

    pub(super) fn open_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.configuration.is_none() || self.bots.is_none() || self.busy {
            return;
        }
        if std::mem::take(&mut self.pending_new) {
            self.open(None, window, cx);
        } else if let Some(id) = self.pending_edit.take() {
            if let Some(index) = self
                .bots
                .as_ref()
                .unwrap()
                .iter()
                .position(|bot| bot.id == id)
            {
                self.open(Some(index), window, cx);
            }
        }
    }

    pub(super) fn open(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.editor.is_some() {
            return;
        }
        let bot = index.and_then(|index| self.bots.as_ref()?.get(index));
        if index.is_some() && bot.is_none() {
            return;
        }
        let baseline = bot
            .map(from_bot)
            .unwrap_or_else(|| new_draft(self.configuration.as_ref()));
        let original = bot.map(|bot| (bot.id.clone(), bot.revision));
        let look = bot
            .map(avatar::Look::of)
            .unwrap_or_else(|| avatar::Look::face(&baseline.avatar_seed));
        let title = bot
            .map(|bot| bot.name.clone())
            .unwrap_or_else(|| "New bot".into());
        let name = cx.new(|cx| TextInput::new(cx, "Researcher", false, false));
        let instructions = cx.new(|cx| {
            TextInput::new(cx, "What this bot does and how it works.", true, false)
                .max_height(px(98.))
        });
        name.update(cx, |input, cx| input.set_text(&baseline.name, cx));
        instructions.update(cx, |input, cx| input.set_text(&baseline.instructions, cx));
        let changes = [&name, &instructions]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |page, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Changed) {
                        if let Some(editor) = &mut page.editor {
                            editor.error = None;
                        }
                        cx.notify();
                    }
                })
            })
            .collect();
        window.focus(&name.read(cx).focus_handle(cx));
        let all_projects_copy = matches!(
            baseline.projects,
            kanto_contracts::bots::BotProjects::All { copy: true }
        );
        self.editor = Some(Editor {
            original,
            draft: baseline.clone(),
            baseline,
            model_menu: None,
            chosen_projects: Vec::new(),
            all_projects_copy,
            grant_highlight: 0,
            look,
            picture_busy: false,
            picture_error: false,
            name,
            instructions,
            _changes: changes,
            engine_fields: Vec::new(),
            engine_changes: Vec::new(),
            focus: cx.focus_handle(),
            confirming: false,
            error: None,
        });
        self.reset_engine_fields(cx);
        self.trail
            .update(cx, |trail, cx| trail.open(Page::Bots, title, cx));
        cx.notify();
    }

    fn new_look(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(editor) = &mut self.editor {
            if editor.picture_busy || editor.look.picture.is_some() {
                return;
            }
            use std::hash::{BuildHasher, Hasher};
            editor.draft.avatar_seed = kanto_frontend_shared::presentation::bot_face::new_seed(
                &editor.draft.avatar_seed,
                || {
                    std::collections::hash_map::RandomState::new()
                        .build_hasher()
                        .finish()
                },
            );
            editor.look = avatar::Look::face(&editor.draft.avatar_seed);
            editor.picture_error = false;
            cx.notify();
        }
    }

    fn remove_picture(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(editor) = &mut self.editor {
            if editor.picture_busy {
                return;
            }
            editor.draft.icon = "agent".into();
            editor.look = avatar::Look::face(&editor.draft.avatar_seed);
            editor.picture_error = false;
            cx.notify();
        }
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
                Some(Ok(icon)) => {
                    editor.look.picture = Some(icon.clone());
                    editor.draft.icon = icon;
                }
                Some(Err(())) => editor.picture_error = true,
                None => (),
            }
            cx.notify();
        });
    }

    fn picture_controls(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = self.editor.as_ref().unwrap();
        avatar_editor::Controls {
            has_picture: editor.look.picture.is_some(),
            busy: editor.picture_busy,
            saving: self.busy,
            rejected: editor.picture_error,
            upload: Self::choose_picture,
            remove: Self::remove_picture,
            shuffle: Some(Self::new_look),
        }
        .render(
            avatar::avatar(
                "settings-bot-avatar",
                editor.look.clone(),
                preview_size(&editor.look),
                theme,
            ),
            theme,
            cx,
        )
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.editor = None;
        self.trail.update(cx, |trail, cx| trail.close(cx));
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        if !editor.can_save(self.busy, cx) {
            return;
        }
        let draft = editor.request(cx);
        let update = editor.update_request(cx);
        window.focus(&editor.focus);
        self.busy = true;
        self.editor.as_mut().unwrap().error = None;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                if super::super::capture_settings_failures() {
                    return Err(String::new());
                }
                let bot = match update {
                    Some(update) => connection.update_bot(update).await,
                    None => connection.create_bot(draft).await,
                }
                .map_err(|_| String::new())?;
                Ok((bot, connection.bots().await.ok()))
            },
            Self::finish_save,
        );
    }

    fn finish_save(
        &mut self,
        result: Result<(Bot, Option<Vec<Bot>>), String>,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        match result {
            Ok((bot, roster)) => {
                if let Some(roster) = roster {
                    self.bots = Some(roster);
                } else {
                    let bots = self.bots.get_or_insert_with(Vec::new);
                    if let Some(saved) = bots.iter_mut().find(|saved| saved.id == bot.id) {
                        *saved = bot;
                    } else {
                        bots.push(bot);
                    }
                }
                if self.editor.is_some() {
                    self.close(cx);
                }
            }
            Err(_) => {
                if let Some(editor) = &mut self.editor {
                    editor.error = Some("Couldn't save the bot. Try again.".into());
                }
            }
        }
        cx.notify();
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(editor) = &mut self.editor else {
            return;
        };
        let Some((id, _)) = &editor.original else {
            return;
        };
        let id = id.clone();
        editor.confirming = false;
        editor.error = None;
        self.busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                if super::super::capture_settings_failures() {
                    return Err(String::new());
                }
                connection
                    .delete_bot(id.clone())
                    .await
                    .map_err(|_| String::new())?;
                Ok((id, connection.bots().await.ok()))
            },
            Self::finish_remove,
        );
    }

    fn finish_remove(
        &mut self,
        result: Result<(String, Option<Vec<Bot>>), String>,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        match result {
            Ok((id, roster)) => {
                if let Some(roster) = roster {
                    self.bots = Some(roster);
                } else if let Some(bots) = &mut self.bots {
                    bots.retain(|bot| bot.id != id);
                }
                if self.editor.is_some() {
                    self.close(cx);
                }
            }
            Err(_) => {
                if let Some(editor) = &mut self.editor {
                    editor.error = Some("Couldn't remove the bot. Try again.".into());
                }
            }
        }
        cx.notify();
    }

    pub(super) fn detail(
        &self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editor = self.editor.as_ref().unwrap();
        let identity = card(theme)
            .p(px(14.))
            .flex()
            .flex_row()
            .items_start()
            .gap(px(16.))
            .child(
                div()
                    .w(px(104.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(self.picture_controls(theme, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(field(
                        "Name",
                        editor.name.clone(),
                        false,
                        self.busy,
                        theme,
                        window,
                        cx,
                    ))
                    .child(field(
                        "Instructions",
                        editor.instructions.clone(),
                        true,
                        self.busy,
                        theme,
                        window,
                        cx,
                    )),
            );
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(compact_section("Identity", div(), identity, theme))
            .child(self.model_section(theme, cx))
            .child(self.engine_section(theme, window, cx))
            .child(self.projects_section(theme, cx))
            .child(self.secrets_section(theme, cx))
            .child(self.approval_section(theme, cx));
        let mut buttons = div().w_full().flex().items_center().gap(px(8.));
        if editor.original.is_some() {
            buttons = buttons.child(
                button("bot-remove", "Remove bot", false, self.busy, theme)
                    .border_color(gpui::transparent_black())
                    .text_color(theme.danger)
                    .pl_0()
                    .on_click(cx.listener(|page, _: &ClickEvent, window, cx| {
                        if !page.busy {
                            if let Some(editor) = &mut page.editor {
                                editor.confirming = true;
                                window.focus(&editor.focus);
                                cx.notify();
                            }
                        }
                    })),
            );
        }
        buttons = buttons
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .flex()
                    .justify_end()
                    .px(px(8.))
                    .when_some(editor.error.as_ref(), |slot, error| {
                        slot.child(super::super::layout::alert(error.clone(), theme))
                    }),
            )
            .child(
                button("bot-cancel", "Cancel", false, self.busy, theme)
                    .on_click(cx.listener(|page, _: &ClickEvent, _, cx| page.close(cx))),
            )
            .child(
                button(
                    "bot-save",
                    "Save",
                    true,
                    !editor.can_save(self.busy, cx),
                    theme,
                )
                .on_click(cx.listener(|page, _: &ClickEvent, window, cx| page.save(window, cx))),
            );
        let mut page = super::super::detail::view(body, Some(buttons.into_any_element()), theme)
            .id("bot-detail")
            .track_focus(&editor.focus)
            .on_key_down(cx.listener(|page, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && page.editor.as_ref().is_some_and(|e| e.confirming)
                {
                    page.dismiss_remove(cx);
                    cx.stop_propagation();
                }
            }));
        if editor.confirming {
            let footer = div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    button("bot-remove-cancel", "Cancel", false, false, theme).on_click(
                        cx.listener(|page, _: &ClickEvent, _, cx| page.dismiss_remove(cx)),
                    ),
                )
                .child(
                    button("bot-remove-confirm", "Remove", false, false, theme)
                        .text_color(theme.danger)
                        .on_click(cx.listener(|page, _: &ClickEvent, _, cx| page.remove(cx))),
                );
            page = page.child(super::super::modal::render(
                &format!("Remove {}?", editor.baseline.name),
                note("Its chats stay. It stops answering.", theme),
                footer,
                theme,
                window,
                cx,
                Self::dismiss_remove,
            ));
        }
        page.into_any_element()
    }

    fn dismiss_remove(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.editor {
            editor.confirming = false;
        }
        cx.notify();
    }
}

// Feedback inherits the mock's 120ms CSS-ease button transition and keyboard focus.
fn button(
    id: &'static str,
    label: &str,
    primary: bool,
    disabled: bool,
    theme: Theme,
) -> crate::motion::Feedback {
    let normal = if primary && !disabled {
        theme.text
    } else {
        gpui::transparent_black()
    };
    let hover = if disabled {
        normal
    } else if primary {
        crate::motion::mix(theme.text, theme.chrome, 0.12)
    } else {
        theme.hover
    };
    crate::motion::feedback(
        div()
            .id(id)
            .h(px(28.))
            .min_w(px(64.))
            .px(px(10.))
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(if primary && !disabled {
                theme.text
            } else {
                theme.line_strong
            })
            .rounded(px(6.))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if primary {
                if disabled {
                    theme.muted
                } else {
                    theme.bg
                }
            } else {
                theme.text
            })
            .when(disabled, |s| s.opacity(0.5).cursor_default())
            .when(!disabled, |s| s.cursor_pointer()),
        normal,
        hover,
        hover,
        theme.motion,
    )
    .when(!disabled, |s| s.focus_border(theme.secondary))
    .child(label.to_owned())
}

fn preview_size(look: &avatar::Look) -> f32 {
    if look.picture.is_some() {
        104.
    } else {
        64.
    }
}

fn field(
    label: &str,
    input: Entity<TextInput>,
    multiline: bool,
    busy: bool,
    theme: Theme,
    window: &Window,
    cx: &App,
) -> Div {
    let focused = input.read(cx).focus_handle(cx).is_focused(window);
    let mut control = div()
        .h(px(if multiline { 112. } else { 28. }))
        .px(px(10.))
        .when(multiline, |s| s.py(px(6.)))
        .when(!multiline, |s| s.flex().items_center())
        .border_1()
        .border_color(if focused {
            theme.secondary
        } else {
            theme.line_strong
        })
        .rounded(px(6.))
        .text_size(px(13.));
    control = if busy {
        control.child(input.read(cx).text().to_owned())
    } else {
        control.child(input)
    };
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .text_size(px(12.))
                .line_height(px(16.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.secondary)
                .child(label.to_owned()),
        )
        .child(control)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_fill_the_preview_while_faces_stay_small() {
        let mut look = avatar::Look::face("seed");
        assert_eq!(preview_size(&look), 64.);
        look.picture = Some("data:image/jpeg;base64,aW1hZ2U=".into());
        assert_eq!(preview_size(&look), 104.);
    }

    #[gpui::test]
    fn new_look_changes_the_seed(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(super::super::super::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            page.open(None, window, cx);
            let before = page.editor.as_ref().unwrap().draft.avatar_seed.clone();
            page.new_look(cx);
            assert_ne!(
                page.editor.as_ref().unwrap().request(cx).avatar_seed,
                before
            );
        })
        .unwrap();
    }

    #[gpui::test]
    fn remove_picture_clears_the_custom_icon(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(super::super::super::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            page.open(None, window, cx);
            let editor = page.editor.as_mut().unwrap();
            editor.draft.icon = "data:image/jpeg;base64,aW1hZ2U=".into();
            editor.look.picture = Some(editor.draft.icon.clone());
            page.remove_picture(cx);
            let editor = page.editor.as_ref().unwrap();
            assert_eq!(editor.request(cx).icon, "agent");
            assert!(editor.look.picture.is_none());
        })
        .unwrap();
    }

    #[gpui::test]
    fn bot_row_opens_its_identity_page(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(super::super::super::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            page.bots = Some(vec![serde_json::from_value(serde_json::json!({
                "id":"bot", "revision":7, "created_at":1, "name":"Reviewer", "icon":"agent",
                "instructions":"Read carefully", "agent_id":"coding", "provider":"p", "model":"m", "thinking_variant":""
            })).unwrap()]);
            page.open(Some(0), window, cx);
            assert_eq!(page.trail.read(cx).crumbs()[0].label.as_ref(), "Reviewer");
            assert_eq!(page.editor.as_ref().unwrap().name.read(cx).text(), "Reviewer");
            let _ = page.render(window, cx);
        }).unwrap();
    }

    #[gpui::test]
    fn save_requires_changes_and_a_nonempty_name(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(super::super::super::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            page.open(None, window, cx);
            let editor = page.editor.as_ref().unwrap();
            assert!(!editor.can_save(false, cx));
            editor
                .name
                .update(cx, |input, cx| input.set_text("Reviewer", cx));
            assert!(editor.can_save(false, cx));
            assert!(!editor.can_save(true, cx));
            editor.name.update(cx, |input, cx| input.set_text("  ", cx));
            assert!(!editor.can_save(false, cx));
        })
        .unwrap();
    }

    #[gpui::test]
    fn identity_update_keeps_the_opened_revision_and_unshown_fields(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(super::super::super::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            let bot: Bot = serde_json::from_value(serde_json::json!({
                "id":"bot", "revision":7, "created_at":1, "name":"Reviewer", "icon":"agent", "avatar_seed":"face",
                "instructions":"Read carefully", "agent_id":"off-agent", "provider":"p", "model":"exact-model", "thinking_variant":"High",
                "engine":{"kind":"container", "image":"custom:pin", "network":true}, "ask_first":[],
                "projects":{"some":[{"project_id":"project", "mode":"live"}]}, "secrets":["ssh-key"]
            })).unwrap();
            let mut expected: NewBot =
                serde_json::from_value(serde_json::to_value(&bot).unwrap()).unwrap();
            page.bots = Some(vec![bot]);
            page.open(Some(0), window, cx);
            let editor = page.editor.as_ref().unwrap();
            assert!(!editor.can_save(false, cx));
            editor.name.update(cx, |input, cx| input.set_text("Renamed", cx));
            expected.name = "Renamed".into();
            assert_eq!(editor.update_request(cx).unwrap(), UpdateBot { id: "bot".into(), expected_revision: 7, draft: expected });
        }).unwrap();
    }

    #[gpui::test]
    fn rejected_save_keeps_bot_edits(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(super::super::super::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            page.open(None, window, cx);
            page.editor
                .as_ref()
                .unwrap()
                .name
                .update(cx, |input, cx| input.set_text("Reviewer", cx));
            page.finish_save(Err("private details".into()), cx);
            let editor = page.editor.as_ref().unwrap();
            assert_eq!(editor.name.read(cx).text(), "Reviewer");
            assert_eq!(
                editor.error.as_deref(),
                Some("Couldn't save the bot. Try again.")
            );
        })
        .unwrap();
    }

    #[gpui::test]
    fn rejected_remove_leaves_saved_bot(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(super::super::super::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            let bot: Bot = serde_json::from_value(serde_json::json!({
                "id":"bot", "revision":7, "created_at":1, "name":"Reviewer", "icon":"agent",
                "instructions":"Read carefully", "agent_id":"coding", "provider":"p", "model":"m", "thinking_variant":""
            })).unwrap();
            page.bots = Some(vec![bot]);
            page.open(Some(0), window, cx);
            page.finish_remove(Err("private details".into()), cx);
            assert_eq!(page.bots.as_ref().unwrap()[0].id, "bot");
            assert_eq!(page.editor.as_ref().unwrap().error.as_deref(), Some("Couldn't remove the bot. Try again."));
        }).unwrap();
    }
}
