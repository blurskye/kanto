//! Service connections, their protected credentials and explicit chat permissions.

use super::layout::{
    card, change_failure, compact_row, compact_section, empty, input_box, labelled, note,
    outline_button, run, segment, switch, tall_box,
};
use super::modal::render as modal;
use crate::composer::input::TextInput;
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, App, ClickEvent, Context, Div, Entity, Render, Window};
use kanto_client::{bots::BotConnection, connectors::ConnectorConnection};
use kanto_contracts::{bots::Bot, connectors::*};

mod editor;
mod messages;
use editor::{ConnectorEditor, Tab};

pub struct ConnectorsPage {
    session: Session,
    connectors: Vec<ConnectorView>,
    bots: Vec<Bot>,
    editor: Option<ConnectorEditor>,
    confirming: Option<LifecycleAction>,
    discard: bool,
    confirming_switch: bool,
    confirming_test: bool,
    loaded: bool,
    busy: bool,
    message: Option<String>,
    focus: gpui::FocusHandle,
    focus_pending: bool,
}

impl ConnectorsPage {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        Self {
            session,
            connectors: Vec::new(),
            bots: Vec::new(),
            editor: None,
            confirming: None,
            discard: false,
            confirming_switch: false,
            confirming_test: false,
            loaded: false,
            busy: false,
            message: None,
            focus: cx.focus_handle(),
            focus_pending: false,
        }
    }

    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                Ok::<_, String>((
                    connection.connectors().await.map_err(change_failure)?,
                    connection.bots().await.map_err(change_failure)?,
                ))
            },
            |page, result, cx| {
                match result {
                    Ok((connectors, bots)) => {
                        page.connectors = connectors;
                        page.bots = bots;
                        page.loaded = true;
                    }
                    Err(error) => {
                        page.message = Some(format!("Couldn't load connections: {error}"))
                    }
                }
                cx.notify();
            },
        );
    }

    fn open(&mut self, index: Option<usize>, service: ConnectorService, cx: &mut Context<Self>) {
        if self.busy || self.editor.is_some() {
            return;
        }
        self.editor = Some(ConnectorEditor::new(
            index.and_then(|i| self.connectors.get(i)).cloned(),
            service,
            self.bots
                .first()
                .map(|bot| bot.id.clone())
                .unwrap_or_default(),
            cx,
        ));
        self.message = None;
        self.confirming = None;
        self.discard = false;
        self.confirming_switch = false;
        self.confirming_test = false;
        self.focus_pending = true;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.editor.as_ref().is_some_and(|editor| editor.dirty(cx)) && !self.discard {
            self.discard = true;
        } else {
            self.editor = None;
            self.discard = false;
            self.confirming = None;
            self.message = None;
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(editor) = &mut self.editor else {
            return;
        };
        let request = match editor.request(cx) {
            Ok(request) => request,
            Err(error) => {
                self.message = Some(error.into());
                cx.notify();
                return;
            }
        };
        let submitted = editor.snapshot(cx);
        self.busy = true;
        self.message = None;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .save_connector(request)
                    .await
                    .map_err(change_failure)
            },
            move |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(view) => {
                        if let Some(editor) = &mut page.editor {
                            // Inputs remain mounted if the user typed while the save was in flight.
                            if editor.snapshot(cx) == submitted {
                                editor.accept(view.clone(), cx);
                            } else {
                                editor.record_saved(view.clone());
                            }
                        }
                        page.reload(cx);
                    }
                    Err(error) => {
                        page.message =
                            Some(format!("Couldn't save: {error}. Your edits were kept."))
                    }
                }
                cx.notify();
            },
        );
    }

    fn lifecycle(&mut self, index: usize, action: LifecycleAction, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(view) = self.connectors.get(index) else {
            return;
        };
        let request = ConnectorLifecycle {
            id: view.definition.id.clone(),
            expected_revision: view.definition.revision,
            action,
        };
        self.busy = true;
        self.message = None;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .connector_lifecycle(request)
                    .await
                    .map_err(change_failure)
            },
            move |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(()) => {
                        if matches!(action, LifecycleAction::Remove) {
                            page.editor = None;
                        }
                        page.confirming = None;
                        page.reload(cx);
                    }
                    Err(error) => {
                        page.message = Some(format!("Couldn't change the connection: {error}"))
                    }
                }
                cx.notify();
            },
        );
    }

    fn selected_index(&self) -> Option<usize> {
        let saved = self.editor.as_ref()?.saved.as_ref()?;
        self.connectors
            .iter()
            .position(|view| view.definition.id == saved.definition.id)
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(editor) = &self.editor else { return };
        if editor.dirty(cx) {
            return;
        }
        let Some(saved) = &editor.saved else { return };
        let request = ConnectorRevision {
            id: saved.definition.id.clone(),
            expected_revision: saved.definition.revision,
        };
        let connection = self.session.connection.clone();
        self.busy = true;
        run(
            cx,
            async move {
                connection
                    .check_connector(request)
                    .await
                    .map_err(change_failure)
            },
            |page, result, cx| {
                page.busy = false;
                page.message = Some(match result {
                    Ok(check) => check.explanation,
                    Err(error) => format!("Couldn't check the connection: {error}"),
                });
                page.reload(cx);
                cx.notify();
            },
        );
    }

    fn activity(&mut self, more: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(editor) = &self.editor else { return };
        let Some(saved) = &editor.saved else { return };
        let request = ConnectorActivityRequest {
            id: saved.definition.id.clone(),
            after: if more { editor.cursor } else { 0 },
            limit: 20,
        };
        let connection = self.session.connection.clone();
        self.busy = true;
        run(
            cx,
            async move {
                connection
                    .connector_activity(request)
                    .await
                    .map_err(change_failure)
            },
            move |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(events) => {
                        if let Some(editor) = &mut page.editor {
                            if !more {
                                editor.events.clear();
                            }
                            editor.events.extend(events.items);
                            editor.cursor = events.next;
                            editor.has_more = events.has_more;
                        }
                    }
                    Err(error) => page.message = Some(format!("Couldn't load activity: {error}")),
                }
                cx.notify();
            },
        );
    }
}

impl Render for ConnectorsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        let mut page = div()
            .id("connectors-page")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(px(28.))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.editor.is_some() {
                    if this.confirming.take().is_none() {
                        this.close(cx);
                    }
                    cx.notify();
                    cx.stop_propagation();
                }
            }));
        if !self.loaded {
            page = page
                .child(note(
                    self.message.clone().unwrap_or_else(|| "Loading…".into()),
                    theme,
                ))
                .child(
                    outline_button("connections-retry", "Reload", theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx))),
                );
            return page;
        }
        if self.editor.is_none() {
            if let Some(message) = &self.message {
                page = page.child(note(message.clone(), theme));
            }
        }
        if !self.connectors.is_empty() {
            let mut connections = card(theme);
            for (index, view) in self.connectors.iter().enumerate() {
                let draft = &view.definition.draft;
                let bot = self
                    .bots
                    .iter()
                    .find(|bot| bot.id == draft.bot_id)
                    .map(|bot| bot.name.as_str())
                    .unwrap_or(&draft.bot_id);
                let mut controls = div().flex().items_center().gap(px(10.));
                if view.status != ConnectorStatus::Connected {
                    controls = controls.child(note(
                        kanto_frontend_shared::presentation::connectors::status_label(view.status),
                        theme,
                    ));
                }
                controls = controls.child(
                    switch(
                        ("connector-enabled", index),
                        view.status == ConnectorStatus::Connected,
                        theme,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            let action =
                                if this.connectors[index].status == ConnectorStatus::Connected {
                                    LifecycleAction::Pause
                                } else {
                                    LifecycleAction::Reconnect
                                };
                            this.lifecycle(index, action, cx);
                        },
                    )),
                );
                connections = connections.child(
                    div()
                        .id(("connector", index))
                        .cursor_pointer()
                        .border_b_1()
                        .border_color(theme.line)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open(Some(index), ConnectorService::Discord, cx)
                        }))
                        .child(compact_row(
                            &draft.label,
                            &format!(
                                "{} · {} · {} people",
                                draft.service.label(),
                                bot,
                                draft.access.sender_ids.len()
                            ),
                            controls,
                            theme,
                        )),
                );
            }
            page = page.child(compact_section("Connected", div(), connections, theme));
        }
        let mut services = div().flex().gap(px(9.));
        for (index, (service, tagline, mark, color)) in [
            (
                ConnectorService::Telegram,
                "Chat with your bots from Telegram",
                "↗",
                0x22a9e8,
            ),
            (
                ConnectorService::Discord,
                "Bring a bot into your server",
                "♧",
                0x5865f2,
            ),
            (
                ConnectorService::Slack,
                "Add a bot to your workspace",
                "#",
                0x611f69,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            services =
                services.child(
                    div()
                        .id(("connector-add", index))
                        .flex_1()
                        .min_w(px(0.))
                        .p(px(13.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(theme.line)
                        .bg(theme.panel)
                        .cursor_pointer()
                        .hover(move |style| style.bg(theme.hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open(None, service, cx)
                        }))
                        .child(
                            div()
                                .size(px(30.))
                                .rounded(px(7.))
                                .bg(gpui::rgb(color))
                                .text_color(gpui::white())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(mark),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(theme.text)
                                .child(service.label()),
                        )
                        .child(note(tagline, theme).text_size(px(11.)).line_height(px(16.))),
                );
        }
        page = page.child(compact_section("Add a connection", div(), services, theme));
        if self.connectors.is_empty() {
            page = page.child(note("No connections yet", theme));
        }
        if self.editor.is_some() {
            page = page.child(self.editor_dialog(window, cx, theme));
        }
        page
    }
}

impl ConnectorsPage {
    fn editor_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        theme: Theme,
    ) -> gpui::AnyElement {
        let editor = self.editor.as_ref().unwrap();
        let mut body = div().flex().flex_col().gap(px(16.));
        let mut tabs = div().flex().gap(px(6.));
        for (index, (tab, label)) in [
            (Tab::General, "General"),
            (Tab::People, "People & chats"),
            (Tab::Test, "Test"),
            (Tab::Activity, "Activity"),
        ]
        .into_iter()
        .enumerate()
        {
            tabs = tabs.child(
                segment(("connector-tab", index), label, editor.tab == tab, theme).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if this.busy {
                            return;
                        }
                        if let Some(editor) = &mut this.editor {
                            editor.tab = tab;
                        }
                        if tab == Tab::Activity {
                            this.activity(false, cx);
                        }
                        cx.notify();
                    }),
                ),
            );
        }
        body = body.child(tabs);
        body = body.child(match editor.tab {
            Tab::General => editor.general(&self.bots, theme, cx),
            Tab::People => editor.people(theme, cx),
            Tab::Test => self.test_form(theme, cx),
            Tab::Activity => {
                let mut list = card(theme);
                if editor.events.is_empty() {
                    list = list.child(empty(
                        if self.busy {
                            "Loading…"
                        } else {
                            "Nothing yet"
                        },
                        theme,
                    ));
                }
                for event in &editor.events {
                    list = list.child(compact_row(
                        &event.explanation,
                        &format!("{} · {}", event.kind, event.at),
                        div(),
                        theme,
                    ));
                }
                if editor.has_more {
                    list = list.child(
                        outline_button("connector-more", "Show more", theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.activity(true, cx)),
                        ),
                    );
                }
                list
            }
        });
        if let Some(message) = &self.message {
            body = body.child(note(message.clone(), theme));
        }
        if editor.saved.is_some() && editor.tab == Tab::General {
            let mut actions = div().flex().flex_wrap().gap(px(8.));
            actions = actions.child(
                outline_button("connector-check", "Check connection", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.check(cx))),
            );
            if let Some(index) = self.selected_index() {
                let view = &self.connectors[index];
                if view.binding.connection_id.as_deref() != Some(view.definition.id.as_str()) {
                    actions = actions.child(
                        outline_button(
                            "connector-use",
                            if self.confirming_switch {
                                "Confirm switch"
                            } else {
                                "Use for bot"
                            },
                            theme,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.use_for_bot(cx))),
                    );
                }
                actions = actions.child(
                    outline_button("connector-disconnect", "Disconnect", theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if this.confirming == Some(LifecycleAction::Disconnect) {
                                this.lifecycle(index, LifecycleAction::Disconnect, cx);
                            } else {
                                this.confirming = Some(LifecycleAction::Disconnect);
                                cx.notify();
                            }
                        }),
                    ),
                );
            }
            body = body.child(actions);
        }
        if self.confirming_switch {
            body = body.child(note("Use this connection for the bot? Its other connection stops. Replies to old messages stay where they were.", theme));
        }
        if let Some(action) = self.confirming {
            body = body.child(note(if action == LifecycleAction::Remove { "Remove this connection? It stops receiving messages and its token is deleted. Click Remove again to confirm." } else { "Disconnect this connection? Click Disconnect again to confirm." }, theme));
        }
        if self.discard {
            body = body.child(note(
                "Discard connector edits? Your changes to this connection are lost.",
                theme,
            ));
        }
        let mut footer = div().flex().items_center().gap(px(8.));
        if let Some(index) = self.selected_index() {
            footer = footer.child(
                outline_button("connector-remove", "Remove", theme)
                    .text_color(theme.danger)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if this.confirming == Some(LifecycleAction::Remove) {
                            this.lifecycle(index, LifecycleAction::Remove, cx);
                        } else {
                            this.confirming = Some(LifecycleAction::Remove);
                            cx.notify();
                        }
                    })),
            );
        }
        footer = footer
            .child(div().flex_1())
            .child(
                outline_button(
                    "connector-close",
                    if self.discard { "Discard" } else { "Close" },
                    theme,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
            )
            .child(
                outline_button(
                    "connector-save",
                    if self.busy { "Saving…" } else { "Save" },
                    theme,
                )
                .bg(theme.primary)
                .text_color(theme.on_primary)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx))),
            );
        modal(
            editor.service.label(),
            body,
            footer,
            theme,
            window,
            cx,
            Self::close,
        )
    }
}
