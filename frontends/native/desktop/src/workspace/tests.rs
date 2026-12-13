use super::*;
use gpui::{AppContext, TestAppContext};
use kanto_client::http::HttpConnection;

fn dashboard_workspace(cx: &mut TestAppContext) -> Entity<Workspace> {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    cx.new(|cx| test_workspace(cx))
}

#[gpui::test]
fn back_to_app_preserves_the_selected_chat_and_tab(cx: &mut TestAppContext) {
    let workspace = dashboard_workspace(cx);
    let (view, index, count, settings) = workspace.update(cx, |workspace, cx| {
        workspace.open_chat(23, cx);
        let view = workspace.active_chat().unwrap().clone();
        let index = workspace.active;
        let count = workspace.tabs.len();
        workspace.open_settings_page(Page::Shortcuts, cx);
        (
            view,
            index,
            count,
            workspace.settings.as_ref().unwrap().0.clone(),
        )
    });
    settings.update(cx, |_, cx| cx.emit(SettingsEvent::Close));
    workspace.update(cx, |workspace, _| {
        assert!(workspace.settings.is_none());
        assert_eq!(workspace.active, index);
        assert_eq!(workspace.tabs.len(), count);
        assert_eq!(workspace.active_chat(), Some(&view));
        assert_eq!(
            workspace.current_saved_chat().map(|(_, chat)| chat),
            Some(23)
        );
    });
}

#[gpui::test]
fn sidebar_footer_orders_controls_and_opens_usage(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    cx.run_until_parked();
    let machine = cx.debug_bounds("sidebar-machine").unwrap();
    let dashboard = cx.debug_bounds("sidebar-dashboard").unwrap();
    let usage = cx.debug_bounds("sidebar-usage").unwrap();
    let settings = cx.debug_bounds("sidebar-settings").unwrap();
    assert!(machine.size.width > dashboard.size.width);
    assert!(machine.center().x < dashboard.center().x);
    assert!(dashboard.center().x < usage.center().x);
    assert!(usage.center().x < settings.center().x);
    assert!(cx.debug_bounds("sidebar-dashboard-badge").is_none());

    cx.simulate_click(usage.center(), gpui::Modifiers::default());
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.settings.as_ref().unwrap().0.read(cx).page(),
            Page::Usage
        );
    });
}

#[gpui::test]
fn dashboard_opens_in_the_workspace_strip(cx: &mut TestAppContext) {
    let workspace = dashboard_workspace(cx);
    workspace.update(cx, |workspace, cx| {
        let index = workspace.tabs.len();
        workspace.open_dashboard(cx);
        assert_eq!(workspace.active, index);
        assert_eq!(workspace.tab_title(index, cx), "Dashboard");
        assert!(workspace.dashboard_focused());
        assert!(workspace.active_chat().is_none());
    });
}

#[gpui::test]
fn dashboard_reuses_its_existing_tab(cx: &mut TestAppContext) {
    let workspace = dashboard_workspace(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.open_dashboard(cx);
        let index = workspace.active;
        workspace.push_tab(None, cx);
        let count = workspace.tabs.len();
        workspace.open_dashboard(cx);
        workspace.open_dashboard(cx);
        assert_eq!(workspace.tabs.len(), count);
        assert_eq!(workspace.active, index);
    });
}

#[gpui::test]
fn dashboard_closes_to_its_neighbour(cx: &mut TestAppContext) {
    let workspace = dashboard_workspace(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.open_dashboard(cx);
        let index = workspace.active;
        workspace.push_tab(None, cx);
        let right = workspace.active_chat().unwrap().clone();
        workspace.open_dashboard(cx);
        workspace.close_tab(index, cx);
        assert_eq!(workspace.active_chat(), Some(&right));
        assert!(!workspace
            .tabs
            .iter()
            .any(|tab| matches!(tab, OpenTab::Dashboard { .. })));
        assert!(!workspace
            .closed
            .iter()
            .any(|tab| matches!(tab, OpenTab::Dashboard { .. })));
    });
}

#[gpui::test]
fn switching_back_restores_the_dashboard_view_in_place(cx: &mut TestAppContext) {
    let workspace = dashboard_workspace(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.open_dashboard(cx);
        let index = workspace.active;
        let OpenTab::Dashboard { view, .. } = &workspace.tabs[index] else { panic!("Dashboard tab") };
        let view = view.clone();
        workspace.select_tab(0, cx);
        assert!(!workspace.dashboard_focused());
        workspace.select_tab(index, cx);
        assert!(workspace.dashboard_focused());
        assert!(matches!(&workspace.tabs[index], OpenTab::Dashboard { view: restored, .. } if restored == &view));
    });
}

#[gpui::test]
fn scheduled_opens_as_a_tab_beside_the_chat_tabs(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let workspace = cx.new(|cx| test_workspace(cx));
    let scheduled_of = |workspace: &Workspace, machine: &MachineKey| {
        workspace
            .tabs
            .iter()
            .find_map(|tab| tab.schedules_of(machine))
            .map(|page| page.entity_id())
    };
    let paired = workspace.update(cx, |workspace, cx| {
        workspace.open_machine_chat(session("paired"), 1, cx);
        let paired = workspace.tabs[workspace.active]
            .chat()
            .unwrap()
            .view
            .clone();
        let chats = workspace.tabs.len();
        workspace.open_scheduled(cx);
        assert!(workspace.scheduled_focused());
        assert_eq!(workspace.tabs.len(), chats + 1);
        assert_eq!(workspace.tab_title(workspace.active, cx), "Scheduled");
        assert!(workspace.active_chat().is_none());
        let scheduled = scheduled_of(workspace, &None).unwrap();
        workspace.open_dashboard(cx);
        assert!(workspace.dashboard_focused());
        assert!(!workspace.scheduled_focused());
        // Opening it again shows the same tab.
        workspace.open_scheduled(cx);
        assert_eq!(workspace.tabs.len(), chats + 2);
        assert_eq!(scheduled_of(workspace, &None), Some(scheduled));
        // Each machine has its own.
        workspace.open_scheduled_on(session("paired"), None, cx);
        assert_eq!(workspace.tabs.len(), chats + 3);
        assert_ne!(
            scheduled_of(workspace, &Some("paired".into())),
            Some(scheduled)
        );
        // A closed Scheduled tab comes back as it was.
        workspace.close_tab(workspace.active, cx);
        assert!(scheduled_of(workspace, &Some("paired".into())).is_none());
        workspace.open_scheduled_on(session("paired"), None, cx);
        assert!(workspace.scheduled_focused());
        let page = workspace.tabs[workspace.active]
            .schedules_of(&Some("paired".into()))
            .unwrap()
            .clone();
        page.update(cx, |page, cx| {
            cx.emit(ScheduleEvent::OpenChat(page.session().clone(), 1));
        });
        paired
    });
    workspace.update(cx, |workspace, cx| {
        assert!(!workspace.scheduled_focused());
        assert_eq!(
            workspace.tabs[workspace.active].chat().unwrap().view,
            paired
        );
        workspace.open_scheduled(cx);
        workspace.new_chat(cx);
        assert!(!workspace.scheduled_focused());
        workspace.open_settings_page(Page::Usage, cx);
        assert!(workspace.settings.is_some());
        assert_eq!(
            workspace.chat_session(&paired).machine.as_deref(),
            Some("paired")
        );
    });
}

#[gpui::test]
fn model_shortcut_opens_from_the_composer_after_leader_escape(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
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
        cx.debug_bounds("runtime-panel").is_some(),
        "Ctrl+Shift+M must draw the model search with composer focus"
    );
}

#[gpui::test]
fn agent_shortcut_opens_from_the_composer(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.execute(Command::FocusComposer, window, cx);
    });
    cx.simulate_input("draft");
    cx.simulate_keystrokes("ctrl-shift-a");
    assert!(cx.debug_bounds("runtime-panel").is_some());
}

#[gpui::test]
fn effort_shortcut_opens_from_the_composer(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.execute(Command::FocusComposer, window, cx);
    });
    cx.simulate_input("draft");
    cx.simulate_keystrokes("ctrl-shift-t");
    assert!(cx.debug_bounds("runtime-panel").is_some());
}

#[gpui::test]
fn picker_shortcuts_require_exact_modifiers(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.execute(Command::FocusComposer, window, cx);
    });
    cx.simulate_keystrokes("ctrl-alt-shift-a ctrl-alt-shift-t ctrl-alt-shift-m");
    assert!(cx.debug_bounds("runtime-panel").is_none());
}

#[gpui::test]
fn leader_opens_while_the_palette_is_closing(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_palette(cx);
        let palette = workspace.palette.as_ref().unwrap().0.clone();
        palette.update(cx, |palette, cx| {
            palette.close_with_motion(PaletteEvent::Close, false, cx);
        });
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

#[gpui::test]
fn leader_moves_between_tabs_from_a_clicked_sidebar_row(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    let sidebar = workspace.read_with(cx, |workspace, _| workspace.sidebar.clone());
    sidebar.update(cx, |sidebar, cx| sidebar.show_project_chats(&[7, 8], cx));
    cx.run_until_parked();
    let tabs = workspace.read_with(cx, |workspace, _| workspace.tabs.len());
    let row = cx
        .debug_bounds("sidebar-chat-preview-7")
        .expect("the project's chat is listed");
    cx.simulate_click(row.center(), gpui::Modifiers::default());
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.tabs.len(), tabs + 1);
        assert_eq!(workspace.active, tabs);
        assert_eq!(
            workspace.current_saved_chat().map(|(_, chat)| chat),
            Some(7)
        );
    });
    let clicked = sidebar
        .read_with(cx, |sidebar, _| sidebar.project_row_focus(7))
        .expect("the row has a focus handle");
    assert!(
        cx.update(|window, _| clicked.is_focused(window)),
        "the clicked row holds focus"
    );
    let (clicked, strong) = (clicked.downgrade(), clicked);
    drop(strong);

    // A refresh rebuilds the row: it stays listed and selected, under a new focus handle, so
    // the focused handle is no longer in the window. No other frame comes between it and the
    // keys, as in the idle app.
    sidebar.update(cx, |sidebar, cx| sidebar.rebuild_project_row(7, cx));
    let rebuilt = sidebar
        .read_with(cx, |sidebar, _| sidebar.project_row_focus(7))
        .expect("the row is still listed");
    assert_ne!(rebuilt, clicked);
    assert!(
        cx.update(|window, cx| workspace.read(cx).focus.contains_focused(window, cx)),
        "the workspace takes focus back from the row that went away"
    );

    cx.simulate_keystrokes("ctrl-space h");
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.leader);
        assert_eq!(
            workspace.active,
            tabs - 1,
            "Ctrl+Space then H goes to the previous tab"
        );
    });
    cx.simulate_keystrokes("ctrl-space w");
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.tabs.len(), tabs, "Ctrl+Space then W closes it");
        assert_eq!(
            workspace.current_saved_chat().map(|(_, chat)| chat),
            Some(7)
        );
    });
}

#[gpui::test]
fn leader_works_while_the_clicked_sidebar_row_keeps_focus(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    let sidebar = workspace.read_with(cx, |workspace, _| workspace.sidebar.clone());
    sidebar.update(cx, |sidebar, cx| sidebar.show_project_chats(&[7, 8], cx));
    cx.run_until_parked();
    let tabs = workspace.read_with(cx, |workspace, _| workspace.tabs.len());
    let row = cx
        .debug_bounds("sidebar-chat-preview-7")
        .expect("the project's chat is listed");
    cx.simulate_click(row.center(), gpui::Modifiers::default());
    let clicked = sidebar
        .read_with(cx, |sidebar, _| sidebar.project_row_focus(7))
        .expect("the row has a focus handle");
    assert!(cx.update(|window, _| clicked.is_focused(window)));
    cx.simulate_keystrokes("ctrl-space h");
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(
            workspace.active,
            tabs - 1,
            "Ctrl+Space then H goes to the previous tab"
        );
    });
}

#[gpui::test]
fn leader_survives_ctrl_let_go_before_space_on_a_clicked_sidebar_row(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    // The app's own keymaps, as main binds them.
    cx.update(|cx| {
        cx.bind_keys(crate::composer::input::key_bindings());
        cx.bind_keys(crate::editor::input::key_bindings());
    });
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    let sidebar = workspace.read_with(cx, |workspace, _| workspace.sidebar.clone());
    sidebar.update(cx, |sidebar, cx| sidebar.show_project_chats(&[7, 8], cx));
    cx.run_until_parked();
    let tabs = workspace.read_with(cx, |workspace, _| workspace.tabs.len());
    let row = cx
        .debug_bounds("sidebar-chat-preview-7")
        .expect("the project's chat is listed");
    cx.simulate_click(row.center(), gpui::Modifiers::default());
    let clicked = sidebar
        .read_with(cx, |sidebar, _| sidebar.project_row_focus(7))
        .expect("the row has a focus handle");
    assert!(
        cx.update(|window, _| clicked.is_focused(window)),
        "the click focuses the row"
    );
    // xdotool, and many people, let go of Ctrl before Space. GPUI clicks the focused row on an
    // unmodified Space key-up, which reopened the chat and closed the leader.
    let leader_keys = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_keystrokes("ctrl-space");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("space").unwrap(),
        });
        cx.run_until_parked();
    };
    leader_keys(&mut *cx);
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.leader, "the leader stays open")
    });
    assert!(
        cx.debug_bounds("leader-menu").is_some(),
        "the leader menu is drawn"
    );
    cx.simulate_keystrokes("h");
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.leader);
        assert_eq!(
            workspace.active,
            tabs - 1,
            "Ctrl+Space then H goes to the previous tab"
        );
    });
    leader_keys(&mut *cx);
    workspace.read_with(cx, |workspace, _| assert!(workspace.leader));
    cx.simulate_keystrokes("w");
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.tabs.len(), tabs, "Ctrl+Space then W closes it");
        assert_eq!(
            workspace.current_saved_chat().map(|(_, chat)| chat),
            Some(7)
        );
    });
}

#[gpui::test]
fn leader_then_i_opens_add_project(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-space");
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("space").unwrap(),
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| assert!(workspace.leader));
    cx.simulate_keystrokes("i");
    cx.run_until_parked();
    let sidebar = workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.leader);
        workspace.sidebar.clone()
    });
    assert!(
        sidebar.read_with(cx, |sidebar, _| sidebar.has_dialog()),
        "Ctrl+Space then I opens the Add project dialog"
    );
}

#[gpui::test]
fn escape_reaches_settings_while_focus_sits_outside_it(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    workspace.update(cx, |workspace, cx| {
        workspace.open_settings_page(Page::Shortcuts, cx)
    });
    cx.run_until_parked();
    let settings = workspace.read_with(cx, |workspace, _| {
        workspace.settings.as_ref().unwrap().0.clone()
    });
    // Focus on the workspace itself, outside Settings: Settings' own Escape never sees the key.
    workspace.update_in(cx, |workspace, window, _| window.focus(&workspace.focus));
    cx.simulate_keystrokes("escape");
    let closed = workspace.read_with(cx, |workspace, _| workspace.settings.is_none());
    assert!(
        closed || settings.read_with(cx, |settings, _| settings.is_leaving()),
        "Escape goes on to Settings, which closes or asks about unsaved changes"
    );
}

fn test_workspace(cx: &mut Context<Workspace>) -> Workspace {
    let local = session("local");
    Workspace::new(local.clone(), local, || Some(Vec::new()), None, cx)
}

fn session(machine: &str) -> Session {
    Session {
        machine: (machine != "local").then(|| machine.to_owned()),
        runtime_id: "shared-runtime".into(),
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
    let workspace = cx.new(|cx| test_workspace(cx));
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
        assert!(workspace.session.machine.is_none());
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
                .machine
                .as_deref(),
            Some("paired")
        );
    });
}

#[gpui::test]
fn one_title_row_then_the_inset_panel_with_no_header_row(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (_, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    cx.run_until_parked();
    let window = cx.update(|window, _| window.viewport_size());
    let bounds = |cx: &mut gpui::VisualTestContext, name: &'static str| {
        cx.debug_bounds(name)
            .unwrap_or_else(|| panic!("{name} is drawn"))
    };
    let px = gpui::px;

    // The 47px title row, its tabs floating on the chrome: 33px tall, centred under the 1px
    // top padding, 220px wide while there is room, 18px after the brand.
    let title = bounds(cx, "title-row");
    assert_eq!((title.top(), title.size.height), (px(0.), px(47.)));
    let tab = bounds(cx, "tab-0");
    assert_eq!(tab.size.height, px(33.));
    assert!(
        (7. ..=8.).contains(&f32::from(tab.top())),
        "tab top {:?}",
        tab.top()
    );
    assert_eq!(tab.left(), px(320. + 18.));
    assert_eq!(tab.size.width, px(220.));
    let toggle = bounds(cx, "sidebar-toggle");
    assert_eq!(toggle.size, gpui::size(px(28.), px(28.)));
    assert_eq!(toggle.right(), px(320. - 8.));

    // The panel starts right under the title row, 8px in from the window's other edges.
    let panel = bounds(cx, "content-panel");
    assert_eq!(panel.top(), px(47.));
    assert_eq!(panel.left(), px(328.));
    assert_eq!(panel.right(), window.width - px(8.));
    assert_eq!(panel.bottom(), window.height - px(8.));
    // The unframed row holds the chat and any open tool surface.
    let chat = bounds(cx, "chat-view");
    assert_eq!(chat, panel);
    assert_eq!(bounds(cx, "chat-surface"), chat);
    // The right panel's toggle is a 28px button in the panel's top-right corner.
    let surfaces = bounds(cx, "conversation-surfaces");
    assert_eq!(surfaces.size, gpui::size(px(28.), px(28.)));
    assert_eq!(surfaces.top(), chat.top() + px(8.));
    assert_eq!(surfaces.right(), chat.right() - px(8.));
}

#[test]
fn a_dragged_tab_takes_the_drop_targets_place_and_the_active_tab_follows() {
    // Tabs a b c d; b (1) dropped on d (3) gives a c d b.
    assert_eq!(moved_index(1, 1, 3), 3);
    assert_eq!(moved_index(2, 1, 3), 1);
    assert_eq!(moved_index(3, 1, 3), 2);
    assert_eq!(moved_index(0, 1, 3), 0);
    // d (3) dropped on a (0) gives d a b c.
    assert_eq!(moved_index(3, 3, 0), 0);
    assert_eq!(moved_index(0, 3, 0), 1);
    assert_eq!(moved_index(2, 3, 0), 3);
}

#[gpui::test]
fn moving_a_tab_keeps_the_same_tab_active(cx: &mut TestAppContext) {
    let workspace = dashboard_workspace(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.open_chat(23, cx);
        workspace.open_chat(24, cx);
        let active = workspace.tabs[workspace.active].key();
        let last = workspace.tabs.len() - 1;
        workspace.move_tab(last, 0, cx);
        assert_eq!(workspace.tabs[workspace.active].key(), active);
        assert_eq!(workspace.tabs[0].key(), active);
        // A drop on itself or past the end changes nothing.
        workspace.move_tab(0, 0, cx);
        workspace.move_tab(0, 99, cx);
        assert_eq!(workspace.tabs[0].key(), active);
    });
}

/// The keys of the open tabs, in order.
fn tab_keys(workspace: &Workspace) -> Vec<gpui::EntityId> {
    workspace.tabs.iter().map(OpenTab::key).collect()
}

#[gpui::test]
fn pinned_tabs_stay_at_the_start_and_unpinning_puts_a_tab_just_after_them(cx: &mut TestAppContext) {
    let workspace = dashboard_workspace(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.open_chat(23, cx);
        workspace.open_chat(24, cx);
        workspace.open_dashboard(cx);
        // New chat, 23, 24, Dashboard.
        let [new, a, b, dash] = tab_keys(workspace)[..] else {
            panic!("four tabs")
        };
        let shown = workspace.tabs[workspace.active].key();
        workspace.toggle_pin(2, cx);
        assert_eq!(tab_keys(workspace), [b, new, a, dash]);
        workspace.toggle_pin(3, cx);
        assert_eq!(tab_keys(workspace), [b, dash, new, a]);
        assert_eq!(workspace.pinned_count(), 2);
        assert_eq!(workspace.tabs[workspace.active].key(), shown);
        // A tab dragged onto a pinned one stops after them; a pinned one stays among them.
        workspace.move_tab(3, 0, cx);
        assert_eq!(tab_keys(workspace), [b, dash, a, new]);
        workspace.move_tab(0, 3, cx);
        assert_eq!(tab_keys(workspace), [dash, b, a, new]);
        workspace.toggle_pin(0, cx);
        assert_eq!(tab_keys(workspace), [b, dash, a, new]);
        assert_eq!(workspace.pinned_count(), 1);
        assert_eq!(workspace.tabs[workspace.active].key(), shown);
    });
}

#[gpui::test]
fn the_tab_menu_offers_what_each_tab_can_do(cx: &mut TestAppContext) {
    let workspace = dashboard_workspace(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.open_chat(23, cx);
        workspace.open_chat(24, cx);
        let labels: Vec<_> = workspace
            .tab_menu_rows(1)
            .iter()
            .map(|(action, _)| action.label())
            .collect();
        assert_eq!(
            labels,
            [
                "New tab to the right",
                "Duplicate",
                "Pin",
                "Close",
                "Close other tabs",
                "Close tabs to the right",
                "Reopen closed tab",
            ]
        );
        let enabled = |workspace: &Workspace, index: usize, action: TabAction| {
            workspace
                .tab_menu_rows(index)
                .into_iter()
                .find(|(row, _)| *row == action)
                .unwrap_or_else(|| panic!("{action:?} is in the menu"))
                .1
        };
        // A chat not sent yet has nothing to show twice; nothing has been closed yet.
        assert!(!enabled(workspace, 0, TabAction::Duplicate));
        assert!(enabled(workspace, 1, TabAction::Duplicate));
        assert!(!enabled(workspace, 1, TabAction::Reopen));
        assert!(enabled(workspace, 1, TabAction::CloseRight));
        assert!(!enabled(workspace, 2, TabAction::CloseRight));
        assert!(enabled(workspace, 2, TabAction::CloseOthers));
        // Pinned tabs are neither "other" nor "to the right".
        workspace.toggle_pin(2, cx);
        workspace.toggle_pin(2, cx);
        assert!(enabled(workspace, 0, TabAction::Unpin));
        assert!(enabled(workspace, 0, TabAction::CloseRight));
        assert!(!enabled(workspace, 2, TabAction::CloseOthers));
        workspace.open_dashboard(cx);
        assert!(!enabled(workspace, workspace.active, TabAction::Duplicate));
    });
}

#[gpui::test]
fn closing_other_tabs_keeps_the_pinned_ones_and_reopen_puts_each_back_in_place(
    cx: &mut TestAppContext,
) {
    let workspace = dashboard_workspace(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.open_chat(23, cx);
        workspace.open_chat(24, cx);
        workspace.open_chat(25, cx);
        workspace.toggle_pin(3, cx);
        let [pin, new, a, b] = tab_keys(workspace)[..] else {
            panic!("four tabs")
        };
        workspace.close_other_tabs(2, true, cx);
        assert_eq!(tab_keys(workspace), [pin, new, a]);
        assert_eq!(workspace.tabs[workspace.active].key(), a);
        workspace.reopen_closed_tab(cx);
        assert_eq!(tab_keys(workspace), [pin, new, a, b]);
        assert_eq!(workspace.tabs[workspace.active].key(), b);
        // The empty new chat isn't kept, so only 24 comes back.
        workspace.close_other_tabs(2, false, cx);
        assert_eq!(tab_keys(workspace), [pin, a]);
        assert!(workspace.can_reopen());
        workspace.reopen_closed_tab(cx);
        assert_eq!(tab_keys(workspace), [pin, a, b]);
        assert!(!workspace.can_reopen());
        workspace.reopen_closed_tab(cx);
        assert_eq!(tab_keys(workspace), [pin, a, b]);
        // A closed pinned tab comes back pinned, where it stood.
        workspace.close_tab(0, cx);
        assert_eq!(tab_keys(workspace), [a, b]);
        workspace.reopen_closed_tab(cx);
        assert_eq!(tab_keys(workspace), [pin, a, b]);
        assert_eq!(workspace.pinned_count(), 1);
        // Opened again from the sidebar, a closed pinned tab goes back among the pinned ones.
        workspace.close_tab(0, cx);
        workspace.open_chat(25, cx);
        assert_eq!(tab_keys(workspace), [pin, a, b]);
    });
}

#[gpui::test]
fn a_closed_dashboard_reopens_where_it_stood(cx: &mut TestAppContext) {
    let workspace = dashboard_workspace(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.open_dashboard(cx);
        workspace.open_chat(23, cx);
        workspace.close_tab(1, cx);
        assert!(!workspace.dashboard_focused());
        assert!(workspace.can_reopen());
        workspace.reopen_closed_tab(cx);
        assert_eq!(workspace.active, 1);
        assert!(workspace.dashboard_focused());
        assert!(!workspace.can_reopen());
    });
}

#[gpui::test]
fn duplicate_and_new_tab_to_the_right_open_beside_the_tab(cx: &mut TestAppContext) {
    let workspace = dashboard_workspace(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.open_chat(23, cx);
        workspace.open_chat(24, cx);
        let [new, a, b] = tab_keys(workspace)[..] else {
            panic!("three tabs")
        };
        workspace.duplicate_tab(1, cx);
        assert_eq!(workspace.tabs.len(), 4);
        assert_eq!(workspace.active, 2);
        let copy = workspace.tabs[2].key();
        assert_ne!(copy, a);
        assert_eq!(
            workspace.tabs[2].chat().and_then(|tab| tab.chat_id),
            Some(23)
        );
        assert_eq!(tab_keys(workspace), [new, a, copy, b]);
        // A chat not sent yet isn't duplicated.
        workspace.duplicate_tab(0, cx);
        assert_eq!(workspace.tabs.len(), 4);
        workspace.new_tab_right(0, cx);
        assert_eq!(workspace.active, 1);
        assert_eq!(workspace.tabs[1].chat().map(|tab| tab.chat_id), Some(None));
        // Right of a pinned tab, the new tab goes after the pinned ones, unpinned.
        workspace.toggle_pin(4, cx);
        workspace.toggle_pin(4, cx);
        workspace.new_tab_right(0, cx);
        assert_eq!(workspace.pinned_count(), 2);
        assert_eq!(workspace.active, 2);
    });
}

#[gpui::test]
fn right_click_opens_the_tab_menu_and_pin_shrinks_the_tab_to_its_icon(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    workspace.update(cx, |workspace, cx| workspace.open_chat(23, cx));
    cx.run_until_parked();
    let chat = workspace.read_with(cx, |workspace, _| workspace.tabs[1].key());
    let tab = cx.debug_bounds("tab-1").expect("the chat's tab is drawn");
    cx.simulate_mouse_down(
        tab.center(),
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );
    cx.run_until_parked();
    let menu = cx.debug_bounds("tab-menu").expect("the tab menu opens");
    assert_eq!(menu.size.width, gpui::px(240.));
    assert_eq!(
        cx.debug_bounds("tab-menu-0").unwrap().size.height,
        gpui::px(30.)
    );
    // A menu opened with the mouse has no row lit.
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(
            workspace.tab_menu.as_ref().map(|menu| menu.highlight),
            Some(None)
        );
    });
    let pin = cx.debug_bounds("tab-menu-2").expect("Pin is the third row");
    cx.simulate_click(pin.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.tab_menu.is_none());
        assert_eq!(workspace.tabs[0].key(), chat);
        assert_eq!(workspace.pinned_count(), 1);
    });
    let pinned = cx.debug_bounds("tab-0").expect("the pinned tab is drawn");
    assert_eq!(pinned.size, gpui::size(gpui::px(40.), gpui::px(33.)));
    assert!(
        cx.debug_bounds("tab-close-0").is_none(),
        "a pinned tab has no ×"
    );
    assert!(cx.debug_bounds("tab-close-1").is_some());

    // With focus on the workspace, Shift+F10 opens the shown tab's menu with its first row lit;
    // Down moves on and Escape closes it.
    workspace.update_in(cx, |workspace, window, _| window.focus(&workspace.focus));
    cx.simulate_keystrokes("shift-f10");
    workspace.read_with(cx, |workspace, _| {
        let menu = workspace
            .tab_menu
            .as_ref()
            .expect("Shift+F10 opens the menu");
        assert_eq!(menu.highlight, Some(0));
    });
    cx.simulate_keystrokes("down");
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.tab_menu.as_ref().unwrap().highlight, Some(1));
    });
    cx.simulate_keystrokes("escape");
    workspace.read_with(cx, |workspace, _| assert!(workspace.tab_menu.is_none()));
}

#[test]
fn the_selected_tab_has_brave_level_contrast_in_both_themes() {
    let rgb = |color: gpui::Hsla| {
        let color = gpui::Rgba::from(color);
        let byte = |channel: f32| (channel * 255.).round() as u32;
        (
            byte(color.r) << 16 | byte(color.g) << 8 | byte(color.b),
            (color.a * 100.).round(),
        )
    };
    let dark = tab_ink(Theme::dark());
    assert_eq!(rgb(dark.fill), (0x333336, 100.));
    assert_eq!(rgb(dark.ring), (0xffffff, 18.));
    assert_eq!(rgb(dark.idle_text), (0x8f8f93, 100.));
    assert_eq!(
        (dark.shadow.offset.y, dark.shadow.blur_radius),
        (gpui::px(1.), gpui::px(2.))
    );
    assert_eq!(rgb(dark.shadow.color), (0, 35.));
    let light = tab_ink(Theme::light());
    assert_eq!(rgb(light.fill), (0xffffff, 100.));
    assert_eq!(rgb(light.ring), (0, 16.));
    assert_eq!(rgb(light.idle_text), (0x6a6a6a, 100.));
    assert_eq!(
        (light.shadow.offset.y, light.shadow.blur_radius),
        (gpui::px(1.), gpui::px(3.))
    );
    assert_eq!(rgb(light.shadow.color), (0, 14.));
}

#[test]
fn a_tab_is_revealed_24px_inside_the_row_and_never_past_its_ends() {
    let bounds = |left: f32, width: f32| {
        gpui::Bounds::new(
            gpui::point(gpui::px(left), gpui::px(0.)),
            gpui::size(gpui::px(width), gpui::px(33.)),
        )
    };
    let row = bounds(100., 600.);
    // In view already: no move.
    assert_eq!(reveal_offset(row, bounds(300., 120.), -50., 1000.), -50.);
    // Past the right edge: it stops 24px inside it.
    assert_eq!(reveal_offset(row, bounds(650., 120.), -50., 1000.), -144.);
    // Past the left edge: 24px inside that one.
    assert_eq!(reveal_offset(row, bounds(60., 120.), -200., 1000.), -136.);
    // Never before the start or past the end.
    assert_eq!(reveal_offset(row, bounds(90., 120.), -5., 1000.), 0.);
    assert_eq!(reveal_offset(row, bounds(900., 120.), -950., 1000.), -1000.);
}

/// Draws the window until the tab row stops moving: the active tab's reveal takes a frame or two.
fn settle(cx: &mut gpui::VisualTestContext) {
    for _ in 0..4 {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
}

#[gpui::test]
fn crowded_tabs_keep_120px_and_the_row_scrolls_with_the_active_tab_in_view(
    cx: &mut TestAppContext,
) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    workspace.update(cx, |workspace, cx| {
        for chat in 1..=40 {
            workspace.open_chat(chat, cx);
        }
        workspace.toggle_pin(1, cx);
    });
    settle(cx);
    let px = gpui::px;
    // Shrunk to the readable minimum, pinned tabs staying 40px, and the row overflows.
    assert_eq!(cx.debug_bounds("tab-0").unwrap().size.width, px(40.));
    assert_eq!(cx.debug_bounds("tab-5").unwrap().size.width, px(120.));
    let (row, max, offset) = workspace.read_with(cx, |workspace, _| {
        (
            workspace.tab_scroll.bounds(),
            workspace.tab_scroll.max_offset().width,
            workspace.tab_scroll.offset().x,
        )
    });
    assert!(max > px(0.), "40 tabs overflow the row");
    // The last opened tab is shown (the row ends there, so it can't stop 24px inside the edge);
    // the start is scrolled away and faded.
    let last = cx.debug_bounds("tab-40").expect("the active tab is drawn");
    assert!(last.right() <= row.right(), "{last:?} in {row:?}");
    assert_eq!(offset, -max);
    assert!(last.left() >= row.left());
    assert!(offset < px(0.));
    assert!(cx.debug_bounds("tab-fade-left").is_some());
    assert!(cx.debug_bounds("tab-fade-right").is_none());
    // + stays outside the scrolling row.
    let new = cx.debug_bounds("chat-tab-new").unwrap();
    assert!(new.left() >= row.right());

    // Selecting the first tab brings the row back to its start.
    workspace.update(cx, |workspace, cx| workspace.select_tab(0, cx));
    settle(cx);
    let first = cx.debug_bounds("tab-0").unwrap();
    assert!(first.left() >= row.left(), "{first:?} in {row:?}");
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.tab_scroll.offset().x),
        px(0.)
    );
    assert!(cx.debug_bounds("tab-fade-left").is_none());
    assert!(cx.debug_bounds("tab-fade-right").is_some());

    // A vertical wheel over the row scrolls it sideways.
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: row.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-150.))),
        modifiers: gpui::Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
    });
    cx.run_until_parked();
    let scrolled = workspace.read_with(cx, |workspace, _| workspace.tab_scroll.offset());
    assert_eq!(scrolled.x, px(-150.));
    assert_eq!(scrolled.y, px(0.));
}

/// The tab strip in a window with four tabs, the last one pinned: Dashboard, New chat, 23, 24.
fn tab_strip_window(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut gpui::VisualTestContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let (workspace, cx) = cx.add_window_view(|_, cx| test_workspace(cx));
    workspace.update(cx, |workspace, cx| {
        workspace.open_chat(23, cx);
        workspace.open_chat(24, cx);
        workspace.open_dashboard(cx);
        let last = workspace.tabs.len() - 1;
        workspace.toggle_pin(last, cx);
        workspace.select_tab(1, cx);
    });
    // Let the opening tabs grow to their width.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    (workspace, cx)
}

fn hold(cx: &mut gpui::VisualTestContext, at: gpui::Point<gpui::Pixels>) {
    cx.simulate_mouse_move(at, gpui::MouseButton::Left, gpui::Modifiers::default());
}

fn nudge(at: gpui::Point<gpui::Pixels>, x: f32) -> gpui::Point<gpui::Pixels> {
    gpui::point(at.x + px(x), at.y)
}

#[gpui::test]
fn a_tab_lifts_after_four_pixels_and_a_click_still_selects(cx: &mut TestAppContext) {
    let (workspace, cx) = tab_strip_window(cx);
    let third = cx.debug_bounds("tab-2").expect("drawn");
    // 3px is a click: it selects the tab and nothing lifts.
    cx.simulate_mouse_down(
        third.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    hold(cx, nudge(third.center(), 3.));
    assert!(!workspace.read_with(cx, |workspace, _| workspace.tab_lifted()));
    cx.simulate_mouse_up(
        nudge(third.center(), 3.),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    workspace.read_with(cx, |workspace, _| assert_eq!(workspace.active, 2));

    // 6px lifts it; let go in its own slot and it settles back, selecting nothing.
    let second = cx.debug_bounds("tab-1").expect("drawn");
    let keys = workspace.read_with(cx, |workspace, _| tab_keys(workspace));
    cx.simulate_mouse_down(
        second.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    hold(cx, nudge(second.center(), 6.));
    assert!(workspace.read_with(cx, |workspace, _| workspace.tab_lifted()));
    let lifted = cx.debug_bounds("tab-1").expect("still drawn");
    assert_eq!(lifted.left(), second.left() + px(6.));
    cx.simulate_mouse_up(
        nudge(second.center(), 6.),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.tab_drag.is_none());
        assert_eq!(workspace.active, 2);
        assert_eq!(tab_keys(workspace), keys);
    });
}

#[gpui::test]
fn a_dragged_tab_slides_past_the_others_but_not_into_the_pinned(cx: &mut TestAppContext) {
    let (workspace, cx) = tab_strip_window(cx);
    let [dash, new, a, b] = workspace.read_with(cx, |workspace, _| tab_keys(workspace))[..] else {
        panic!("four tabs")
    };
    let last = cx.debug_bounds("tab-3").expect("drawn");
    let first = cx.debug_bounds("tab-0").expect("drawn");
    cx.simulate_mouse_down(
        last.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    hold(cx, nudge(last.center(), -6.));
    // Far past the pinned tab: it stops after it, and the tabs it passed step right.
    let end = gpui::point(first.left() - px(40.), last.center().y);
    hold(cx, end);
    cx.run_until_parked();
    let moved = cx.debug_bounds("tab-3").expect("drawn");
    assert!(
        moved.left() >= first.right(),
        "the lifted tab stays after the pinned one"
    );
    workspace.read_with(cx, |workspace, _| {
        let (to, steps) = workspace.tab_drag_targets().expect("lifted");
        assert_eq!(to, 1);
        let width = f32::from(last.size.width);
        assert_eq!(steps[0], 0.);
        assert!(steps[1] >= width && steps[2] >= width, "{steps:?}");
    });
    cx.simulate_mouse_up(end, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.tab_drag.is_none());
        assert_eq!(tab_keys(workspace), [dash, b, new, a]);
        // The same tab stays selected.
        assert_eq!(workspace.tabs[workspace.active].key(), new);
    });

    // The pinned tab stays among the pinned.
    let pinned = cx.debug_bounds("tab-0").expect("drawn");
    cx.simulate_mouse_down(
        pinned.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    hold(cx, nudge(pinned.center(), 6.));
    hold(cx, nudge(pinned.center(), 400.));
    workspace.read_with(cx, |workspace, _| {
        let (to, steps) = workspace.tab_drag_targets().expect("lifted");
        assert_eq!(to, 0);
        assert!(steps.iter().all(|step| *step == 0.));
    });
    cx.simulate_mouse_up(
        nudge(pinned.center(), 400.),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(tab_keys(workspace), [dash, b, new, a]);
    });
}

#[gpui::test]
fn the_close_button_never_drags_and_escape_springs_a_tab_back(cx: &mut TestAppContext) {
    let (workspace, cx) = tab_strip_window(cx);
    let keys = workspace.read_with(cx, |workspace, _| tab_keys(workspace));
    let close = cx
        .debug_bounds("tab-close-1")
        .expect("the active tab shows ×");
    cx.simulate_mouse_down(
        close.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    hold(cx, nudge(close.center(), 40.));
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.tab_drag.is_none());
        assert!(!workspace.tab_lifted());
    });
    cx.simulate_mouse_up(
        nudge(close.center(), 40.),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    assert_eq!(
        workspace.read_with(cx, |workspace, _| tab_keys(workspace)),
        keys
    );

    let tab = cx.debug_bounds("tab-1").expect("drawn");
    cx.simulate_mouse_down(
        tab.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    hold(cx, nudge(tab.center(), 6.));
    hold(cx, nudge(tab.center(), 300.));
    cx.simulate_keystrokes("escape");
    cx.simulate_mouse_up(
        nudge(tab.center(), 300.),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.tab_drag.is_none());
        assert_eq!(tab_keys(workspace), keys);
    });
}
