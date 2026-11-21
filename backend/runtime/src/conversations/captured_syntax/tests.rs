use super::*;
use crate::storage::db::queries::conversations as queries;
use kanto_contracts::{conversations::sessions::StoredMessage, projects::language::ByteRange};

pub(crate) async fn database() -> Database {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    crate::storage::db::migrations::canonical::migrate(&db)
        .await
        .unwrap();
    db
}
async fn owner(db: &Database) -> Principal {
    let identity = crate::identity::IdentityService::new(db.clone());
    identity.migrate().await.unwrap();
    identity
        .create_initial_admin("owner", "Owner", "unused fixture PHC", 1)
        .await
        .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let session = identity.issue_session("owner", now).await.unwrap();
    identity
        .authenticate(&session.token, now)
        .await
        .unwrap()
        .unwrap()
}
async fn stored(db: &Database, chat: i64, presentation: ToolPresentation) -> (i64, String) {
    let raw = serde_json::to_string(&presentation).unwrap();
    let id = queries::save_message(
        db,
        &StoredMessage {
            steered: false,
            bot_id: None,
            id: 0,
            chat_id: chat,
            role: "tool".into(),
            content: "Written".into(),
            tool_name: Some("write_file".into()),
            tool_title: Some("Write file".into()),
            tool_target: presentation.target,
            tool_success: Some(true),
            tool_presentation_json: Some(raw.clone()),
            provider_payload_json: None,
            attachments: vec![],
        },
    )
    .await
    .unwrap();
    (id, raw)
}
#[tokio::test]
async fn authority_chat_side_revision_digest_and_utf8_mismatches_fail_closed() {
    let db = database().await;
    let chat = queries::create_chat(&db, "Captured").await.unwrap();
    let other = queries::create_chat(&db, "Other").await.unwrap();
    let (message, raw) = stored(
        &db,
        chat,
        ToolPresentation {
            kind: ToolPresentationKind::Write,
            target: Some("never-open-this.rs".into()),
            before: None,
            after: Some("fn main() { let s = \"é🙂\"; }\n".into()),
            ..Default::default()
        },
    )
    .await;
    let metadata: CapturedMetadata =
        serde_json::from_str(&annotate(&raw, raw.clone(), chat, message).unwrap()).unwrap();
    assert_eq!(
        metadata.captured_evidence.len(),
        1,
        "unknown before is not an empty source"
    );
    let evidence = metadata.captured_evidence[0].clone();
    assert_eq!(evidence.side, EvidenceSide::After);
    let request = CapturedSyntaxRequest {
        runtime_id: "r".into(),
        client_epoch: "e".into(),
        range: ByteRange {
            start: 0,
            end: evidence.source_bytes,
        },
        evidence,
    };
    let admin = owner(&db).await;
    let denied = Principal::verified("viewer".into(), "viewer".into());
    assert!(load(&db, &denied, &request).await.is_err());
    assert_eq!(
        load(&db, &admin, &request).await.unwrap().text,
        "fn main() { let s = \"é🙂\"; }\n"
    );
    let mut bad = request.clone();
    bad.evidence.chat_id = other;
    assert!(load(&db, &admin, &bad).await.is_err());
    bad = request.clone();
    bad.evidence.side = EvidenceSide::Before;
    assert!(load(&db, &admin, &bad).await.is_err());
    bad = request.clone();
    bad.evidence.presentation_revision = "f".repeat(64);
    assert!(load(&db, &admin, &bad).await.is_err());
    bad = request.clone();
    bad.evidence.source_digest = "f".repeat(64);
    assert!(load(&db, &admin, &bad).await.is_err());
    bad = request.clone();
    bad.range.start = "fn main() { let s = \"".len() as u32 + 1;
    assert!(load(&db, &admin, &bad).await.is_err());
    bad = request;
    bad.evidence.file = EvidenceFile::FileEdit { index: 0 };
    assert!(load(&db, &admin, &bad).await.is_err());
}
#[test]
fn projection_never_promotes_legacy_recovered_or_spoofed_source_to_stored_truth() {
    let original = ToolPresentation {
        kind: ToolPresentationKind::Write,
        target: Some("legacy.ts".into()),
        ..Default::default()
    };
    let raw = serde_json::to_string(&original).unwrap();
    let restored = ToolPresentation {
        after: Some("const recovered = true;\n".into()),
        ..original
    };
    let projected = annotate(&raw, serde_json::to_string(&restored).unwrap(), 1, 2).unwrap();
    let metadata: CapturedMetadata = serde_json::from_str(&projected).unwrap();
    assert!(metadata.captured_evidence.is_empty());
    assert!(
        projected.contains("recovered"),
        "presentation fallback stays available and plain"
    );
    let mut spoofed: serde_json::Value = serde_json::from_str(&raw).unwrap();
    spoofed["captured_evidence"] = serde_json::json!([{ "principal": "admin" }]);
    let spoofed = spoofed.to_string();
    assert!(serde_json::from_str::<CapturedMetadata>(
        &annotate(&spoofed, spoofed.clone(), 1, 2).unwrap()
    )
    .unwrap()
    .captured_evidence
    .is_empty());
}
#[tokio::test]
async fn confirmed_file_edits_have_exact_independent_sides_and_omitted_files_are_not_invented() {
    use kanto_contracts::tools::project::FileChange;
    let db = database().await;
    let chat = queries::create_chat(&db, "Partial").await.unwrap();
    let (id, raw) = stored(
        &db,
        chat,
        ToolPresentation {
            kind: ToolPresentationKind::Edit,
            project_details: Some(ProjectToolDetails::FileEdits {
                files: vec![FileChange {
                    kind: kanto_contracts::tools::project::FileChangeKind::Modified,
                    path: "file.ts".into(),
                    before: "".into(),
                    after: "let v = 1;\n".into(),
                }],
                omitted_files: 2,
            }),
            ..Default::default()
        },
    )
    .await;
    let metadata: CapturedMetadata =
        serde_json::from_str(&annotate(&raw, raw.clone(), chat, id).unwrap()).unwrap();
    assert_eq!(metadata.captured_evidence.len(), 2);
    assert_eq!(
        metadata.captured_evidence[0].source_bytes, 0,
        "known empty before is distinct from unavailable"
    );
    let admin = owner(&db).await;
    for evidence in metadata.captured_evidence {
        let request = CapturedSyntaxRequest {
            runtime_id: "r".into(),
            client_epoch: "e".into(),
            range: ByteRange {
                start: 0,
                end: evidence.source_bytes,
            },
            evidence,
        };
        let result = load(&db, &admin, &request).await.unwrap();
        assert_eq!(result.language, "typescript");
        assert_eq!(
            result.text,
            if request.evidence.side == EvidenceSide::Before {
                ""
            } else {
                "let v = 1;\n"
            }
        );
    }
}
#[tokio::test]
async fn all_32_file_edits_receive_both_captured_sides() {
    use kanto_contracts::tools::project::{FileChange, FileChangeKind};
    let db = database().await;
    let chat = queries::create_chat(&db, "32 files").await.unwrap();
    let (id, raw) = stored(
        &db,
        chat,
        ToolPresentation {
            kind: ToolPresentationKind::Edit,
            project_details: Some(ProjectToolDetails::FileEdits {
                files: (0..32)
                    .map(|index| FileChange {
                        kind: FileChangeKind::Modified,
                        path: format!("file{index}.rs"),
                        before: "fn before() {}\n".into(),
                        after: "fn after() {}\n".into(),
                    })
                    .collect(),
                omitted_files: 0,
            }),
            ..Default::default()
        },
    )
    .await;
    let metadata: CapturedMetadata =
        serde_json::from_str(&annotate(&raw, raw.clone(), chat, id).unwrap()).unwrap();
    assert_eq!(metadata.captured_evidence.len(), 64);
    let admin = owner(&db).await;
    for side in [EvidenceSide::Before, EvidenceSide::After] {
        let evidence = metadata
            .captured_evidence
            .iter()
            .find(|e| e.file == EvidenceFile::FileEdit { index: 31 } && e.side == side)
            .unwrap()
            .clone();
        let request = CapturedSyntaxRequest {
            runtime_id: "r".into(),
            client_epoch: "e".into(),
            range: ByteRange {
                start: 0,
                end: evidence.source_bytes,
            },
            evidence,
        };
        assert_eq!(
            load(&db, &admin, &request).await.unwrap().text,
            if side == EvidenceSide::Before {
                "fn before() {}\n"
            } else {
                "fn after() {}\n"
            }
        );
    }
}

#[test]
fn binary_and_oversized_sources_receive_no_descriptor() {
    for text in [
        "binary\0source".into(),
        "x".repeat(MAX_SOURCE_BYTES as usize + 1),
    ] {
        let raw = serde_json::to_string(&ToolPresentation {
            kind: ToolPresentationKind::Write,
            target: Some("file.rs".into()),
            after: Some(text),
            ..Default::default()
        })
        .unwrap();
        let result: CapturedMetadata =
            serde_json::from_str(&annotate(&raw, raw.clone(), 1, 2).unwrap()).unwrap();
        assert!(result.captured_evidence.is_empty());
    }
}
