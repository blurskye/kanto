use super::*;
use crate::projects::selection;
use kanto_contracts::projects::ProjectTarget;

fn authority() -> Authority {
    Arc::new(|| Box::pin(async { Ok(()) }))
}

fn request() -> StartTerminal {
    StartTerminal {
        scope: TerminalScope {
            runtime_id: "runtime-a".into(),
            project_directory_id: "project".into(),
            chat_id: 1,
        },
        operation_id: "start-one".into(),
        acknowledgement: Some(HostAccessAcknowledgement::FullHostAccess),
        size: TerminalSize::default(),
    }
}
fn command(action: TerminalAction, sequence: u64) -> TerminalCommand {
    TerminalCommand {
        scope: request().scope,
        session_id: "session".into(),
        sequence,
        action,
    }
}
#[tokio::test]
async fn retained_authority_observes_revocation_before_later_effects() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let revoked = Arc::new(AtomicBool::new(false));
    let captured = revoked.clone();
    let authority: Authority = Arc::new(move || {
        let captured = captured.clone();
        Box::pin(async move {
            anyhow::ensure!(!captured.load(Ordering::SeqCst), "client revoked");
            Ok(())
        })
    });
    require_authority(&authority).await.unwrap();
    revoked.store(true, Ordering::SeqCst);
    assert_eq!(
        require_authority(&authority).await,
        Err(TerminalError::Unauthorized)
    );
}

#[test]
fn input_retries_cannot_double_send_or_change_payload_and_sequences_are_ordered() {
    let mut state = State::new(&request(), "session".into());
    state.phase(TerminalPhase::Running, None);
    let input = command(
        TerminalAction::Input {
            text: "界\r".into(),
            paste: false,
        },
        1,
    );
    assert_eq!(state.admit(&input), Ok(true));
    assert_eq!(state.admit(&input), Ok(false));
    let changed = command(
        TerminalAction::Input {
            text: "another".into(),
            paste: false,
        },
        1,
    );
    assert_eq!(state.admit(&changed), Err(TerminalError::SequenceConflict));
    assert_eq!(
        state.admit(&command(TerminalAction::Close, 3)),
        Err(TerminalError::SequenceConflict)
    );
    // A failed physical send still consumes its sequence and remains retry-safe.
    state.phase(TerminalPhase::Failed, Some("partial input"));
    assert_eq!(state.admit(&input), Ok(false));
    assert_eq!(
        state.admit(&command(
            TerminalAction::Input {
                text: "x".into(),
                paste: false
            },
            2
        )),
        Err(TerminalError::NotRunning)
    );
}
#[test]
fn dimensions_paste_modes_and_scope_validation_are_bounded() {
    assert!(TerminalSize::default().valid());
    assert!(!TerminalSize { rows: 0, cols: 80 }.valid());
    assert!(validate_command(&command(
        TerminalAction::Resize {
            size: TerminalSize {
                rows: MAX_ROWS + 1,
                cols: 80
            }
        },
        1
    ))
    .is_err());
    assert_eq!(
        input_bytes("界\nsecond", true, true),
        "\x1b[200~界\rsecond\x1b[201~".as_bytes()
    );
    assert_eq!(input_bytes("x\n", true, false), b"x\r");
    assert!(validate_command(&command(
        TerminalAction::Input {
            text: "\x1b[201~".into(),
            paste: true
        },
        1
    ))
    .is_err());
    assert_eq!(
        validate_scope(&request().scope, "runtime-b"),
        Err(TerminalError::StaleScope)
    );
}
#[test]
fn unchanged_reads_do_not_retransmit_grid_and_eof_never_fabricates_exit() {
    let mut state = State::new(&request(), "session".into());
    state.phase(TerminalPhase::Eof, None);
    let snapshot = state.snapshot(Some(state.revision), 0);
    assert!(snapshot.screen.is_none());
    assert_eq!(snapshot.status.exit_code, None);
    assert!(!snapshot.status.cleanup_confirmed);
    let mut entry = Entry {
        principal: "owner".into(),
        request: request(),
        state: Arc::new(Mutex::new(state)),
        input: mpsc::channel(1).0,
    };
    assert_eq!(
        entry.check(
            &Principal::verified("other".into(), "admin".into()),
            &request().scope
        ),
        Err(TerminalError::Unauthorized)
    );
    entry.request.scope.chat_id = 2;
    assert_eq!(
        entry.check(
            &Principal::verified("owner".into(), "admin".into()),
            &request().scope
        ),
        Err(TerminalError::StaleScope)
    );
}
#[tokio::test]
async fn unverified_unknown_or_removed_admin_fails_before_pty_and_each_effect() {
    let store = crate::storage::installed::DurableStore::connect("sqlite::memory:")
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let database = store.database.clone();
    let stale = Principal::verified("removed-admin".into(), "admin".into());
    assert_eq!(
        authorize(&database, &stale, &request().scope, "runtime-a").await,
        Err(TerminalError::Unauthorized)
    );
    let pool = TerminalPool::default();
    assert_eq!(
        pool.start(
            database.clone(),
            stale.clone(),
            authority(),
            "runtime-a",
            RuntimeLifecycle::new_shared(),
            request()
        )
        .await,
        Err(TerminalError::Unauthorized)
    );
    assert!(pool.entries.lock().unwrap().is_empty());
    assert_eq!(
        pool.read(
            &database,
            &stale,
            "runtime-a",
            ReadTerminal {
                scope: request().scope,
                session_id: "session".into(),
                after_revision: None,
                scrollback: 0
            }
        )
        .await,
        Err(TerminalError::Unauthorized)
    );
    assert_eq!(
        pool.command(
            &database,
            &stale,
            "runtime-a",
            command(TerminalAction::Close, 1),
            authority()
        )
        .await,
        Err(TerminalError::Unauthorized)
    );
}

#[tokio::test]
async fn authorized_start_still_requires_explicit_host_acknowledgement_and_valid_size() {
    let root = std::env::temp_dir().join(format!(
        "kanto-terminal-authority-{:032x}",
        rand::random::<u128>()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let store = crate::storage::installed::DurableStore::connect("sqlite::memory:")
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let database = store.database.clone();
    IdentityService::new(database.clone())
        .create_initial_admin("fixture-admin", "fixture", "not-used", 1)
        .await
        .unwrap();
    let principal = Principal::verified("fixture-admin".into(), "admin".into());
    let goal = crate::conversations::goals::create_chat_goal(&database, "fixture")
        .await
        .unwrap();
    let selected = selection::select(
        &database,
        &principal,
        ProjectTarget::Create {
            title: "Disposable terminal".into(),
            path: root.to_str().unwrap().into(),
        },
        Some(goal.chat_id),
    )
    .await
    .unwrap();
    let mut intent = request();
    intent.scope.project_directory_id = selected.directory.unwrap().id;
    intent.scope.chat_id = goal.chat_id;
    intent.acknowledgement = None;
    let pool = TerminalPool::default();
    let lifecycle = RuntimeLifecycle::new_shared();
    assert_eq!(
        pool.start(
            database.clone(),
            principal.clone(),
            authority(),
            "runtime-a",
            lifecycle.clone(),
            intent.clone()
        )
        .await,
        Err(TerminalError::AcknowledgementRequired)
    );
    intent.acknowledgement = Some(HostAccessAcknowledgement::FullHostAccess);
    intent.size.rows = 0;
    assert_eq!(
        pool.start(
            database.clone(),
            principal.clone(),
            authority(),
            "runtime-a",
            lifecycle.clone(),
            intent.clone()
        )
        .await,
        Err(TerminalError::InvalidRequest)
    );
    assert!(pool.entries.lock().unwrap().is_empty());
    assert_eq!(lifecycle.outstanding(), 0);
    // A copied old Principal object cannot substitute for current grants.
    selection::select(
        &database,
        &principal,
        ProjectTarget::Default,
        Some(goal.chat_id),
    )
    .await
    .unwrap();
    assert_eq!(
        authorize(&database, &principal, &intent.scope, "runtime-a").await,
        Err(TerminalError::StaleScope)
    );
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

/// Opt-in fixture. Never discovers a home, real installation, provider or repository.
/// An absent user systemd manager is a failed prerequisite, not an unsupervised
/// fallback/pass.
#[tokio::test]
#[ignore = "requires KANTO_TERMINAL_DISPOSABLE_TESTS=1 and a usable non-root systemd --user"]
async fn real_pty_resize_duplicate_input_project_revocation_exit_and_shutdown() {
    assert_eq!(
        std::env::var("KANTO_TERMINAL_DISPOSABLE_TESTS").as_deref(),
        Ok("1")
    );
    let root = std::env::temp_dir().join(format!(
        "kanto-terminal-fixture-{:032x}",
        rand::random::<u128>()
    ));
    std::fs::create_dir_all(root.join("project")).unwrap();
    std::fs::create_dir_all(root.join("other")).unwrap();
    let store = crate::storage::installed::DurableStore::connect("sqlite::memory:")
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let database = store.database.clone();
    let identity = IdentityService::new(database.clone());
    identity
        .create_initial_admin("fixture-admin", "fixture", "not-used", 1)
        .await
        .unwrap();
    let principal = Principal::verified("fixture-admin".into(), "admin".into());
    let selected = selection::select(
        &database,
        &principal,
        ProjectTarget::Create {
            title: "Disposable terminal".into(),
            path: root.join("project").to_str().unwrap().into(),
        },
        None,
    )
    .await
    .unwrap();
    // create_goal is an ordinary isolated chat operation; it uses this supplied DB.
    let goal = crate::conversations::goals::create_chat_goal(&database, "fixture")
        .await
        .unwrap();
    selection::select(
        &database,
        &principal,
        ProjectTarget::Saved(selected.record.as_ref().unwrap().id),
        Some(goal.chat_id),
    )
    .await
    .unwrap();
    let mut intent = request();
    intent.scope.project_directory_id = selected.directory.unwrap().id;
    intent.scope.chat_id = goal.chat_id;
    let pool = TerminalPool::default();
    let lifecycle = RuntimeLifecycle::new_shared();
    let first = pool
        .start(
            database.clone(),
            principal.clone(),
            authority(),
            "runtime-a",
            lifecycle.clone(),
            intent.clone(),
        )
        .await
        .unwrap();
    let duplicate = pool
        .start(
            database.clone(),
            principal.clone(),
            authority(),
            "runtime-a",
            lifecycle.clone(),
            intent.clone(),
        )
        .await
        .unwrap();
    assert_eq!(first.session_id, duplicate.session_id);
    let read = ReadTerminal {
        scope: intent.scope.clone(),
        session_id: first.session_id.clone(),
        after_revision: None,
        scrollback: 0,
    };
    let bound = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let value = pool
            .read(&database, &principal, "runtime-a", read.clone())
            .await
            .unwrap();
        if value.status.phase == TerminalPhase::Running {
            break;
        }
        assert_eq!(
            value.status.phase,
            TerminalPhase::Starting,
            "supervised PTY prerequisite failed: {:?}",
            value.status
        );
        assert!(tokio::time::Instant::now() < bound);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let resize = TerminalCommand {
        scope: intent.scope.clone(),
        session_id: first.session_id.clone(),
        sequence: 1,
        action: TerminalAction::Resize {
            size: TerminalSize {
                rows: 30,
                cols: 100,
            },
        },
    };
    assert_eq!(
        pool.command(&database, &principal, "runtime-a", resize, authority())
            .await
            .unwrap()
            .screen
            .unwrap()
            .size,
        TerminalSize {
            rows: 30,
            cols: 100
        }
    );
    // Duplicate send must append only once to a DISPOSABLE owned file.
    let input = TerminalCommand {
        scope: intent.scope.clone(),
        session_id: first.session_id.clone(),
        sequence: 2,
        action: TerminalAction::Input {
            text: "printf x >> exactly-once; printf '\\033[31m界\\033[0m\\n'\r".into(),
            paste: false,
        },
    };
    pool.command(
        &database,
        &principal,
        "runtime-a",
        input.clone(),
        authority(),
    )
    .await
    .unwrap();
    pool.command(&database, &principal, "runtime-a", input, authority())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        std::fs::read(root.join("project/exactly-once")).unwrap(),
        b"x"
    );
    let exit = TerminalCommand {
        scope: intent.scope.clone(),
        session_id: first.session_id.clone(),
        sequence: 3,
        action: TerminalAction::Input {
            text: "exit 7\r".into(),
            paste: false,
        },
    };
    pool.command(&database, &principal, "runtime-a", exit, authority())
        .await
        .unwrap();
    loop {
        let value = pool
            .read(&database, &principal, "runtime-a", read.clone())
            .await
            .unwrap();
        if value.status.cleanup_confirmed {
            assert_eq!(value.status.exit_code, Some(7));
            break;
        }
        assert!(tokio::time::Instant::now() < bound);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    intent.operation_id = "second-terminal".into();
    let second = pool
        .start(
            database.clone(),
            principal.clone(),
            authority(),
            "runtime-a",
            lifecycle.clone(),
            intent.clone(),
        )
        .await
        .unwrap();
    // Changing project membership invalidates the captured session; no A→B
    // request may write to the old project after revocation.
    let other = selection::select(
        &database,
        &principal,
        ProjectTarget::Create {
            title: "Other".into(),
            path: root.join("other").to_str().unwrap().into(),
        },
        Some(goal.chat_id),
    )
    .await
    .unwrap();
    assert_eq!(
        pool.read(
            &database,
            &principal,
            "runtime-a",
            ReadTerminal {
                session_id: second.session_id,
                ..read
            }
        )
        .await,
        Err(TerminalError::StaleScope)
    );
    intent.operation_id = "explicit-close".into();
    intent.scope.project_directory_id = other.directory.unwrap().id;
    let third = pool
        .start(
            database.clone(),
            principal.clone(),
            authority(),
            "runtime-a",
            lifecycle.clone(),
            intent.clone(),
        )
        .await
        .unwrap();
    let closed = pool
        .command(
            &database,
            &principal,
            "runtime-a",
            TerminalCommand {
                scope: intent.scope.clone(),
                session_id: third.session_id,
                sequence: 1,
                action: TerminalAction::Close,
            },
            authority(),
        )
        .await
        .unwrap();
    assert!(closed.status.cleanup_confirmed);
    assert_eq!(closed.status.phase, TerminalPhase::Closed);
    intent.operation_id = "shutdown-detached-session".into();
    pool.start(
        database.clone(),
        principal.clone(),
        authority(),
        "runtime-a",
        lifecycle.clone(),
        intent,
    )
    .await
    .unwrap();
    assert!(lifecycle.shutdown(Duration::from_secs(6)).await.clean());
    assert!(pool.entries.lock().unwrap().values().all(|e| e
        .state
        .lock()
        .unwrap()
        .status
        .cleanup_confirmed));
    drop(pool);
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
