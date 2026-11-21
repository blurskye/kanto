use super::*;

fn definition() -> Definition {
    Definition {
        title: "Review project".into(),
        description: String::new(),
        code: "let reviews = await parallel({jobs:args}); reviews".into(),
    }
}

#[tokio::test]
async fn large_valid_workflows_have_bounded_pages_and_complete_cursors() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    crate::storage::db::migrations::canonical::migrate(&db)
        .await
        .unwrap();
    let owner = queries::fixture_principal(&db, "large-workflows").await;
    for i in 0..32 {
        save(
            &db,
            &owner,
            SaveWorkflow {
                id: format!("large-{i:02}"),
                expected_revision: 0,
                definition: Definition {
                    code: ";\n".repeat(65_536),
                    ..definition()
                },
            },
        )
        .await
        .unwrap();
    }
    let mut after = None;
    let mut ids = std::collections::BTreeSet::new();
    loop {
        let page = list(&db, &owner, after).await.unwrap();
        assert!(serde_json::to_vec(&page).unwrap().len() < 4 * 1024 * 1024);
        for workflow in page.workflows {
            assert!(ids.insert(workflow.reference.id));
            assert_eq!(workflow.definition.code.len(), 128 * 1024);
        }
        after = page.next_after;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(ids.len(), 32);
}

#[tokio::test]
async fn versions_survive_cas_conflicts_retirement_and_foreign_read_attempts() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    crate::storage::db::migrations::canonical::migrate(&db)
        .await
        .unwrap();
    let a = queries::fixture_principal(&db, "workflow-a").await;
    let b = queries::fixture_principal(&db, "workflow-b").await;
    let request = SaveWorkflow {
        id: "inspect-project".into(),
        expected_revision: 0,
        definition: definition(),
    };
    let first = save(&db, &a, request.clone()).await.unwrap();
    assert_eq!(save(&db, &a, request.clone()).await.unwrap(), first);
    assert_eq!(
        list(&db, &a, None).await.unwrap().workflows,
        vec![first.clone()]
    );
    assert!(matches!(
        load(&db, &b, first.reference.clone()).await,
        Err(Failure::Forbidden)
    ));
    assert!(list(&db, &b, None).await.unwrap().workflows.is_empty());
    let other = save(&db, &b, request.clone()).await.unwrap();
    assert_eq!(
        other.reference, first.reference,
        "names are scoped to their owner"
    );
    let mut other_edit = request.clone();
    other_edit.expected_revision = 1;
    other_edit.definition.code = "args".into();
    let other_edit = save(&db, &b, other_edit).await.unwrap();
    assert_ne!(other_edit.definition, first.definition);
    assert_eq!(load(&db, &a, first.reference.clone()).await.unwrap(), first);
    let mut edit = request.clone();
    edit.expected_revision = 1;
    edit.definition.title = "Changed title".into();
    let second = save(&db, &a, edit.clone()).await.unwrap();
    assert_eq!(second.reference.revision, 2);
    assert_eq!(save(&db, &a, edit).await.unwrap(), second);
    let mut stale = request.clone();
    stale.definition.title = "Stale title".into();
    assert!(matches!(save(&db, &a, stale).await, Err(Failure::Conflict)));
    assert!(matches!(
        save(&db, &a, request).await,
        Err(Failure::Conflict)
    ));
    assert_eq!(
        load(&db, &a, first.reference.clone())
            .await
            .unwrap()
            .definition,
        first.definition
    );
    retire(&db, &a, second.reference.clone()).await.unwrap();
    let old = load(&db, &a, first.reference).await.unwrap();
    assert!(old.retired);
    assert_eq!(old.definition, first.definition);
    let edit = SaveWorkflow {
        id: second.reference.id,
        expected_revision: 2,
        definition: second.definition,
    };
    assert!(matches!(save(&db, &a, edit).await, Err(Failure::Conflict)));
    crate::storage::db::queries::settings_fixtures::disable_principal(&db, a.user_id()).await;
    assert!(matches!(list(&db, &a, None).await, Err(Failure::Forbidden)));
}

#[tokio::test]
async fn scheduled_pin_must_name_a_current_version_at_save_time() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    crate::storage::db::migrations::canonical::migrate(&db)
        .await
        .unwrap();
    let owner = queries::fixture_principal(&db, "scheduled-workflow").await;
    let saved = save(
        &db,
        &owner,
        SaveWorkflow {
            id: "review-projects".into(),
            expected_revision: 0,
            definition: definition(),
        },
    )
    .await
    .unwrap();
    let pin = kanto_contracts::schedules::ScheduledWorkflow {
        reference: saved.reference.clone(),
        args: serde_json::json!({"topics": ["first"]}),
    };
    validate_pin(&db, &owner, &pin).await.unwrap();
    let missing = kanto_contracts::schedules::ScheduledWorkflow {
        reference: Reference {
            id: "missing".into(),
            revision: 1,
        },
        args: serde_json::json!({}),
    };
    assert!(validate_pin(&db, &owner, &missing).await.is_err());
    retire(&db, &owner, saved.reference.clone()).await.unwrap();
    assert!(
        validate_pin(&db, &owner, &pin).await.is_err(),
        "a retired pin cannot be saved; its occurrences are blocked instead"
    );
}
