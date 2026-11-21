//! Chat-owned command tasks. Execution and tree cleanup stay in the command runner.
mod output;
use super::CommandResult;
use crate::resources::{OwnedWork, RuntimeHandles};
use crate::storage::db::{queries::background_jobs as queries, Database};
use anyhow::{ensure, Result};
use kanto_contracts::tools::project::{BackgroundJob, CommandStatus, JobOutput, RunCommand};
pub(crate) use output::Output;
use std::{
    collections::HashMap,
    future::Future,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::watch;

#[derive(Default)]
pub struct Jobs {
    data_dir: Option<std::path::PathBuf>,
    running: Mutex<HashMap<String, Arc<ActiveJob>>>,
    reads: tokio::sync::Mutex<()>,
}
impl Jobs {
    pub(crate) fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: Some(data_dir.to_owned()),
            ..Self::default()
        }
    }
    pub(crate) fn data_dir(&self) -> Result<std::path::PathBuf> {
        self.data_dir.clone().ok_or_else(|| {
            anyhow::anyhow!("Background commands require the runtime's data directory.")
        })
    }
}
struct ActiveJob {
    output: Arc<Output>,
    stop: watch::Sender<bool>,
    finished: watch::Sender<bool>,
}

tokio::task_local! { static OUTPUT: Arc<Output>; }
pub(super) fn current_output() -> Option<Arc<Output>> {
    OUTPUT.try_with(Arc::clone).ok()
}

pub(crate) async fn start<F, Fut>(
    database: &Database,
    handles: &RuntimeHandles,
    chat: i64,
    run: &str,
    principal: &str,
    command: &RunCommand,
    execute: F,
) -> Result<String>
where
    F: FnOnce(watch::Receiver<bool>) -> Fut + Send + 'static,
    Fut: Future<Output = Result<CommandResult>> + Send + 'static,
{
    ensure!(
        !handles.lifecycle.is_stopping(),
        "Runtime stopped; no new command started."
    );
    let id = format!("job-{:032x}", rand::random::<u128>());
    let directory = handles.jobs.data_dir()?.join("background-jobs");
    tokio::fs::create_dir_all(&directory).await?;
    let path = directory.join(format!("{id}.log"));
    let job = BackgroundJob {
        id: id.clone(),
        chat_id: chat,
        started_by_run_id: run.into(),
        command: command.command.clone(),
        cwd: command.cwd.clone(),
        notify: command.notify.unwrap_or_default(),
        status: "running".into(),
        exit_code: None,
        started_at: i64::try_from(crate::storage::unix_timestamp()?)?,
        ended_at: None,
    };
    let output = Output::create(database.clone(), job.clone(), path.clone()).await?;
    if let Err(error) = queries::insert(database, &job, &path.to_string_lossy(), principal).await {
        let _ = tokio::fs::remove_file(path).await;
        return Err(error);
    }
    let active = Arc::new(ActiveJob {
        output: output.clone(),
        stop: watch::channel(false).0,
        finished: watch::channel(false).0,
    });
    handles
        .jobs
        .running
        .lock()
        .map_err(|_| anyhow::anyhow!("Command registry unavailable"))?
        .insert(id.clone(), active.clone());
    let task_database = database.clone();
    let log_path = path;
    let jobs = handles.jobs.clone();
    let owned_id = id.clone();
    let task = handles.lifecycle.spawn(OwnedWork::Effect, None, async move {
        let database = task_database;
        let command = OUTPUT.scope(output.clone(), execute(active.stop.subscribe()));
        tokio::pin!(command);
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.tick().await;
        let result = loop {
            tokio::select! {
                result = &mut command => break result,
                _ = tick.tick() => {
                    // Deleting the chat removes the job row; stop its process tree then.
                    if !queries::exists(&database, job.chat_id, &owned_id).await.unwrap_or(true) { active.stop.send_replace(true); }
                    if let Err(error) = output.report_lines(false).await { tracing::warn!(%error, "Command output report failed"); }
                }
            }
        };
        let (status, code) = match &result {
            Ok(report) => (match report.outcome.status {
                CommandStatus::Exited => "exited", CommandStatus::TimedOut => "timed_out",
                CommandStatus::Cancelled => "stopped", _ => "interrupted",
            }, report.outcome.exit_code.or_else(|| report.outcome.signal.map(|signal| 128 + signal))),
            Err(_) => ("interrupted", None),
        };
        if let Err(error) = &result { let _ = output.append(format!("\nCommand failed: {error:#}\n").as_bytes()).await; }
        let tail = output.tail().await.unwrap_or_else(|error| format!("Output unavailable: {error}"));
        let report = end_report(&job, status, code, &tail);
        let mut delay = Duration::from_millis(100);
        loop {
            if matches!(queries::exists(&database, job.chat_id, &owned_id).await, Ok(false)) {
                break;
            }
            let saved = async {
                output.report_lines(true).await?;
                queries::finish(&database, &owned_id, status, code, &report).await
            }.await;
            match saved {
                Ok(()) => break,
                Err(error) => tracing::warn!(job=%owned_id, %error, "Could not save background command exit; retrying"),
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(5));
        }
        if matches!(queries::exists(&database, job.chat_id, &owned_id).await, Ok(false)) {
            let _ = tokio::fs::remove_file(&log_path).await;
        }
        active.finished.send_replace(true);
        output.changed.notify_waiters();
        if let Ok(mut running) = jobs.running.lock() { running.remove(&owned_id); }
    });
    if task.is_none() {
        handles
            .jobs
            .running
            .lock()
            .map_err(|_| anyhow::anyhow!("Command registry unavailable"))?
            .remove(&id);
        queries::finish(
            database,
            &id,
            "interrupted",
            None,
            "Background command interrupted by runtime shutdown before spawn.",
        )
        .await?;
        anyhow::bail!("Runtime stopped; no new command started.");
    }
    Ok(id)
}

fn end_report(job: &BackgroundJob, status: &str, code: Option<i32>, output: &str) -> String {
    let command: String = job.command.chars().take(120).collect();
    let code = code
        .map(|code| code.to_string())
        .unwrap_or_else(|| "unknown".into());
    format!(
        "Background command {} (`{command}`) exited with {code} ({status})\n{output}",
        job.id
    )
}

/// Called once before startup admits work. Processes are never silently restarted.
pub async fn recover(database: &Database) -> Result<()> {
    for stored in queries::running(database).await? {
        let tail = output::tail_file(Path::new(&stored.output_path))
            .await
            .unwrap_or_default();
        queries::finish(
            database,
            &stored.job.id,
            "interrupted",
            None,
            &end_report(&stored.job, "interrupted", None, &tail),
        )
        .await?;
    }
    Ok(())
}

/// Startup only: remove logs whose chat/job rows were deleted before cleanup completed.
pub async fn remove_orphan_logs(database: &Database, data_dir: &Path) -> Result<()> {
    let retained: std::collections::HashSet<_> = queries::retained_output_paths(database)
        .await?
        .into_iter()
        .collect();
    let directory = data_dir.join("background-jobs");
    let mut entries = match tokio::fs::read_dir(&directory).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("job-")
            && name.ends_with(".log")
            && !retained.contains(path.to_string_lossy().as_ref())
            && entry.file_type().await?.is_file()
        {
            tokio::fs::remove_file(path).await?;
        }
    }
    Ok(())
}

pub async fn list(
    database: &Database,
    principal: &crate::identity::Principal,
    chat: i64,
) -> Result<Vec<BackgroundJob>> {
    authorize(database, principal, chat).await?;
    queries::list(database, chat, principal.user_id()).await
}

pub async fn authorize(
    database: &Database,
    principal: &crate::identity::Principal,
    chat: i64,
) -> Result<()> {
    ensure!(
        principal.is_admin(),
        "Background commands are not authorized."
    );
    let mut tx = database.transaction().await?;
    ensure!(crate::storage::db::queries::conversations::runtime_selections::access_preference_authorized(&mut tx, chat, principal.user_id()).await?,
        "Background commands are not authorized for this chat.");
    tx.rollback().await?;
    Ok(())
}

/// Chat authority plus ownership of one command: only the principal that
/// started it can read or stop it.
pub async fn authorize_job(
    database: &Database,
    principal: &crate::identity::Principal,
    chat: i64,
    id: &str,
) -> Result<()> {
    authorize(database, principal, chat).await?;
    ensure!(
        queries::owned(database, chat, principal.user_id(), id).await?,
        "Background command not found for this principal in this chat."
    );
    Ok(())
}

pub async fn stop(
    database: &Database,
    handles: &RuntimeHandles,
    principal: &crate::identity::Principal,
    chat: i64,
    id: &str,
) -> Result<JobOutput> {
    authorize_job(database, principal, chat, id).await?;
    let result = stop_in_chat(database, handles, chat, id).await?;
    authorize_job(database, principal, chat, id).await?;
    Ok(result)
}
pub(crate) async fn stop_in_chat(
    database: &Database,
    handles: &RuntimeHandles,
    chat: i64,
    id: &str,
) -> Result<JobOutput> {
    let stored = queries::get(database, chat, id).await?;
    let active = handles
        .jobs
        .running
        .lock()
        .map_err(|_| anyhow::anyhow!("Command registry unavailable"))?
        .get(id)
        .cloned();
    if let Some(active) = active {
        let mut finished = active.finished.subscribe();
        active.stop.send_replace(true);
        finished.wait_for(|finished| *finished).await?;
    } else {
        ensure!(
            stored.job.status != "running",
            "Background command owner is unavailable; restart recovery must interrupt this job."
        );
    }
    read(database, handles, chat, id, 0, None).await
}
/// Workflow settlement uses the actual command owner, including commands whose
/// starting worker already completed. A missing live owner cannot be declared
/// stopped from its row alone; startup recovery remains the owner of that case.
pub(crate) async fn settle_subtree(
    database: &Database,
    handles: &RuntimeHandles,
    run: &str,
    stop: bool,
) -> Result<()> {
    let jobs = queries::subtree_jobs(database, run).await?;
    // Signal every owned command before awaiting any one of them.
    let mut waiting = Vec::new();
    for (id, chat) in jobs {
        let active = handles
            .jobs
            .running
            .lock()
            .map_err(|_| anyhow::anyhow!("Command registry unavailable"))?
            .get(&id)
            .cloned();
        if let Some(active) = active {
            if stop {
                active.stop.send_replace(true);
            }
            waiting.push((id, chat, Some(active.finished.subscribe())));
        } else {
            waiting.push((id, chat, None));
        }
    }
    for (id, chat, finished) in waiting {
        if let Some(mut finished) = finished {
            finished.wait_for(|finished| *finished).await
                .map_err(|_| anyhow::anyhow!("Background command {id} lost its owner before settlement; inspect without replay."))?;
        }
        let stored = queries::get(database, chat, &id).await?;
        ensure!(stored.job.status != "running",
            "Background command {id} settlement is unconfirmed; its actual owner or restart recovery must settle it.");
    }
    Ok(())
}
pub(crate) async fn read(
    database: &Database,
    handles: &RuntimeHandles,
    chat: i64,
    id: &str,
    wait: u64,
    offset: Option<i64>,
) -> Result<JobOutput> {
    ensure!(wait <= 600, "wait_seconds must be between 0 and 600.");
    ensure!(
        offset.is_none_or(|offset| offset >= 0),
        "offset must be nonnegative."
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(wait);
    loop {
        let active = handles
            .jobs
            .running
            .lock()
            .map_err(|_| anyhow::anyhow!("Command registry unavailable"))?
            .get(id)
            .cloned();
        let mut changed = active
            .as_ref()
            .map(|active| Box::pin(active.output.changed.notified()));
        if let Some(changed) = &mut changed {
            changed.as_mut().enable();
        }
        let _reader = handles.jobs.reads.lock().await;
        let _writer = match &active {
            Some(active) => Some(active.output.lock.lock().await),
            None => None,
        };
        let stored = queries::get(database, chat, id).await?;
        let (bytes, end) = output::read_file(&stored, offset).await?;
        if !bytes.is_empty()
            || stored.job.status != "running"
            || tokio::time::Instant::now() >= deadline
        {
            return Ok(JobOutput {
                next_offset: end,
                job_id: id.into(),
                status: stored.job.status,
                exit_code: stored.job.exit_code,
                output: String::from_utf8_lossy(&bytes).into_owned(),
            });
        }
        drop(_writer);
        drop(_reader);
        if let Some(changed) = changed {
            let _ = tokio::time::timeout_at(deadline, changed).await;
        } else {
            tokio::time::sleep_until(deadline).await;
        }
    }
}

#[cfg(test)]
mod tests;
