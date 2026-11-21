use super::*;
use crate::features::settings_services::{
    paired_tests::{mount, mount_panel, pump, Transport, EXACT},
    RequestOwner,
};
fn panel(app: Signal<AppState>) -> Element {
    rsx! {SecretsSettingsPanel {app}}
}
fn transport() -> Transport {
    Transport::new(|path, _| {
        assert_eq!(path, "/api/settings/secrets/list");
        Ok(serde_json::to_vec(&SecretList {
            items: vec![SecretView {
                reference: SecretRef {
                    id: "fixture-reference".into(),
                    revision: 2,
                },
                definition: SecretDefinition {
                    name: "Paired credential metadata".into(),
                    project_id: None,
                    consumers: vec![SecretConsumer {
                        kind: SecretConsumerKind::HookEnvironment,
                        id: "installed-hook".into(),
                        slot: "APP_TOKEN".into(),
                    }],
                    expires_at: None,
                },
                source: SecretSource::Stored,
                state: SecretState::Configured,
                updated_at: 7,
            }],
            next_after: None,
        })
        .unwrap())
    })
}
#[tokio::test]
async fn actual_secret_panel_load_uses_genuine_cookie_less_owner_and_fresh_metadata_checks() {
    let transport = transport();
    let (mut dom, probe) = mount_panel(transport.owner().await, Some(panel));
    pump(&mut dom);
    assert!(probe.borrow().app.unwrap().peek().auth.binding.is_none());
    assert!(dioxus::ssr::render(&dom).contains("Paired credential metadata"));
    let calls = transport.calls.borrow();
    let at = calls
        .iter()
        .position(|p| p == "/api/settings/secrets/list")
        .unwrap();
    assert_eq!(calls[at - 1], "/api/auth/status");
    assert_eq!(calls[at + 1], "/api/auth/status");
}
#[tokio::test]
async fn delayed_secret_metadata_without_fresh_proof_is_not_published() {
    let transport = transport();
    let owner = transport.owner().await;
    let release = transport.delay("/api/settings/secrets/list");
    let (mut dom, _probe) = mount_panel(owner, Some(panel));
    pump(&mut dom);
    transport.status.borrow_mut().authenticated = false;
    release.send(()).unwrap();
    pump(&mut dom);
    assert!(!dioxus::ssr::render(&dom).contains("Paired credential metadata"));
    assert_eq!(transport.calls.borrow().last().unwrap(), "/api/auth/status");
}
#[tokio::test]
async fn original_editor_project_edit_aba_keeps_write_only_exact_input_and_activity() {
    let transport = transport();
    let (_dom, probe) = mount(transport.owner().await);
    let mut app = probe.borrow().app.unwrap();
    let source = RequestOwner::view(probe.borrow().source.clone().unwrap());
    assert_eq!(source.revalidate().await, Ok(()));
    let mut draft = Editor {
        id: "unchanged-operation".into(),
        expected: Some(3),
        definition: SecretDefinition {
            name: "Draft".into(),
            project_id: Some("project-a".into()),
            consumers: vec![],
            expires_at: None,
        },
        expiry: Expiry::Never,
        baseline: None,
        replacement: ProtectedValue(EXACT.into()),
        activity: Activity::default(),
        source,
    };
    let edit = draft.activity.edit.clone();
    app.write().ui.project_selection_view = Default::default();
    app.write().ui.project_selection_view = Default::default();
    assert!(!draft.source.current());
    draft.activity.composition(true);
    assert!(!draft.activity.accepts(&edit));
    assert_eq!(
        draft
            .request()
            .replacement
            .unwrap()
            .expose_for_write()
            .as_bytes(),
        EXACT.as_bytes()
    );
    assert_eq!(format!("{:?}", draft.replacement), "[REDACTED]");
}
fn wide_panel(app: Signal<AppState>) -> Element {
    rsx! {SecretsSettingsPanel {app, compact: false}}
}
#[tokio::test]
async fn wide_secrets_list_shows_names_and_uses_without_values_or_native_select() {
    let transport = transport();
    let (mut dom, _probe) = mount_panel(transport.owner().await, Some(wide_panel));
    pump(&mut dom);
    let html = dioxus::ssr::render(&dom);
    for text in ["Paired credential metadata", "1 use", "Add secret"] {
        assert!(html.contains(text), "missing {text}: {html}");
    }
    // Configured is the normal state: no chip for it.
    assert!(
        !html.contains("Configured") && !html.contains("sk-chip"),
        "{html}"
    );
    assert!(!html.contains("<select"), "{html}");
}
