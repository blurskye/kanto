//! Script admission and observation over ordinary tasks and child runs.
use super::{Failure, PAGE_SIZE};
use crate::{
    identity::Principal,
    runs::{context::AdmittedRunRequest, coordinator::RunContext},
    storage::db::{Database, Transaction},
};
use kanto_contracts::{
    runs::AgentChatIntent,
    schedules::ScheduledWorkflow,
    tasks::{SubmitTask, TaskHandle},
    workflows::{
        Definition, Reference, StartWorkflow, WorkflowRunCursor, WorkflowRunPage, WorkflowRunView,
    },
};
use serde::{Deserialize, Serialize};

/// Private immutable capture inside the canonical admitted run snapshot. Its
/// containing snapshot carries context, exact default pins and original authority.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Capture {
    pub(crate) reference: Reference,
    pub(crate) definition: Definition,
    pub(crate) args: serde_json::Value,
    pub(crate) worker_limit: Option<i64>,
}

pub(super) fn validate_args(args: &serde_json::Value) -> anyhow::Result<()> {
    anyhow::ensure!(
        args.is_object() && serde_json::to_vec(args)?.len() <= 64 * 1024,
        "Workflow args must be a JSON object up to 64 KiB."
    );
    Ok(())
}

pub async fn start(
    context: &RunContext<'_>,
    principal: &Principal,
    input: StartWorkflow,
) -> anyhow::Result<TaskHandle> {
    validate_args(&input.args)?;
    crate::tasks::validate(&input.task)?;
    let _admission = crate::runs::admission::original_authority::begin(context, principal).await?;
    let hash =
        crate::tasks::intent_hash_for_workflow(&input.task, Some((&input.reference, &input.args)))?;
    if let Some(handle) = crate::tasks::reconcile_submission(
        context.database,
        principal,
        &input.task.operation_id,
        &hash,
    )
    .await?
    {
        return Ok(handle);
    }
    let prepared = prepare_capture(
        context,
        principal,
        input.task.request.clone(),
        input.reference,
        input.args,
        Some(i64::from(input.task.limits.parallel_workers)),
    )
    .await?;
    crate::tasks::admit(context, principal, &input.task, prepared).await
}

/// A scheduled occurrence pins one saved version. The task writer rechecks it
/// with `require_capture_in` in the same acceptance transaction as the run.
pub(crate) async fn prepare_scheduled(
    context: &RunContext<'_>,
    principal: &Principal,
    intent: &SubmitTask,
    pin: &ScheduledWorkflow,
) -> anyhow::Result<AdmittedRunRequest> {
    prepare_capture(
        context,
        principal,
        intent.request.clone(),
        pin.reference.clone(),
        pin.args.clone(),
        Some(i64::from(intent.limits.parallel_workers)),
    )
    .await
}

/// Saving a schedule checks its pin now. Retirement or a later script problem is
/// checked again at each occurrence and blocks that occurrence visibly.
pub(crate) async fn validate_pin(
    database: &Database,
    principal: &Principal,
    pin: &ScheduledWorkflow,
) -> anyhow::Result<()> {
    validate_args(&pin.args)?;
    let saved = super::load(database, principal, pin.reference.clone()).await?;
    anyhow::ensure!(
        !saved.retired,
        "This workflow is retired. Choose a current saved workflow for the schedule."
    );
    super::validate(&saved.definition)?;
    Ok(())
}

async fn prepare_capture(
    context: &RunContext<'_>,
    principal: &Principal,
    request: AgentChatIntent,
    reference: Reference,
    args: serde_json::Value,
    worker_limit: Option<i64>,
) -> anyhow::Result<AdmittedRunRequest> {
    let saved = super::load(context.database, principal, reference).await?;
    anyhow::ensure!(
        !saved.retired,
        "This workflow is retired. Save a new workflow before starting it."
    );
    super::validate(&saved.definition)?;
    let mut prepared = crate::runs::admission::prepare_workflow(context, principal, request)
        .await?
        .request;
    prepared.workflow = Some(Capture {
        reference: saved.reference,
        definition: saved.definition,
        args,
        worker_limit,
    });
    Ok(prepared)
}

/// Recheck version and retirement in the SAME admission writer, including child
/// launch. A concurrent retirement may not race acceptance into a new run.
pub(crate) async fn require_capture_in(
    tx: &mut Transaction<'_>,
    principal: &Principal,
    capture: &Capture,
) -> anyhow::Result<()> {
    super::authorize(tx, principal).await?;
    let saved =
        crate::storage::db::queries::workflows::load(tx, principal.user_id(), &capture.reference)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Workflow version is unavailable."))?;
    anyhow::ensure!(
        !saved.retired && saved.definition == capture.definition,
        "Workflow version changed or was retired before acceptance."
    );
    Ok(())
}

pub async fn inspect(
    database: &Database,
    principal: &Principal,
    run: &str,
) -> anyhow::Result<WorkflowRunView> {
    crate::tasks::authorize_run(database, principal, run).await?;
    let (status, request, _, _, _) = crate::runs::service::load_execution(database, run)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Workflow run is unavailable."))?;
    let capture = request
        .workflow
        .ok_or_else(|| anyhow::anyhow!("This is not a workflow run."))?;
    let error = crate::storage::db::queries::workflows::run_error(database, run).await?;
    // A pause only means something while the run is active; a finished run never reports it.
    let paused = status.is_active()
        && crate::storage::db::queries::workflows::run_paused(database, run).await?;
    let result = crate::storage::db::queries::workflows::run_result(database, run)
        .await?
        .map(|text| serde_json::from_str(&text))
        .transpose()?;
    Ok(WorkflowRunView {
        run_id: run.into(),
        chat_id: request.chat_id,
        reference: capture.reference,
        definition: capture.definition,
        args: capture.args,
        status,
        paused,
        error,
        result,
    })
}

/// Newest-first captured runs this principal may observe now. One sentinel row
/// past the page reports whether an older cursor exists.
pub async fn list_runs(
    database: &Database,
    principal: &Principal,
    before: Option<WorkflowRunCursor>,
) -> Result<WorkflowRunPage, Failure> {
    if before.as_ref().is_some_and(|cursor| {
        cursor.created_at < 0 || cursor.run_id.is_empty() || cursor.run_id.len() > 128
    }) {
        return Err(Failure::Invalid("Invalid workflow run cursor."));
    }
    let mut tx = database
        .transaction()
        .await
        .map_err(|_| Failure::Unavailable)?;
    super::authorize(&mut tx, principal).await?;
    let mut runs = crate::storage::db::queries::workflows::list_runs(
        &mut tx,
        principal.user_id(),
        before.as_ref(),
        PAGE_SIZE + 1,
    )
    .await
    .map_err(|_| Failure::Unavailable)?;
    tx.commit().await.map_err(|_| Failure::Unavailable)?;
    let more = runs.len() > PAGE_SIZE;
    runs.truncate(PAGE_SIZE);
    let next_before = more.then(|| {
        let last = runs.last().expect("nonempty page");
        WorkflowRunCursor {
            created_at: last.created_at,
            run_id: last.run_id.clone(),
        }
    });
    Ok(WorkflowRunPage { runs, next_before })
}

/// Pause blocks only new host calls. Running children finish under their own
/// owners, the deadline keeps running and resume clears the persisted flag.
pub async fn set_paused(
    database: &Database,
    principal: &Principal,
    run: &str,
    paused: bool,
) -> anyhow::Result<WorkflowRunView> {
    inspect(database, principal, run).await?;
    anyhow::ensure!(
        crate::storage::db::queries::workflows::set_run_paused(database, run, paused).await?,
        "Only an active workflow run can be paused."
    );
    super::CHANGED.notify_waiters();
    inspect(database, principal, run).await
}

/// Returns terminal state only after every owned descendant released its physical
/// claim. On timeout the stop remains requested and the caller sees an error.
pub async fn stop(
    context: &RunContext<'_>,
    principal: &Principal,
    run: &str,
) -> anyhow::Result<WorkflowRunView> {
    inspect(context.database, principal, run).await?;
    crate::runs::cancellation::request_cancellation(context.database, run).await?;
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            crate::execution::command::jobs::settle_subtree(
                context.database,
                &context.handles,
                run,
                true,
            )
            .await?;
            if workers_finished(context, run, true).await? {
                return anyhow::Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(75)).await;
        }
    })
    .await
    .map_err(|_| anyhow::anyhow!("Stop requested; workflow cleanup is still running."))??;
    inspect(context.database, principal, run).await
}

/// Tool launches are children, so they cannot acquire another budget. The
/// accepted Task/Chat ledger is resolved by its existing shared budget owner.
pub(crate) async fn launch_from_tool(
    context: &RunContext<'_>,
    parent_id: &str,
    reference: Reference,
    args: serde_json::Value,
) -> anyhow::Result<String> {
    validate_args(&args)?;
    let (_, parent, _, _, depth) =
        crate::runs::service::load_execution(context.database, parent_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Calling run is unavailable."))?;
    anyhow::ensure!(
        parent.workflow.is_none() && depth == 0,
        "Launch a workflow from the chat or task root; nested scripts are unsupported."
    );
    let limits =
        crate::storage::db::queries::tasks::accepted_work_limits(context.database, parent_id)
            .await?;
    crate::storage::db::queries::tasks::require_dispatch(context.database, parent_id).await?;
    let role = crate::identity::IdentityService::new(context.database.clone())
        .user_role(parent.execution_principal.as_deref().unwrap_or_default())
        .await?
        .ok_or_else(|| anyhow::anyhow!("Workflow authority unavailable."))?;
    let principal =
        Principal::verified(parent.execution_principal.clone().unwrap_or_default(), role);
    let saved = super::load(context.database, &principal, reference).await?;
    anyhow::ensure!(!saved.retired, "Workflow is retired.");
    super::validate(&saved.definition)?;
    let capture = Capture {
        reference: saved.reference,
        definition: saved.definition,
        args,
        worker_limit: limits.worker_limit,
    };
    crate::runs::children::delegate(
        context,
        parent_id,
        parent.chat_id,
        depth,
        crate::runs::children::Delegate::workflow(&capture),
        &capture.definition.title,
        true,
        false,
        None,
    )
    .await
}

pub(crate) async fn prepare_child(
    context: &RunContext<'_>,
    parent: &AdmittedRunRequest,
    capture: &Capture,
) -> anyhow::Result<AdmittedRunRequest> {
    let mut request = parent.clone();
    request.workflow = Some(capture.clone());
    request.allowed_tools = Some(
        crate::tools::registry::grantable_names(
            context.database,
            &context.credentials,
            &context.handles.provider_operations,
            parent,
        )
        .await?,
    );
    request.agent_id = None;
    request.bot_id = None;
    request.chat_id = 0;
    request.prompt = capture.definition.title.clone();
    request.attachment_ids.clear();
    Ok(request)
}

/// Stop descendants and wait for their owners to finish.
pub(crate) async fn cleanup(context: &RunContext<'_>, run: &str, chat: i64) -> anyhow::Result<()> {
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            // A worker may have admitted its own child just before its stop
            // transaction. Observe the fresh subtree, not the initial snapshot.
            let children = crate::storage::db::queries::runs::descendant_agent_runs(context.database, run).await?;
            for child in &children {
                crate::runs::cancellation::request_cancellation(context.database, child).await?;
            }
            crate::runs::cancellation::interrupt_descendants(context.database, &context.data_dir, run, chat,
                "Workflow stopped; completed results are retained and uncertain actions were not replayed.").await?;
            crate::execution::command::jobs::settle_subtree(context.database, &context.handles, run, true).await?;
            if workers_finished(context, run, false).await? { return anyhow::Ok(()); }
            tokio::time::sleep(std::time::Duration::from_millis(75)).await;
        }
    }).await.map_err(|_| anyhow::anyhow!("Workflow workers are still stopping."))?
}

async fn workers_finished(
    context: &RunContext<'_>,
    run: &str,
    include_run: bool,
) -> anyhow::Result<bool> {
    let mut runs =
        crate::storage::db::queries::runs::descendant_agent_runs(context.database, run).await?;
    if include_run {
        runs.push(run.into());
    }
    for id in runs {
        if crate::runs::lifecycle::status(context.database, &id)
            .await?
            .is_some_and(|s| !crate::runs::lifecycle::is_terminal(s))
            || crate::runs::coordinator::try_acquire_run_owner(&context.data_dir, &id)?.is_none()
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Success waits for all worker and command owners too.
pub(crate) async fn settle_owned(context: &RunContext<'_>, run: &str) -> anyhow::Result<()> {
    loop {
        crate::runs::cancellation::ensure_not_cancelled(
            context.database,
            run,
            &context.handles.lifecycle,
        )
        .await?;
        let limits =
            crate::storage::db::queries::tasks::accepted_work_limits(context.database, run).await?;
        anyhow::ensure!(
            limits.deadline > crate::storage::unix_timestamp()? as i64,
            "Workflow deadline expired while settling owned work."
        );
        if workers_finished(context, run, false).await? {
            let remaining = limits
                .deadline
                .saturating_sub(crate::storage::unix_timestamp()? as i64)
                .max(0) as u64;
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_secs(remaining)) => anyhow::bail!("Workflow deadline expired while settling background commands."),
                result = crate::execution::command::jobs::settle_subtree(context.database, &context.handles, run, false) => result?,
                result = crate::runs::cancellation::wait_for_cancellation(context.database, run, &context.handles.lifecycle) => { result?; }
            }
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(75)).await;
    }
}
