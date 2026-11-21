use super::*;
fn config() -> LspServerConfig {
    LspServerConfig {
        id: "fixture".into(),
        language_id: "rust".into(),
        command: "/usr/bin/fixture-only".into(),
        args: vec!["--fixture-arg".into()],
        env: [(
            "FIXTURE_SECRET".into(),
            "disposable-not-a-credential".into(),
        )]
        .into(),
        file_extensions: vec!["rs".into()],
        working_dir: None,
    }
}
#[test]
fn registration_authority_limits_and_protected_roundtrip() {
    let root = std::env::temp_dir().join(format!("kanto-lsp-registry-{}", uuid::Uuid::new_v4()));
    let member = crate::identity::Principal::verified("member".into(), "member".into());
    assert!(register_server(&root, &member, config()).is_err());
    assert!(!root.exists());
    let admin = crate::identity::Principal::verified("owner".into(), "admin".into());
    register_server(&root, &admin, config()).unwrap();
    let saved = find_server(&root, "fixture").unwrap();
    assert_eq!(saved.env, config().env);
    assert_eq!(saved.args, config().args);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(registry_path(&root))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    let mut unsafe_config = config();
    unsafe_config.command = "project-owned-relative-executable".into();
    assert!(register_server(&root, &admin, unsafe_config).is_err());
    let mut unsafe_config = config();
    unsafe_config.working_dir = Some("/outside".into());
    assert!(register_server(&root, &admin, unsafe_config).is_err());
    assert_eq!(read_registry(&root).unwrap().len(), 1);
    fs::remove_dir_all(root).unwrap();
}
#[cfg(unix)]
#[test]
fn known_servers_are_found_only_as_executables_on_absolute_search_path_entries() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!(
        "kanto-known-servers-{:032x}",
        rand::random::<u128>()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("kanto-test-language-server");
    std::fs::write(&server, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755)).unwrap();
    let inert = dir.join("kanto-test-inert-file");
    std::fs::write(&inert, "not a program\n").unwrap();
    let search_path = std::env::join_paths([dir.clone(), PathBuf::from("relative-dir")]).unwrap();
    assert_eq!(
        find_on_path("kanto-test-language-server", &search_path),
        Some(server)
    );
    assert_eq!(find_on_path("kanto-test-inert-file", &search_path), None);
    assert_eq!(find_on_path("kanto-test-missing", &search_path), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn an_empty_pull_takes_the_report_pushed_for_the_same_version() {
    // rust-analyzer answers a pull with nothing and publishes the error as a notification.
    assert_eq!(
        pulled_messages(&["--pull", "--push", "--empty-pull"]).await,
        ["oops"]
    );
    // A pull with items is the report alone, so the same error is not counted twice.
    assert_eq!(pulled_messages(&["--pull", "--push"]).await, ["oops"]);
}

#[cfg(unix)]
async fn opened_fixture(flags: &[&str]) -> (DocumentServer, PathBuf) {
    use std::os::unix::fs::MetadataExt;
    let dir =
        std::env::temp_dir().join(format!("kanto-lsp-fixture-{:032x}", rand::random::<u128>()));
    fs::create_dir_all(&dir).unwrap();
    let admin = crate::identity::Principal::verified("owner".into(), "admin".into());
    crate::projects::language::fixture_server::register(&dir, &admin, flags);
    let config = find_server(&dir, "fixture").unwrap();
    let metadata = fs::metadata(&dir).unwrap();
    let directory = crate::projects::Directory::open(
        dir.to_str().unwrap(),
        &metadata.dev().to_string(),
        &metadata.ino().to_string(),
    )
    .unwrap();
    let root = ProjectRoot::new(dir.clone(), &directory).unwrap();
    let mut server = DocumentServer::spawn(&config, root, "main.rs", "rust", 1).unwrap();
    server.initialize("rust", "oops").await.unwrap();
    (server, dir)
}

#[cfg(unix)]
async fn operate(
    server: &mut DocumentServer,
    operation: &kanto_contracts::projects::language::LanguageOperation,
) -> kanto_contracts::projects::language::LanguageResult {
    use kanto_contracts::projects::language::{DocumentVersion, LanguageScope};
    let document = DocumentVersion {
        scope: LanguageScope {
            runtime_id: "test-runtime".into(),
            project_directory_id: "test-project".into(),
            client_epoch: "test-epoch".into(),
            chat_id: None,
        },
        document_id: "test-document".into(),
        revision: 1,
    };
    let read = |_: &str| -> anyhow::Result<String> { anyhow::bail!("no other file is read") };
    let allowed = |_: &str| true;
    server
        .operation(&document, "main.rs", "oops", operation, &read, &allowed)
        .await
        .unwrap()
}

#[cfg(unix)]
async fn pulled_messages(flags: &[&str]) -> Vec<String> {
    use kanto_contracts::projects::language::{LanguageOperation, LanguageResult};
    let (mut server, dir) = opened_fixture(flags).await;
    let result = operate(&mut server, &LanguageOperation::Diagnostics).await;
    server.stop().await.unwrap();
    fs::remove_dir_all(&dir).unwrap();
    match result {
        LanguageResult::Diagnostics { items, .. } => {
            items.into_iter().map(|item| item.message).collect()
        }
        other => panic!("expected diagnostics, got {other:?}"),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_save_reaches_only_a_server_that_asks_for_it() {
    use kanto_contracts::projects::language::LanguageOperation;
    // A hover after the save is answered after the server has read the save, so the receipt is
    // there or it never will be.
    let (mut quiet, quiet_dir) = opened_fixture(&["--push"]).await;
    quiet.saved("oops").await.unwrap();
    operate(&mut quiet, &LanguageOperation::Hover { offset: 0 }).await;
    assert!(!quiet_dir.join("saved.json").exists());
    quiet.stop().await.unwrap();
    fs::remove_dir_all(&quiet_dir).unwrap();

    let (mut asks, asks_dir) = opened_fixture(&["--save", "--include-text"]).await;
    asks.saved("oops").await.unwrap();
    operate(&mut asks, &LanguageOperation::Hover { offset: 0 }).await;
    let receipt: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(asks_dir.join("saved.json")).unwrap()).unwrap();
    assert_eq!(receipt["text"], "oops");
    asks.stop().await.unwrap();
    fs::remove_dir_all(&asks_dir).unwrap();
}
