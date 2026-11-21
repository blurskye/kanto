use super::*;
use gpui::{AppContext, TestAppContext};
use kanto_contracts::memory::MemoryScope;

fn browser(cx: &mut TestAppContext) -> Entity<MemoryBrowser> {
    cx.new(|cx| {
        MemoryBrowser::new(
            Session {
                connection: kanto_client::http::HttpConnection::new("http://localhost:9", "test")
                    .unwrap()
                    .into(),
                runtime_id: "a".repeat(32),
            },
            cx,
        )
    })
}

fn record(id: &str) -> StoredMemory {
    StoredMemory {
        id: id.into(),
        version: 1,
        scope: MemoryScope::Session,
        scope_id: 42,
        owner_id: String::new(),
        title: "Preference".into(),
        folder: String::new(),
        kind: MemoryKind::Preference,
        when: None,
        content: "Saved text".into(),
        pinned: false,
        lifecycle: MemoryLifecycle::Active,
        provenance: "explicit".into(),
        sources: vec![],
        desired_embedding_space: None,
        updated_at: String::new(),
    }
}

#[gpui::test]
fn pagination_keeps_records_on_failure_and_deduplicates(cx: &mut TestAppContext) {
    browser(cx).update(cx, |browser, _| {
        browser.apply_page(
            Ok(MemoryPage {
                records: vec![record("a")],
                more: true,
            }),
            "tea".into(),
            false,
        );
        browser.apply_page(Err("offline".into()), "tea".into(), true);
        assert_eq!(browser.records.as_ref().unwrap().records.len(), 1);
        assert!(browser.records.as_ref().unwrap().more);
        assert_eq!(browser.query, "tea");
        assert!(browser.error.is_none());
        browser.apply_page(
            Ok(MemoryPage {
                records: vec![record("a"), record("b")],
                more: false,
            }),
            "tea".into(),
            true,
        );
        assert_eq!(browser.records.as_ref().unwrap().records.len(), 2);
        assert!(!browser.records.as_ref().unwrap().more);
    });
}

#[gpui::test]
fn rejected_memory_export_shows_only_plain_feedback(cx: &mut TestAppContext) {
    browser(cx).update(cx, |browser, _| {
        browser.finish_export(Err("private details".into()));
        assert_eq!(
            browser.export_feedback(),
            Some("Couldn't export the memories. Try again.")
        );
        assert!(browser.exported.is_none() && browser.error.is_none());
    });
}

#[gpui::test]
fn without_saved_chat_memory_changes_never_submit(cx: &mut TestAppContext) {
    browser(cx).update(cx, |browser, cx| {
        browser.edit(record("a"), cx);
        for action in ["save", "pin", "delete"] {
            browser.change(action, cx);
        }
        assert!(browser.pending.is_none());
        assert!(!browser.busy);
    });
}

#[gpui::test]
fn close_asks_before_discarding_and_pending_change_stays_checkable(cx: &mut TestAppContext) {
    browser(cx).update(cx, |browser, cx| {
        browser.chat = 42;
        browser.edit(record("a"), cx);
        browser
            .editor
            .as_ref()
            .unwrap()
            .content
            .update(cx, |input, cx| input.set_text("Draft", cx));
        browser.request_close(cx);
        assert!(browser.confirm_close);
        assert_eq!(
            browser.editor.as_ref().unwrap().content.read(cx).text(),
            "Draft"
        );
        let editor = browser.editor.as_ref().unwrap();
        let intent = MemoryOperationIntent::Correct(editor.fields(cx).correction(
            &editor.base,
            42,
            "edit".into(),
        ));
        let reference = reference(browser.session.runtime_id.clone(), &intent).unwrap();
        browser.pending = Some(SubmitMemoryOperation {
            reference: reference.clone(),
            intent,
        });
        browser.changed(
            Ok(MemoryOperationStatus {
                reference,
                expected_revision: Some(1),
                outcome: MemoryOperationOutcome::Unknown,
            }),
            cx,
        );
        assert!(browser.pending.is_some());
        assert_eq!(
            browser.error.as_deref(),
            Some("Couldn't confirm the change.")
        );
        browser.request_close(cx);
        assert!(browser.pending.is_some());
        assert_eq!(
            browser.editor.as_ref().unwrap().content.read(cx).text(),
            "Draft"
        );
    });
}

#[gpui::test]
fn saved_record_ack_keeps_newer_draft_and_rejects_foreign_status(cx: &mut TestAppContext) {
    browser(cx).update(cx, |browser, cx| {
        browser.chat = 42;
        let original = record("a");
        browser.edit(original.clone(), cx);
        let intent =
            MemoryOperationIntent::Correct(browser.editor.as_ref().unwrap().fields(cx).correction(
                &original,
                42,
                "edit".into(),
            ));
        let reference = reference(browser.session.runtime_id.clone(), &intent).unwrap();
        browser.pending = Some(SubmitMemoryOperation {
            reference: reference.clone(),
            intent,
        });
        browser
            .editor
            .as_ref()
            .unwrap()
            .content
            .update(cx, |input, cx| input.set_text("Newer draft", cx));
        let mut saved = original;
        saved.version = 2;
        let mut foreign = reference.clone();
        foreign.operation_id = "different".into();
        browser.changed(
            Ok(MemoryOperationStatus {
                reference: foreign,
                expected_revision: Some(1),
                outcome: MemoryOperationOutcome::ConfirmedMemory(saved.clone()),
            }),
            cx,
        );
        assert!(browser.pending.is_some());
        assert_eq!(browser.editor.as_ref().unwrap().base.version, 1);
        browser.changed(
            Ok(MemoryOperationStatus {
                reference,
                expected_revision: Some(1),
                outcome: MemoryOperationOutcome::ConfirmedMemory(saved),
            }),
            cx,
        );
        assert!(browser.pending.is_none());
        let editor = browser.editor.as_ref().unwrap();
        assert_eq!(editor.base.version, 2);
        assert_eq!(editor.content.read(cx).text(), "Newer draft");
        assert!(editor.dirty(cx));
    });
}

#[gpui::test]
fn rejected_edit_keeps_fields_and_shows_plain_feedback(cx: &mut TestAppContext) {
    browser(cx).update(cx, |browser, cx| {
        browser.edit(record("a"), cx);
        browser
            .editor
            .as_ref()
            .unwrap()
            .content
            .update(cx, |input, cx| input.set_text("Draft", cx));
        browser.changed(
            Err(ClientError::Refused {
                status: 422,
                message: "private details".into(),
            }),
            cx,
        );
        assert_eq!(
            browser.editor.as_ref().unwrap().content.read(cx).text(),
            "Draft"
        );
        assert_eq!(
            browser.error.as_deref(),
            Some("Couldn't save the memory. Try again.")
        );
        assert!(browser.pending.is_none());
    });
}
