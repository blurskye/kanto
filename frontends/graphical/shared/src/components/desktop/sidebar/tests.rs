use super::*;

fn render(mode: SidebarMode, dashboard: bool) -> String {
    #[component]
    fn Fixture(mode: SidebarMode, dashboard: bool) -> Element {
        let app = use_signal(|| {
            let mut app = AppState::default();
            app.auth.username = Some("alice".into());
            app.machine_name = "studio".into();
            app.ui.sidebar_mode = mode;
            app.ui.bootstrap_loading = false;
            app
        });
        use_context_provider(|| app);
        crate::components::shared::sidebar::provide_account();
        let open = use_signal(|| false);
        rsx! { Sidebar {
            app,
            active_modal: None, projects: vec![],
            selected_chat: 0, selected_project: String::new(), on_new_chat: |_| {},
            on_load_chat: |_| {}, on_open_modal: |_| {},
            dashboard: dashboard.then_some(open),
        } }
    }
    let mut dom = VirtualDom::new_with_props(Fixture, FixtureProps { mode, dashboard });
    dom.rebuild_in_place();
    dioxus::ssr::render(&dom)
}

#[test]
fn sidebar_rows_and_labels_match_the_design() {
    let html = render(SidebarMode::Bots, true);
    for absent in [
        "Skills",
        "Tasks",
        "Workflows",
        "Usage and quota",
        "Account: ",
        "account-settings",
        "account-avatar",
        "Search chat",
    ] {
        assert!(!html.contains(absent), "unexpected sidebar piece: {absent}");
    }
    for label in [
        "New chat",
        "Search",
        "Scheduled",
        "New bot",
        "No bots yet.",
        "New project",
        "Find a project",
    ] {
        assert!(html.contains(label), "missing: {label}");
    }
    assert!(html.contains("aria-label=\"Create bot\""));
    assert!(html.contains("aria-label=\"Create project\""));
    assert!(html.contains("aria-label=\"Search projects\""));
    // The switcher: three text tabs, the open one raised and focusable.
    assert!(html.contains("class=\"sidebar-segments\""));
    assert!(html.contains("sidebar-tab-indicator"));
    for tab in ["Bots", "Projects", "Chats"] {
        assert!(html.contains(&format!("id=\"sidebar-tab-{tab}\"")));
    }
    let bots = html
        .split('>')
        .find(|tag| tag.contains("id=\"sidebar-tab-Bots\""))
        .unwrap()
        .to_owned();
    assert!(
        bots.contains("aria-selected=\"true\"") && bots.contains("tabindex=\"0\""),
        "{bots}"
    );
    // Footer: the machine row, Dashboard and Settings.
    assert!(html.contains("aria-label=\"Machine: studio\""));
    assert!(html.contains("aria-label=\"Dashboard\""));
    assert!(html.contains("aria-label=\"Settings\""));
    assert!(
        !html.contains("need you"),
        "the count stays hidden until the list loads"
    );
    assert!(
        !html.contains("aria-label=\"Offline\""),
        "no always-OK status"
    );
    // The stylesheet never reaches outside the wide sidebar.
    let css = include_str!("sidebar.css");
    assert!(css
        .lines()
        .filter(|line| line.contains('{'))
        .all(|line| line.starts_with(".kanto-app[data-phone=false] .desktop-navigation")
            || line.starts_with("@media (prefers-reduced-motion: reduce) { .kanto-app[data-phone=false] .desktop-navigation ")));
}

#[test]
fn inactive_sidebar_panels_are_inert() {
    let html = render(SidebarMode::Chats, false);
    let panel = |name: &str| {
        html.split('>')
            .find(|tag| tag.contains(&format!("id=\"sidebar-{name}\"")))
            .unwrap_or_default()
            .to_owned()
    };
    assert!(panel("Bots").contains("inert"));
    assert!(panel("Projects").contains("inert"));
    assert!(!panel("Chats").contains("inert"));
    assert!(
        !html.contains("aria-label=\"Dashboard\""),
        "the narrow window has no Dashboard switch"
    );
}

#[test]
fn the_dashboard_count_shows_only_when_something_needs_you() {
    use kanto_contracts::attention::AttentionFeed;
    let empty = AttentionFeed {
        rows: vec![],
        count: 0,
    };
    assert_eq!(
        footer::needs_count(None, 2),
        None,
        "unknown until the list loads"
    );
    assert_eq!(footer::needs_count(Some(&empty), 0), None);
    assert_eq!(
        footer::needs_count(Some(&empty), 2),
        Some(2),
        "bot copies count"
    );
    assert_eq!(
        footer::needs_count(
            Some(&AttentionFeed {
                rows: vec![],
                count: 3
            }),
            1
        ),
        Some(4)
    );
}
