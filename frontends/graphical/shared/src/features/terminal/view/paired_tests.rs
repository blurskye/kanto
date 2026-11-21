//! Actual registered root, mounted terminal plane and the SAME typed dispatch.
use super::*;
use crate::features::{
    session::{fixtures, verify_paired_owner},
    terminal::transport::{dispatch, Calls, Work},
    workspace::paired_fixtures,
};
use kanto_client::{
    connection::ClientError,
    in_process::{InProcessBody, InProcessConnection},
    terminal::{execute, TerminalCallError},
};
use kanto_frontend_shared::terminal::{TerminalFailure, TerminalReply};
use std::cell::RefCell;

fn snapshot(
    scope: &kanto_contracts::projects::terminal::TerminalScope,
    closed: bool,
    sequence: u64,
) -> TerminalSnapshot {
    TerminalSnapshot {
        scope: scope.clone(),
        session_id: "retained-pty".into(),
        revision: sequence,
        next_sequence: sequence,
        status: TerminalStatus {
            phase: if closed {
                TerminalPhase::Closed
            } else {
                TerminalPhase::Running
            },
            exit_code: None,
            signal: None,
            cleanup_confirmed: closed,
            output_bytes: 5,
            detail: None,
        },
        screen: None,
    }
}

#[tokio::test]
async fn terminal_unavailable_shows_mock_alert_and_retries_read() {
    let runtime = "a".repeat(32);
    let endpoint = fixtures::endpoint(
        Rc::new(RefCell::new(fixtures::paired_status(&runtime, "alice"))),
        Default::default(),
    );
    let owner = verify_paired_owner(fixtures::session(endpoint, &runtime, "alice"))
        .await
        .unwrap();
    let probe = Rc::new(RefCell::new(paired_fixtures::Probe {
        terminal_view: true,
        ..Default::default()
    }));
    let mut dom = VirtualDom::new_with_props(paired_fixtures::root, (owner, probe.clone()));
    dom.rebuild_in_place();
    paired_fixtures::settle(&mut dom).await;
    let mut store = probe.borrow().terminal.unwrap();
    let scope = store.peek().binding.clone().unwrap();
    let mut state = store.write();
    let model = state.model_mut(&scope);
    let request = model
        .session
        .start("test", TerminalSize::default())
        .unwrap();
    model.finish(TerminalReply {
        request,
        result: Ok(snapshot(&scope.target, false, 1)),
    });
    let request = model.session.input("pwd\r".into(), false).unwrap().unwrap();
    let retained = request.call.clone();
    model.finish(TerminalReply {
        request,
        result: Err(TerminalFailure {
            message: "The terminal is gone.".into(),
            definite: false,
            missing: true,
        }),
    });
    drop(state);
    paired_fixtures::settle(&mut dom).await;
    let html = dioxus::ssr::render(&dom);
    let alert = html.split("class=\"kanto-terminal-error\"").nth(1).unwrap();
    let alert = alert.split("</div>").next().unwrap();
    assert!(alert.contains("role=\"alert\""));
    assert!(alert.contains("The terminal could not be read. Pending work was retained."));
    assert!(alert.contains(">Retry</button>"));
    assert!(!html.contains("Session lost."));
    assert!(!html.contains("Process cleanup is unknown"));
    assert!(!html.contains("The terminal is gone."));
    store.write().retry(&scope);
    assert!(store.peek().model(&scope).unwrap().session.pending() == Some(&retained));
    assert!(matches!(
        store
            .peek()
            .model(&scope)
            .unwrap()
            .outgoing
            .as_ref()
            .unwrap()
            .call,
        kanto_frontend_shared::terminal::Call::Read(_)
    ));
}

#[tokio::test]
async fn paired_mounted_terminal_same_owner_start_close_retirement_and_unknown_input_never_replay()
{
    let runtime = "a".repeat(32);
    let status = Rc::new(RefCell::new(fixtures::paired_status(&runtime, "alice")));
    let auth = status.clone();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let seen = calls.clone();
    let endpoint = InProcessConnection::from_dispatch(move |path, body, _| {
        seen.borrow_mut().push(path.to_owned());
        let result = if path == "/api/auth/status" {
            Ok(serde_json::to_vec(&*auth.borrow()).unwrap())
        } else if path == "/api/projects/terminal/start" {
            let request: StartTerminal = serde_json::from_value(body["request"].clone()).unwrap();
            assert_eq!(
                request.acknowledgement,
                Some(HostAccessAcknowledgement::FullHostAccess)
            );
            Ok(
                serde_json::to_vec(&TerminalResult::Ok(snapshot(&request.scope, false, 1)))
                    .unwrap(),
            )
        } else if path == "/api/projects/terminal/command" {
            let request: TerminalCommand = serde_json::from_value(body["request"].clone()).unwrap();
            assert_eq!(request.session_id, "retained-pty");
            if matches!(request.action, TerminalAction::Close) {
                Ok(serde_json::to_vec(&TerminalResult::Ok(snapshot(
                    &request.scope,
                    true,
                    request.sequence + 1,
                )))
                .unwrap())
            } else {
                assert!(
                    matches!(request.action, TerminalAction::Input { ref text, .. } if text == "雪🙂\r\n\rliteral ▎|\n")
                );
                Err(ClientError::Offline)
            }
        } else if path == "/api/projects/terminal/read" {
            let request: ReadTerminal = serde_json::from_value(body["request"].clone()).unwrap();
            assert_eq!(request.session_id, "retained-pty");
            Ok(serde_json::to_vec(&TerminalResult::Ok(snapshot(&request.scope, true, 4))).unwrap())
        } else {
            Err(ClientError::Incompatible)
        };
        Box::pin(async move { result.map(InProcessBody::from_bytes) })
    });
    let session = fixtures::session(endpoint, &runtime, "alice");
    let owner = verify_paired_owner(session.clone()).await.unwrap();
    let probe = Rc::new(RefCell::new(paired_fixtures::Probe {
        terminal_view: true,
        ..Default::default()
    }));
    let mut dom = VirtualDom::new_with_props(paired_fixtures::root, (owner, probe.clone()));
    dom.rebuild_in_place();
    paired_fixtures::settle(&mut dom).await;
    let initial_auth = calls
        .borrow()
        .iter()
        .filter(|path| path.as_str() == "/api/auth/status")
        .count();
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_millis(120)).await;
        paired_fixtures::settle(&mut dom).await;
    }
    assert_eq!(
        calls
            .borrow()
            .iter()
            .filter(|path| path.as_str() == "/api/auth/status")
            .count(),
        initial_auth,
        "an unopened terminal must not poll authentication every 100ms"
    );
    let mut store = probe.borrow().terminal.unwrap();
    let scope = store.peek().binding.clone().unwrap();
    let source = probe.borrow().source.clone().unwrap();
    assert!(scope.matches_app(&source.app.peek()));
    assert!(source.app.peek().auth.binding.is_none());
    // Pressing Start sends the engine's start through the same authority gate as every call.
    store.write().model_mut(&scope).acknowledgement = true;
    store.write().start(&scope);
    let start = store.write().model_mut(&scope).outgoing.take().unwrap();
    let reply = execute(
        &Calls {
            source: &source,
            scope: &scope,
        },
        start,
    )
    .await;
    store.write().model_mut(&scope).finish(reply);
    assert!(
        probe
            .borrow()
            .relay
            .as_ref()
            .unwrap()
            .retire(&probe.borrow().relay.as_ref().unwrap().capture())
            .is_err(),
        "actual running PTY custody blocks retirement"
    );
    let text = "雪🙂\r\n\rliteral ▎|\n";
    store.write().input(&scope, text.into(), false);
    let input = store.write().model_mut(&scope).outgoing.take().unwrap();
    let input_call = input.clone();
    let reply = execute(
        &Calls {
            source: &source,
            scope: &scope,
        },
        input,
    )
    .await;
    assert_eq!(
        reply.result,
        Err(TerminalFailure {
            message: TerminalCallError::Transport(ClientError::Offline).to_string(),
            definite: false,
            missing: false,
        })
    );
    store.write().model_mut(&scope).finish(reply);
    store.write().model_mut(&scope).capture_text = text.into();
    store.write().model_mut(&scope).capture_base = text.into();
    store.write().model_mut(&scope).composing = true;
    let mut active = probe.borrow().active.unwrap();
    for shown in [false, true] {
        active.set(shown);
        paired_fixtures::settle(&mut dom).await;
    }
    assert_eq!(
        calls
            .borrow()
            .iter()
            .filter(|p| p.as_str() == "/api/projects/terminal/command")
            .count(),
        1
    );
    assert_eq!(
        store.peek().model(&scope).unwrap().capture_text.as_bytes(),
        text.as_bytes()
    );
    assert!(store.peek().model(&scope).unwrap().composing);
    assert!(store
        .peek()
        .model(&scope)
        .unwrap()
        .session
        .pending()
        .is_some());
    // Definitive external reconciliation is represented by the SAME retained
    // sequence, not a second input. The production read/stop protocol owns it.
    let mut reconciled = snapshot(&scope.target, false, 2);
    reconciled.status.output_bytes = 7;
    store.write().model_mut(&scope).finish(TerminalReply {
        request: input_call,
        result: Ok(reconciled),
    });
    store.write().model_mut(&scope).composing = false;
    store.write().stop(&scope);
    let close = store.write().model_mut(&scope).outgoing.take().unwrap();
    let reply = execute(
        &Calls {
            source: &source,
            scope: &scope,
        },
        close,
    )
    .await;
    store.write().model_mut(&scope).finish(reply);
    let relay = probe.borrow().relay.clone().unwrap();
    relay.retire(&relay.capture()).unwrap();
    let before = calls.borrow().len();
    let forbidden = TerminalCommand {
        scope: scope.target.clone(),
        session_id: "retained-pty".into(),
        sequence: 3,
        action: TerminalAction::Input {
            text: "no grant".into(),
            paste: false,
        },
    };
    assert_eq!(
        dispatch(&source, &scope, Work::Command(forbidden)).await,
        Err(TerminalCallError::Transport(ClientError::StaleContext))
    );
    assert_eq!(calls.borrow().len(), before);
    let read = ReadTerminal {
        scope: scope.target.clone(),
        session_id: "retained-pty".into(),
        after_revision: None,
        scrollback: 0,
    };
    assert!(
        dispatch(&source, &scope, Work::Read(read))
            .await
            .unwrap()
            .status
            .cleanup_confirmed
    );
    assert!(
        !source.current(),
        "retained receipt read never rearms projection or Start"
    );
}
