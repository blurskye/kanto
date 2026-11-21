//! App-level chat tabs: no file tabs, Changes tab or workspace operation forms.
//! Editor tabs share the strip, so a chat link opens one beside its chat.
use super::EditorOwner;
use crate::{
    components::shared::{
        avatar::{AvatarHost, BotAvatar, BotCluster},
        sidebar::StatusGlyph,
    },
    features::attention::{sidebar_status, Live},
    features::projects::editor as ide,
    models::AppState,
    primitives::controls::{Button, Div},
};
use dioxus::prelude::*;
use kanto_frontend_shared::presentation::row_status::RowStatus;

/// One entry in the strip: a chat, or an Editor tab.
#[derive(Clone, Copy, PartialEq)]
enum Strip {
    Chat(EditorOwner),
    Editor(u64),
}

impl Strip {
    fn dom_id(self) -> String {
        match self {
            Strip::Chat(owner) => format!("chat-tab-{owner}"),
            Strip::Editor(id) => format!("editor-tab-{id}"),
        }
    }
}

/// Everything one strip entry shows, computed before the rsx loop.
struct Entry {
    strip: Strip,
    dom_id: String,
    title: String,
    selected: bool,
    icon: &'static str,
    /// The bots in a bot or group chat; a Kanto chat has none and shows its icon.
    bots: Vec<String>,
    /// A run is producing in this chat: the icon gives way to a spinner.
    raw: RowStatus,
    close_label: String,
}

#[component]
pub(crate) fn ChatTabs(
    app: Signal<AppState>,
    #[props(default)] on_activate: EventHandler<()>,
    #[props(default)] overview: bool,
) -> Element {
    let snapshot = app.read();
    let live = try_consume_context::<Live>();
    let feed = live.as_ref().map(|live| live.feed.read());
    let feed = feed.as_deref().and_then(Option::as_ref);
    let mut tabs: Vec<(Strip, String, RowStatus, Vec<String>)> = snapshot
        .auth
        .owner_identity()
        .as_ref()
        .map(|binding| {
            snapshot
                .chat_sessions
                .entries
                .iter()
                .filter(|e| e.open && e.key.belongs_to(binding))
                .map(|entry| {
                    let label = snapshot
                        .projects
                        .chats
                        .iter()
                        .find(|c| c.id == entry.key.chat)
                        .map(|c| c.title.clone())
                        .unwrap_or_else(|| entry.title.clone());
                    let raw = sidebar_status(&snapshot, live, feed, entry.key.chat, None);
                    let bots = snapshot
                        .projects
                        .chat_activity
                        .get(&entry.key.chat)
                        .map(|activity| activity.bot_ids.clone())
                        .unwrap_or_default();
                    (Strip::Chat(entry.owner), label, raw, bots)
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    tabs.extend(snapshot.projects.editor_tabs.items.iter().map(|tab| {
        (
            Strip::Editor(tab.id),
            tab.label.clone(),
            RowStatus::Idle,
            Vec::new(),
        )
    }));
    let active = super::active_owner(&snapshot);
    let showing = ide::showing(&snapshot);
    let blocked = super::state::blocker(&snapshot).is_some();
    drop(snapshot);
    let entries: Vec<Entry> = tabs
        .into_iter()
        .map(|(strip, title, raw, bots)| {
            let (selected, icon, close_label) = match strip {
                Strip::Chat(owner) => (
                    showing.is_none() && active == Some(owner),
                    "message-square",
                    format!("Close {title} tab; keep draft"),
                ),
                Strip::Editor(id) => (
                    showing == Some(id),
                    "file",
                    format!("Close {title} editor tab"),
                ),
            };
            Entry {
                strip,
                dom_id: strip.dom_id(),
                title,
                selected: selected && !overview,
                icon,
                bots,
                raw,
                close_label,
            }
        })
        .collect();
    let keys: Vec<Strip> = entries.iter().map(|entry| entry.strip).collect();
    rsx! {
        style { dangerous_inner_html: include_str!("../../../assets/chat-sessions.css") }
        style { dangerous_inner_html: crate::components::shared::avatar::STYLE }
        Div { class: "chat-app-tabs", role: "tablist", aria_label: "Chat tabs",
            for (index, Entry { strip, dom_id, title, selected, icon, bots, raw, close_label }) in entries.into_iter().enumerate() {
                AvatarHost { key: "{dom_id}", class: if selected { "chat-app-tab selected" } else { "chat-app-tab" }, role: "presentation",
                    Button { class: "chat-app-tab-select", r#type: "button", role: "tab",
                        id: "{dom_id}", aria_selected: selected.to_string(), title: "{title}",
                        tabindex: if selected || (overview && index == 0) { "0" } else { "-1" },
                        aria_controls: "chat-session-panel", disabled: blocked,
                        onclick: move |_| { on_activate.call(()); activate(app, strip); },
                        onkeydown: { let keys = keys.clone(); move |event: KeyboardEvent| {
                            if destination(&event.key(), index, keys.len()).is_some() && !event.is_composing() && !event.is_auto_repeating() && event.modifiers().is_empty() && super::state::blocker(&app.peek()).is_none() {
                                on_activate.call(());
                            }
                            tab_key(app, &keys, index, event);
                        } },
                        if raw != RowStatus::Idle {
                            StatusGlyph { raw }
                        } else if let [bot] = bots.as_slice() {
                            BotAvatar { id: bot.clone(), size: 16, working: raw == RowStatus::Working }
                        } else if bots.len() > 1 {
                            BotCluster { ids: bots.clone(), size: 16 }
                        } else {
                            span { class: "chat-app-tab-icon", crate::components::shared::icons::MatchIcon { name: icon.to_string() } }
                        }
                        span { class: "chat-app-tab-label", "{title}" }
                    }
                    Button { class: "chat-app-tab-close", r#type: "button", aria_label: "{close_label}", disabled: blocked,
                        onclick: move |_| close(app, strip), crate::components::shared::icons::IconClose {} }
                }
            }
            Button { class: "chat-app-new-tab", r#type: "button", aria_label: "New chat tab", disabled: blocked,
                onclick: move |_| { on_activate.call(()); crate::features::conversations::start_new_chat(app); }, crate::components::shared::icons::IconPlus {} }
        }
    }
}

fn activate(mut app: Signal<AppState>, strip: Strip) {
    app.write().ui.desktop_scheduled = false;
    match strip {
        Strip::Chat(owner) => {
            ide::show_chat(app);
            super::select(app, owner);
        }
        Strip::Editor(id) => ide::select_tab(app, id),
    }
}

fn close(app: Signal<AppState>, strip: Strip) {
    match strip {
        Strip::Chat(owner) => {
            super::close(app, owner);
            ide::forget_owner(app, owner);
        }
        Strip::Editor(id) => ide::close_tab(app, id),
    }
}

fn destination(key: &Key, index: usize, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    match key {
        Key::ArrowRight => Some((index + 1).min(len - 1)),
        Key::ArrowLeft => Some(index.saturating_sub(1)),
        Key::Home => Some(0),
        Key::End => Some(len - 1),
        _ => None,
    }
}
fn tab_key(app: Signal<AppState>, tabs: &[Strip], index: usize, event: KeyboardEvent) {
    if event.is_composing() || event.is_auto_repeating() || !event.modifiers().is_empty() {
        return;
    }
    let Some(next) = destination(&event.key(), index, tabs.len()) else {
        return;
    };
    if super::state::blocker(&app.peek()).is_some() {
        return;
    }
    event.prevent_default();
    event.stop_propagation();
    activate(app, tabs[next]);
    // Typed focus restoration remains owned by the shared focus primitive.
    crate::primitives::focus::request(&tabs[next].dom_id());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overview_deselects_tabs_without_losing_the_chat_or_keyboard_entry() {
        use std::{cell::RefCell, rc::Rc};
        fn scene(control: Rc<RefCell<Option<Signal<bool>>>>) -> Element {
            let app = use_signal(|| {
                let mut state = AppState::default();
                state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
                    runtime_id: "a".repeat(32),
                    principal_id: "owner".into(),
                    session_id: "b".repeat(64),
                });
                state.chat.selected_chat = 7;
                state.chat.input = "Keep this draft".into();
                super::super::state::synchronize(&mut state);
                state
            });
            let overview = use_signal(|| false);
            *control.borrow_mut() = Some(overview);
            rsx! { ChatTabs { app, overview: overview() } }
        }
        let control = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new_with_props(scene, control.clone());
        dom.rebuild_in_place();
        let mut overview = control.borrow().unwrap();
        let chat = dioxus::ssr::render(&dom);
        assert_eq!(chat.matches("aria-selected=\"true\"").count(), 1);
        overview.set(true);
        dom.render_immediate_to_vec();
        let dashboard = dioxus::ssr::render(&dom);
        assert!(!dashboard.contains("chat-app-tab selected"));
        assert!(!dashboard.contains("aria-selected=\"true\""));
        assert!(dashboard.contains("tabindex=\"0\""));
        assert_eq!(dashboard.matches("role=\"tab\"").count(), 1);
        overview.set(false);
        dom.render_immediate_to_vec();
        assert_eq!(dioxus::ssr::render(&dom), chat);
    }

    #[test]
    fn roving_keys_clamp_and_do_not_replace_semantic_shortcuts() {
        assert_eq!(destination(&Key::ArrowLeft, 0, 3), Some(0));
        assert_eq!(destination(&Key::ArrowRight, 2, 3), Some(2));
        assert_eq!(destination(&Key::Home, 2, 3), Some(0));
        assert_eq!(destination(&Key::End, 0, 3), Some(2));
        assert_eq!(destination(&Key::Enter, 0, 3), None);
    }
}
