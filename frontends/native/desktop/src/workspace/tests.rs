use super::*;
use gpui::{AppContext, TestAppContext};
use kanto_client::http::HttpConnection;

#[gpui::test]
fn dashboard_and_scheduled_navigation_preserves_chat_tabs(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let workspace = cx.new(|cx| Workspace::new(session("local"), cx));
    workspace.update(cx, |workspace, cx| {
        workspace.open_machine_chat(session("paired"), 1, cx);
        let paired = workspace.tabs[workspace.active]
            .chat()
            .unwrap()
            .view
            .clone();
        workspace.open_scheduled(cx);
        let scheduled = workspace.scheduled.as_ref().unwrap().0.entity_id();
        assert!(workspace.scheduled_open);
        assert!(!workspace.dashboard_open);
        workspace.open_dashboard(cx);
        let dashboard = workspace.dashboard.as_ref().unwrap().0.entity_id();
        assert!(workspace.dashboard_open);
        assert!(!workspace.scheduled_open);
        workspace.open_scheduled(cx);
        assert!(!workspace.dashboard_open);
        assert_eq!(
            workspace.scheduled.as_ref().unwrap().0.entity_id(),
            scheduled
        );
        workspace.open_machine_chat(session("paired"), 1, cx);
        assert!(!workspace.scheduled_open);
        assert_eq!(
            workspace.tabs[workspace.active].chat().unwrap().view,
            paired
        );
        workspace.open_dashboard(cx);
        workspace.push_tab(None, cx);
        assert!(!workspace.dashboard_open);
        assert_eq!(
            workspace.dashboard.as_ref().unwrap().0.entity_id(),
            dashboard
        );
        assert!(!workspace.scheduled_open);
        workspace.open_scheduled(cx);
        workspace.new_chat(cx);
        assert!(!workspace.scheduled_open);
        workspace.open_settings_page(Page::Usage, cx);
        assert!(workspace.settings.is_some());
        assert_eq!(workspace.chat_session(&paired).runtime_id, "paired");
    });
}

#[gpui::test]
fn model_shortcut_opens_from_the_composer_after_leader_escape(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| Workspace::new(session("local"), cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.execute(Command::FocusComposer, window, cx);
    });
    cx.simulate_keystrokes("ctrl-space escape");
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(!workspace.leader);
        assert!(workspace.tabs[workspace.active]
            .chat()
            .unwrap()
            .view
            .read(cx)
            .editing_composer(window, cx));
    });
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.execute(Command::FocusComposer, window, cx);
        });
    });
    cx.simulate_keystrokes("ctrl-space escape ctrl-shift-m");
    assert!(
        cx.debug_bounds("runtime-options").is_some(),
        "Ctrl+Shift+M must draw the model search with composer focus"
    );
}

#[gpui::test]
fn agent_shortcut_opens_from_the_composer(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| Workspace::new(session("local"), cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.execute(Command::FocusComposer, window, cx);
    });
    cx.simulate_input("draft");
    cx.simulate_keystrokes("ctrl-shift-a");
    assert!(cx.debug_bounds("runtime-options").is_some());
}

#[gpui::test]
fn effort_shortcut_opens_from_the_composer(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| Workspace::new(session("local"), cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.execute(Command::FocusComposer, window, cx);
    });
    cx.simulate_input("draft");
    cx.simulate_keystrokes("ctrl-shift-t");
    assert!(cx.debug_bounds("runtime-options").is_some());
}

#[gpui::test]
fn picker_shortcuts_require_exact_modifiers(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| Workspace::new(session("local"), cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.execute(Command::FocusComposer, window, cx);
    });
    cx.simulate_keystrokes("ctrl-alt-shift-a ctrl-alt-shift-t ctrl-alt-shift-m");
    assert!(cx.debug_bounds("runtime-options").is_none());
}

#[gpui::test]
fn leader_opens_while_the_palette_is_closing(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| Workspace::new(session("local"), cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_palette(cx);
        let palette = workspace.palette.as_ref().unwrap().0.clone();
        palette.update(cx, |palette, cx| palette.close(PaletteEvent::Close, cx));
        // No frame can finish the exit between closing and dispatching the shortcut.
        assert!(palette.read(cx).is_closing());
        workspace.on_key_down(
            &KeyDownEvent {
                keystroke: gpui::Keystroke::parse("ctrl-space").unwrap(),
                is_held: false,
            },
            window,
            cx,
        );
        assert!(workspace.leader);
        assert!(workspace.palette.is_some());
    });
}

fn session(runtime: &str) -> Session {
    Session {
        runtime_id: runtime.into(),
        connection: HttpConnection::new("http://localhost:9", "test-token")
            .unwrap()
            .into(),
    }
}

#[gpui::test]
fn opening_paired_chats_preserves_local_tabs_and_namespaces_ids(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let workspace = cx.new(|cx| Workspace::new(session("local"), cx));
    workspace.update(cx, |workspace, cx| {
        workspace.open_chat(1, cx);
        let local = workspace.tabs[workspace.active]
            .chat()
            .unwrap()
            .view
            .entity_id();
        workspace.open_machine_chat(session("paired"), 1, cx);
        let paired = workspace.tabs[workspace.active]
            .chat()
            .unwrap()
            .view
            .entity_id();
        assert_ne!(local, paired);
        assert_eq!(workspace.tabs.len(), 3);
        assert_eq!(workspace.session.runtime_id, "local");
        workspace.open_chat(1, cx);
        assert_eq!(
            workspace.tabs[workspace.active]
                .chat()
                .unwrap()
                .view
                .entity_id(),
            local
        );
        workspace.open_machine_chat(session("paired"), 1, cx);
        assert_eq!(
            workspace.tabs[workspace.active]
                .chat()
                .unwrap()
                .view
                .entity_id(),
            paired
        );
        workspace.close_tab(workspace.active, cx);
        workspace.open_machine_chat(session("paired"), 1, cx);
        assert_eq!(
            workspace.tabs[workspace.active]
                .chat()
                .unwrap()
                .view
                .entity_id(),
            paired
        );
        assert_eq!(
            workspace
                .chat_session(&workspace.tabs[workspace.active].chat().unwrap().view)
                .runtime_id,
            "paired"
        );
    });
}

#[gpui::test]
fn one_title_row_then_the_inset_panel_with_no_header_row(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (_, cx) = cx.add_window_view(|_, cx| Workspace::new(session("local"), cx));
    cx.run_until_parked();
    let window = cx.update(|window, _| window.viewport_size());
    let bounds = |cx: &mut gpui::VisualTestContext, name: &'static str| {
        cx.debug_bounds(name)
            .unwrap_or_else(|| panic!("{name} is drawn"))
    };
    let px = gpui::px;

    let title = bounds(cx, "title-row");
    assert_eq!((title.top(), title.size.height), (px(0.), px(40.)));
    let tab = bounds(cx, "tab-0");
    assert_eq!(tab.size.height, px(28.));
    assert_eq!(tab.top(), px(6.));
    assert_eq!(tab.left(), px(320. + 8.));
    let toggle = bounds(cx, "sidebar-toggle");
    assert_eq!(toggle.size, gpui::size(px(28.), px(28.)));
    assert_eq!(toggle.right(), px(320. - 8.));

    // The panel starts right under the title row, 8px in from the window's other edges.
    let panel = bounds(cx, "content-panel");
    assert_eq!(panel.top(), px(40.));
    assert_eq!(panel.left(), px(320.));
    assert_eq!(panel.right(), window.width - px(8.));
    assert_eq!(panel.bottom(), window.height - px(8.));
    // The chat fills the panel inside its hairline: no header row above it.
    let chat = bounds(cx, "chat-view");
    assert_eq!(chat.top(), panel.top() + px(1.));
    assert_eq!(chat.size.height, panel.size.height - px(2.));
    // The right panel's toggle is a 28px button in the panel's top-right corner.
    let surfaces = bounds(cx, "conversation-surfaces");
    assert_eq!(surfaces.size, gpui::size(px(28.), px(28.)));
    assert_eq!(surfaces.top(), chat.top() + px(8.));
    assert_eq!(surfaces.right(), chat.right() - px(8.));
}
