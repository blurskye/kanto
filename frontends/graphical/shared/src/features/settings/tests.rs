//! Owner fixtures use no canonical files, providers or apps.
use super::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[test]
fn inventory_has_distinct_titles_slugs_and_groups() {
    let tabs: Vec<_> = SettingsTab::all().collect();
    assert_eq!(tabs.len(), 27);
    assert_eq!(
        tabs.iter()
            .map(|t| t.title())
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        27
    );
    assert_eq!(
        tabs.iter()
            .map(|t| t.slug())
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        27
    );
    assert_eq!(
        GROUPS.iter().map(|g| g.title).collect::<Vec<_>>(),
        [
            "You",
            "AI & usage",
            "Tools & integrations",
            "Machine & security",
            "Data & maintenance"
        ]
    );
    assert_eq!(
        GROUPS
            .iter()
            .map(|g| g.destinations.len())
            .collect::<Vec<_>>(),
        [4, 7, 8, 4, 4]
    );
    assert_eq!(
        tabs.iter().map(|t| t.title()).collect::<Vec<_>>(),
        [
            "General",
            "Appearance",
            "Notifications",
            "Keyboard shortcuts",
            "Quota & usage",
            "Providers & accounts",
            "Pools & models",
            "Model overrides",
            "Agents",
            "Context & memory",
            "Media & voice",
            "Tools & permissions",
            "Editor & terminal",
            "Browser",
            "Extensions & MCP",
            "Skills",
            "Connectors",
            "Hooks",
            "Schedules",
            "Connected machines",
            "Access & devices",
            "Secrets",
            "Network & proxies",
            "Storage & data",
            "Import & export",
            "Diagnostics",
            "About & updates",
        ]
    );
}
fn nav_fixture((query, _platform): (String, AppPlatform)) -> Element {
    rsx! { SettingsNavList { query, selected: Some(SettingsTab::Providers), on_select: |_| {} } }
}
fn render_nav(query: &str, platform: AppPlatform) -> String {
    let mut dom = VirtualDom::new_with_props(nav_fixture, (query.to_owned(), platform));
    dom.rebuild_in_place();
    dioxus::ssr::render(&dom)
}
#[test]
fn ssr_inventory_has_every_destination_once_without_logout() {
    for platform in [AppPlatform::Web, AppPlatform::Desktop, AppPlatform::Mobile] {
        let html = render_nav("", platform);
        for tab in SettingsTab::all() {
            assert_eq!(
                html.matches(&format!("id=\"settings-destination-{}\"", tab.slug()))
                    .count(),
                1,
                "{html}"
            );
        }
        assert_eq!(html.matches("aria-current=\"page\"").count(), 1);
        assert!(html.contains(">Skills<") && !html.contains("Log out"));
        assert!(!html.contains("Dashboard") && !html.contains("Connections</span>"));
    }
}
#[test]
fn search_indexes_control_terms_all_words_and_real_destinations() {
    for (query, tab) in [
        ("quiet HOURS", SettingsTab::Notifications),
        ("expiry consumer", SettingsTab::Secrets),
        ("alias routing", SettingsTab::PoolsModels),
        ("discord bot", SettingsTab::Connectors),
        ("filter timeout", SettingsTab::Hooks),
        ("first token", SettingsTab::QuotaUsage),
        ("custom instructions", SettingsTab::Agents),
        ("retention cleanup", SettingsTab::Storage),
    ] {
        let html = render_nav(query, AppPlatform::Desktop);
        assert!(
            html.contains(&format!("id=\"settings-destination-{}\"", tab.slug())),
            "{query}: {html}"
        );
        assert!(catalog::matches(query, tab.metadata()));
    }
    let html = render_nav("unmatched-📄", AppPlatform::Mobile);
    assert!(html.contains("No settings match"));
    assert!(!html.contains("settings-release-nav-row"));
    assert!(crate::features::settings_controls::settings_match(
        "日本語",
        "日本語 設定"
    ));
    assert!(crate::features::settings_controls::settings_match(
        "ÖVER",
        "över inställning"
    ));
}
#[test]
fn phone_sections_parse_their_slugs_and_old_names_are_gone() {
    for tab in SettingsTab::all() {
        assert_eq!(SettingsTab::parse(tab.slug()), Some(tab));
        let nav = Navigation::new(tab.slug(), true);
        assert!(!nav.unknown_route && nav.visited == [tab]);
    }
    for slug in ["interface", "personalization", "connections", "not-a-route"] {
        assert_eq!(SettingsTab::parse(slug), None, "{slug}");
    }
    // A desktop page link opens the phone section that holds it.
    assert_eq!(SettingsTab::parse("general"), Some(SettingsTab::App));
    assert_eq!(SettingsTab::parse("chat"), Some(SettingsTab::App));
    assert_eq!(SettingsTab::parse("models"), Some(SettingsTab::PoolsModels));
    assert_eq!(SettingsTab::parse(""), Some(SettingsTab::App));
    let unknown = Navigation::new("not-a-route", true);
    assert!(unknown.unknown_route && unknown.visited.is_empty());
}
#[test]
fn desktop_catalog_has_twenty_three_pages_in_four_groups_and_data() {
    use catalog::{DesktopPage, DESKTOP_GROUPS};
    let pages: Vec<_> = DesktopPage::all().collect();
    assert_eq!(pages.len(), 23);
    assert_eq!(
        DESKTOP_GROUPS.iter().map(|g| g.label).collect::<Vec<_>>(),
        ["App", "AI", "Tools", "Machine", "Data & updates"]
    );
    assert_eq!(
        pages.iter().map(|p| p.slug()).collect::<Vec<_>>(),
        [
            "general",
            "chat",
            "appearance",
            "notifications",
            "shortcuts",
            "providers",
            "models",
            "agents",
            "bots",
            "memory",
            "media",
            "usage",
            "tools",
            "extensions",
            "skills",
            "hooks",
            "editor-terminal",
            "browser",
            "machines",
            "projects",
            "secrets",
            "network",
            "data",
        ]
    );
    for page in pages {
        assert_eq!(DesktopPage::parse(page.slug()), Some(page));
        // App pages use this device; every other page follows the chosen machine.
        let app = [
            "general",
            "chat",
            "appearance",
            "notifications",
            "shortcuts",
        ];
        assert_eq!(page.entry().machine, !app.contains(&page.slug()));
    }
    assert_eq!(DesktopPage::parse(""), Some(DesktopPage::General));
    assert_eq!(DesktopPage::parse("quota-usage"), Some(DesktopPage::Usage));
    assert_eq!(DesktopPage::parse("schedules"), None);
    assert_eq!(DesktopPage::parse("interface"), None);
}
#[test]
fn desktop_search_finds_rows_by_the_title_shown() {
    use catalog::{row_hits, DesktopPage};
    for (query, title, page) in [
        ("your name", "Your name", DesktopPage::General),
        ("Send with", "Send with", DesktopPage::Chat),
        ("composer motion", "Composer motion", DesktopPage::Chat),
    ] {
        let hits = row_hits(query);
        assert!(
            hits.iter()
                .any(|row| row.title == title && row.page == page),
            "{query}"
        );
    }
    assert!(row_hits("").is_empty() && row_hits("zz-no-such-row").is_empty());
}
#[test]
fn wide_routes_open_a_pool_as_its_own_page() {
    use catalog::DesktopPage;
    let mut nav = Navigation::new("", false);
    nav.route("models", true, false, Some("pool-7".into()));
    assert_eq!(nav.page, DesktopPage::Models);
    assert_eq!(nav.item.as_deref(), Some("pool-7"));
    for (path, item) in [
        ("/settings/models/pool-7", "pool-7"),
        ("/settings/models/unsaved-0", "unsaved-0"),
    ] {
        match path.parse::<crate::routes::AppRoute>() {
            Ok(crate::routes::AppRoute::SettingsDetail {
                section,
                item: parsed,
            }) => assert_eq!((section.as_str(), parsed.as_str()), ("models", item)),
            _ => panic!("{path} did not parse as a pool page"),
        }
    }
}

#[test]
fn wide_routes_open_a_provider_account_as_its_own_page() {
    use catalog::DesktopPage;
    let mut nav = Navigation::new("", false);
    nav.route("providers", true, false, Some("account-3".into()));
    assert_eq!(nav.page, DesktopPage::Providers);
    assert_eq!(nav.item.as_deref(), Some("account-3"));
    nav.route("providers", true, false, None);
    assert_eq!(nav.item, None);
    match "/settings/providers/account-3".parse::<crate::routes::AppRoute>() {
        Ok(crate::routes::AppRoute::SettingsDetail { section, item }) => {
            assert_eq!(
                (section.as_str(), item.as_str()),
                ("providers", "account-3")
            )
        }
        _ => panic!("/settings/providers/account-3 did not parse as a provider page"),
    }
}

#[test]
fn wide_routes_open_pages_and_list_items() {
    use catalog::DesktopPage;
    let mut nav = Navigation::new("", false);
    nav.route("bots", true, false, Some("kanto".into()));
    assert_eq!(nav.page, DesktopPage::Bots);
    assert_eq!(nav.item.as_deref(), Some("kanto"));
    nav.route("bots", true, false, None);
    assert_eq!(nav.item, None);
    nav.route("nope", true, false, Some("x".into()));
    assert!(nav.unknown_route && nav.item.is_none());
    for (path, section, item) in [
        ("/settings/bots/kanto", "bots", Some("kanto")),
        ("/settings/bots", "bots", None),
    ] {
        match (path.parse::<crate::routes::AppRoute>(), item) {
            (
                Ok(crate::routes::AppRoute::SettingsDetail {
                    section: s,
                    item: i,
                }),
                Some(item),
            ) => {
                assert_eq!((s.as_str(), i.as_str()), (section, item));
            }
            (Ok(crate::routes::AppRoute::SettingsSection { section: s }), None) => {
                assert_eq!(s, section);
            }
            _ => panic!("{path} did not parse as a settings route"),
        }
    }
}
#[test]
fn compact_back_and_history_preserve_selection_visited_and_query_owner() {
    let mut nav = Navigation::new("", false);
    nav.select(SettingsTab::Providers);
    nav.select(SettingsTab::PoolsModels);
    let visited = nav.visited.clone();
    nav.back();
    assert_eq!(nav.selected, SettingsTab::PoolsModels);
    assert_eq!(nav.visited, visited);
    assert!(!nav.panel_active(SettingsTab::PoolsModels, true, true));
    nav.route("providers", true, true, None);
    assert_eq!(nav.selected, SettingsTab::Providers);
    nav.route("", false, true, None);
    assert_eq!(nav.selected, SettingsTab::Providers);
    assert!(!nav.section_open);
    nav.route("providers", true, false, None);
    assert!(nav.panel_active(SettingsTab::Providers, true, false));
    nav.route("bad", true, true, None);
    assert!(nav.unknown_route && nav.visited == visited);
}
#[test]
fn scopes_distinguish_device_machine_and_project_without_platform_routing_changes() {
    assert_eq!(SettingsTab::App.metadata().scope, SettingsScope::Device);
    assert_eq!(
        SettingsTab::Providers.metadata().scope,
        SettingsScope::Machine
    );
    assert_eq!(SettingsTab::Hooks.metadata().scope, SettingsScope::Project);
    assert_eq!(SettingsScope::Device.label(AppPlatform::Web), "Kanto app");
    assert_eq!(
        SettingsScope::Device.label(AppPlatform::Mobile),
        "Kanto app"
    );
}

#[test]
fn ssr_scope_header_names_only_the_actual_device_machine_or_project() {
    fn scene(scope: SettingsScope) -> Element {
        let app = use_signal(|| {
            let mut state = AppState::default();
            state.machine_name = "Remote Alpha".into();
            state.projects.selected_id = Some("project-a".into());
            state
                .projects
                .registered
                .push(kanto_contracts::projects::ProjectDirectory {
                    id: "project-a".into(),
                    label: "Project 日本語".into(),
                    path: "/not-read".into(),
                    record_id: None,
                });
            state
        });
        rsx! { ScopeLabel { app, scope, platform: AppPlatform::Web } }
    }
    let render = |scope| {
        let mut dom = VirtualDom::new_with_props(scene, scope);
        dom.rebuild_in_place();
        dioxus::ssr::render(&dom)
    };
    let device = render(SettingsScope::Device);
    assert!(
        device.contains("Kanto app")
            && !device.contains("Remote Alpha")
            && !device.contains("/not-read")
    );
    let machine = render(SettingsScope::Machine);
    assert_eq!(machine.matches("Remote Alpha").count(), 1);
    assert!(machine.contains("Not authenticated"));
    let project = render(SettingsScope::Project);
    assert!(project.contains("Project 日本語") && !project.contains("/not-read"));
}

#[derive(Clone)]
struct Fixture {
    navigation: Signal<Navigation>,
    compact: Signal<bool>,
    active: Signal<bool>,
    query: Signal<String>,
    app: Signal<AppState>,
    draft: Rc<RefCell<Option<Signal<String>>>>,
    mounts: Rc<Cell<usize>>,
}
#[derive(Clone)]
struct Probe {
    draft: Rc<RefCell<Option<Signal<String>>>>,
    mounts: Rc<Cell<usize>>,
}
fn retained_editor(props: SettingsPanelProps) -> Element {
    let probe = use_context::<Probe>();
    use_hook(|| probe.mounts.set(probe.mounts.get() + 1));
    let mut text = use_signal(String::new);
    *probe.draft.borrow_mut() = Some(text);
    rsx! { crate::primitives::controls::Textarea { aria_label: "Retained owner draft", value: text(), oninput: move |e: FormEvent| text.set(e.value()) }
    span { "Active {props.active}" } }
}
fn other_panel(_props: SettingsPanelProps) -> Element {
    rsx! { p { "Other real owner fixture" } }
}
fn retained_fixture(control: Rc<RefCell<Option<Fixture>>>) -> Element {
    crate::primitives::focus::provide();
    let relay = crate::features::authority_retirement::provide();
    crate::features::authority_retirement::provide_root_authority(&relay.capture());
    let navigation = use_signal(|| Navigation::new("providers", true));
    let compact = use_signal(|| false);
    let active = use_signal(|| true);
    let query = use_signal(String::new);
    let app = use_signal(|| {
        let mut app = AppState::default();
        app.auth.binding = Some(kanto_contracts::identity::SessionBinding {
            runtime_id: "a".repeat(32),
            principal_id: "owner".into(),
            session_id: "1".repeat(64),
        });
        app.chat.input = "原文\r\n🙂e\u{301}\n\r\n".into();
        app.chat.draft_activity.composition(true);
        app.preferences.custom_instructions = "\r\nKeep  spaces  日本語\n".into();
        app
    });
    use_hook(move || {
        assert!(
            crate::features::run_view::capture(app).runtime_current(),
            "retention fixture starts under a current authenticated root"
        )
    });
    let probe = use_context_provider(|| Probe {
        draft: Default::default(),
        mounts: Rc::new(Cell::new(0)),
    });
    use_context_provider(|| SettingsPanelAssembly {
        providers_accounts: Some(retained_editor),
        diagnostics: Some(other_panel),
        ..Default::default()
    });
    *control.borrow_mut() = Some(Fixture {
        navigation,
        compact,
        active,
        query,
        app,
        draft: probe.draft,
        mounts: probe.mounts,
    });
    let nav = navigation.read().clone();
    rsx! {
        SettingsNavList { query: query(), selected: Some(nav.selected), on_select: |_| {} }
        for tab in SettingsTab::all().filter(|t| nav.visited.contains(t)) {
        RetainedPanel { key: "{tab.slug()}", tab, app, compact: compact(), active: nav.panel_active(tab, active(), compact()), visible: !nav.unknown_route && tab == nav.selected, on_navigate: |_| {} }
    } }
}
#[test]
fn mounted_feature_and_exact_unsaved_bytes_survive_search_route_compact_and_close() {
    let control = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new_with_props(retained_fixture, control.clone());
    dom.rebuild_in_place();
    let mut fixture = control.borrow().as_ref().unwrap().clone();
    let mut text = fixture.draft.borrow().unwrap();
    let exact = "秘密ではない設定\r\n👩‍💻e\u{301}\n  keep trailing  \r\n";
    text.set(exact.into());
    dom.render_immediate_to_vec();
    let before = fixture.app.peek().clone();
    fixture.query.set("NO MATCH 🔎".into());
    dom.render_immediate_to_vec();
    assert_eq!(fixture.mounts.get(), 1);
    fixture
        .navigation
        .with_mut(|n| n.select(SettingsTab::Diagnostics));
    dom.render_immediate_to_vec();
    assert_eq!(fixture.mounts.get(), 1);
    fixture.compact.set(true);
    fixture.navigation.with_mut(Navigation::back);
    fixture.active.set(false);
    dom.render_immediate_to_vec();
    assert_eq!(&*text.peek(), exact);
    assert!(*fixture.app.peek() == before);
    fixture.active.set(true);
    fixture
        .navigation
        .with_mut(|n| n.select(SettingsTab::Providers));
    dom.render_immediate_to_vec();
    assert_eq!(fixture.mounts.get(), 1);
    assert_eq!(&*fixture.draft.borrow().unwrap().peek(), exact);
    assert!(fixture.app.peek().chat.draft_activity.composing);
    assert_eq!(
        fixture
            .app
            .peek()
            .preferences
            .custom_instructions
            .as_bytes(),
        before.preferences.custom_instructions.as_bytes()
    );
    let html = dioxus::ssr::render(&dom);
    assert_eq!(
        html.matches("aria-label=\"Retained owner draft\"").count(),
        1
    );
}
#[test]
fn inactive_panels_are_dom_inert_but_remain_mounted_for_reversed_exit() {
    let control = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new_with_props(retained_fixture, control.clone());
    dom.rebuild_in_place();
    let mut fixture = control.borrow().as_ref().unwrap().clone();
    fixture.compact.set(true);
    fixture.navigation.with_mut(Navigation::back);
    dom.render_immediate_to_vec();
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("inert") && html.contains("aria-hidden=\"true\""));
    assert!(
        html.contains("Retained owner draft"),
        "outgoing content is not disposed during exit"
    );
    fixture
        .navigation
        .with_mut(|n| n.select(SettingsTab::Providers));
    dom.render_immediate_to_vec();
    assert_eq!(fixture.mounts.get(), 1);
}
#[test]
fn scope_change_retains_and_isolates_old_form_without_automatic_remount() {
    let control = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new_with_props(retained_fixture, control.clone());
    dom.rebuild_in_place();
    let mut fixture = control.borrow().as_ref().unwrap().clone();
    let mut draft = fixture.draft.borrow().unwrap();
    draft.set("Kept previous scope\r\n設定".into());
    fixture.app.write().auth.binding = Some(kanto_contracts::identity::SessionBinding {
        runtime_id: "b".repeat(32),
        principal_id: "other".into(),
        session_id: "3".repeat(64),
    });
    dom.render_immediate_to_vec();
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("a machine or project you left") && html.contains("Discard these edits"));
    assert!(
        html.contains("settings-release-body") && html.contains("hidden") && html.contains("inert")
    );
    assert_eq!(fixture.mounts.get(), 1);
    assert_eq!(&*draft.peek(), "Kept previous scope\r\n設定");
}

#[test]
fn missing_feature_assembly_is_truthful_not_fake_connected_success_or_zero() {
    fn scene() -> Element {
        let app = use_signal(AppState::default);
        rsx! { RetainedPanel { tab: SettingsTab::Connectors, app, compact: false, active: true, visible: true, on_navigate: |_| {} } }
    }
    let mut dom = VirtualDom::new(scene);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    assert!(
        html.contains("Unavailable")
            && html.contains("Connector settings")
            && html.contains("available here")
    );
    assert!(
        !html.contains("Connected</") && !html.contains("Success") && !html.contains("0 requests")
    );
    assert!(!html.contains("type=\"password\""));
}
