use super::*;
use crate::conversations::service::{set_chat_project_id, update_chat_title};
use crate::registry::service::create_sidebar_item;
use crate::storage::installed::DurableStore;

async fn fixture() -> (
    crate::storage::db::test_support::TestDirectory,
    DurableStore,
    String,
    Principal,
) {
    let root = crate::storage::db::test_support::TestDirectory::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&*root, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let url = format!("sqlite://{}", root.join("state.db").display());
    let store = DurableStore::connect(&url).await.unwrap();
    store.migrate().await.unwrap();
    let pool = store.database.sqlite_pool().expect("sqlite fixture");
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('owner','owner','admin',true,1,1)").execute(pool).await.unwrap();
    let token = store.identity().issue_session("owner", 1).await.unwrap();
    let owner = store
        .identity()
        .authenticate(&token.token, 2)
        .await
        .unwrap()
        .unwrap();
    (root, store, url, owner)
}
#[tokio::test]
async fn pages_search_all_chats_and_relative_drag_keeps_unloaded_rows() {
    use kanto_contracts::conversations::browse::*;
    let (_root, store, _, owner) = fixture().await;
    let project = create_sidebar_item(&store.database, "projects", "Specific project", None)
        .await
        .unwrap();
    let mut all = Vec::new();
    for n in 0..135 {
        let id = store.create_chat(&format!("Chat {n}")).await.unwrap();
        if n % 3 == 0 {
            set_chat_project_id(&store.database, id, Some(project))
                .await
                .unwrap();
        }
        all.push(id);
    }
    let pool = store.database.sqlite_pool().expect("sqlite fixture");
    sqlx::query(
        "insert into messages(chat_id,role,content) values($1,'user','buried message needle')",
    )
    .bind(all[0])
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("update chats set title='literal %_! name' where id=$1")
        .bind(all[1])
        .execute(pool)
        .await
        .unwrap();
    let request = ChatPageRequest {
        group: ChatGroup::All,
        query: String::new(),
        after: None,
        limit: 9,
    };
    let first = page(&store.database, &owner, &request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.chats.len(), 9);
    assert!(first.next.is_some());
    let mut next = Some(first.clone());
    let mut loaded = Vec::new();
    while let Some(current) = next {
        assert!(current.chats.len() <= 9);
        loaded.extend(ids(&current.chats));
        next = if let Some(cursor) = current.next {
            Some(
                page(
                    &store.database,
                    &owner,
                    &ChatPageRequest {
                        after: Some(cursor),
                        ..request.clone()
                    },
                )
                .await
                .unwrap()
                .unwrap(),
            )
        } else {
            None
        };
    }
    assert_eq!(loaded.len(), 135);
    assert_eq!(
        loaded
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        135
    );
    let inserted = store.create_chat("New arrival").await.unwrap();
    let continuation = page(
        &store.database,
        &owner,
        &ChatPageRequest {
            after: first.next.clone(),
            ..request.clone()
        },
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(ids(&continuation.chats), loaded[9..18]);
    assert!(!continuation.chats.iter().any(|c| c.id == inserted));
    sqlx::query("delete from chats where id=$1")
        .bind(inserted)
        .execute(pool)
        .await
        .unwrap();
    for (query, expected) in [("buried message needle", all[0]), ("%_!", all[1])] {
        let found = page(
            &store.database,
            &owner,
            &ChatPageRequest {
                query: query.into(),
                ..request.clone()
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(ids(&found.chats), [expected]);
    }
    let assigned = page(
        &store.database,
        &owner,
        &ChatPageRequest {
            group: ChatGroup::Project(project),
            query: "Specific project".into(),
            limit: 100,
            ..request.clone()
        },
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(assigned.chats.len(), 45);
    assert!(assigned.chats.iter().all(|c| c.project_id == Some(project)));
    let unassigned = page(
        &store.database,
        &owner,
        &ChatPageRequest {
            group: ChatGroup::Unassigned,
            limit: 100,
            ..request.clone()
        },
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(unassigned.chats.len(), 90);
    assert!(unassigned.chats.iter().all(|c| c.project_id.is_none()));
    // Place a chat beyond the old 100-row cap using only its visible anchor.
    let placement = ChatPlacement {
        chat_id: *loaded.last().unwrap(),
        anchor_id: loaded[0],
        after: false,
        revision: first.revision,
    };
    let revision = place(&store.database, &owner, &placement)
        .await
        .unwrap()
        .unwrap();
    assert!(revision > first.revision);
    assert!(place(&store.database, &owner, &placement)
        .await
        .unwrap()
        .is_none());
    assert!(page(
        &store.database,
        &owner,
        &ChatPageRequest {
            after: first.next,
            ..request.clone()
        }
    )
    .await
    .unwrap()
    .is_none());
    let reordered = page(&store.database, &owner, &request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reordered.chats[0].id, placement.chat_id);
    assert_eq!(reordered.chats[1].id, placement.anchor_id);
    let count: i64 = sqlx::query_scalar("select count(*) from chats")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(count, 135);
    assert!(!ChatPageRequest {
        limit: 101,
        ..request
    }
    .valid());
}

#[tokio::test]
async fn explicit_move_checks_owner_and_membership_without_selecting_or_granting_a_directory() {
    let (_root, store, url, owner) = fixture().await;
    let pool = store.database.sqlite_pool().expect("sqlite fixture");
    let a = store.create_chat("A").await.unwrap();
    let b = store.create_chat("B").await.unwrap();
    let public = create_sidebar_item(
        &store.database,
        "projects",
        "Unavailable directory",
        Some("~/not-a-real-directory"),
    )
    .await
    .unwrap();
    let private = create_sidebar_item(&store.database, "projects", "Other owner", None)
        .await
        .unwrap();
    sqlx::query("insert into project_owners(project_id,principal_id) values($1,'someone-else')")
        .bind(private)
        .execute(pool)
        .await
        .unwrap();
    let request = ChatProjectChange {
        chat_id: a,
        project_id: Some(private),
        expected_project_id: None,
    };
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('reader','reader','user',true,1,1)").execute(pool).await.unwrap();
    let token = store.identity().issue_session("reader", 1).await.unwrap();
    let reader = store
        .identity()
        .authenticate(&token.token, 2)
        .await
        .unwrap()
        .unwrap();
    assert!(move_chat(&store.database, &reader, &request).await.is_err());
    use kanto_contracts::conversations::browse::*;
    assert!(page(
        &store.database,
        &reader,
        &ChatPageRequest {
            group: ChatGroup::All,
            query: String::new(),
            after: None,
            limit: 10
        }
    )
    .await
    .is_err());
    assert!(place(
        &store.database,
        &reader,
        &ChatPlacement {
            chat_id: a,
            anchor_id: b,
            after: false,
            revision: 0
        }
    )
    .await
    .is_err());
    assert!(!move_chat(&store.database, &owner, &request).await.unwrap());
    let request = ChatProjectChange {
        project_id: Some(public),
        ..request
    };
    assert!(move_chat(&store.database, &owner, &request).await.unwrap());
    assert!(!move_chat(
        &store.database,
        &owner,
        &ChatProjectChange {
            project_id: None,
            ..request
        }
    )
    .await
    .unwrap());
    assert_eq!(
        store
            .list_chats()
            .await
            .unwrap()
            .iter()
            .find(|c| c.id == b)
            .unwrap()
            .project_id,
        None
    );
    for query in [
        "select count(*) from workspaces",
        "select count(*) from workspace_selections",
        "select count(*) from project_directories",
    ] {
        let count: i64 = sqlx::query_scalar(query).fetch_one(pool).await.unwrap();
        assert_eq!(count, 0);
    }
    drop(store);
    let store = DurableStore::connect(&url).await.unwrap();
    store.migrate().await.unwrap();
    assert_eq!(
        store
            .list_chats()
            .await
            .unwrap()
            .iter()
            .find(|c| c.id == a)
            .unwrap()
            .project_id,
        Some(public)
    );
    assert!(move_chat(
        &store.database,
        &owner,
        &ChatProjectChange {
            chat_id: a,
            project_id: None,
            expected_project_id: Some(public)
        }
    )
    .await
    .unwrap());
    assert_eq!(
        store
            .list_chats()
            .await
            .unwrap()
            .iter()
            .find(|c| c.id == a)
            .unwrap()
            .project_id,
        None
    );
}

fn ids(rows: &[StoredChatSummary]) -> Vec<i64> {
    rows.iter().map(|r| r.id).collect()
}

#[tokio::test]
async fn unicode_search_matches_titles_projects_and_message_content() {
    use kanto_contracts::conversations::browse::*;
    let (_root, store, _, owner) = fixture().await;
    let title = store.create_chat("План").await.unwrap();
    let project = create_sidebar_item(&store.database, "projects", "État", None)
        .await
        .unwrap();
    let by_project = store.create_chat("project chat").await.unwrap();
    set_chat_project_id(&store.database, by_project, Some(project))
        .await
        .unwrap();
    let message = store.create_chat("message chat").await.unwrap();
    sqlx::query("insert into messages(chat_id,role,content) values($1,'user','Résumé')")
        .bind(message)
        .execute(store.database.sqlite_pool().unwrap())
        .await
        .unwrap();
    for (query, id) in [
        ("План", title),
        ("пЛаН", title),
        ("État", by_project),
        ("éTAT", by_project),
        ("Résumé", message),
        ("rÉSUMÉ", message),
    ] {
        let result = page(
            &store.database,
            &owner,
            &ChatPageRequest {
                group: ChatGroup::All,
                query: query.into(),
                after: None,
                limit: 20,
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            result.chats.iter().map(|chat| chat.id).collect::<Vec<_>>(),
            vec![id],
            "{query}"
        );
    }
}
