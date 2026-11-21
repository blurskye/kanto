//! Exercise the exported API without reaching into piece-table/history internals.
use crate::editor::{Buffer, BufferError, SaveTicket, Selection, ViewState};
use kanto_contracts::projects::editor::{FileRevision, FileSnapshot, FileTarget};

fn snapshot(content: &str) -> FileSnapshot {
    FileSnapshot {
        target: FileTarget {
            project_directory_id: "grant".into(),
            path: "file.rs".into(),
        },
        revision: FileRevision("ab".repeat(32)),
        content: content.into(),
    }
}

#[test]
fn borrowed_projections_and_owner_adoption_keep_same_buffer_undo_and_save_checkpoint() {
    let source = "alpha\r\n日本🙂\n";
    let mut first_owner = Some(Box::new(Buffer::open(snapshot(source)).unwrap()));
    let buffer = first_owner.as_deref_mut().unwrap();
    let original_selection = Selection { anchor: 5, head: 0 };
    buffer.select(vec![original_selection]).unwrap();
    buffer.insert(buffer.revision(), "e\u{301}").unwrap();
    let edited = "e\u{301}\r\n日本🙂\n";
    let retained_view = ViewState {
        top_line: 1,
        top_fraction: 0.25,
        left_column: 3,
        visible_lines: 8,
    };
    buffer.view = retained_view.clone();
    let original_object = buffer as *const Buffer;
    let revision = buffer.revision();
    let ticket: SaveTicket = buffer.save_ticket().unwrap();

    // Different surfaces may project the source, but must not reopen a model
    // from that projection. Read APIs do not consume Undo or change selection.
    assert_eq!(buffer.slice(buffer.line_range(0)), "e\u{301}");
    assert_eq!(buffer.slice(buffer.line_range(1)), "日本🙂");
    assert_eq!(buffer.position(buffer.byte_at(1, 2)), (1, 2));
    assert_eq!(buffer.source(), edited);
    assert_eq!(buffer.selections(), &[Selection::caret(3)]);
    assert_eq!(buffer.revision(), revision);

    // Move the owned allocation, not a source snapshot or an independent clone.
    let mut second_owner = vec![first_owner.take().unwrap()];
    assert!(first_owner.is_none());
    let adopted = second_owner[0].as_mut();
    assert!(std::ptr::eq(original_object, adopted as *const Buffer));
    assert_eq!(adopted.view, retained_view);
    assert_eq!(adopted.selections(), &[Selection::caret(3)]);
    assert_eq!(adopted.revision(), revision);
    assert!(adopted.can_undo());
    assert!(adopted.dirty());

    // A previously captured save can finish after adoption and a newer edit.
    adopted.insert(adopted.revision(), "x").unwrap();
    let newer = "e\u{301}x\r\n日本🙂\n";
    let acknowledgement = FileSnapshot {
        target: adopted.target.clone(),
        revision: FileRevision("cd".repeat(32)),
        content: ticket.request.content.clone(),
    };
    assert!(adopted.acknowledge(&ticket, &acknowledgement));
    assert_eq!(adopted.source(), newer);
    assert_eq!(adopted.selections(), &[Selection::caret(4)]);
    assert!(adopted.dirty());
    assert!(adopted.undo(adopted.revision()).unwrap());
    assert_eq!(adopted.source(), edited);
    assert!(
        !adopted.dirty(),
        "Undo reaches the acknowledged saved checkpoint"
    );
    assert!(adopted.undo(adopted.revision()).unwrap());
    assert_eq!(adopted.source(), source);
    assert_eq!(adopted.selections(), &[original_selection]);
    assert!(
        adopted.dirty(),
        "original source is older than the saved checkpoint"
    );
    assert!(adopted.redo(adopted.revision()).unwrap());
    assert!(adopted.redo(adopted.revision()).unwrap());
    assert_eq!(adopted.source(), newer);
    assert_eq!(adopted.source_revision, acknowledgement.revision);
}

#[test]
fn adopting_owned_buffer_preserves_uncommitted_composition_and_one_undo_transaction() {
    let mut first_owner = Some(Buffer::open(snapshot("one/two")).unwrap());
    let buffer = first_owner.as_mut().unwrap();
    let selections = vec![
        Selection { anchor: 3, head: 0 },
        Selection { anchor: 7, head: 4 },
    ];
    buffer.select(selections.clone()).unwrap();
    buffer.start_composition();
    buffer.update_composition("👩🏽‍".into());
    assert_eq!(buffer.source(), "one/two");
    assert_eq!(buffer.revision(), 0);

    let mut adopted = first_owner.take().unwrap();
    assert!(first_owner.is_none());
    assert!(adopted.composing());
    assert_eq!(adopted.preedit(), "👩🏽‍");
    assert_eq!(adopted.selections(), selections);
    assert!(matches!(adopted.save_ticket(), Err(BufferError::Composing)));
    assert_eq!(adopted.undo(0), Err(BufferError::Composing));
    adopted.commit_composition("👩🏽‍🚀").unwrap();
    assert_eq!(adopted.source(), "👩🏽‍🚀/👩🏽‍🚀");
    assert_eq!(adopted.revision(), 1);
    assert!(!adopted.composing());
    assert!(adopted.undo(1).unwrap());
    assert_eq!(adopted.source(), "one/two");
    assert_eq!(adopted.selections(), selections);
    assert!(!adopted.dirty());
    assert!(adopted.redo(2).unwrap());
    assert_eq!(adopted.source(), "👩🏽‍🚀/👩🏽‍🚀");
    assert_eq!(adopted.source_revision, FileRevision("ab".repeat(32)));
}
