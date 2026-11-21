use crate::primitives::controls::{Button, Div, Header};
use dioxus::prelude::*;

use crate::components::shared::icons::IconMenu;
use crate::models::AppState;

#[component]
pub(crate) fn MobileTopBar(
    app: Signal<AppState>,
    on_toggle_sidebar: EventHandler<()>,
    on_new_chat: EventHandler<()>,
) -> Element {
    let click_gate = try_consume_context::<super::shell::ClickGate>();
    let workspace_gate = click_gate.clone();
    let new_chat_gate = click_gate.clone();

    rsx! {
        style { dangerous_inner_html: include_str!("phone.css") }
        Header { class: "mobile-top-bar relative z-50 flex min-h-[calc(56px+env(safe-area-inset-top,0px))] items-center gap-2 border-b border-kanto-border bg-kanto-canvas px-2.5 pb-2 pt-[calc(8px+env(safe-area-inset-top,0px))]",
            Button {
                id: "mobile-navigation-trigger",
                class: "mobile-top-action shrink-0 grid size-11 place-items-center rounded-[14px] border-0 bg-transparent text-kanto-primary outline-none transition-[background-color,transform] duration-150 hover:bg-kanto-hover focus-visible:outline-2 focus-visible:outline-kanto-accent active:scale-95 active:bg-kanto-hover",
                aria_label: "Open navigation",
                onclick: move |_| {
                    if click_gate.as_ref().is_none_or(|gate| gate.allowed()) { on_toggle_sidebar.call(()); }
                },
                IconMenu {}
            }
            Div { class: "flex min-w-0 flex-1 items-center px-1",
                crate::features::conversations::navigation::ChatHeading {app, phone: true}
            }
            Div { class: "flex shrink-0 items-center gap-1",
                Button {
                    class: "mobile-top-action shrink-0 grid size-11 place-items-center rounded-[14px] border-0 bg-transparent text-kanto-primary outline-none transition-[background-color,transform] duration-150 hover:bg-kanto-hover focus-visible:outline-2 focus-visible:outline-kanto-accent active:scale-95 active:bg-kanto-hover",
                    aria_label: "New chat",
                    onclick: move |_| {
                        if new_chat_gate.as_ref().is_none_or(|gate| gate.allowed()) { on_new_chat.call(()); }
                    },
                    svg { width: "18", height: "18", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.5", path { d: "M12 5v14M5 12h14" } }
                }
                crate::features::workspace::Toggle { app, phone: true, on_toggle: move |_| {
                    if workspace_gate.as_ref().is_none_or(|gate| gate.allowed()) { crate::features::workspace::toggle(app); }
                } }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::provider_catalog::state::RuntimePickerView;

    #[test]
    fn new_chat_precedes_right_sidebar_toggle_in_visual_and_keyboard_order() {
        fn fixture() -> Element {
            let app = use_signal(AppState::default);
            rsx! { MobileTopBar { app, on_toggle_sidebar: |_| {}, on_new_chat: |_| {} } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        let navigation = html.find("aria-label=\"Open navigation\"").unwrap();
        let new_chat = html.find("aria-label=\"New chat\"").unwrap();
        let right_sidebar = html.find("aria-label=\"Open tools\"").unwrap();
        assert!(navigation < new_chat && new_chat < right_sidebar);
        assert_eq!(html.matches("aria-label=\"New chat\"").count(), 1);
        assert_eq!(html.matches("class=\"kanto-workspace-toggle\"").count(), 1);
    }

    #[test]
    fn title_sits_in_the_same_row_as_the_menu_and_icons() {
        fn fixture() -> Element {
            let app = use_signal(AppState::default);
            rsx! { MobileTopBar { app, on_toggle_sidebar: |_| {}, on_new_chat: |_| {} } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        // One header row: menu, then the truncating title, then the icons.
        assert!(html.contains("mobile-top-bar relative z-50 flex"));
        assert!(
            html.contains(&format!("<style>{}</style>", include_str!("phone.css"))),
            "phone selectors must reach the browser as CSS, not escaped HTML text"
        );
        let menu = html.find("aria-label=\"Open navigation\"").unwrap();
        let title = html.find("id=\"chat-heading\"").unwrap();
        let icons = html.find("aria-label=\"New chat\"").unwrap();
        assert!(menu < title && title < icons);
    }

    #[test]
    fn project_request_opens_the_shared_directory_picker() {
        fn fixture() -> Element {
            let app = use_signal(|| {
                let mut state = AppState::default();
                state.runtime.picker = Some(RuntimePickerView::Project);
                state
            });
            rsx! {
                MobileTopBar { app, on_toggle_sidebar: |_| {}, on_new_chat: |_| {} }
                crate::features::projects::ProjectPicker { app }
            }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        dom.render_immediate_to_vec();
        let html = dioxus::ssr::pre_render(&dom);
        // SSR has no viewport, so this picker renders its wide search and trigger.
        assert!(html.contains("placeholder=\"Search projects\""));
        assert!(html.contains("aria-label=\"Search projects\""));
        assert!(html.contains("No project"));
        assert!(!html.contains("mobile-project-sheet"));
        assert!(!html.contains("Project context"));
    }
}
