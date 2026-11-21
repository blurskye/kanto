//! Project selection regressions: ownership, atomic chat binding and the
//! runtime select/clear behavior through the API store fixtures.
#[path = "selection_contention_tests.rs"]
mod contention;
use crate::conversations::service::create_chat_in_project;
use crate::identity::Principal;
use crate::projects::selection::{directories, list, select};
use crate::projects::Projects;
use crate::registry::service::create_sidebar_item;
use crate::storage::installed::DurableStore;
use kanto_contracts::projects::ProjectTarget;

async fn principal(store: &DurableStore, id: &str) -> Principal {
    let pool = store.database.sqlite_pool().expect("SQLite fixture");
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values($1,$1,'admin',true,1,1)").bind(id).execute(pool).await.unwrap();
    let session = store.identity().issue_session(id, 1).await.unwrap();
    store
        .identity()
        .authenticate(&session.token, 2)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn one_project_selects_its_directory_and_chat_and_survives_reload() {
    let root = std::env::temp_dir().join(format!("kanto-project-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let url = format!("sqlite://{}", root.join("state.db").display());
    let store = DurableStore::connect(&url).await.unwrap();
    store.migrate().await.unwrap();
    let owner = principal(&store, "owner").await;
    let record = create_sidebar_item(
        &store.database,
        "projects",
        "d",
        Some(root.to_str().unwrap()),
    )
    .await
    .unwrap();
    let chat = store.create_chat("Project chat").await.unwrap();
    let chosen = select(
        &store.database,
        &owner,
        ProjectTarget::Saved(record),
        Some(chat),
    )
    .await
    .unwrap();
    assert_eq!(chosen.record.as_ref().unwrap().id, record);
    assert_eq!(chosen.record.as_ref().unwrap().title, "d");
    assert_eq!(chosen.directory.as_ref().unwrap().record_id, Some(record));
    assert_eq!(
        store.list_chats().await.unwrap()[0].project_id,
        Some(record)
    );
    let again = directories(&store.database, &owner).await.unwrap();
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].record_id, Some(record));
    assert_eq!(list(&store.database, &owner).await.unwrap().len(), 1);
    store.database.sqlite_pool().unwrap().close().await;
    drop(store);
    let store = DurableStore::connect(&url).await.unwrap();
    store.migrate().await.unwrap();
    assert_eq!(
        store.list_chats().await.unwrap()[0].project_id,
        Some(record)
    );
    assert_eq!(directories(&store.database, &owner).await.unwrap(), again);
    assert_eq!(
        Projects::new(store.database.clone())
            .selected(&owner)
            .await
            .unwrap(),
        Some(again[0].id.clone())
    );
    // A failed chat write cannot leave the default directory changed.
    assert!(select(
        &store.database,
        &owner,
        ProjectTarget::Default,
        Some(chat + 999)
    )
    .await
    .is_err());
    assert_eq!(
        Projects::new(store.database.clone())
            .selected(&owner)
            .await
            .unwrap(),
        Some(again[0].id.clone())
    );
    assert_eq!(
        store.list_chats().await.unwrap()[0].project_id,
        Some(record)
    );
    select(&store.database, &owner, ProjectTarget::Default, Some(chat))
        .await
        .unwrap();
    assert!(Projects::new(store.database.clone())
        .selected(&owner)
        .await
        .unwrap()
        .is_none());
    assert!(store.list_chats().await.unwrap()[0].project_id.is_none());
    let admitted = create_chat_in_project(&store.database, "Admitted", Some(record))
        .await
        .unwrap();
    assert_eq!(
        store
            .list_chats()
            .await
            .unwrap()
            .iter()
            .find(|c| c.id == admitted)
            .unwrap()
            .project_id,
        Some(record)
    );
    assert!(
        create_chat_in_project(&store.database, "Invalid", Some(record + 999))
            .await
            .is_err()
    );
    assert_eq!(store.list_chats().await.unwrap().len(), 2);
    println!("Project persistence fixture retained: {}", root.display());
}

#[tokio::test]
async fn new_directory_projects_are_private_and_missing_paths_do_not_select() {
    let root = std::env::temp_dir().join(format!("kanto-project-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    store.migrate().await.unwrap();
    let owner = principal(&store, "owner").await;
    let other = principal(&store, "other").await;
    let chosen = select(
        &store.database,
        &owner,
        ProjectTarget::Create {
            title: "private".into(),
            path: root.to_str().unwrap().into(),
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(chosen.record.as_ref().unwrap().title, "private");
    assert!(select(
        &store.database,
        &owner,
        ProjectTarget::Create {
            title: "different".into(),
            path: root.to_str().unwrap().into()
        },
        None
    )
    .await
    .is_err());
    assert_eq!(list(&store.database, &owner).await.unwrap().len(), 1);
    let id = chosen.record.as_ref().unwrap().id;
    assert!(list(&store.database, &other).await.unwrap().is_empty());
    assert!(
        select(&store.database, &other, ProjectTarget::Saved(id), None)
            .await
            .is_err()
    );
    assert!(select(
        &store.database,
        &other,
        ProjectTarget::Registered(chosen.directory.as_ref().unwrap().id.clone()),
        None
    )
    .await
    .is_err());
    assert!(directories(&store.database, &other)
        .await
        .unwrap()
        .is_empty());
    let missing = create_sidebar_item(
        &store.database,
        "projects",
        "missing",
        Some(root.join("missing").to_str().unwrap()),
    )
    .await
    .unwrap();
    assert!(
        select(&store.database, &owner, ProjectTarget::Saved(missing), None)
            .await
            .is_err()
    );
    assert_eq!(
        Projects::new(store.database.clone())
            .selected(&owner)
            .await
            .unwrap(),
        chosen.directory.map(|d| d.id)
    );
    std::fs::remove_dir(root).unwrap();
}
