//! Wide layout: one bot's chat connections on its own page (`Bots / Kanto`),
//! each opening as a page under it (`Bots / Kanto / Kanto on Telegram`), and
//! Add connection as a three-step dialog. Tokens are typed into password fields
//! and never shown again. The phone keeps `ConnectorsSettingsPanel`.
use super::{controller, grants, state::PanelState};
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::run_view;
use crate::features::settings::kit::{
    MenuButton, MenuItem, SkCard, SkIcon, SkRow, SkSection, SkSwitch, SubDetailPage,
};
use crate::models::AppState;
use crate::primitives::controls::{Anchor, Button, Form, Input, Textarea};
use dioxus::prelude::*;
use kanto_contracts::connectors::*;

mod page;
mod setup;

pub(crate) use page::ConnectionPage;
use setup::ConnectionSetup;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Tab {
    General,
    People,
    Test,
    Activity,
}

const TABS: [(Tab, &str); 4] = [
    (Tab::General, "General"),
    (Tab::People, "People & chats"),
    (Tab::Test, "Test"),
    (Tab::Activity, "Activity"),
];

const SERVICES: [ConnectorService; 3] = [
    ConnectorService::Telegram,
    ConnectorService::Discord,
    ConnectorService::Slack,
];

/// One bot page's connections: the loaded list, the open editor, and the
/// tokens typed for it (input memory only, never stored).
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Connections {
    panel: Signal<PanelState>,
    token: Signal<String>,
    app_token: Signal<String>,
    /// The open connection page's tab.
    tab: Signal<Option<Tab>>,
    /// The Add connection dialog's step.
    step: Signal<Option<u8>>,
    /// A user ID being typed into People.
    person: Signal<String>,
}

impl Connections {
    fn clear_inputs(mut self) {
        self.token.set(String::new());
        self.app_token.set(String::new());
        self.person.set(String::new());
    }
    fn open(mut self, app: Signal<AppState>, view: ConnectorView) {
        self.panel
            .write()
            .select(Some(view), run_view::capture(app));
        self.clear_inputs();
        self.step.set(None);
        self.tab.set(Some(Tab::General));
    }
    fn start(mut self, app: Signal<AppState>, service: ConnectorService, bot_id: &str, bot: &str) {
        let mut panel = self.panel;
        panel
            .write()
            .new_connection(service, run_view::capture(app));
        panel.write().edit(|editor| {
            editor.draft.bot_id = bot_id.to_owned();
            editor.draft.label = format!("{bot} on {}", service.label());
            editor.draft.access.actions = vec![
                ConnectorAction::ReceiveText,
                ConnectorAction::SendText,
                ConnectorAction::ReplyInThread,
            ];
        });
        self.clear_inputs();
        self.tab.set(None);
        self.step.set(Some(1));
    }
    /// Close the page or dialog; its unsaved edits and typed tokens go with it.
    fn close(mut self) {
        self.panel.with_mut(|state| {
            state.editor = None;
            state.baseline = None;
            state.confirmation = None;
            state.notice = None;
            state.error = None;
        });
        self.clear_inputs();
        self.tab.set(None);
        self.step.set(None);
    }
    fn dirty(&self) -> bool {
        self.panel.read().dirty()
            || !self.token.read().is_empty()
            || !self.app_token.read().is_empty()
    }
}

pub(crate) fn use_connections(app: Signal<AppState>) -> Connections {
    let mut panel = use_signal(PanelState::default);
    let connections = Connections {
        panel,
        token: use_signal(String::new),
        app_token: use_signal(String::new),
        tab: use_signal(|| None),
        step: use_signal(|| None),
        person: use_signal(String::new),
    };
    let context = use_memo(move || {
        let state = app.read();
        (
            state.auth.binding.clone(),
            state.auth.selection_epoch.clone(),
            state.runtime.selection_epoch.clone(),
        )
    });
    // Another machine or session: start over from its list.
    use_effect(move || {
        let _ = context();
        connections.close();
        panel.with_mut(|state| {
            state.loaded = false;
            state.loading = false;
            state.pending = false;
            state.items.clear();
            state.bots.clear();
            state.generation = state.generation.wrapping_add(1);
        });
        controller::refresh(app, panel);
    });
    // A new connection saved: open it on Test. A removed one: back to the bot.
    let mut tab = connections.tab;
    let mut step = connections.step;
    use_effect(move || {
        let state = panel.read();
        let id = state.editor.as_ref().and_then(|editor| editor.id.clone());
        if step().is_some() && id.is_some() {
            drop(state);
            step.set(None);
            tab.set(Some(Tab::Test));
            return;
        }
        let gone = id.is_some_and(|id| {
            !state
                .items
                .iter()
                .any(|view| view.definition.id == id && view.status != ConnectorStatus::Retired)
        });
        if tab().is_some() && state.loaded && !state.pending && gone {
            drop(state);
            connections.close();
        }
    });
    connections
}

/// The service's mark, in its colour.
#[component]
fn ServiceMark(service: ConnectorService) -> Element {
    let (color, path) = match service {
        ConnectorService::Telegram => ("#2aabee", "M14.536 21.686a.5.5 0 0 0 .937-.024l6.5-19a.496.496 0 0 0-.635-.635l-19 6.5a.5.5 0 0 0-.024.937l7.93 3.18a2 2 0 0 1 1.112 1.11zM21.854 2.147l-10.94 10.939"),
        ConnectorService::Discord => ("#5865f2", "M6 11h4M8 9v4M15 12h.01M18 10h.01M17.32 5H6.68a4 4 0 0 0-3.978 3.59c-.006.052-.01.101-.017.152C2.604 9.416 2 14.456 2 16a3 3 0 0 0 3 3c1 0 1.5-.5 2-1l1.414-1.414A2 2 0 0 1 9.828 16h4.344a2 2 0 0 1 1.414.586L17 18c.5.5 1 1 2 1a3 3 0 0 0 3-3c0-1.545-.604-6.584-.685-7.258-.007-.05-.011-.1-.017-.151A4 4 0 0 0 17.32 5z"),
        ConnectorService::Slack => ("#611f69", "M4 9h16M4 15h16M10 3 8 21M16 3l-2 18"),
    };
    rsx! {
        span { class: "sk-row-icon sk-service-mark", style: "color:{color}", aria_hidden: "true",
            svg { width: "16", height: "16", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.8",
                stroke_linecap: "round", stroke_linejoin: "round", path { d: path } }
        }
    }
}

fn service_from_key(key: &str) -> ConnectorService {
    match key {
        "telegram" => ConnectorService::Telegram,
        "slack" => ConnectorService::Slack,
        _ => ConnectorService::Discord,
    }
}

/// The row's chip: nothing while connected.
fn status_chip(status: ConnectorStatus) -> Option<(&'static str, &'static str)> {
    match status {
        ConnectorStatus::Connected => None,
        ConnectorStatus::Paused => Some(("sk-chip", "Paused")),
        _ => Some(("sk-chip bad", "Not connected")),
    }
}

/// Field names for a chat on each service: source, conversation, thread.
/// Telegram's source and conversation are the same chat.
fn chat_fields(service: ConnectorService) -> (&'static str, &'static str, &'static str) {
    match service {
        ConnectorService::Telegram => ("Chat ID", "Chat ID", "Topic ID"),
        ConnectorService::Discord => ("Server ID", "Channel ID", "Thread ID"),
        ConnectorService::Slack => ("Workspace ID", "Channel ID", "Thread ID"),
    }
}

pub(super) fn destination_name(destination: &ExternalDestination) -> String {
    if destination.direct {
        format!("Direct chat {}", destination.conversation_id)
    } else if let Some(thread) = &destination.thread_id {
        format!("{} / {thread}", destination.conversation_id)
    } else {
        destination.conversation_id.clone()
    }
}

fn senders(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

fn add_person(connections: Connections) {
    let mut person = connections.person;
    let id = person.peek().trim().to_owned();
    if id.is_empty() {
        return;
    }
    let mut panel = connections.panel;
    panel.write().edit(|editor| {
        let mut list = senders(&editor.senders);
        if !list.contains(&id) {
            list.push(id);
        }
        editor.senders = list.join("\n");
    });
    person.set(String::new());
}

fn edit_chat(
    mut panel: Signal<PanelState>,
    index: usize,
    change: impl FnOnce(&mut ExternalDestination),
) {
    panel.write().edit(|editor| {
        if let Some(chat) = editor.draft.access.destinations.get_mut(index) {
            change(chat);
        }
    });
}

/// The bot page's Connections section.
#[component]
pub(crate) fn BotConnections(
    app: Signal<AppState>,
    connections: Connections,
    bot_id: String,
    bot_name: String,
) -> Element {
    let panel = connections.panel;
    let state = panel.read();
    let rows = state
        .items
        .iter()
        .filter(|view| {
            view.definition.draft.bot_id == bot_id && view.status != ConnectorStatus::Retired
        })
        .cloned()
        .collect::<Vec<_>>();
    let (loaded, loading, pending) = (state.loaded, state.loading, state.pending);
    let error = state
        .error
        .clone()
        .filter(|_| (connections.tab)().is_none() && (connections.step)().is_none());
    drop(state);
    let items = SERVICES
        .iter()
        .map(|service| MenuItem {
            value: service.key().to_owned(),
            label: service.label().to_owned(),
            icon: None,
        })
        .collect::<Vec<_>>();
    let empty = rows.is_empty();
    rsx! {
        SkSection { title: "Connections",
            actions: rsx! { MenuButton { label: "Add connection", items, disabled: !loaded || pending,
                on_pick: move |key: String| connections.start(app, service_from_key(&key), &bot_id, &bot_name) } },
            SkCard {
                for view in rows {
                    ConnectionRow { key: "{view.definition.id}", app, connections, view: view.clone(), pending }
                }
                if empty { div { class: "sk-empty", if loading && !loaded { "Loading…" } else { "No connections" } } }
            }
            if let Some(error) = error {
                p { class: "sk-alert", role: "alert", "{error}" }
                if !loaded {
                    div { class: "sk-toolbar",
                        Button { r#type: "button", class: "sk-btn", disabled: loading, onclick: move |_| controller::refresh(app, panel), "Retry" }
                    }
                }
            }
        }
        ConnectionSetup { app, connections }
    }
}

#[component]
fn ConnectionRow(
    app: Signal<AppState>,
    connections: Connections,
    view: ConnectorView,
    pending: bool,
) -> Element {
    let service = view.definition.draft.service;
    let label = view.definition.draft.label.clone();
    let handle = view.platform_identity.clone().unwrap_or_default();
    let chip = status_chip(view.status);
    let connected = view.status == ConnectorStatus::Connected;
    let open = view.clone();
    rsx! {
        SkRow { title: service.label(), meta: handle,
            leading: rsx! { ServiceMark { service } },
            onclick: move |_| connections.open(app, open.clone()),
            end: rsx! {
                if let Some((class, text)) = chip { span { class, "{text}" } }
                SkSwitch { label: "Receive messages on {label}", value: connected, disabled: pending,
                    on_change: move |on: bool| controller::lifecycle(app, connections.panel, view.clone(),
                        if on { LifecycleAction::Reconnect } else { LifecycleAction::Pause }) }
            }
        }
    }
}
