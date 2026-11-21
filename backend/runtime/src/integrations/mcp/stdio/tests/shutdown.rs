use super::*;

#[tokio::test]
async fn pending_initialization_stops_within_owned_work_deadline_and_reaps_child() {
    use std::os::unix::fs::DirBuilderExt;
    let root = std::env::temp_dir().join(format!("kanto-mcp-start-stop-{}", uuid::Uuid::new_v4()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .unwrap();
    let store = crate::storage::installed::DurableStore::connect("sqlite::memory:")
        .await
        .unwrap();
    let resources = crate::resources::RuntimeResources::from_store(store, &root).unwrap();
    let definition = McpDefinition {
        id: "held-init".into(),
        label: "Held initialization".into(),
        transport: kanto_contracts::mcp_settings::McpTransport::Stdio {
            executable: "/bin/sh".into(),
            arguments: vec![
                "-c".into(),
                "echo $$ > child.pid; read line; touch started; sleep 60".into(),
            ],
            project_id: String::new(),
            environment: vec![],
        },
    };
    let pool = resources.handles.mcp_stdio.clone();
    let cwd = WorkingDirectory::new(crate::projects::Directory::at(&root).unwrap()).unwrap();
    let connecting = tokio::spawn(async move {
        pool.connect(
            "owner",
            &definition,
            &cwd,
            &[],
            Arc::new(Allowed(AtomicBool::new(true))),
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while !root.join("started").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let pid = std::fs::read_to_string(root.join("child.pid")).unwrap();
    let report = tokio::time::timeout(
        Duration::from_secs(2),
        resources.shutdown_owned_work(Duration::from_secs(1)),
    )
    .await
    .unwrap();
    assert!(report.clean(), "{report:?}");
    assert!(connecting.await.unwrap().is_err());
    assert!(
        !Path::new("/proc").join(pid.trim()).exists(),
        "MCP child was not reaped"
    );
    std::fs::remove_dir_all(root).unwrap();
}
