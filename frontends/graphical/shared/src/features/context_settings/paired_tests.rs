use super::*;
use crate::features::{
    draft::Edit,
    settings_services::{
        paired_tests::{mount, mount_panel, pump, Transport, EXACT},
        RequestOwner,
    },
};

fn transport(failure: Option<ClientError>) -> Transport {
    Transport::new(move |path, body| {
        assert_eq!(path, "/api/app/configuration/save");
        let mut saved: kanto_contracts::configuration::Configuration =
            serde_json::from_value(body["configuration"].clone()).unwrap();
        assert_eq!(saved.revision, 4);
        assert_eq!(
            saved.preferences.custom_instructions.as_bytes(),
            EXACT.as_bytes()
        );
        assert!(saved.preferences.chat_budget.is_none());
        if let Some(failure) = &failure {
            return Err(failure.clone());
        }
        saved.revision += 1;
        Ok(serde_json::to_vec(&saved).unwrap())
    })
}
fn draft(app: Signal<AppState>) -> Draft {
    let mut draft = Draft::new(app.peek().configuration.clone().unwrap());
    draft.common = EXACT.into();
    draft.edited();
    draft
}

#[tokio::test]
async fn actual_context_save_uses_original_pair_and_exact_frozen_cas_then_acknowledges() {
    let transport = transport(None);
    let (mut dom, probe) = mount(transport.owner().await);
    let mut app = probe.borrow().app.unwrap();
    app.write().chat.input = EXACT.into();
    app.write().chat.draft_activity.composition(true);
    let (form, error) = dom.in_scope(ScopeId::APP, || {
        (Signal::new(Some(draft(app))), Signal::new(None::<String>))
    });
    let source = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    assert_eq!(source.revalidate().await, Ok(()));
    dom.in_scope(ScopeId::APP, || save(app, form, error, source, None));
    pump(&mut dom);
    assert_eq!(app.peek().configuration.as_ref().unwrap().revision, 5);
    assert!(!form.peek().as_ref().unwrap().pending);
    assert_eq!(
        form.peek().as_ref().unwrap().common.as_bytes(),
        EXACT.as_bytes()
    );
    assert!(error.peek().is_none());
    assert_eq!(app.peek().chat.input.as_bytes(), EXACT.as_bytes());
    assert!(app.peek().chat.draft_activity.composing);
    let calls = transport.calls.borrow();
    let at = calls
        .iter()
        .position(|p| p == "/api/app/configuration/save")
        .unwrap();
    assert_eq!(calls[at - 1], "/api/auth/status");
    assert_eq!(calls[at + 1], "/api/auth/status");
}

#[tokio::test]
async fn original_runtime_and_equal_text_edit_aba_cannot_publish_context_reply_or_clear_pending() {
    for runtime in [false, true] {
        let transport = transport(None);
        let (mut dom, probe) = mount(transport.owner().await);
        let mut app = probe.borrow().app.unwrap();
        app.write().chat.input = EXACT.into();
        app.write().settings.error = Some("retained unknown outcome".into());
        let (mut form, error) = dom.in_scope(ScopeId::APP, || {
            (Signal::new(Some(draft(app))), Signal::new(None::<String>))
        });
        let source = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
        assert_eq!(source.revalidate().await, Ok(()));
        let release = transport.delay("/api/app/configuration/save");
        dom.in_scope(ScopeId::APP, || save(app, form, error, source, None));
        pump(&mut dom);
        assert!(form.peek().as_ref().unwrap().pending);
        if runtime {
            app.write().runtime.selection_epoch = Edit::default();
            app.write().runtime.selection_epoch = Edit::default();
        } else {
            form.with_mut(|d| {
                let d = d.as_mut().unwrap();
                d.common.push('x');
                d.edited();
                d.common.pop();
                d.edited();
            });
        }
        release.send(()).unwrap();
        pump(&mut dom);
        assert_eq!(app.peek().configuration.as_ref().unwrap().revision, 4);
        assert!(form.peek().as_ref().unwrap().pending);
        assert_eq!(
            form.peek().as_ref().unwrap().common.as_bytes(),
            EXACT.as_bytes()
        );
        assert_eq!(app.peek().chat.input.as_bytes(), EXACT.as_bytes());
        assert_eq!(
            app.peek().settings.error.as_deref(),
            Some("retained unknown outcome")
        );
        assert_eq!(
            transport
                .calls
                .borrow()
                .iter()
                .filter(|p| p.as_str() == "/api/app/configuration/save")
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn fresh_proof_failure_after_possible_write_keeps_unknown_not_rejected_or_replayed() {
    let transport = transport(Some(ClientError::Conflict));
    let (mut dom, probe) = mount(transport.owner().await);
    let app = probe.borrow().app.unwrap();
    let (form, error) = dom.in_scope(ScopeId::APP, || {
        (Signal::new(Some(draft(app))), Signal::new(None::<String>))
    });
    let source = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    assert_eq!(source.revalidate().await, Ok(()));
    let release = transport.delay("/api/app/configuration/save");
    dom.in_scope(ScopeId::APP, || save(app, form, error, source, None));
    pump(&mut dom);
    transport.status.borrow_mut().authenticated = false;
    release.send(()).unwrap();
    pump(&mut dom);
    assert!(form.peek().as_ref().unwrap().pending);
    assert!(error.peek().is_none());
    assert_eq!(app.peek().configuration.as_ref().unwrap().revision, 4);
    dom.in_scope(ScopeId::APP, || {
        save(
            app,
            form,
            error,
            RequestOwner::runtime(probe.borrow().source.clone().unwrap()),
            None,
        )
    });
    pump(&mut dom);
    assert_eq!(
        transport
            .calls
            .borrow()
            .iter()
            .filter(|p| p.as_str() == "/api/app/configuration/save")
            .count(),
        1
    );
}

#[tokio::test]
async fn fresh_validation_wait_rechecks_original_edit_before_dispatch() {
    let transport = transport(None);
    let (mut dom, probe) = mount(transport.owner().await);
    let app = probe.borrow().app.unwrap();
    let (mut form, error) = dom.in_scope(ScopeId::APP, || {
        (Signal::new(Some(draft(app))), Signal::new(None::<String>))
    });
    let source = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    assert_eq!(source.revalidate().await, Ok(()));
    let release = transport.delay("/api/auth/status");
    dom.in_scope(ScopeId::APP, || save(app, form, error, source, None));
    pump(&mut dom);
    form.with_mut(|d| {
        let d = d.as_mut().unwrap();
        d.common.push('x');
        d.edited();
        d.common.pop();
        d.edited();
    });
    release.send(()).unwrap();
    pump(&mut dom);
    assert!(!transport
        .calls
        .borrow()
        .iter()
        .any(|p| p == "/api/app/configuration/save"));
    // Nothing was dispatched, so the save is no longer pending and can be retried.
    assert!(!form.peek().as_ref().unwrap().pending);
    assert_eq!(
        form.peek().as_ref().unwrap().common.as_bytes(),
        EXACT.as_bytes()
    );
}

fn desktop_panel(app: Signal<AppState>) -> Element {
    rsx! { ContextSettingsPanel { app, chat_id: 1 } }
}
#[tokio::test]
async fn context_settings_desktop_recovers_from_a_quiet_read_without_saving_untouched_settings() {
    use kanto_contracts::memory::{MemoryMode, MemorySettings, MemorySettingsSnapshot};
    let first = std::cell::Cell::new(true);
    let transport = Transport::new(move |path, _| match path {
        "/api/app/configuration/load" if first.replace(false) => Err(ClientError::Offline),
        "/api/app/configuration/load" => Ok(serde_json::to_vec(&Configuration {
            revision: 4,
            ..Default::default()
        })
        .unwrap()),
        "/api/settings/extensions/list" => Ok(serde_json::to_vec(
            &kanto_contracts::extension_settings::ExtensionPage {
                items: vec![],
                next_after: None,
            },
        )
        .unwrap()),
        "/api/settings/context/memory/load" => Ok(serde_json::to_vec(&MemorySettingsSnapshot {
            revision: 2,
            settings: MemorySettings {
                mode: MemoryMode::Off,
                ..Default::default()
            },
        })
        .unwrap()),
        "/api/embeddings/descriptors" => Ok(b"[]".to_vec()),
        _ => panic!("unexpected effect: {path}"),
    });
    let (mut dom, _) = mount_panel(transport.owner().await, Some(desktop_panel));
    pump(&mut dom);
    let initial = dioxus::ssr::render(&dom);
    assert!(!initial.contains("role=\"alert\""));
    assert!(!initial.contains("Make room at"));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    pump(&mut dom);
    let html = dioxus::ssr::render(&dom);
    for label in [
        "Instructions for every agent",
        "Common instructions",
        "Make room at",
        "Let the model provider summarize",
        "Max turns per goal",
        "Set per-chat limits",
        "Enable memory",
        "Saved memories",
    ] {
        assert!(html.contains(label), "missing {label}");
    }
    // Memory is off, so its options stay hidden.
    assert!(!html.contains("Memory size"));
    assert!(!html.contains("<select"));
    assert!(!transport
        .calls
        .borrow()
        .iter()
        .any(|p| p == "/api/app/configuration/save"));
}

#[tokio::test]
async fn instruction_pagination_keeps_previous_choices_until_its_quiet_retry_returns() {
    use kanto_contracts::extension_settings::{
        ExtensionKind, ExtensionPage, ExtensionRef, ExtensionView,
    };
    let first = std::cell::Cell::new(true);
    let previous = ExtensionView {
        reference: ExtensionRef {
            id: "previous".into(),
            revision: 1,
        },
        name: "Previous instructions".into(),
        version: "1".into(),
        kind: ExtensionKind::Instructions,
        enabled: true,
        granted_tools: vec![],
        instructions_granted: true,
        available_tools: vec![],
        digest: String::new(),
        versions: vec![1],
    };
    let mut next = previous.clone();
    next.reference.id = "next".into();
    let t = Transport::new(move |path, body| {
        assert_eq!(path, "/api/settings/extensions/list");
        assert_eq!(body["after"], "cursor");
        if first.replace(false) {
            Err(ClientError::Offline)
        } else {
            Ok(serde_json::to_vec(&ExtensionPage {
                items: vec![next.clone()],
                next_after: None,
            })
            .unwrap())
        }
    });
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let (choices, cursor) = dom.in_scope(ScopeId::APP, || {
        let choices = Signal::new(vec![previous.clone()]);
        let cursor = Signal::new(Some("cursor".to_owned()));
        load_more(owner, choices, cursor, Signal::new(0));
        (choices, cursor)
    });
    pump(&mut dom);
    assert_eq!(&*choices.peek(), &[previous.clone()]);
    assert_eq!(cursor.peek().as_deref(), Some("cursor"));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    pump(&mut dom);
    assert_eq!(choices.peek()[0], previous);
    assert_eq!(choices.peek()[1].reference.id, "next");
    assert!(cursor.peek().is_none());
}
