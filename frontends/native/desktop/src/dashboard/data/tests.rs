use super::*;
use kanto_client::http::HttpConnection;
use kanto_contracts::configuration::Configuration;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn machine(name: &str) -> (Session, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let name = name.to_owned();
    let runtime_id = name.clone();
    let server = tokio::spawn(async move {
        let configuration = Configuration {
            revision: 1,
            machine_name: Some(name.clone()),
            ..Default::default()
        };
        let replies: Vec<(&str, Value)> = vec![
            (
                "/api/app/configuration/load",
                serde_json::to_value(configuration).unwrap(),
            ),
            ("/api/bots/list", json!([])),
            (
                "/api/conversations/page",
                json!({"chats":[{"id":1,"title":format!("{name} chat"),"updated_at":"2026-11-03","project_id":1}],"next":null,"revision":1}),
            ),
            (
                "/api/app/projects",
                json!([{"id":1,"title":format!("{name} project"),"location":"workspace"}]),
            ),
            (
                "/api/agent/workers",
                json!({"root_run_id":"same-run","more":false,"workers":[{
                    "run_id":"same-run","root_run_id":"same-run","chat_id":1,"parent_run_id":null,"depth":0,"agent_id":null,"name":"Sisyphus",
                    "bot_id":null,"provider_id":null,"model_id":null,"status":"running","phase":"tool","assignment":"Work","error":null
                }, {
                    "run_id":"finished-run","root_run_id":"finished-run","chat_id":1,"parent_run_id":null,"depth":0,"agent_id":null,"name":"Sisyphus",
                    "bot_id":null,"provider_id":null,"model_id":null,"status":"completed","phase":"tool","assignment":"Finished work","error":null
                }]}),
            ),
            ("/api/agent/run/active", json!(null)),
            (
                "/api/settings/schedules/list",
                json!({"schedules":[],"next_after":null}),
            ),
            (
                "/api/runs/list",
                json!({"runs":[{"run_id":"history-run","chat_id":1,"parent_run_id":null,"kind":"chat","title":"History","agent_id":null,"model":null,"project_id":"1","bot_id":null,"origin":{"type":"session"},"created_at":500,"settled_at":700,"status":"completed","worker_count":0,"step":null,"report":null}],"next_before":500}),
            ),
            ("/api/runs/list", json!({"runs":[],"next_before":null})),
            ("/api/agent/run/cancel", json!(null)),
        ];
        let mut history_pages = 0;
        for (path, value) in replies {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let header_end = loop {
                let mut bytes = [0; 4096];
                let n = stream.read(&mut bytes).await.unwrap();
                assert!(n > 0);
                request.extend_from_slice(&bytes[..n]);
                if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    break end + 4;
                }
            };
            let headers = String::from_utf8_lossy(&request[..header_end]).to_string();
            assert!(
                headers.starts_with(&format!("POST {path} HTTP/1.1\r\n")),
                "{headers}"
            );
            let length: usize = headers
                .lines()
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().unwrap())
                })
                .unwrap_or(0);
            while request.len() < header_end + length {
                let mut bytes = [0; 4096];
                let n = stream.read(&mut bytes).await.unwrap();
                assert!(n > 0);
                request.extend_from_slice(&bytes[..n]);
            }
            if path == "/api/runs/list" {
                assert_eq!(
                    serde_json::from_slice::<Value>(&request[header_end..]).unwrap(),
                    json!({"request":{"from":100,"to":1000,"before":if history_pages == 0 { None } else { Some(500) },"limit":200}})
                );
                history_pages += 1;
            }
            if path == "/api/agent/run/cancel" {
                assert_eq!(
                    serde_json::from_slice::<Value>(&request[header_end..]).unwrap(),
                    json!({"run_id":"same-run"})
                );
            }
            let body = value.to_string();
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        }
    });
    (
        Session {
            connection: HttpConnection::new(&origin, "test-token").unwrap().into(),
            runtime_id,
        },
        server,
    )
}

#[tokio::test]
async fn failed_machine_refresh_keeps_its_rows_while_another_updates() {
    let (local, local_server) = machine("Local").await;
    let (remote, remote_server) = machine("Remote").await;
    let remote_session = remote.clone();
    let (_, mut previous) = load_machine(local, "local", "Local", 100, 1000)
        .await
        .unwrap();
    let (_, remote) = load_machine(remote, "paired", "Remote", 100, 1000)
        .await
        .unwrap();
    previous.merge_previous(remote);
    local_server.abort();
    remote_server.abort();
    assert!(remote_server.await.unwrap_err().is_cancelled());
    assert!(load_machine(remote_session, "paired", "Remote", 100, 1000)
        .await
        .is_err());
    let (updated, updated_server) = machine("Updated").await;
    let (_, mut refreshed) = load_machine(updated, "local", "Local", 100, 1000)
        .await
        .unwrap();
    updated_server.abort();
    refreshed.failed.insert("paired".into());
    refreshed.machines_known = true;
    refreshed.merge_previous(previous);
    assert_eq!(
        refreshed
            .runs
            .iter()
            .map(|r| (r.machine.as_str(), r.title.as_str()))
            .collect::<Vec<_>>(),
        [("local", "Updated chat"), ("paired", "Remote chat")]
    );
    assert_eq!(refreshed.finished.len(), 2);
    assert_eq!(refreshed.finished[1].session.runtime_id, "Remote");
    assert_eq!(refreshed.history.len(), 2);
    assert_eq!(refreshed.history[1].session.runtime_id, "Remote");
    assert_eq!(refreshed.projects, ["Remote project", "Updated project"]);
    assert!(!refreshed.history_ready);
}

#[tokio::test]
async fn rows_keep_their_machine_when_chat_project_and_run_ids_overlap() {
    let (local, local_server) = machine("desync").await;
    let (remote, remote_server) = machine("Research VPS").await;
    let (local, remote) = tokio::join!(
        load_machine(local, "local", "This computer", 100, 1000),
        load_machine(remote, "paired", "Remote", 100, 1000)
    );
    let (_, local) = local.unwrap();
    let (_, remote) = remote.unwrap();
    assert_eq!(local.machines[0].name, "desync");
    assert_eq!(remote.machines[0].name, "Research VPS");
    assert!(remote.history_ready);
    assert_eq!(remote.history.len(), 1);
    assert_eq!(remote.history[0].session.runtime_id, "Research VPS");
    assert_eq!(
        remote.history[0].project.as_deref(),
        Some("Research VPS project")
    );
    assert_eq!(local.runs.len(), 1);
    assert_eq!(remote.runs.len(), 1);
    assert_eq!(local.finished.len(), 1);
    assert_eq!(remote.finished.len(), 1);
    assert_eq!(remote.finished[0].worker.run_id, "finished-run");
    assert_eq!(remote.finished[0].machine, "paired");
    assert_eq!(remote.finished[0].session.runtime_id, "Research VPS");
    assert!(!remote.finished[0].worker.status.is_active());
    let local = &local.runs[0];
    let remote = &remote.runs[0];
    assert_eq!(local.worker.run_id, remote.worker.run_id);
    assert_eq!(local.worker.chat_id, remote.worker.chat_id);
    assert_eq!(local.project.as_deref(), Some("desync project"));
    assert_eq!(remote.project.as_deref(), Some("Research VPS project"));
    assert_eq!(local.machine, "local");
    assert_eq!(remote.machine, "paired");
    assert_eq!(remote.chat_title, "Research VPS chat");
    assert!(super::super::machine_matches(
        Some("paired"),
        &remote.machine
    ));
    assert!(!super::super::machine_matches(
        Some("paired"),
        &local.machine
    ));
    assert!(super::super::project_matches(
        &Some(Some("Research VPS project".into())),
        remote.project.as_deref()
    ));
    remote
        .session
        .connection
        .cancel_run(&remote.worker.run_id)
        .await
        .unwrap();
    local
        .session
        .connection
        .cancel_run(&local.worker.run_id)
        .await
        .unwrap();
    remote_server.await.unwrap();
    local_server.await.unwrap();
}
