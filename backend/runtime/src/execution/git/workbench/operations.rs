//! Durable admission wraps the existing guarded effect engine; never replays it.
use super::*;
use crate::storage::db::git_operations as journal;

/// Sibling effect leaves may report only a state they actually observed (including
/// conflict/wait, abort and quit). A nonzero process exit by itself is NOT one.
#[derive(Debug)]
struct ObservedOutcome {
    state: GitOperationState,
    message: String,
}
impl std::fmt::Display for ObservedOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ObservedOutcome {}
pub(super) fn observed_outcome(
    state: GitOperationState,
    message: impl Into<String>,
) -> anyhow::Error {
    ObservedOutcome {
        state,
        message: message.into(),
    }
    .into()
}
fn settlement(result: &Result<()>) -> (GitOperationState, String) {
    match result {
        Ok(()) => (GitOperationState::Succeeded, "Effect owner observed successful completion. This does not imply a clean checkout or an atomic Git/database transaction.".into()),
        Err(error) => match error.downcast_ref::<ObservedOutcome>() {
            Some(observed) if !matches!(observed.state, GitOperationState::EffectInFlight | GitOperationState::Succeeded) =>
                (observed.state.clone(), observed.message.clone()),
            _ => (GitOperationState::Unknown, "Git operation failed. Partial changes may remain; inspect the repository before retrying.".into()),
        },
    }
}
/// Checked wrappers retain their success/output-completeness gate. Only a
/// physically settled, complete cancellation observation gets a known state.
pub(super) fn checked_command(result: crate::execution::command::CommandResult) -> Result<String> {
    if result.outcome.status == kanto_contracts::tools::project::CommandStatus::Cancelled
        && result.outcome.cleanup_confirmed
        && !result.outcome.output_lossy
        && !result.outcome.output_truncated
    {
        return Err(observed_outcome(GitOperationState::Cancelled, "Owned process cancellation was observed. Earlier Git/file effects may remain; this is not Git abort or rollback."));
    }
    if !result.ok() || result.outcome.output_lossy || result.outcome.output_truncated {
        // Git diagnostics can contain configured URLs, paths or file contents.
        // Retain actionable known reasons, never copy untrusted stderr to history.
        let stderr = result.stderr.to_ascii_lowercase();
        let reason = if stderr.contains("index.lock") {
            "Git could not write the index: check .git/index.lock and any other running Git process."
        } else if stderr.contains("permission denied") {
            "Git could not access repository data: permission denied."
        } else if stderr.contains("no space left on device") {
            "Git could not write repository data: no space left on device."
        } else if stderr.contains("corrupt") || stderr.contains("bad object") {
            "Git reported damaged or unavailable repository objects."
        } else {
            "Git failed or returned incomplete output."
        };
        return Err(observed_outcome(
            GitOperationState::Unknown,
            format!(
            "{reason} Status {:?}, exit {:?}. Partial changes may remain; inspect before retrying.",
            result.outcome.status, result.outcome.exit_code
        ),
        ));
    }
    Ok(result.stdout)
}
pub(super) fn valid_request_id(id: &str) -> Result<()> {
    ensure!(
        id.len() >= 16
            && id.len() <= 128
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
        "Use the retained Git preview request ID; no implicit retry identity."
    );
    Ok(())
}
/// History remains readable when Git metadata is damaged/oversized. Current
/// identity and original project grant still gate every read and its reply.
/// Captured chat is a history selector, not today's mutable project selection.
async fn authorize_scope<A, F>(
    resources: &RuntimeResources,
    runtime: &str,
    principal: &Principal,
    scope: &GitScope,
    authority: &A,
) -> Result<()>
where
    A: Fn() -> F,
    F: Future<Output = Result<()>>,
{
    authority().await?;
    ensure!(
        !resources.handles.lifecycle.is_stopping(),
        "Runtime is stopping."
    );
    ensure!(
        !scope.runtime_id.is_empty() && scope.runtime_id == runtime,
        "Selected runtime does not match this backend."
    );
    ensure!(
        !scope.project_directory_id.is_empty()
            && scope.project_directory_id.len() <= 128
            && scope.chat_id.is_none_or(|n| n > 0),
        "Invalid Git scope."
    );
    ensure!(
        principal.is_admin()
            && resources
                .store
                .identity()
                .user_role(principal.user_id())
                .await?
                .as_deref()
                == Some("admin"),
        "Git authority was revoked."
    );
    Projects::new(resources.store.database.clone())
        .authorize(principal, &scope.project_directory_id)
        .await?;
    // Conversation service currently has no independent per-chat grants: machine
    // admins access chats, while the journal additionally requires the original
    // verified principal/project. A moved/deleted chat must not hide lost-ACK
    // facts. NEW effects still enter Workbench::open/authorize below, which
    // requires today's chat selection to match the captured project.
    Ok(())
}
pub(super) async fn query<A, F>(
    resources: &RuntimeResources,
    runtime: &str,
    principal: &Principal,
    scope: GitScope,
    query: GitOperationsQuery,
    authority: A,
) -> Result<GitQueryResult>
where
    A: Fn() -> F,
    F: Future<Output = Result<()>>,
{
    authorize_scope(resources, runtime, principal, &scope, &authority).await?;
    let db = &resources.store.database;
    let result = match query {
        GitOperationsQuery::Get { request_id } => {
            valid_request_id(&request_id)?;
            let record = journal::get(db, principal.user_id(), &scope, &request_id).await?;
            GitOperationsResult::Record {
                scope: scope.clone(),
                request_id,
                record,
            }
        }
        GitOperationsQuery::List { before, limit } => {
            let (mut records, mut next_before) =
                journal::list(db, principal.user_id(), &scope, before, limit).await?;
            // Page complete records, not clipped intent/messages. A smaller page
            // remains traversable through the last actually returned sequence.
            let mut bytes = 0usize;
            let mut keep = 0;
            for record in &records {
                let size = serde_json::to_vec(record)?.len() + 1;
                if keep > 0 && bytes.saturating_add(size) > EVIDENCE_LIMIT - 4096 {
                    break;
                }
                bytes += size;
                keep += 1;
            }
            if keep < records.len() {
                records.truncate(keep);
                next_before = records.last().map(|r| r.sequence);
            }
            GitOperationsResult::Page {
                scope: scope.clone(),
                records,
                next_before,
            }
        }
    };
    ensure!(
        serde_json::to_vec(&result)?.len() <= EVIDENCE_LIMIT,
        "Operation record exceeds the exact response bound; no clipped history returned."
    );
    authorize_scope(resources, runtime, principal, &scope, &authority).await?;
    Ok(GitQueryResult::Operations(result))
}
pub(super) async fn apply<A, F>(
    resources: &RuntimeResources,
    runtime: &str,
    principal: &Principal,
    request: GitApplyRequest,
    authority: A,
) -> Result<GitApplyResult>
where
    A: Fn() -> F + Send + Sync + 'static,
    F: Future<Output = Result<()>> + Send,
{
    valid_request_id(&request.request_id)?;
    ensure!(
        serde_json::to_vec(&request)?.len() <= EVIDENCE_LIMIT - 8192,
        "Git intent exceeds its durable exact-record bound."
    );
    authorize_scope(resources, runtime, principal, &request.scope, &authority).await?;
    let db = &resources.store.database;
    if let Some(operation) = journal::reconcile(db, principal.user_id(), &request).await? {
        authorize_scope(resources, runtime, principal, &request.scope, &authority).await?;
        return Ok(GitApplyResult::Recorded { operation });
    }
    // Hook processes run before this operation takes its original project lease.
    let hook = crate::hooks::native::before_git_mutation(resources, principal, &request).await?;
    let revision = match &hook {
        Some((hooks, _)) => hooks.policy_revision(),
        None => {
            crate::policy::settings::ToolPolicies::new(db.clone())
                .load(principal)
                .await?
                .revision
        }
    };
    // The waiter may disconnect after admission. Runtime ownership keeps the
    // effect, its cleanup and the final database update together.
    let owned_resources = resources.clone();
    let owned_principal = principal.clone();
    let runtime = runtime.to_owned();
    let task = resources
        .handles
        .lifecycle
        .spawn(crate::resources::OwnedWork::Effect, None, async move {
            let resources = &owned_resources;
            let principal = &owned_principal;
            let db = &resources.store.database;
            let mut bench = Workbench::open(
                resources,
                &runtime,
                principal,
                request.scope.clone(),
                authority,
            )
            .await?;
            bench.git_gate = hook.as_ref().map(|(_, permit)| permit.clone());
            bench.policy_revision = Some(revision);
            // These admitted intents are the legacy standalone writers. Read-only
            // context support must not widen their per-command metadata policy.
            bench.standalone_write = true;
            let snapshot = bench.snapshot().await?;
            let preview = bench.preview(&snapshot, request.operation.clone()).await?;
            require_preview(&request, &preview)?;
            bench.authorize().await?;
            ensure!(
                bench.snapshot().await?.state == snapshot.state,
                "Git changed before effect. No operation started."
            );
            let current = bench.preview(&snapshot, preview.operation.clone()).await?;
            require_preview(&request, &current)?;
            ensure!(
                current == preview,
                "Git preview evidence changed before effect. No operation started."
            );
            // Admission commits before even object preparation, file writes or helper
            // startup. A duplicate can never become an effect, even under contention.
            match journal::admit(db, principal.user_id(), &request, &preview.summary).await? {
                journal::Admission::Existing(operation) => {
                    return Ok(GitApplyResult::Recorded { operation })
                }
                journal::Admission::Inserted(operation) => {
                    ensure!(
                        operation.state == GitOperationState::EffectInFlight,
                        "Git admission ownership changed before effect; no effect started."
                    );
                }
            }
            let effect = async {
                bench.authorize().await?;
                bench.effect(&preview).await
            }
            .await;
            let result = finish(db, principal.user_id(), &request, &effect, bench.snapshot()).await;
            let original = if effect.is_ok() {
                kanto_contracts::hooks::HookOriginalOutcome::Succeeded
            } else {
                match settlement(&effect).0 {
                    GitOperationState::Cancelled => {
                        kanto_contracts::hooks::HookOriginalOutcome::Cancelled
                    }
                    GitOperationState::Failed => {
                        kanto_contracts::hooks::HookOriginalOutcome::Failed
                    }
                    _ => kanto_contracts::hooks::HookOriginalOutcome::Unknown,
                }
            };
            drop(bench); // Post actions must not recursively acquire our mutation lease.
            if let Some((hooks, _)) = hook {
                let _ = hooks
                    .observe(hooks.git_after_event(&request.request_id, original))
                    .await;
            }
            result
        })
        .context("Runtime stopped before Git operation started.")?;
    task.await
        .context("Git operation owner failed; inspect its retained request ID without replay.")?
}

async fn finish(
    db: &crate::storage::db::Database,
    principal: &str,
    request: &GitApplyRequest,
    effect: &Result<()>,
    after: impl Future<Output = Result<GitSnapshot>>,
) -> Result<GitApplyResult> {
    let (state, message) = settlement(effect);
    // Persist BEFORE polling the fallible after-snapshot; losing inspection must
    // never erase an observed success, conflict, cancellation, abort or quit.
    let operation = match journal::settle(db, principal, request, &state, &message).await {
        Ok(operation) => operation,
        Err(_) => return Ok(GitApplyResult::Uncertain { message: format!("Git outcome could not be durably settled for request {}. Admission is retained; look it up in Operations. Do not replay.", request.request_id) }),
    };
    if operation.state != GitOperationState::Succeeded {
        return Ok(GitApplyResult::Recorded { operation });
    }
    match after.await {
        Ok(snapshot) => Ok(GitApplyResult::Applied {
            previous_state: request.expected_state.clone(),
            snapshot,
        }),
        Err(_) => Ok(GitApplyResult::Recorded { operation }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nonzero_or_generic_errors_never_fabricate_conflict_or_cancellation() {
        let unknown: Result<()> = Err(anyhow::anyhow!("exit 1"));
        assert_eq!(settlement(&unknown).0, GitOperationState::Unknown);
        for state in [
            GitOperationState::Waiting(GitWaitReason::Conflicts),
            GitOperationState::Cancelled,
            GitOperationState::Aborted,
            GitOperationState::Quit,
            GitOperationState::Failed,
        ] {
            let result = Err(observed_outcome(state.clone(), "actual observation"));
            assert_eq!(settlement(&result), (state, "actual observation".into()));
        }
        assert_eq!(settlement(&Ok(())).0, GitOperationState::Succeeded);
    }
    #[test]
    fn invalid_identity_cannot_silently_mint_a_new_effect() {
        for id in ["", "short", "contains space here", "id/with/slashes/xxxx"] {
            assert!(valid_request_id(id).is_err());
        }
        assert!(valid_request_id("captured-request-0001").is_ok());
    }
    #[test]
    fn checked_commands_keep_exact_output_and_distinguish_proven_stop_from_unknown() {
        use kanto_contracts::tools::project::{CommandOutcome, CommandStatus};
        let outcome = CommandOutcome {
            scope: "owned-scope".into(),
            status: CommandStatus::Exited,
            exit_code: Some(0),
            signal: None,
            stdout_bytes: 6,
            stderr_bytes: 0,
            output_lossy: false,
            output_truncated: false,
            cleanup_confirmed: true,
        };
        let result = |outcome| crate::execution::command::CommandResult {
            outcome,
            stdout: "x\r\n界".into(),
            stderr: String::new(),
            detail: None,
        };
        assert_eq!(checked_command(result(outcome.clone())).unwrap(), "x\r\n界");
        let mut cancelled = outcome.clone();
        cancelled.status = CommandStatus::Cancelled;
        cancelled.exit_code = None;
        let error = checked_command(result(cancelled.clone())).map(|_| ());
        assert_eq!(settlement(&error).0, GitOperationState::Cancelled);
        for n in 0..4 {
            let mut uncertain = cancelled.clone();
            match n {
                0 => uncertain.cleanup_confirmed = false,
                1 => uncertain.output_lossy = true,
                2 => uncertain.output_truncated = true,
                _ => {
                    uncertain.status = CommandStatus::Exited;
                    uncertain.exit_code = Some(1);
                }
            }
            assert_eq!(
                settlement(&checked_command(result(uncertain)).map(|_| ())).0,
                GitOperationState::Unknown
            );
        }
        let mut locked = result(outcome.clone());
        locked.outcome.exit_code = Some(128);
        locked.stderr = "fatal: Unable to create '/private/secret-token/.git/index.lock': File exists. credential=do-not-persist".into();
        let failure = checked_command(locked).map(|_| ());
        let (state, message) = settlement(&failure);
        assert_eq!(state, GitOperationState::Unknown);
        assert!(message.contains(".git/index.lock"));
        assert!(!message.contains("secret-token"));
        assert!(!message.contains("do-not-persist"));
        let mut lossy_success = outcome;
        lossy_success.output_lossy = true;
        assert!(checked_command(result(lossy_success)).is_err());
    }
    fn request() -> GitApplyRequest {
        GitApplyRequest {
            request_id: "captured-request-0001".into(),
            scope: GitScope {
                runtime_id: "runtime".into(),
                project_directory_id: "project".into(),
                chat_id: None,
            },
            operation: GitOperation::SwitchBranch {
                branch: "topic".into(),
                object_id: "a".repeat(40),
            },
            expected_state: "exact-preview".into(),
            confirmation: None,
        }
    }
    #[tokio::test]
    async fn durable_success_precedes_snapshot_poll_and_survives_snapshot_failure() {
        let db = crate::storage::db::Database::connect("sqlite::memory:")
            .await
            .unwrap();
        crate::storage::db::migrations::canonical::migrate(&db)
            .await
            .unwrap();
        let request = request();
        journal::admit(&db, "owner", &request, "Switch to topic")
            .await
            .unwrap();
        let result = finish(&db, "owner", &request, &Ok(()), async {
            assert_eq!(
                journal::get(&db, "owner", &request.scope, &request.request_id)
                    .await?
                    .unwrap()
                    .state,
                GitOperationState::Succeeded
            );
            bail!("after-snapshot unavailable")
        })
        .await
        .unwrap();
        let GitApplyResult::Recorded { operation } = result else {
            panic!("retained result")
        };
        assert_eq!(operation.state, GitOperationState::Succeeded);
        assert_eq!(
            journal::reconcile(&db, "owner", &request).await.unwrap(),
            Some(operation)
        );
    }
    #[tokio::test]
    async fn known_conflict_is_durable_without_polling_unavailable_snapshot() {
        let db = crate::storage::db::Database::connect("sqlite::memory:")
            .await
            .unwrap();
        crate::storage::db::migrations::canonical::migrate(&db)
            .await
            .unwrap();
        let request = request();
        journal::admit(&db, "owner", &request, "sequence")
            .await
            .unwrap();
        let effect = Err(observed_outcome(
            GitOperationState::Waiting(GitWaitReason::Conflicts),
            "Observed unmerged stages",
        ));
        let result = finish(&db, "owner", &request, &effect, async {
            panic!("must not inspect before conflict settlement")
        })
        .await
        .unwrap();
        assert!(matches!(
            result,
            GitApplyResult::Recorded {
                operation: GitOperationRecord {
                    state: GitOperationState::Waiting(GitWaitReason::Conflicts),
                    ..
                }
            }
        ));
    }
    #[tokio::test]
    async fn authorized_lookup_needs_no_git_and_duplicate_never_reopens_a_repository() {
        let root =
            std::env::temp_dir().join(format!("kanto-journal-domain-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let store = crate::storage::installed::DurableStore::connect("sqlite::memory:")
            .await
            .unwrap();
        store.migrate().await.unwrap();
        store
            .identity()
            .create_initial_admin("owner", "Owner", "unused-test-hash", 1)
            .await
            .unwrap();
        let principal = Principal::verified("owner".into(), "admin".into());
        let project = Projects::new(store.database.clone())
            .register(&principal, root.to_str().unwrap())
            .await
            .unwrap();
        let resources = RuntimeResources::from_store(store, &root.join("runtime")).unwrap();
        let mut request = request();
        request.scope.project_directory_id = project.id;
        let db = &resources.store.database;
        let chat = crate::conversations::service::create_chat(db, "journal fixture")
            .await
            .unwrap();
        crate::projects::selection::select(
            db,
            &principal,
            kanto_contracts::projects::ProjectTarget::Registered(
                request.scope.project_directory_id.clone(),
            ),
            Some(chat),
        )
        .await
        .unwrap();
        request.scope.chat_id = Some(chat);
        journal::admit(db, "owner", &request, "persisted before lost effect")
            .await
            .unwrap();
        journal::settle(
            db,
            "owner",
            &request,
            &GitOperationState::Unknown,
            "unknown",
        )
        .await
        .unwrap();
        crate::projects::selection::select(
            db,
            &principal,
            kanto_contracts::projects::ProjectTarget::Default,
            Some(chat),
        )
        .await
        .unwrap();
        // Moving the chat must not make its ORIGINAL admitted facts unreadable.
        // This directory has NO .git. Duplicate admission must return before
        // Workbench::open or any fresh preview/command can run.
        assert!(matches!(
            apply(
                &resources,
                "runtime",
                &principal,
                request.clone(),
                || async { Ok(()) }
            )
            .await
            .unwrap(),
            GitApplyResult::Recorded { .. }
        ));
        let query = GitOperationsQuery::Get {
            request_id: request.request_id.clone(),
        };
        assert!(matches!(
            super::query(
                &resources,
                "runtime",
                &principal,
                request.scope.clone(),
                query.clone(),
                || async { Ok(()) }
            )
            .await
            .unwrap(),
            GitQueryResult::Operations(GitOperationsResult::Record {
                record: Some(_),
                ..
            })
        ));
        assert!(super::query(
            &resources,
            "other",
            &principal,
            request.scope.clone(),
            query.clone(),
            || async { Ok(()) }
        )
        .await
        .is_err());
        let checks = std::cell::Cell::new(0);
        let authority = || {
            let n = checks.get();
            checks.set(n + 1);
            async move {
                ensure!(n == 0, "revoked before response");
                Ok(())
            }
        };
        assert!(super::query(
            &resources,
            "runtime",
            &principal,
            request.scope.clone(),
            query.clone(),
            authority
        )
        .await
        .is_err());
        assert_eq!(checks.get(), 2);
        assert!(apply(
            &resources,
            "runtime",
            &principal,
            request.clone(),
            || async { bail!("revoked before duplicate lookup") }
        )
        .await
        .is_err());
        let mut fresh = request.clone();
        fresh.request_id = "new-deliberate-request".into();
        let error = apply(&resources, "runtime", &principal, fresh, || async {
            Ok(())
        })
        .await
        .unwrap_err();
        assert!(
            error.to_string().contains("Chat project changed"),
            "historical disclosure never authorizes a NEW stale-scope write: {error}"
        );
        let mut changed = request;
        changed.operation = GitOperation::AddWorktree {
            branch: "topic".into(),
            commit: "a".repeat(40),
        };
        assert!(apply(&resources, "runtime", &principal, changed, || async {
            Ok(())
        })
        .await
        .is_err());
        resources
            .shutdown_owned_work(std::time::Duration::from_secs(3))
            .await;
        drop(resources);
        std::fs::remove_dir_all(root).unwrap();
    }
}
