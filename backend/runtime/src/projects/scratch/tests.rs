//! Scratch workspace, upload and Saved-copy behavior.
use super::*;
use crate::{
    attachments::service as attachments,
    identity::caller::{test_support::caller, AuthenticatedCaller},
    resources::RuntimeResources,
    storage::{db::test_support::Fixture, installed::DurableStore},
};
use kanto_contracts::{
    attachments::{CopyAttachment, UploadAttachment},
    projects::PrepareChatWorkspace,
};

async fn fixture() -> (Fixture, RuntimeResources, AuthenticatedCaller) {
    let fixture = Fixture::sqlite().await;
    let store = DurableStore::from_test_database(fixture.database.clone(), fixture.root.clone());
    store
        .identity()
        .create_initial_admin("owner", "owner", "fixture", 1)
        .await
        .unwrap();
    let resources = RuntimeResources::from_store(store, &fixture.root).unwrap();
    let caller = caller(&resources, "owner").await.unwrap();
    (fixture, resources, caller)
}

#[tokio::test]
async fn upload_reuses_workspace_after_reconnect_and_saved_copy_keeps_original() {
    let (fixture, resources, caller) = fixture().await;
    let request = PrepareChatWorkspace {
        operation_id: "files-first".into(),
        chat_id: 0,
    };
    let workspace = prepare(&resources, &caller, request.clone()).await.unwrap();
    assert!(workspace.chat_id > 0);
    assert_eq!(
        prepare(&resources, &caller, request.clone()).await.unwrap(),
        workspace
    );
    assert_eq!(
        read(&resources, &caller, workspace.chat_id).await.unwrap(),
        Some(workspace.clone())
    );
    assert!(Projects::new(fixture.database.clone())
        .list(caller.principal())
        .await
        .unwrap()
        .is_empty());
    assert!(Projects::new(fixture.database.clone())
        .selected(caller.principal())
        .await
        .unwrap()
        .is_none());
    let original = attachments::upload(
        &fixture.database,
        &resources.data_dir,
        &resources.handles.blobs,
        caller.principal(),
        UploadAttachment {
            project_directory_id: workspace.directory_id.clone(),
            chat_id: Some(workspace.chat_id),
            name: "notes.txt".into(),
            content_type: "text/plain".into(),
            data_base64: "a2VlcA==".into(),
        },
        None,
    )
    .await
    .unwrap();
    let saved = attachments::list(
        &fixture.database,
        caller.principal(),
        &workspace.directory_id,
        None,
    )
    .await
    .unwrap();
    assert_eq!(saved, vec![original.clone()]);
    let path = fixture.root.join("destination");
    std::fs::create_dir(&path).unwrap();
    let destination = Projects::new(fixture.database.clone())
        .register(caller.principal(), path.to_str().unwrap())
        .await
        .unwrap();
    let copy_request = CopyAttachment {
        source_directory_id: workspace.directory_id.clone(),
        id: original.file.id.clone(),
        target_directory_id: destination.id.clone(),
    };
    let copied = attachments::copy(&resources, &caller, copy_request.clone())
        .await
        .unwrap();
    assert_ne!(copied.file.id, original.file.id);
    assert_eq!(copied.sha256, original.sha256);
    assert_eq!(
        attachments::copy(&resources, &caller, copy_request)
            .await
            .unwrap(),
        copied
    );
    assert_eq!(
        attachments::scoped(
            &fixture.database,
            caller.principal(),
            &workspace.directory_id,
            &original.file.id
        )
        .await
        .unwrap(),
        original
    );
    assert!(attachments::scoped(
        &fixture.database,
        caller.principal(),
        &destination.id,
        &original.file.id
    )
    .await
    .is_err());
    let bytes = attachments::read(
        &fixture.database,
        &resources.data_dir,
        &resources.handles.blobs,
        caller.principal(),
        &destination.id,
        &copied.file.id,
        0,
    )
    .await
    .unwrap();
    assert_eq!(bytes.data_base64, "a2VlcA==");
    assert_eq!(
        attachments::list(&fixture.database, caller.principal(), &destination.id, None)
            .await
            .unwrap(),
        vec![copied]
    );
    // Reconnecting as the same owner must not create another workspace.
    let another = crate::identity::caller::test_support::caller(&resources, "owner")
        .await
        .unwrap();
    assert_eq!(
        prepare(&resources, &another, request.clone())
            .await
            .unwrap(),
        workspace
    );
    assert!(prepare(
        &resources,
        &another,
        PrepareChatWorkspace {
            operation_id: request.operation_id,
            chat_id: workspace.chat_id,
        }
    )
    .await
    .is_err());
    let pool = fixture.database.sqlite_pool().unwrap();
    let runs: i64 = sqlx::query_scalar("select count(*) from agent_runs")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(
        runs, 0,
        "preparing files and copying never start a model run"
    );
    let report = resources
        .handles
        .lifecycle
        .shutdown(std::time::Duration::from_secs(1))
        .await;
    assert!(report.clean());
}

#[tokio::test]
async fn project_chat_cannot_acquire_scratch_and_foreign_directory_cannot_receive_a_copy() {
    let (fixture, resources, caller) = fixture().await;
    let path = fixture.root.join("project");
    std::fs::create_dir(&path).unwrap();
    let selection = crate::projects::selection::select(
        &fixture.database,
        caller.principal(),
        kanto_contracts::projects::ProjectTarget::Directory(path.to_str().unwrap().into()),
        None,
    )
    .await
    .unwrap();
    let chat = crate::conversations::service::create_chat_in_project(
        &fixture.database,
        "Project chat",
        Some(selection.record.unwrap().id),
    )
    .await
    .unwrap();
    assert!(prepare(
        &resources,
        &caller,
        PrepareChatWorkspace {
            operation_id: "files-project".into(),
            chat_id: chat
        }
    )
    .await
    .is_err());
    assert!(attachments::copy(
        &resources,
        &caller,
        CopyAttachment {
            source_directory_id: selection.directory.unwrap().id,
            id: "missing".into(),
            target_directory_id: "foreign".into(),
        }
    )
    .await
    .is_err());
    let report = resources
        .handles
        .lifecycle
        .shutdown(std::time::Duration::from_secs(1))
        .await;
    assert!(report.clean());
}

async fn assert_single_scratch(fixture: &Fixture, resources: &RuntimeResources) {
    // The database fixture already contains its initial chat.
    for (query, expected) in [
        ("select count(*) from workspaces", 1),
        ("select count(*) from scratch_folders", 1),
        ("select count(*) from chats", 2),
    ] {
        let count: i64 = sqlx::query_scalar(query)
            .fetch_one(fixture.database.sqlite_pool().unwrap())
            .await
            .unwrap();
        assert_eq!(count, expected, "unexpected count for {query}");
    }
    assert_eq!(
        std::fs::read_dir(resources.data_dir.join("scratch"))
            .unwrap()
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_new_chat_preparations_remove_the_unused_folder() {
    let (fixture, resources, caller) = fixture().await;
    let request = PrepareChatWorkspace {
        operation_id: "concurrent-files".into(),
        chat_id: 0,
    };
    let (first, second) = tokio::join!(
        prepare(&resources, &caller, request.clone()),
        prepare(&resources, &caller, request),
    );
    assert_eq!(first.unwrap(), second.unwrap());
    assert_single_scratch(&fixture, &resources).await;
    assert!(resources
        .handles
        .lifecycle
        .shutdown(std::time::Duration::from_secs(1))
        .await
        .clean());
}

#[tokio::test]
async fn unused_cleanup_preserves_files_and_bound_workspaces() {
    let (fixture, resources, caller) = fixture().await;
    let directory = chat_folder(
        &fixture.database,
        &resources.data_dir,
        caller.principal(),
        0,
    )
    .await
    .unwrap();
    let path = Projects::new(fixture.database.clone())
        .frozen_root("owner", &directory)
        .await
        .unwrap();
    std::fs::write(path.join("keep.txt"), "user data").unwrap();
    remove_unused(&fixture.database, caller.principal(), &directory)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(path.join("keep.txt")).unwrap(),
        "user data"
    );
    std::fs::remove_file(path.join("keep.txt")).unwrap();
    let chat = crate::conversations::service::create_chat(&fixture.database, "Files")
        .await
        .unwrap();
    let mut tx = fixture.database.write_transaction().await.unwrap();
    chat_tools::attach_scratch(&mut tx, &directory, chat)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    remove_unused(&fixture.database, caller.principal(), &directory)
        .await
        .unwrap();
    assert!(path.is_dir());
    assert_single_scratch(&fixture, &resources).await;
    assert!(resources
        .handles
        .lifecycle
        .shutdown(std::time::Duration::from_secs(1))
        .await
        .clean());
}

/// Simultaneous file/run/media preparations must capture the same folder before
/// either starts freezing instructions or grants.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_preparations_of_an_existing_chat_return_its_same_folder() {
    let (fixture, resources, caller) = fixture().await;
    let chat = crate::conversations::service::create_chat(&fixture.database, "Shared files")
        .await
        .unwrap();
    let (first, second) = tokio::join!(
        chat_folder(
            &fixture.database,
            &resources.data_dir,
            caller.principal(),
            chat
        ),
        chat_folder(
            &fixture.database,
            &resources.data_dir,
            caller.principal(),
            chat
        ),
    );
    let first = first.unwrap();
    assert_eq!(first, second.unwrap());
    let bound = read(&resources, &caller, chat).await.unwrap().unwrap();
    assert_eq!(bound.directory_id, first);
    assert_single_scratch(&fixture, &resources).await;
    assert!(Projects::new(fixture.database.clone())
        .list(caller.principal())
        .await
        .unwrap()
        .is_empty());
    let report = resources
        .handles
        .lifecycle
        .shutdown(std::time::Duration::from_secs(1))
        .await;
    assert!(report.clean());
}
