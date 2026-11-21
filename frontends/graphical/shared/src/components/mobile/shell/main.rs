use crate::primitives::controls::{Div, Main, Section};
use dioxus::prelude::*;

use crate::components::mobile::composer::{
    page_height, ComposerDrawer, DrawerPage, MobileComposer,
};
use crate::components::mobile::sidebar::MobileNavigationDrawer;

mod composer_motion;
mod drag;
use crate::components::mobile::chat::{MobileChatArea, MobileChatLoadingState};
pub(crate) use crate::components::mobile::top_bar::MobileTopBar;
use crate::models::AppState;
use crate::models::ModalView;
pub(super) use composer_motion::ComposerGesture;
pub(super) use drag::ClickGate;

#[component]
pub(crate) fn MobileShell(
    app: Signal<AppState>,
    has_messages: bool,
    on_send: EventHandler<()>,
    on_new_chat: EventHandler<()>,
    on_load_chat: EventHandler<usize>,
    on_open_modal: EventHandler<ModalView>,
    on_close_sidebar: EventHandler<()>,
    on_toggle_sidebar: EventHandler<()>,
    #[props(default = true)] active: bool,
) -> Element {
    let mut sheet_open = use_signal(|| false);
    let mut sheet_page = use_signal(|| DrawerPage::Actions);
    let sheet_height = use_signal(|| None::<(DrawerPage, f64)>);
    let actions_height = use_signal(|| 378.0_f64);
    let chat_edge = use_signal(|| None::<(usize, bool)>);
    let viewport = try_consume_context::<crate::platform::viewport::Viewport>();
    let drawer_width_signal = use_signal(|| {
        super::sidebar::mobile_drawer_width(viewport.map(|v| (v.0)().0).unwrap_or(390.0))
    });
    // Measured composer height, published as a CSS custom property so the
    // transcript can keep scroll targets clear of the pinned composer.
    let composer_height = use_signal(|| 0.0_f64);
    let mut heading_height = use_signal(|| 0.0_f64);
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    let ime = {
        let allowed = use_memo(use_reactive!(|active| {
            let state = app.read();
            active
                && !state.ui.sidebar_open
                && !state.ui.developer_mode
                && state.ui.active_modal.is_none()
                && state.runtime.picker.is_none()
                && !sheet_open()
                && !crate::features::workspace::is_open(&state)
        }));
        crate::platform::android::ime::provide(allowed)
    };
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    let ime_class = if (ime.active)() {
        "mobile-ime-scroll"
    } else {
        ""
    };
    #[cfg(not(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    )))]
    let ime_class = "";
    // UiState already starts closed. A delayed mount effect must not close a
    // drawer the user has opened while startup/bootstrap is still completing.
    let reduced_motion = try_consume_context::<crate::features::appearance::Appearance>()
        .map(|appearance| appearance.value().reduce_motion(*appearance.system.read()));
    let snapshot = app.read();
    let drawer_width = drawer_width_signal();
    // The native status bar sits above the lifted card; keep it on the shell
    // colour the card is inset from. The memo is what the effect subscribes to:
    // a captured bool would paint once and never again.
    let chrome_lifted = use_memo(move || app.read().ui.sidebar_open);
    use_effect(move || crate::features::appearance::paint_shell(chrome_lifted()));
    // Whatever is on top answers back. Agent management lives in Settings.
    crate::features::back::use_back_handler(move || {
        if !active {
            return false;
        }
        let mut app = app;
        let state = app.peek();
        let kind = if state.runtime.picker.is_some() {
            Some(0)
        } else if state.ui.active_modal.is_some() {
            Some(1)
        } else if state.ui.sidebar_open {
            Some(2)
        } else {
            None
        };
        drop(state);
        match kind {
            Some(0) => {
                app.write().runtime.picker = None;
                true
            }
            Some(1) => {
                app.write().ui.active_modal = None;
                true
            }
            Some(_) => {
                app.write().ui.sidebar_open = false;
                true
            }
            None => false,
        }
    });
    let pane_style = mobile_pane_style(composer_height(), heading_height());
    let gesture_blocked =
        !active || snapshot.ui.active_modal.is_some() || snapshot.runtime.picker.is_some();
    let at_bottom = !snapshot.chat.loading_chat
        && (!has_messages || chat_edge() == Some((snapshot.chat.selected_chat, true)));
    let editor_tab = crate::features::projects::editor::showing(&snapshot);

    rsx! {
        style { dangerous_inner_html: include_str!("phone.css") }
        drag::DrawerMotion {
            open: snapshot.ui.sidebar_open,
            width: drawer_width,
            blocked: gesture_blocked || sheet_open() || crate::features::workspace::is_open(&snapshot),
            reduced: reduced_motion.unwrap_or(false),
            on_change: move |open| { let mut app = app; app.write().ui.sidebar_open = open; },
            composer_motion::ComposerMotion {
                open: sheet_open(),
                height: page_height(sheet_page(), actions_height(), sheet_height()),
                at_bottom,
                blocked: gesture_blocked || snapshot.ui.sidebar_open || crate::features::workspace::is_open(&snapshot),
                reduced: reduced_motion.unwrap_or(false),
                on_change: move |open| {
                    if open { sheet_page.set(DrawerPage::Actions); }
                    sheet_open.set(open);
                    super::focus_mobile_surface(if open { "mobile-composer-drawer" } else { "mobile-composer-trigger" });
                },
            MobileNavigationDrawer {
                open: snapshot.ui.sidebar_open,
                projects: crate::features::projects::catalog(&snapshot),
                selected_chat: snapshot.chat.selected_chat,
                on_new_chat,
                on_load_chat,
                on_open_modal,
                on_close: on_close_sidebar,
                width: drawer_width_signal,
                app,
            }

            Main {
                id: "chat-session-panel",
                class: "mobile-main-pane {ime_class} min-h-0 overflow-clip relative flex flex-1 flex-col",
                style: "{pane_style}",
                // Mobile keeps one conversation header even in landscape.
                // Retained drafts and recovery do not require a tab strip.
                if let Some(tab) = editor_tab { crate::features::projects::editor::EditorTabView { app, tab, phone: true } }
                Div { class: "contents", hidden: editor_tab.is_some(), inert: editor_tab.is_some().then_some("true"),
                crate::features::workspace::Frame { app, on_load_chat, phone: true, suspended: !active || sheet_open() || editor_tab.is_some(),
                Div { class: "mobile-pane-heading shrink-0 z-50",
                    onresize: move |event: ResizeEvent| {
                        if let Ok(size) = event.data().get_border_box_size() {
                            if (size.height - *heading_height.peek()).abs() > 0.5 { heading_height.set(size.height); }
                        }
                    },
                    MobileTopBar {
                        app,
                        on_toggle_sidebar: move |_| {
                            on_toggle_sidebar.call(());
                            super::focus_mobile_surface("mobile-navigation-drawer");
                        },
                        on_new_chat,
                    }
                    crate::features::bootstrap::notice::ConnectionNotice {}
                    crate::features::work::jobs::BackgroundCommands { app }
                    if let Some(message) = snapshot.ui.project_load_error.as_deref() {
                        Div { class: "shrink-0 border-b border-kanto-border bg-kanto-panel px-4 py-2 text-xs leading-5 text-kanto-danger", role: "alert", "{message}" }
                    }
                }
                Div { class: "mobile-chat-layer min-h-0 overflow-clip [background:var(--bg-main)] relative flex flex-1 flex-col",
                    if snapshot.chat.loading_chat {
                        MobileChatLoadingState {}
                    } else if has_messages {
                        MobileChatArea { app, messages: snapshot.chat.messages.clone(), edge: chat_edge }
                    } else {
                        MobileGreeting {}
                    }
                }
                MobileComposer {
                    app,
                    on_send,
                    height: composer_height,
                    drawer_open: sheet_open,
                    drawer_page: sheet_page,
                }
                crate::features::developer::MetricsFooter { app }
                }
                }
            }
            ComposerDrawer {
                app,
                open: sheet_open(),
                page: sheet_page,
                sheet_height,
                actions_height,
                on_close: move |_| {
                    sheet_open.set(false);
                    super::focus_mobile_surface("mobile-composer-trigger");
                },
            }
            }
        }
    }
}

/// Web uses these same gesture owners without replacing the retained children.
/// At wide widths gestures are disabled; responsive composition supplies genuine
/// desktop chrome and neutralizes only the phone wrapper geometry.
#[component]
pub(crate) fn WebPresentationMotion(
    phone: bool,
    navigation_open: bool,
    drawer_width: f64,
    composer_open: bool,
    composer_height: f64,
    at_bottom: bool,
    navigation_blocked: bool,
    composer_blocked: bool,
    reduced: bool,
    on_navigation: EventHandler<bool>,
    on_composer: EventHandler<bool>,
    children: Element,
) -> Element {
    rsx! {
        drag::DrawerMotion {
            open: phone && navigation_open, width: drawer_width,
            blocked: !phone || navigation_blocked, reduced,
            on_change: on_navigation,
            composer_motion::ComposerMotion {
                open: phone && composer_open, height: composer_height, at_bottom: phone && at_bottom,
                blocked: !phone || composer_blocked, reduced, on_change: on_composer,
                {children}
            }
        }
    }
}

pub(crate) fn web_drawer_width(width: f64) -> f64 {
    super::sidebar::mobile_drawer_width(width)
}

#[component]
pub(crate) fn PhoneNavigation(
    app: Signal<AppState>,
    open: bool,
    width: Signal<f64>,
    on_new_chat: EventHandler<()>,
    on_load_chat: EventHandler<usize>,
    on_open_modal: EventHandler<ModalView>,
    on_close: EventHandler<()>,
) -> Element {
    let snapshot = app.read();
    rsx! {
        MobileNavigationDrawer {
            app, open, width,
            projects: crate::features::projects::catalog(&snapshot),
            selected_chat: snapshot.chat.selected_chat,
            on_new_chat, on_load_chat, on_open_modal, on_close,
        }
    }
}

fn mobile_pane_style(composer: f64, heading: f64) -> String {
    let height = |n: f64| if n.is_finite() { n.max(0.0) } else { 0.0 };
    format!(
        "--mobile-composer-height:{}px;--kanto-ime-chat-top:{}px;",
        height(composer),
        height(heading)
    )
}

#[cfg(test)]
mod integration_tests {
    use super::mobile_pane_style;
    #[test]
    fn ime_reading_top_uses_only_the_measured_conversation_header() {
        assert_eq!(
            mobile_pane_style(96.0, 58.0),
            "--mobile-composer-height:96px;--kanto-ime-chat-top:58px;"
        );
        assert_eq!(
            mobile_pane_style(f64::NAN, -1.0),
            "--mobile-composer-height:0px;--kanto-ime-chat-top:0px;"
        );
    }
}

#[component]
pub(crate) fn MobileGreeting() -> Element {
    rsx! {
        Section { class: "mobile-greeting flex flex-1 items-center justify-center px-7 py-8 text-center",
            Div { class: "max-w-[340px]",
                h1 { class: "m-0 text-[27px] font-medium leading-[1.12] tracking-[-0.035em] text-kanto-primary", "How can I help with this repo?" }
            }
        }
    }
}
