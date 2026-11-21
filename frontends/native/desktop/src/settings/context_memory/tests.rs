use super::*;
use gpui::{AppContext, TestAppContext};

fn memory(revision: i64, budget: u32) -> MemorySettingsSnapshot {
    MemorySettingsSnapshot {
        revision,
        settings: kanto_contracts::memory::MemorySettings {
            context_budget_tokens: budget,
            ..Default::default()
        },
    }
}

fn page(cx: &mut TestAppContext) -> Entity<ContextMemoryPage> {
    cx.new(|cx| {
        ContextMemoryPage::new(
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

#[gpui::test]
fn memory_reload_keeps_edits_and_their_original_revision(cx: &mut TestAppContext) {
    page(cx).update(cx, |page, cx| {
        page.show_memory(memory(1, 2000), cx);
        page.memory_mode = MemoryMode::Direct;
        page.memory_budget
            .update(cx, |input, cx| input.set_text("4096", cx));
        page.show_memory(memory(2, 1024), cx);
        assert_eq!(page.memory.as_ref().unwrap().revision, 1);
        assert_eq!(page.memory_mode, MemoryMode::Direct);
        assert_eq!(page.memory_budget.read(cx).text(), "4096");
        assert!(page.memory_dirty(cx));
    });
}

#[gpui::test]
fn memory_budget_validation_never_submits_invalid_text(cx: &mut TestAppContext) {
    page(cx).update(cx, |page, cx| {
        page.show_memory(memory(1, 2000), cx);
        for text in ["255", "8193", "3.5", "NaN", ""] {
            page.memory_budget
                .update(cx, |input, cx| input.set_text(text, cx));
            page.commit(Row::Budget, cx);
            assert!(page.errors[Row::Budget as usize]
                .unwrap()
                .contains("256 and 8192"));
            assert!(page.memory_pending.is_none());
            assert!(!page.memory_busy);
        }
    });
}

#[gpui::test]
fn memory_acknowledgement_keeps_edits_typed_during_save(cx: &mut TestAppContext) {
    page(cx).update(cx, |page, cx| {
        page.show_memory(memory(1, 2000), cx);
        page.memory_budget
            .update(cx, |input, cx| input.set_text("4096", cx));
        let reference = MemoryOperationReference {
            runtime_id: "a".repeat(32),
            operation_id: "save-memory".into(),
            fingerprint: "b".repeat(64),
        };
        page.memory_pending = Some(reference.clone());
        page.memory_saved(
            Ok(MemoryOperationStatus {
                reference,
                expected_revision: Some(1),
                outcome: MemoryOperationOutcome::ConfirmedSettings(memory(2, 2048)),
            }),
            cx,
        );
        assert_eq!(page.memory.as_ref().unwrap().revision, 2);
        assert_eq!(page.memory_budget.read(cx).text(), "4096");
        assert!(page.memory_dirty(cx));
        assert!(page.memory_pending.is_none());
    });
}

#[gpui::test]
fn uncertain_memory_save_can_only_be_checked_not_submitted_again(cx: &mut TestAppContext) {
    page(cx).update(cx, |page, cx| {
        page.show_memory(memory(1, 2000), cx);
        let reference = MemoryOperationReference {
            runtime_id: "a".repeat(32),
            operation_id: "save-memory".into(),
            fingerprint: "b".repeat(64),
        };
        page.memory_pending = Some(reference.clone());
        page.memory_saved(
            Ok(MemoryOperationStatus {
                reference: reference.clone(),
                expected_revision: Some(1),
                outcome: MemoryOperationOutcome::Unknown,
            }),
            cx,
        );
        page.commit(Row::Budget, cx);
        assert_eq!(page.memory_pending, Some(reference));
        assert_eq!(page.memory.as_ref().unwrap().revision, 1);
        assert_eq!(
            page.errors[Row::Mode as usize],
            Some("Couldn't confirm the save.")
        );
    });
}

#[gpui::test]
fn dirty_context_keeps_its_original_revision(cx: &mut TestAppContext) {
    let page = cx.new(|cx| {
        ContextMemoryPage::new(
            Session {
                connection: kanto_client::http::HttpConnection::new("http://localhost:9", "test")
                    .unwrap()
                    .into(),
                runtime_id: "test".into(),
            },
            cx,
        )
    });
    page.update(cx, |page, cx| {
        page.show_saved(
            Configuration {
                revision: 1,
                ..Default::default()
            },
            cx,
        );
        page.instructions
            .update(cx, |input, cx| input.set_text("unsaved instructions", cx));
        let mut newer = page.saved.clone().unwrap();
        newer.revision = 2;
        newer.preferences.context.goal_turn_limit += 1;
        page.show(newer, cx);
        page.apply_reads(None, None, cx);
        assert!(page.errors.iter().all(Option::is_none));
        assert_eq!(page.saved.as_ref().unwrap().revision, 1);
        assert_eq!(page.instructions.read(cx).text(), "unsaved instructions");
    });
}

#[gpui::test]
fn rejected_context_save_keeps_the_instructions(cx: &mut TestAppContext) {
    page(cx).update(cx, |page, cx| {
        let saved = Configuration::default();
        page.show_saved(saved.clone(), cx);
        page.instructions
            .update(cx, |input, cx| input.set_text("Draft", cx));
        page.finish_save(
            Err("private details".into()),
            Row::Instructions,
            "Draft",
            cx,
        );
        assert_eq!(page.instructions.read(cx).text(), "Draft");
        assert_eq!(
            page.errors[Row::Instructions as usize],
            Some(Row::Instructions.save_error())
        );
        page.memory_saved(Err(ClientError::InvalidRequest), cx);
        assert_eq!(
            page.errors[Row::Mode as usize],
            Some(Row::Mode.save_error())
        );
        assert_eq!(
            page.errors[Row::Instructions as usize],
            Some(Row::Instructions.save_error())
        );
    });
}
