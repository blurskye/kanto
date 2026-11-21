//! Desktop pane focus and the single-key menu. Actions reuse the feature owners.
use crate::{models::AppState, primitives::controls::Button};
use dioxus::prelude::*;
use kanto_frontend_shared::commands::shortcuts::ShortcutAction;

use self::ShortcutAction::*;

pub(crate) const ACTIONS: [ShortcutAction; 12] = [
    FocusLeft,
    FocusDown,
    FocusUp,
    FocusRight,
    NewTab,
    CloseTab,
    PreviousTab,
    NextTab,
    TogglePanel,
    FocusAddress,
    MainChat,
    NextSubagent,
];

pub(crate) fn title(action: ShortcutAction) -> &'static str {
    match action {
        TogglePanel => "Side panel",
        FocusAddress => "Address bar",
        _ => kanto_frontend_shared::commands::shortcuts::shortcut_spec(action).title,
    }
}

pub(crate) fn run(
    action: ShortcutAction,
    mut app: Signal<AppState>,
    on_action: EventHandler<ShortcutAction>,
) {
    let focus = crate::primitives::focus::current();
    if focus.within("Chat workspace") {
        match action {
            NewTab => {
                crate::features::workspace::new_tab(app);
                return;
            }
            CloseTab => {
                crate::features::workspace::close_active_tab(app);
                return;
            }
            PreviousTab | NextTab => {
                crate::features::workspace::move_tab(app, action == PreviousTab);
                return;
            }
            _ => {}
        }
    }
    match action {
        NewTab => on_action.call(ShortcutAction::NewChat),
        CloseTab => {
            let owner = crate::features::chat_sessions::active_owner(&app.peek());
            if let Some(owner) = owner {
                crate::features::chat_sessions::close(app, owner);
            }
        }
        PreviousTab | NextTab => {
            let state = app.peek();
            let tabs: Vec<_> = state
                .auth
                .owner_identity()
                .map(|binding| {
                    state
                        .chat_sessions
                        .entries
                        .iter()
                        .filter(|tab| tab.open && tab.key.belongs_to(&binding))
                        .map(|tab| tab.owner)
                        .collect()
                })
                .unwrap_or_default();
            let index = tabs
                .iter()
                .position(|owner| Some(*owner) == state.chat_sessions.active)
                .unwrap_or(0);
            let next = if tabs.is_empty() {
                None
            } else {
                tabs.get(if action == NextTab {
                    (index + 1) % tabs.len()
                } else {
                    (index + tabs.len() - 1) % tabs.len()
                })
                .copied()
            };
            drop(state);
            if let Some(owner) = next {
                crate::features::chat_sessions::select(app, owner);
            }
        }
        TogglePanel => crate::features::workspace::toggle(app),
        FocusAddress => crate::features::workspace::focus_address(app),
        MainChat | NextSubagent => {
            use kanto_frontend_shared::presentation::subagent_bar::AgentMove;
            let platform = try_consume_context::<crate::models::AppPlatform>()
                .unwrap_or(crate::models::AppPlatform::Web);
            if platform == crate::models::AppPlatform::Web {
                let step = if matches!(action, MainChat) {
                    AgentMove::Main
                } else {
                    AgentMove::Next
                };
                crate::features::conversations::subagent_bar::move_current(app, step);
            } else if matches!(action, MainChat) {
                crate::features::workspace::main_chat(app);
            } else {
                crate::features::workspace::next_subagent(app);
            }
        }
        FocusLeft => {
            if focus.within("Chat workspace") {
                focus.request("Message Kanto Bot");
            } else {
                app.write().ui.desktop_sidebar_collapsed = false;
                focus.request("desktop-sidebar");
            }
        }
        FocusRight => {
            if focus.within("desktop-sidebar") {
                focus.request("Message Kanto Bot");
            } else {
                let state = app.peek();
                if let Some(entry) = crate::features::workspace::Scope::capture(&state)
                    .and_then(|scope| state.workspace.get(&scope))
                    .filter(|entry| entry.open)
                {
                    focus.request(&format!("workspace-{}-{}-tab", entry.id, entry.active));
                }
            }
        }
        FocusUp => {
            if focus.within("Message Kanto Bot") {
                focus.request("Conversation");
            }
        }
        FocusDown => {
            if focus.within("Conversation") {
                focus.request("Message Kanto Bot");
            }
        }
        _ => {}
    }
}

/// Pickers use the same directional keys as desktop pane navigation.
pub(crate) fn picker_key(key: Key, modifiers: Modifiers) -> Key {
    if modifiers == Modifiers::CONTROL {
        match key.to_string().as_str() {
            "h" => return Key::ArrowLeft,
            "j" => return Key::ArrowDown,
            "k" => return Key::ArrowUp,
            "l" => return Key::ArrowRight,
            _ => {}
        }
    }
    key
}

#[component]
pub(crate) fn LeaderMenu(
    mut open: Signal<bool>,
    on_action: EventHandler<ShortcutAction>,
) -> Element {
    crate::features::back::use_back_handler(move || {
        if open() {
            open.set(false);
            true
        } else {
            false
        }
    });
    if !open() {
        return rsx! {};
    }
    rsx! {
        Button { class: "desktop-leader-dismiss", tabindex: "-1", aria_hidden: "true", aria_label: "Close key menu", onclick: move |_| open.set(false) }
        crate::components::shared::command_picker::LeaderRows { class: "desktop-leader-menu", desktop: true,
            on_action: move |action| { open.set(false); on_action.call(action); } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picker_directions_use_control_without_stealing_text_or_other_modifiers() {
        for (letter, arrow) in [
            ("h", Key::ArrowLeft),
            ("j", Key::ArrowDown),
            ("k", Key::ArrowUp),
            ("l", Key::ArrowRight),
        ] {
            assert_eq!(
                picker_key(Key::Character(letter.into()), Modifiers::CONTROL),
                arrow
            );
            assert_eq!(
                picker_key(Key::Character(letter.into()), Modifiers::empty()),
                Key::Character(letter.into())
            );
            assert_eq!(
                picker_key(
                    Key::Character(letter.into()),
                    Modifiers::CONTROL | Modifiers::ALT
                ),
                Key::Character(letter.into())
            );
        }
    }

    #[test]
    fn menu_renders_only_connected_actions() {
        fn fixture() -> Element {
            let open = use_signal(|| true);
            rsx! { LeaderMenu { open, on_action: |_| {} } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Ctrl+Space menu"));
        assert!(html.contains("Previous tab"));
        assert!(html.contains("All commands"));
        assert!(html.contains("Address bar"));
        assert!(html.contains("Main chat"));
        assert!(html.contains("Next subagent"));
        assert_eq!(html.matches("class=\"desktop-leader-row\"").count(), 14);
    }
}
