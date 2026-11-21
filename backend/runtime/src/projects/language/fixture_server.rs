//! Registers the disposable fake language server for tests of the agent's code tools.
use super::{cleanup, Document, LanguageService};
use crate::identity::Principal;
use kanto_contracts::lsp::LspServerConfig;
use std::{path::Path, sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};

pub(super) async fn next(
    receiver: &mut mpsc::UnboundedReceiver<oneshot::Sender<bool>>,
) -> oneshot::Sender<bool> {
    tokio::time::timeout(Duration::from_secs(2), receiver.recv())
        .await
        .unwrap()
        .unwrap()
}
pub(super) async fn control(
    document: &Arc<Document>,
) -> mpsc::UnboundedReceiver<oneshot::Sender<bool>> {
    let (control, attempts) = cleanup::StopControl::new();
    document.state.lock().await.stop_control = Some(control);
    attempts
}
pub(super) async fn join_stopped(service: &LanguageService) {
    tokio::time::timeout(
        Duration::from_secs(3),
        service.cleanup.join_stopped_for_test(),
    )
    .await
    .unwrap();
}
pub(super) async fn receipt(root: &Path, name: &str) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while !root.join("project").join(name).exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("fake server protocol handshake");
}
pub(super) async fn assert_stopped(pids: &[i32]) {
    // The direct child must be reaped; descendants may await host init reaping.
    for (index, pid) in pids.iter().enumerate() {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                    Ok(stat)
                        if index != 0
                            && stat
                                .split(')')
                                .nth(1)
                                .is_some_and(|tail| tail.trim_start().starts_with('Z')) =>
                    {
                        break
                    }
                    _ => tokio::task::yield_now().await,
                }
            }
        })
        .await
        .expect("actual fake process stop and direct-child reap");
    }
}

/// Registers the fake server for `.rs` files. `flags` choose what it can do.
pub(crate) fn register(data_dir: &Path, principal: &Principal, flags: &[&str]) {
    let script = data_dir.join("fake-server.py");
    std::fs::write(&script, include_str!("fake_server.py")).unwrap();
    // Nix builders have no /usr/bin/python3; production needs an absolute path anyway.
    let python = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|path| path.is_absolute())
        .map(|path| path.join("python3"))
        .find(|path| path.is_file())
        .expect("Disposable LSP tests require Python 3 on the builder PATH")
        .canonicalize()
        .unwrap();
    let mut args = vec![script.to_str().unwrap().to_owned()];
    args.extend(flags.iter().map(|flag| (*flag).to_owned()));
    crate::integrations::lsp::register_server(
        data_dir,
        principal,
        LspServerConfig {
            id: "fixture".into(),
            language_id: "rust".into(),
            command: python.to_str().unwrap().into(),
            args,
            env: Default::default(),
            file_extensions: vec!["rs".into()],
            working_dir: None,
        },
    )
    .unwrap();
}
