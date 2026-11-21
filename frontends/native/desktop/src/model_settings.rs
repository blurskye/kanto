//! The Advanced model settings dialog the composer's runtime list opens. It loads the
//! settings for one chat and model, edits a local draft and saves with the revision it
//! loaded. Escape, the scrim and Back close it without saving.

mod draft;
mod form;

use crate::theme::px;
use crate::{
    chat::ChatView,
    composer::input::{InputEvent, TextInput},
    motion, net,
    session::Session,
    theme::Theme,
};
use draft::{Draft, Field, Format};
use gpui::{
    div, prelude::*, rgba, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Hsla,
    KeyDownEvent, MouseButton, Render, Subscription, Task, Window, WindowAppearance,
};
use kanto_client::{connection::ClientError, model_settings::ModelSettingsConnection};
use kanto_contracts::providers::model_settings::{
    ModelSettings, ModelSettingsTarget, ModelSettingsView, SaveModelSettings, SettingsScope,
    Verbosity,
};
use std::time::Duration;

/// What the dialog tells its owner.
pub enum ModelSettingsEvent {
    /// Closed without saving, or saved.
    Close,
}

/// Every text field, in the order the form writes them.
const FIELDS: [Field; 8] = [
    Field::Number(0),
    Field::Number(1),
    Field::Number(2),
    Field::Number(3),
    Field::Number(4),
    Field::SchemaName,
    Field::Schema,
    Field::Stops,
];

/// The text inputs. Each one mirrors one part of the draft.
struct Fields {
    numbers: [Entity<TextInput>; 5],
    schema_name: Entity<TextInput>,
    schema: Entity<TextInput>,
    stops: Entity<TextInput>,
}

impl Fields {
    fn get(&self, field: Field) -> &Entity<TextInput> {
        match field {
            Field::Number(index) => &self.numbers[index],
            Field::SchemaName => &self.schema_name,
            Field::Schema => &self.schema,
            Field::Stops => &self.stops,
        }
    }
}

pub struct ModelSettingsDialog {
    session: Session,
    /// The chat the dialog was opened from. Its current chat and model decide staleness.
    chat: Option<Entity<ChatView>>,
    target: ModelSettingsTarget,
    model_label: String,
    /// The settings as the daemon returned them; None until they load.
    view: Option<ModelSettingsView>,
    draft: Draft,
    fields: Fields,
    details_open: bool,
    pending: bool,
    save_error: Option<String>,
    /// The dialog takes the keyboard when it opens, so Escape reaches it.
    focus: FocusHandle,
    focus_pending: bool,
    _load: Option<Task<()>>,
    _save: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ModelSettingsEvent> for ModelSettingsDialog {}

impl ModelSettingsDialog {
    /// Open the dialog for `target` and start loading its settings.
    pub fn new(
        session: Session,
        chat: Entity<ChatView>,
        target: ModelSettingsTarget,
        cx: &mut Context<Self>,
    ) -> Self {
        let label = chat.read(cx).model_name(&target.model_id);
        Self::open(session, Some(chat), target, label, cx)
    }

    /// Edit a model default from Settings, independently of the active chat.
    pub fn for_model(
        session: Session,
        mut target: ModelSettingsTarget,
        label: String,
        cx: &mut Context<Self>,
    ) -> Self {
        target.chat_id = None;
        Self::open(session, None, target, label, cx)
    }

    fn open(
        session: Session,
        chat: Option<Entity<ChatView>>,
        target: ModelSettingsTarget,
        label: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut dialog = Self::create(session, chat, target, label, cx);
        dialog.load(cx);
        dialog
    }

    fn create(
        session: Session,
        chat: Option<Entity<ChatView>>,
        target: ModelSettingsTarget,
        model_label: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = Vec::new();
        let mut input_for = |field: Field| {
            let multiline = matches!(field, Field::Schema | Field::Stops);
            let input = cx.new(|cx| TextInput::new(cx, "", multiline, false));
            subscriptions.push(cx.subscribe(
                &input,
                move |this: &mut Self, input: Entity<TextInput>, event: &InputEvent, cx| {
                    this.on_field_event(field, &input, event, cx);
                },
            ));
            input
        };
        let fields = Fields {
            numbers: [
                input_for(Field::Number(0)),
                input_for(Field::Number(1)),
                input_for(Field::Number(2)),
                input_for(Field::Number(3)),
                input_for(Field::Number(4)),
            ],
            schema_name: input_for(Field::SchemaName),
            schema: input_for(Field::Schema),
            stops: input_for(Field::Stops),
        };
        Self {
            session,
            chat,
            target,
            model_label,
            view: None,
            draft: Draft::default(),
            fields,
            details_open: false,
            pending: false,
            save_error: None,
            focus: cx.focus_handle(),
            focus_pending: true,
            _load: None,
            _save: None,
            _subscriptions: subscriptions,
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let target = self.target.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let mut delay = Duration::from_secs(1);
            loop {
                let connection = connection.clone();
                let target = target.clone();
                let Ok(request) = this.update(cx, |_, cx| {
                    net::spawn(
                        cx,
                        async move { connection.load_model_settings(target).await },
                    )
                }) else {
                    return;
                };
                let result = request.await;
                if !matches!(
                    this.update(cx, |dialog, cx| dialog.on_loaded(result, cx)),
                    Ok(false)
                ) {
                    return;
                }
                cx.background_executor().timer(delay).await;
                delay = (delay * 2).min(Duration::from_secs(30));
            }
        }));
    }

    /// The chat or its model changed since the dialog opened.
    fn stale(&self, cx: &App) -> bool {
        crate::captures_failure("model-changed")
            || self
                .chat
                .as_ref()
                .is_some_and(|chat| !chat.read(cx).shows_target(&self.target))
    }

    /// Scope, reset and save work: the settings are loaded and nothing is pending.
    fn can_edit(&self, cx: &App) -> bool {
        self.view.is_some() && !self.pending && !self.stale(cx)
    }

    /// The fields accept edits. A chat that inherits the model default shows them
    /// without letting them change.
    fn form_editable(&self, cx: &App) -> bool {
        self.can_edit(cx) && !(self.draft.inherit && !self.draft.scope_default)
    }

    fn input(&self, field: Field) -> Entity<TextInput> {
        self.fields.get(field).clone()
    }

    fn on_loaded(
        &mut self,
        result: Result<ModelSettingsView, ClientError>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Ok(view) = result else { return false };
        self.draft = Draft::new(&view);
        self.view = Some(view);
        self.show_draft(cx);
        cx.notify();
        true
    }

    /// Write the draft into every text input. Setting text does not count as an edit.
    fn show_draft(&self, cx: &mut Context<Self>) {
        for field in FIELDS {
            let text = self.draft.text(field).to_owned();
            self.fields
                .get(field)
                .update(cx, |input, cx| input.set_text(&text, cx));
        }
    }

    fn on_field_event(
        &mut self,
        field: Field,
        input: &Entity<TextInput>,
        event: &InputEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Changed => {
                if self.form_editable(cx) {
                    let text = input.read(cx).text().to_owned();
                    self.draft.set_text(field, text);
                } else {
                    // Typing into a field that cannot change is undone.
                    let text = self.draft.text(field).to_owned();
                    input.update(cx, |input, cx| input.set_text(&text, cx));
                }
                cx.notify();
            }
            InputEvent::Submit | InputEvent::Up | InputEvent::Down => {}
        }
    }

    /// Edit the model default or this chat. A chat without an id has no settings of its
    /// own, so it can only edit the model default.
    fn choose_scope(&mut self, model_default: bool, cx: &mut Context<Self>) {
        let Some(view) = self.view.clone() else {
            return;
        };
        let unavailable = !model_default && view.target.chat_id.is_none();
        if !self.can_edit(cx) || unavailable || self.draft.scope_default == model_default {
            return;
        }
        self.draft.scope_default = model_default;
        if model_default {
            self.draft.load(&view.model_default);
        } else {
            self.draft.inherit = view.chat_override.is_none();
            self.draft.load(&view.effective);
        }
        self.show_draft(cx);
        cx.notify();
    }

    /// The "Use saved model default" switch. Turning it on loads the model default.
    fn set_inherit(&mut self, inherit: bool, cx: &mut Context<Self>) {
        let Some(defaults) = self.view.as_ref().map(|view| view.model_default.clone()) else {
            return;
        };
        if !self.can_edit(cx) {
            return;
        }
        self.draft.inherit = inherit;
        if inherit {
            self.draft.load(&defaults);
        }
        self.show_draft(cx);
        cx.notify();
    }

    /// Reset all: the chat stops inheriting and every field becomes unset.
    fn reset_all(&mut self, cx: &mut Context<Self>) {
        if !self.can_edit(cx) {
            return;
        }
        self.draft.inherit = false;
        self.draft.load(&ModelSettings::default());
        self.show_draft(cx);
        cx.notify();
    }

    /// The Default or Reset button of one field, or the stop list's Reset.
    fn clear_field(&mut self, field: Field, cx: &mut Context<Self>) {
        if !self.form_editable(cx) {
            return;
        }
        self.draft.set_text(field, String::new());
        self.show_draft(cx);
        cx.notify();
    }

    fn set_verbosity(&mut self, verbosity: Option<Verbosity>, cx: &mut Context<Self>) {
        if !self.form_editable(cx) {
            return;
        }
        self.draft.verbosity = verbosity;
        cx.notify();
    }

    fn set_format(&mut self, format: Format, cx: &mut Context<Self>) {
        if !self.form_editable(cx) {
            return;
        }
        self.draft.format = format;
        cx.notify();
    }

    /// Save the draft against the revision it loaded at. The dialog closes when the
    /// daemon accepts the save.
    fn save(&mut self, cx: &mut Context<Self>) {
        if !self.can_edit(cx) {
            return;
        }
        let Some(view) = self.view.as_ref() else {
            return;
        };
        let settings = if crate::captures_failure("output-format") {
            Err(draft::CHECK_FORMAT.to_owned())
        } else {
            self.draft.settings(&view.capabilities)
        };
        let settings = match settings {
            Ok(settings) => settings,
            Err(message) => {
                self.save_error = Some(message);
                cx.notify();
                return;
            }
        };
        let request = SaveModelSettings {
            target: view.target.clone(),
            expected_revision: view.revision,
            scope: if self.draft.scope_default {
                SettingsScope::ModelDefault
            } else {
                SettingsScope::Chat
            },
            settings,
        };
        self.pending = true;
        self.save_error = None;
        let connection = self.session.connection.clone();
        let saving = net::spawn(cx, async move {
            connection.save_model_settings(request).await.map(|_| ())
        });
        self._save = Some(cx.spawn(async move |this, cx| {
            let result = saving.await;
            this.update(cx, |dialog, cx| dialog.on_saved(result, cx))
                .ok();
        }));
        cx.notify();
    }

    fn on_saved(&mut self, result: Result<(), ClientError>, cx: &mut Context<Self>) {
        self.pending = false;
        match result {
            Ok(()) => cx.emit(ModelSettingsEvent::Close),
            Err(_) => self.save_error = Some("Couldn't confirm the save.".to_owned()),
        }
        cx.notify();
    }
}

impl Render for ModelSettingsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        let viewport = window.viewport_size();
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let scrim: Hsla = if dark {
            rgba(0x000000a3).into()
        } else {
            rgba(0x1616146b).into()
        };
        let card = div()
            .id("model-settings-card")
            .w(px(560.))
            .max_w(viewport.width - px(32.))
            .max_h(viewport.height - px(32.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p(px(16.))
            .rounded(px(14.))
            .border_1()
            .border_color(theme.line)
            .bg(theme.raised)
            .text_color(theme.text)
            .text_size(px(13.))
            // A press inside the card does not reach the scrim behind it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(form::heading(theme, cx))
            .child(self.body(theme, cx))
            .child(self.footer(theme, cx));
        let scrim = div()
            .id("model-settings-scrim")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(ModelSettingsEvent::Close);
                }
            }))
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ModelSettingsEvent::Close)))
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .w_full()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(scrim)
            .child(motion::rise(
                "model-settings-card-motion",
                motion::SLOW,
                card.into_any_element(),
            ));
        motion::fade("model-settings-scrim-motion", motion::FAST, scrim)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn load_failure_is_quiet_and_save_rejection_keeps_the_draft(cx: &mut TestAppContext) {
        let session = Session {
            connection: kanto_client::http::HttpConnection::new("http://localhost:9", "test")
                .unwrap()
                .into(),
            runtime_id: "test".into(),
        };
        let target = ModelSettingsTarget {
            provider_id: "test".into(),
            account_id: "test".into(),
            model_id: "test".into(),
            chat_id: None,
            catalog_revision: 1,
        };
        let label = target.model_id.clone();
        let dialog = cx.new(|cx| ModelSettingsDialog::create(session, None, target, label, cx));
        dialog.update(cx, |dialog, cx| {
            dialog.draft.set_text(Field::Schema, "{}".into());
            assert!(!dialog.on_loaded(Err(ClientError::Offline), cx));
            assert_eq!(dialog.draft.text(Field::Schema), "{}");
            assert!(dialog.save_error.is_none());

            dialog.pending = true;
            dialog.on_saved(Err(ClientError::Conflict), cx);
            assert!(!dialog.pending);
            assert_eq!(dialog.draft.text(Field::Schema), "{}");
            assert_eq!(
                dialog.save_error.as_deref(),
                Some("Couldn't confirm the save.")
            );
        });
    }
}
