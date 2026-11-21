use super::*;

#[cfg(unix)]
async fn saved_project() -> (
    crate::storage::db::test_support::TestDirectory,
    Projects,
    Principal,
    Principal,
    ProjectSelection,
    SavedProjectIdentity,
) {
    use crate::storage::db::test_support::{seed_user, TestDirectory};
    let folder = TestDirectory::new();
    let database = crate::storage::installed::DurableStore::connect("sqlite::memory:")
        .await
        .unwrap()
        .database;
    seed_user(&database, "owner").await;
    seed_user(&database, "other").await;
    let owner = Principal::verified("owner".into(), "admin".into());
    let other = Principal::verified("other".into(), "admin".into());
    let saved = selection::create(&database, &owner, "Before", folder.to_str().unwrap())
        .await
        .unwrap();
    let project = SavedProjectIdentity {
        project_id: saved.record.as_ref().unwrap().id,
        directory_id: saved.directory.as_ref().unwrap().id.clone(),
    };
    (
        folder,
        Projects::new(database),
        owner,
        other,
        saved,
        project,
    )
}

#[cfg(unix)]
#[tokio::test]
async fn rename_changes_only_the_owned_title_and_rejects_stale_or_foreign_updates() {
    use crate::storage::db::queries::conversations;
    let (_folder, service, owner, other, mut saved, project) = saved_project().await;
    let chat =
        conversations::create_chat_in_project(&service.database, "Chat", Some(project.project_id))
            .await
            .unwrap();
    let mut events = service.database.signals().subscribe();
    let request = RenameProject {
        project,
        expected_title: "Before".into(),
        title: " After ".into(),
    };
    assert!(service.rename(&other, request.clone()).await.is_err());
    assert!(events.try_recv().is_err());
    saved.record.as_mut().unwrap().title = "After".into();
    assert_eq!(
        service.rename(&owner, request.clone()).await.unwrap(),
        saved
    );
    let event = events.try_recv().unwrap();
    assert_eq!(event.principal, owner.user_id());
    assert_eq!(
        event.event,
        AppEvent::DataChanged {
            domain: ChangeDomain::Sidebar
        }
    );
    assert!(service.rename(&owner, request).await.is_err());
    assert_eq!(
        selection::for_chat(&service.database, owner.user_id(), chat)
            .await
            .unwrap(),
        saved
    );
    assert!(events.try_recv().is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn project_copy_method_round_trips_without_changing_the_default_or_allowing_stale_updates() {
    use crate::storage::db::queries::configuration::load_configuration;
    let (_folder, service, owner, other, _, project) = saved_project().await;
    let before = load_configuration(&service.database)
        .await
        .unwrap()
        .preferences
        .bots;
    assert_eq!(
        service
            .bot_copy_method(&owner, project.clone())
            .await
            .unwrap()
            .method,
        None
    );
    let mut events = service.database.signals().subscribe();
    let request = SaveProjectBotCopyMethod {
        project: project.clone(),
        expected_method: None,
        method: Some(CopyMethod::PlainCopy),
    };
    assert!(service
        .bot_copy_method(&other, project.clone())
        .await
        .is_err());
    assert!(service
        .set_bot_copy_method(&other, request.clone())
        .await
        .is_err());
    assert!(events.try_recv().is_err());
    let saved = service
        .set_bot_copy_method(&owner, request.clone())
        .await
        .unwrap();
    assert_eq!(saved.method, Some(CopyMethod::PlainCopy));
    let event = events.try_recv().unwrap();
    assert_eq!(event.principal, owner.user_id());
    assert_eq!(
        event.event,
        AppEvent::DataChanged {
            domain: ChangeDomain::Sidebar
        }
    );
    let stale = SaveProjectBotCopyMethod {
        method: None,
        ..request
    };
    assert!(service.set_bot_copy_method(&owner, stale).await.is_err());
    assert_eq!(
        service.bot_copy_method(&owner, project).await.unwrap(),
        saved
    );
    assert_eq!(
        load_configuration(&service.database)
            .await
            .unwrap()
            .preferences
            .bots,
        before
    );
    assert!(events.try_recv().is_err());
}

#[tokio::test]
#[cfg(unix)]
async fn forgotten_project_keeps_its_directory_and_can_be_registered_again() {
    use kanto_contracts::projects::ProjectTarget;
    let root = crate::storage::db::test_support::TestDirectory::new();
    let store = crate::storage::installed::DurableStore::connect("sqlite::memory:")
        .await
        .unwrap();
    crate::storage::db::test_support::seed_user(&store.database, "owner").await;
    crate::storage::db::test_support::seed_user(&store.database, "other").await;
    let service = Projects::new(store.database);
    let owner = Principal::verified("owner".into(), "admin".into());
    let other = Principal::verified("other".into(), "admin".into());
    let path = root.to_str().unwrap();
    let work = selection::select(
        &service.database,
        &owner,
        ProjectTarget::Directory(path.into()),
        None,
    )
    .await
    .unwrap();
    let project = SavedProjectIdentity {
        project_id: work.record.unwrap().id,
        directory_id: work.directory.unwrap().id,
    };
    let request = ForgetProject {
        project: project.clone(),
        expected_visible: true,
    };
    let authority: effect::LiveAuthority = std::sync::Arc::new(|| Box::pin(async { Ok(()) }));
    assert!(service
        .forget(&other, authority.clone(), request.clone())
        .await
        .is_err());
    assert!(
        !service
            .forget(&owner, authority.clone(), request.clone())
            .await
            .unwrap()
            .visible
    );
    assert!(
        !service
            .forget(&owner, authority, request)
            .await
            .unwrap()
            .visible
    );
    assert!(service.list(&owner).await.unwrap().is_empty());
    assert!(selection::list(&service.database, &owner)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(service.selected(&owner).await.unwrap(), None);
    assert!(service
        .open_frozen(owner.user_id(), &project.directory_id)
        .await
        .is_ok());
    assert_eq!(
        service.register(&owner, path).await.unwrap().id,
        project.directory_id
    );
    assert_eq!(
        selection::list(&service.database, &owner).await.unwrap()[0].id,
        project.project_id
    );
}

#[test]
#[cfg(unix)]
fn overlapping_directory_grants_cannot_publish_under_separate_root_locks() {
    let root = std::env::temp_dir().join(format!("kanto-overlap-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("child")).unwrap();
    std::fs::write(root.join("child/file"), "original").unwrap();
    let parent = Directory::at(&root).unwrap();
    let child = Directory::at(&root.join("child")).unwrap();
    let parent_lock = parent.mutation_lease().unwrap();
    let child_lock = child.mutation_lease().unwrap();
    assert!(parent
        .write_locked("child/file", "first", ExpectedFile::Content("original"))
        .is_err());
    child
        .write_locked("file", "second", ExpectedFile::Content("original"))
        .unwrap();
    drop(child_lock);
    assert!(parent
        .write_locked("child/file", "first", ExpectedFile::Content("original"))
        .is_err());
    assert_eq!(parent.read("child/file").unwrap(), "second");
    drop(parent_lock);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
#[cfg(unix)]
async fn frozen_project_is_authorized_and_cannot_follow_selection_or_symlinks() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let directory = crate::storage::db::test_support::TestDirectory::new();
    let root = directory.to_path_buf();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    for name in ["a", "b"] {
        std::fs::create_dir(root.join(name)).unwrap();
    }
    let store = crate::storage::installed::DurableStore::connect("sqlite::memory:")
        .await
        .unwrap();
    crate::storage::db::test_support::seed_user(&store.database, "owner").await;
    let service = Projects::new(store.database);
    let owner = Principal::verified("owner".into(), "admin".into());
    let other = Principal::verified("other".into(), "admin".into());
    let a = service
        .register(&owner, root.join("a").to_str().unwrap())
        .await
        .unwrap();
    let b = service
        .register(&owner, root.join("b").to_str().unwrap())
        .await
        .unwrap();
    let selected = selection::select(
        &service.database,
        &owner,
        kanto_contracts::projects::ProjectTarget::Registered(a.id.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        selected.directory.unwrap().record_id,
        selected.record.map(|p| p.id)
    );
    let frozen = service.open_frozen(owner.user_id(), &a.id).await.unwrap();
    selection::select(
        &service.database,
        &owner,
        kanto_contracts::projects::ProjectTarget::Registered(b.id.clone()),
        None,
    )
    .await
    .unwrap();
    frozen.write("nested/proof.txt", "frozen in A").unwrap();
    assert_eq!(frozen.read("nested/proof.txt").unwrap(), "frozen in A");
    assert!(!root.join("b/nested/proof.txt").exists());
    assert!(service.authorize(&other, &a.id).await.is_err());
    assert!(service.list(&other).await.unwrap().is_empty());
    symlink(root.join("b"), root.join("a/escape")).unwrap();
    assert!(frozen.write("escape/blocked.txt", "blocked").is_err());
    assert!(frozen.read("../b/blocked.txt").is_err());
    let page = |path: &str| kanto_contracts::tools::project::ReadFile {
        path: path.into(),
        offset: 1,
        limit: 1,
    };
    assert_eq!(
        frozen.read_page(&page("nested/proof.txt")).unwrap().content,
        "frozen in A"
    );
    for path in [
        "escape/blocked.txt",
        "../b/blocked.txt",
        "/etc/passwd",
        "nested",
    ] {
        assert!(frozen.read_page(&page(path)).is_err());
    }
    frozen
        .write("src/lib.rs", "alpha\nNeedle42 here\n")
        .unwrap();
    frozen.write("src/lib.py", "needle42 in python\n").unwrap();
    assert_eq!(
        frozen
            .read_page(&page("src/lib.r"))
            .unwrap_err()
            .to_string(),
        "File not found: src/lib.r."
    );
    frozen
        .write("src/public.txt.private-backup", "private")
        .unwrap();
    let missing = frozen
        .read_page(&page("src/public.txt"))
        .unwrap_err()
        .to_string();
    assert_eq!(missing, "File not found: src/public.txt.");
    assert!(!missing.contains("private-backup"));
    // Search must skip repository metadata created outside the file tools.
    std::fs::create_dir(root.join("a/.git")).unwrap();
    std::fs::write(root.join("a/.git/hidden.rs"), "Needle42 hidden\n").unwrap();
    frozen
        .write("node_modules/noise.rs", "Needle42 dependency\n")
        .unwrap();
    std::fs::write(root.join("a/src/binary.rs"), [0xff, 0, b'N']).unwrap();
    std::fs::write(root.join("b/secret.rs"), "Needle42 secret").unwrap();
    symlink(root.join("b/secret.rs"), root.join("a/src/link.rs")).unwrap();
    let found = frozen
        .find_files(&kanto_contracts::tools::project::FindFiles {
            pattern: "**/*.rs".into(),
            path: ".".into(),
            max_results: 500,
            max_depth: None,
        })
        .unwrap();
    assert!(found.contains("src/lib.rs"));
    assert!(
        !found.contains("hidden.rs") && !found.contains("noise.rs") && !found.contains("link.rs")
    );
    let searched = frozen
        .search_files(&kanto_contracts::tools::project::SearchFiles {
            pattern: "needle[0-9]+".into(),
            path: ".".into(),
            include: Some("*.rs".into()),
            max_results: 200,
            case_insensitive: true,
        })
        .unwrap();
    assert!(searched.contains("src/lib.rs:2:Needle42 here"));
    assert!(
        !searched.contains("lib.py")
            && !searched.contains("binary.rs")
            && !searched.contains("secret")
    );
    let searched_file = frozen
        .search_files(&kanto_contracts::tools::project::SearchFiles {
            pattern: "Needle42".into(),
            path: "src/lib.rs".into(),
            include: Some("*.rs".into()),
            max_results: 1,
            case_insensitive: false,
        })
        .unwrap();
    assert!(searched_file.contains("src/lib.rs:2:Needle42 here"));
    assert!(frozen
        .search_files(&kanto_contracts::tools::project::SearchFiles {
            pattern: "[".into(),
            path: ".".into(),
            include: None,
            max_results: 200,
            case_insensitive: false,
        })
        .is_err());
    assert!(frozen.write("/absolute", "blocked").is_err());
    std::fs::rename(root.join("a"), root.join("original-a")).unwrap();
    std::fs::create_dir(root.join("a")).unwrap();
    assert!(service.open_frozen(owner.user_id(), &a.id).await.is_err());
    // An already frozen directory descriptor still refers to the authorized resource.
    frozen.write("still-a.txt", "same directory").unwrap();
    assert!(root.join("original-a/still-a.txt").exists());
    drop(frozen);
    drop(service);
    drop(directory);
    assert!(!root.exists());
}

#[tokio::test]
async fn interactive_selection_rejects_non_admin_before_any_directory_work() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    let member = Principal::verified("member".into(), "member".into());
    let error = crate::projects::selection::select(
        &database,
        &member,
        kanto_contracts::projects::ProjectTarget::Default,
        None,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("not authorized"), "{error}");
}

#[tokio::test]
#[cfg(unix)]
async fn agent_creation_keeps_selection_and_refuses_conflicts_and_revocation() {
    use crate::storage::db::test_support::{self, Fixture};
    use kanto_contracts::projects::ProjectTarget;
    let fixture = Fixture::sqlite().await;
    test_support::seed_user(&fixture.database, "owner").await;
    let owner = Principal::verified("owner".into(), "admin".into());
    let service = Projects::new(fixture.database.clone());
    service.migrate().await.unwrap();
    let first = fixture.root.join("first");
    let second = fixture.root.join("second");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    let selected = selection::select(
        &fixture.database,
        &owner,
        ProjectTarget::Create {
            title: "First".into(),
            path: first.to_str().unwrap().into(),
        },
        None,
    )
    .await
    .unwrap();
    selection::create(
        &fixture.database,
        &owner,
        "Second",
        second.to_str().unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(
        service.selected(&owner).await.unwrap(),
        selected.directory.map(|d| d.id)
    );
    assert!(selection::create(
        &fixture.database,
        &owner,
        "Different",
        second.to_str().unwrap()
    )
    .await
    .is_err());
    assert_eq!(
        selection::list(&fixture.database, &owner)
            .await
            .unwrap()
            .len(),
        2
    );
    test_support::execute(
        &fixture.database,
        "update users set enabled=false where id='owner'",
    )
    .await
    .unwrap();
    assert!(selection::create(
        &fixture.database,
        &owner,
        "Revoked",
        second.to_str().unwrap()
    )
    .await
    .unwrap_err()
    .to_string()
    .contains("not authorized"));
    std::fs::remove_dir_all(&fixture.root).unwrap();
}

#[tokio::test]
async fn only_the_owner_can_replace_a_project_secret_list() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    crate::storage::db::migrations::canonical::migrate(&database)
        .await
        .unwrap();
    crate::storage::db::test_support::seed_user(&database, "owner").await;
    crate::storage::db::test_support::seed_user(&database, "other").await;
    crate::storage::db::test_support::execute(
        &database,
        "insert into projects(id,title) values(41,'Owned')",
    )
    .await
    .unwrap();
    crate::storage::db::test_support::execute(
        &database,
        "insert into project_owners(project_id,principal_id) values(41,'owner')",
    )
    .await
    .unwrap();
    let projects = Projects::new(database.clone());
    let owner = Principal::verified("owner".into(), "admin".into());
    let other = Principal::verified("other".into(), "admin".into());
    projects
        .set_secret_names(&owner, 41, &["GITHUB_TOKEN".to_owned()])
        .await
        .unwrap();
    assert_eq!(
        crate::storage::db::queries::projects::secret_names(&database, 41)
            .await
            .unwrap(),
        ["GITHUB_TOKEN"]
    );
    assert!(projects.set_secret_names(&other, 41, &[]).await.is_err());
    assert_eq!(
        crate::storage::db::queries::projects::secret_names(&database, 41)
            .await
            .unwrap(),
        ["GITHUB_TOKEN"]
    );
}
