use super::*;
use gpui::TestAppContext;

#[gpui::test]
fn sidebar_new_bot_waits_for_data_and_opens_once(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let page = cx.add_window(|_, cx| {
        let trail = cx.new(|_| Trail::default());
        BotsPage::new(super::super::tests::session(), trail, cx)
    });
    page.update(cx, |page, window, cx| {
        page.request_new(cx);
        page.open_pending(window, cx);
        assert!(page.editor.is_none());
        page.on_loaded(Ok(Configuration::default()), Ok(Vec::new()), cx);
        page.open_pending(window, cx);
        assert!(page.editor.is_some());
        page.editor = None;
        page.open_pending(window, cx);
        assert!(page.editor.is_none());
    })
    .unwrap();
}

#[gpui::test]
fn sidebar_edit_bot_resolves_identity_after_roster_reorders(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    let bot = |id| {
        serde_json::from_value::<Bot>(serde_json::json!({
            "id": id, "name": id, "icon": "agent", "instructions": "", "agent_id": "",
            "provider": "", "model": "", "thinking_variant": "", "created_at": 0
        }))
        .unwrap()
    };
    let page = cx.add_window(|_, cx| {
        let trail = cx.new(|_| Trail::default());
        BotsPage::new(super::super::tests::session(), trail, cx)
    });
    page.update(cx, |page, window, cx| {
        page.configuration = Some(Configuration::default());
        page.bots = Some(vec![bot("requested"), bot("other")]);
        page.loading = true;
        page.request_edit("requested".into(), cx);
        page.open_pending(window, cx);
        assert!(page.editor.is_none());
        page.on_loaded(
            Ok(Configuration::default()),
            Ok(vec![bot("other"), bot("requested")]),
            cx,
        );
        page.open_pending(window, cx);
        assert_eq!(
            page.editor.as_ref().unwrap().update_request(cx).unwrap().id,
            "requested"
        );
        page.editor = None;
        page.open_pending(window, cx);
        assert!(page.editor.is_none());
    })
    .unwrap();
}

#[gpui::test]
fn defaults_precede_the_bot_list_with_mock_labels(cx: &mut TestAppContext) {
    let page = cx.add_window(|_, cx| {
        let trail = cx.new(|_| Trail::default());
        BotsPage::new(super::super::tests::session(), trail, cx)
    });
    page.update(cx, |page, window, cx| {
        let titles = page
            .sections(Theme::for_appearance(window.appearance()), cx)
            .map(|(title, _)| title);
        assert_eq!(titles, ["Bot defaults", "Bots"]);
        assert_eq!(
            (COPY_TITLE, COPY_META),
            (
                "Project copies",
                "How a bot's own copy of a project is made"
            )
        );
        assert_eq!(
            METHODS.map(|(_, label)| label),
            ["Git worktree", "Plain copy"]
        );
    })
    .unwrap();
}

#[tokio::test]
async fn copy_segments_save_only_the_machine_copy_method() {
    use std::cell::RefCell;
    struct Connection(RefCell<Configuration>);
    impl ConfigurationConnection for Connection {
        async fn load_configuration(&self) -> Result<Configuration, ClientError> {
            Ok(self.0.borrow().clone())
        }
        async fn save_configuration(
            &self,
            configuration: Configuration,
        ) -> Result<Configuration, ClientError> {
            assert_eq!(configuration.revision, self.0.borrow().revision);
            *self.0.borrow_mut() = configuration.clone();
            Ok(configuration)
        }
    }
    let original = Configuration {
        revision: 7,
        machine_name: Some("My machine".into()),
        ..Default::default()
    };
    let connection = Connection(RefCell::new(original.clone()));
    for (method, _) in METHODS.into_iter().rev() {
        let saved = save_copy_method(&connection, method).await.unwrap();
        let mut expected = original.clone();
        expected.preferences.bots.copy_method = method;
        assert_eq!(
            serde_json::to_value(saved).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
        assert_eq!(connection.0.borrow().preferences.bots.copy_method, method);
    }
}

#[gpui::test]
fn failed_key_refresh_keeps_confirmed_keys_and_retries(cx: &mut TestAppContext) {
    let page = cx.add_window(|_, cx| {
        let trail = cx.new(|_| Trail::default());
        BotsPage::new(super::super::tests::session(), trail, cx)
    });
    page.update(cx, |page, _, cx| {
        page.on_engine_keys(Ok(vec!["ssh-key".into()]), cx);
        page.on_engine_keys(Err("read failed".into()), cx);
        assert_eq!(page.engine_keys, ["ssh-key"]);
        assert!(!page.engine_keys_empty());
        assert!(page.engine_keys_retry.is_some());
    })
    .unwrap();
}

#[gpui::test]
fn empty_key_hint_needs_a_confirmed_empty_result(cx: &mut TestAppContext) {
    let page = cx.add_window(|_, cx| {
        let trail = cx.new(|_| Trail::default());
        BotsPage::new(super::super::tests::session(), trail, cx)
    });
    page.update(cx, |page, _, cx| {
        page.on_engine_keys(Err("read failed".into()), cx);
        assert!(!page.engine_keys_empty());
        page.on_engine_keys(Ok(Vec::new()), cx);
        assert!(page.engine_keys_empty());
    })
    .unwrap();
}

#[gpui::test]
fn failed_project_refresh_keeps_last_list_and_retries(cx: &mut TestAppContext) {
    let page = cx.add_window(|_, cx| {
        let trail = cx.new(|_| Trail::default());
        BotsPage::new(super::super::tests::session(), trail, cx)
    });
    page.update(cx, |page, _, cx| {
        let projects = vec![kanto_contracts::projects::ProjectDirectory {
            id: "project".into(),
            label: "Project".into(),
            path: "/project".into(),
            record_id: None,
        }];
        page.on_projects(Ok(projects.clone()), cx);
        page.on_projects(Err("read failed".into()), cx);
        assert_eq!(page.projects, Some(projects));
        assert!(page.projects_retry.is_some());
    })
    .unwrap();
}
