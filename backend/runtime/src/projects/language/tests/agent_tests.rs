//! The agent reads files from disk through the editor's language service.
use super::*;

async fn hover(f: &Fixture, caller: &LiveLanguageCaller, path: &str) -> Value {
    let (_, result) = f
        .service
        .on_disk(
            caller,
            &f.scope.project_directory_id,
            7,
            path,
            |_| Ok(LanguageOperation::Hover { offset: 0 }),
            Duration::from_secs(10),
            &|_: &str| true,
        )
        .await
        .unwrap();
    let LanguageResult::Hover { contents, .. } = result else {
        panic!("hover required: {result:?}")
    };
    serde_json::from_str(&contents[0]).unwrap()
}
fn agent_documents(f: &Fixture) -> usize {
    f.service
        .documents
        .lock()
        .unwrap()
        .values()
        .filter(|document| document.scope.client_epoch == "agent")
        .count()
}

#[tokio::test]
async fn cpp_only_registration_opens_agent_headers_as_cpp() {
    let f = Fixture::new().await;
    f.install_fake();
    let mut registry = lsp::read_registry(&f.root).unwrap();
    registry[0].language_id = "cpp".into();
    registry[0].file_extensions = vec!["h".into(), "hpp".into(), "cpp".into()];
    lsp::write_registry(&f.root, &registry).unwrap();
    std::fs::write(f.root.join("project/a.h"), "class Example {};\n").unwrap();
    let result = hover(&f, &f.caller().await, "a.h").await;
    assert_eq!(result["language"], "cpp");
    f.finish().await;
}

#[tokio::test]
async fn idle_servers_are_reclaimed_across_chats_without_losing_buffers() {
    let f = Fixture::new().await;
    f.install_fake();
    let caller = f.caller().await;
    for index in 0..9 {
        let path = format!("file-{index}.rs");
        let text = format!("unsaved buffer {index}");
        let mut scope = f.scope.clone();
        scope.chat_id = Some(index / 4 + 1);
        let opened = f
            .service
            .open(
                &f.principal,
                OpenDocument {
                    scope,
                    path,
                    language: "rust".into(),
                    revision: 1,
                    content: text.clone(),
                },
            )
            .await
            .unwrap();
        let reply = f
            .service
            .lsp(
                &caller,
                LanguageRequest {
                    document: opened.document,
                    server_id: "fixture".into(),
                    request_id: format!("hover-{index}"),
                    operation: LanguageOperation::Hover { offset: 0 },
                },
            )
            .await
            .unwrap();
        let LanguageResult::Hover { contents, .. } = reply.result else {
            panic!("hover")
        };
        let value: Value = serde_json::from_str(&contents[0]).unwrap();
        assert_eq!(value["text"].as_str(), Some(text.as_str()));
    }
    assert_eq!(f.service.documents.lock().unwrap().len(), 9);
    assert_eq!(f.service.servers.available_permits(), 0);
    f.finish().await;
}

#[tokio::test]
async fn a_stopped_agent_cannot_start_language_work() {
    let f = Fixture::new().await;
    f.install_fake();
    let live = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let guard = live.clone();
    let caller = LiveLanguageCaller::for_run(
        f.service.runtime_id().into(),
        f.identity.clone(),
        f.principal.user_id(),
        Some(kanto_contracts::runs::access::AccessScope::FullAccess),
        Arc::new(move || {
            let guard = guard.clone();
            Box::pin(async move {
                anyhow::ensure!(
                    guard.load(std::sync::atomic::Ordering::Acquire),
                    "Run stopped"
                );
                Ok(())
            })
        }),
    )
    .await
    .unwrap();
    std::fs::write(f.root.join("project/a.rs"), "fn main() {}\n").unwrap();
    live.store(false, std::sync::atomic::Ordering::Release);
    let result = f
        .service
        .on_disk(
            &caller,
            &f.scope.project_directory_id,
            7,
            "a.rs",
            |_| Ok(LanguageOperation::Hover { offset: 0 }),
            Duration::from_secs(10),
            &|_: &str| true,
        )
        .await;
    assert!(result.unwrap_err().to_string().contains("Run stopped"));
    assert_eq!(agent_documents(&f), 0);
    f.finish().await;
}

#[tokio::test]
async fn a_document_follows_the_file_and_each_chat_keeps_a_few() {
    let f = Fixture::new().await;
    f.install_fake();
    let caller = LiveLanguageCaller::for_run(
        f.service.runtime_id().into(),
        f.identity.clone(),
        f.principal.user_id(),
        Some(kanto_contracts::runs::access::AccessScope::FullAccess),
        Arc::new(|| Box::pin(async { Ok(()) })),
    )
    .await
    .unwrap();
    let editor = f.open("main.rs", "unsaved", "rust").await.document;

    let project = f.root.join("project");
    std::fs::write(project.join("a.rs"), "first").unwrap();
    let first = hover(&f, &caller, "a.rs").await;
    assert_eq!(
        (first["text"].as_str(), first["version"].as_u64()),
        (Some("first"), Some(1))
    );
    // The same open document is brought up to date, not opened again.
    std::fs::write(project.join("a.rs"), "second").unwrap();
    let second = hover(&f, &caller, "a.rs").await;
    assert_eq!(
        (second["text"].as_str(), second["version"].as_u64()),
        (Some("second"), Some(2))
    );
    assert_eq!(first["pid"], second["pid"]);
    assert_eq!(agent_documents(&f), 1);

    for name in ["b.rs", "c.rs", "d.rs", "e.rs"] {
        std::fs::write(project.join(name), name).unwrap();
        hover(&f, &caller, name).await;
    }
    assert_eq!(agent_documents(&f), 4);
    // The editor's own document is not the agent's to close.
    assert!(f.service.document(&f.principal, &editor).await.is_ok());

    let missing = f
        .service
        .on_disk(
            &caller,
            &f.scope.project_directory_id,
            7,
            "gone.rs",
            |_| Ok(LanguageOperation::Diagnostics),
            Duration::from_secs(10),
            &|_: &str| true,
        )
        .await;
    assert!(missing.is_err());
    f.finish().await;
}
