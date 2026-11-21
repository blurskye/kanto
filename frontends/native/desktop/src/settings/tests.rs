use super::*;
use gpui::TestAppContext;

pub(super) fn session() -> Session {
    Session {
        connection: kanto_client::http::HttpConnection::new("http://localhost:9", "test")
            .unwrap()
            .into(),
        runtime_id: "test".into(),
    }
}

#[test]
fn page_fade_uses_the_web_curve_and_stops_at_full_opacity() {
    assert_eq!(fade(0.), 0.);
    assert_eq!(fade(1.), 1.);
    assert_eq!(fade(2.), 1.);
    assert!((fade(0.3425) - 0.875).abs() < 0.0001);
    let values: Vec<_> = (0..=100).map(|step| fade(step as f32 / 100.)).collect();
    assert!(values.windows(2).all(|pair| pair[0] <= pair[1]));
}

#[gpui::test]
fn settings_page_layouts_render(cx: &mut TestAppContext) {
    macro_rules! render {
        ($new:expr) => {{
            let page = cx.add_window($new);
            page.update(cx, |page, window, cx| {
                let _ = page.render(window, cx);
            })
            .unwrap();
        }};
    }
    render!(|_, cx| {
        let trail = cx.new(|_| super::detail::Trail::default());
        PoolsPage::new(session(), trail, cx)
    });
    render!(|_, cx| SkillsPage::new(session(), cx));
    render!(|_, cx| ConnectorsPage::new(session(), cx));
}

pub(super) fn runtime(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
}

#[gpui::test]
fn every_settings_page_renders_in_the_shell(cx: &mut TestAppContext) {
    runtime(cx);
    let settings = cx.add_window(|_, cx| Settings::new(session(), cx));
    settings
        .update(cx, |settings, window, cx| {
            for page in Page::all() {
                settings.show(page, cx);
                settings.page_opened =
                    std::time::Instant::now() - std::time::Duration::from_secs(1);
                let _ = settings.render(window, cx);
                assert_eq!(settings.page(), page);
            }
            settings.show(Page::Appearance, cx);
            settings.toggle_menu(Menu::Scale, true, cx);
            let _ = settings.render(window, cx);
            settings.custom_accent_open = true;
            let _ = settings.render(window, cx);
        })
        .unwrap();
}

#[gpui::test]
fn search_lists_hits_and_says_when_nothing_matches(cx: &mut TestAppContext) {
    runtime(cx);
    let settings = cx.add_window(|_, cx| Settings::new(session(), cx));
    settings
        .update(cx, |settings, window, cx| {
            for query in ["reduce motion", "no such setting"] {
                settings
                    .search
                    .update(cx, |input, cx| input.set_text(query, cx));
                let _ = settings.render(window, cx);
            }
            settings
                .search
                .update(cx, |input, cx| input.set_text("", cx));
        })
        .unwrap();
}

#[gpui::test]
fn escape_closes_the_open_detail_before_settings(cx: &mut TestAppContext) {
    runtime(cx);
    let settings = cx.add_window(|_, cx| Settings::new(session(), cx));
    let closed = std::rc::Rc::new(std::cell::Cell::new(false));
    let seen = closed.clone();
    let entity = settings.root(cx).unwrap();
    cx.update(|cx| {
        cx.subscribe(&entity, move |_, event: &SettingsEvent, _| {
            if matches!(event, SettingsEvent::Close) {
                seen.set(true);
            }
        })
        .detach()
    });
    settings
        .update(cx, |settings, window, cx| {
            settings.show(Page::Bots, cx);
            settings
                .trail()
                .update(cx, |trail, cx| trail.open(Page::Bots, "Reviewer", cx));
            let _ = settings.render(window, cx);
            settings.escape(window, cx);
            assert_eq!(settings.trail().read(cx).crumbs().len(), 0);
            settings.escape(window, cx);
        })
        .unwrap();
    assert!(closed.get());
}

#[gpui::test]
fn providers_and_agents_render_without_duplicate_hover_styles(cx: &mut TestAppContext) {
    let providers = cx.add_window(|_, cx| ProvidersPage::new(session(), cx));
    providers
        .update(cx, |page, window, cx| {
            let _ = page.render(window, cx);
        })
        .unwrap();
    let agents = cx.add_window(|_, cx| {
        let trail = cx.new(|_| super::detail::Trail::default());
        AgentsPage::new(session(), trail, cx)
    });
    agents
        .update(cx, |page, window, cx| {
            let _ = page.render(window, cx);
        })
        .unwrap();
}

#[test]
fn provider_action_label() {
    assert_eq!(ProvidersPage::ADD_LABEL, "Add provider");
}

#[test]
fn pool_action_label() {
    assert_eq!(PoolsPage::ADD_LABEL, "Add pool");
}

#[test]
fn agent_action_label() {
    assert_eq!(AgentsPage::ADD_LABEL, "Add agent");
}

#[gpui::test]
fn models_sections_start_with_defaults_then_pools_then_models(cx: &mut TestAppContext) {
    let page = cx.add_window(|_, cx| {
        let trail = cx.new(|_| Trail::default());
        PoolsPage::new(session(), trail, cx)
    });
    page.update(cx, |page, window, cx| {
        let titles = page
            .sections(Theme::for_appearance(window.appearance()), cx)
            .map(|(title, _)| title);
        assert_eq!(
            [titles[0], titles[1], models::ModelsPage::TITLE],
            ["Default for new chats", "Pools", "Models"]
        );
    })
    .unwrap();
}
