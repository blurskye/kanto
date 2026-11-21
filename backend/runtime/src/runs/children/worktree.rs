//! Optional Git checkout inside the already-authorized project directory.
use crate::{
    projects::{effect::LiveAuthority, Directory},
    runs::{context::AdmittedRunRequest, coordinator::RunContext},
};
use std::{os::fd::AsRawFd, path::PathBuf, sync::Arc};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct WorkerWorktree {
    pub path: String,
    pub branch: String,
    pub base: String,
    pub owner: String,
}

async fn project(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
) -> anyhow::Result<Directory> {
    crate::projects::Projects::new(context.database.clone())
        .open_frozen(
            request
                .execution_principal
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("Worker has no project authority."))?,
            request.project_directory_id.as_deref().ok_or_else(|| {
                anyhow::anyhow!("Worktree isolation requires a selected Git project.")
            })?,
        )
        .await
}

fn path(directory: &Directory) -> anyhow::Result<PathBuf> {
    let file = directory.protection_root()?;
    Ok(std::fs::read_link(format!(
        "/proc/self/fd/{}",
        file.as_raw_fd()
    ))?)
}

fn authority(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    run: &str,
    directory: Arc<Directory>,
) -> LiveAuthority {
    let database = context.database.clone();
    let lifecycle = context.handles.lifecycle.clone();
    let owner = context.run_owner();
    let request = request.clone();
    let run = run.to_owned();
    let tool = crate::tools::dispatch::current_effect_authority();
    Arc::new(move || {
        let database = database.clone();
        let lifecycle = lifecycle.clone();
        let owner = owner.clone();
        let request = request.clone();
        let run = run.clone();
        let directory = directory.clone();
        let tool = tool.clone();
        Box::pin(async move {
            // Retain the actual run claim through the command owner's cleanup.
            let _owner = owner;
            crate::runs::cancellation::ensure_not_cancelled(&database, &run, &lifecycle).await?;
            crate::policy::access::require_effect(
                crate::policy::access::captured(&request)?,
                crate::policy::access::Effect::HostCommand,
            )?;
            crate::policy::access::require_bound(&database, &request, &run, request.chat_id)
                .await?;
            if let Some(tool) = tool {
                tool().await?;
            }
            let principal =
                crate::tools::dispatch::authorize(&database, &request, request.chat_id).await?;
            let current = crate::projects::Projects::new(database.clone())
                .open_frozen(
                    principal,
                    request
                        .project_directory_id
                        .as_deref()
                        .ok_or_else(|| anyhow::anyhow!("Worker has no project authority."))?,
                )
                .await?;
            anyhow::ensure!(
                directory.same_directory(&current)?,
                "Worktree project directory changed."
            );
            crate::runs::cancellation::ensure_not_cancelled(&database, &run, &lifecycle).await
        })
    })
}

#[cfg(target_os = "linux")]
fn git_error(error: anyhow::Error) -> anyhow::Error {
    // Tool results use Display, not anyhow's alternate cause-chain formatting.
    let message = format!("Git worktree command failed: {error:#}");
    error.context(message)
}

async fn git(
    context: &RunContext<'_>,
    directory: &Directory,
    cwd: &str,
    args: &[&str],
    authority: &LiveAuthority,
) -> anyhow::Result<String> {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (context, directory, cwd, args, authority);
        anyhow::bail!("Worktree isolation requires Linux command supervision.");
    }
    #[cfg(target_os = "linux")]
    {
        use crate::execution::command::{run_authorized, system_tool};
        use kanto_contracts::tools::project::RunCommand;
        use std::time::Duration;

        authority().await?;
        let executable = system_tool("git")?;
        let executable = executable
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("System Git path must be UTF-8."))?;
        // Literal argv only. Unlike workbench inspection, an explicitly full-access
        // checkout must retain the repository's configured clean/smudge filters.
        let command = std::iter::once(executable)
            .chain(["-c", "core.hooksPath=/dev/null"])
            .chain(args.iter().copied())
            .map(|arg| format!("'{}'", arg.replace('\'', "'\\''")))
            .collect::<Vec<_>>()
            .join(" ");
        let lifecycle = context.handles.lifecycle.clone();
        let live = authority.clone();
        let stopped = async move {
            loop {
                live().await?;
                tokio::select! {
                    _ = lifecycle.wait_for_stop() => return Ok(()),
                    _ = tokio::time::sleep(Duration::from_millis(250)) => {}
                }
            }
        };
        let output = run_authorized(
            &context.handles.lifecycle,
            directory.mutation_lease()?,
            &RunCommand {
                command,
                cwd: cwd.into(),
                timeout_seconds: Some(30),
                background: false,
                notify: None,
            },
            authority.clone(),
            crate::execution::engine::host(),
            stopped,
        )
        .await
        .map_err(git_error)?;
        // Do not let a racing stop hide an unconfirmed process-tree cleanup.
        anyhow::ensure!(
            output.outcome.cleanup_confirmed,
            "Git worktree process cleanup was not confirmed: {}",
            output.render()
        );
        authority().await?;
        anyhow::ensure!(
            output.ok() && !output.outcome.output_lossy && !output.outcome.output_truncated,
            "Git worktree operation did not complete: {}",
            output.render()
        );
        Ok(output.stdout.trim().to_owned())
    }
}

/// The admitted run identity also names a checkout whose creation lost its ACK.
/// Recovery can report it without running repository programs or granting work.
fn location(owner: &str) -> anyhow::Result<(String, String)> {
    anyhow::ensure!(
        !owner.is_empty()
            && owner.len() <= 128
            && owner
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
        "Invalid checkout run identity."
    );
    Ok((
        format!(".kanto/worktrees/run-{owner}"),
        format!("kanto/run-{owner}"),
    ))
}

pub(crate) async fn interrupted_checkout(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    run: &str,
) -> anyhow::Result<String> {
    let (path, branch) = match &request.worktree {
        Some(tree) => (tree.path.clone(), tree.branch.clone()),
        None => {
            let (path, branch) = location(run)?;
            // Probe only through the original authorized directory descriptor.
            // A revoked grant cannot block settlement or authorize Git cleanup.
            let Ok(directory) = project(context, request).await else {
                return Ok(String::new());
            };
            if directory.subdirectory(&path, false).is_err() {
                return Ok(String::new());
            }
            (path, branch)
        }
    };
    // No Git inspection is safe here: authority may have been revoked and its
    // configured programs must not run during settlement. Keep the deterministic
    // location inspectable even if the crash preceded snapshot attachment.
    Ok(format!(" Checkout retained at {path} (branch {branch}) in the selected project; it was not replayed or removed during recovery."))
}

pub(super) async fn create(
    context: &RunContext<'_>,
    parent: &AdmittedRunRequest,
    parent_run: &str,
    owner: &str,
    agent: &str,
) -> anyhow::Result<WorkerWorktree> {
    // A bot's folder can be its copy, which this checkout does not know about yet.
    anyhow::ensure!(
        parent.bot_id.is_none(),
        "Isolated workers can't start from a bot yet."
    );
    // Git runs the checkout filters and fsmonitor named by the repository's own config.
    // Those are programs, so only full-access runs may create an isolated checkout.
    crate::policy::access::require_effect(
        crate::policy::access::captured(parent)?,
        crate::policy::access::Effect::HostCommand,
    )?;
    let (relative, branch) = location(owner)?;
    crate::runs::events::append_event(
        context.database,
        parent_run,
        &kanto_contracts::runs::AgentEvent::ChildRunProgress {
            run_id: owner.into(),
            agent_id: agent.into(),
            status: "preparing_checkout".into(),
            detail: serde_json::json!({"path":relative,"branch":branch}).to_string(),
        },
    )
    .await?;
    let directory = Arc::new(project(context, parent).await?);
    let parent_authority = authority(context, parent, parent_run, directory.clone());
    let database = context.database.clone();
    let lifecycle = context.handles.lifecycle.clone();
    let child = owner.to_owned();
    let authority: LiveAuthority = Arc::new(move || {
        let parent_authority = parent_authority.clone();
        let database = database.clone();
        let lifecycle = lifecycle.clone();
        let child = child.clone();
        Box::pin(async move {
            parent_authority().await?;
            crate::runs::cancellation::ensure_not_cancelled(&database, &child, &lifecycle).await
        })
    });
    let root = path(&directory)?;
    let base = git(
        context,
        &directory,
        parent
            .worktree
            .as_ref()
            .map_or(".", |tree| tree.path.as_str()),
        &["rev-parse", "--verify", "HEAD"],
        &authority,
    )
    .await?;
    authority().await?;
    directory.subdirectory(".kanto/worktrees", true)?;
    let target = root.join(&relative);
    let target = target
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Project path is not UTF-8."))?;
    let common = git(
        context,
        &directory,
        ".",
        &["rev-parse", "--git-common-dir"],
        &authority,
    )
    .await?;
    let common = root.join(common);
    // Exclude updates share the project directory lock with other file mutations.
    authority().await?;
    let lease = directory.mutation_lease()?;
    let relative_common = common.strip_prefix(&root).map_err(|_| anyhow::anyhow!("Git metadata is outside the authorized project. Select the repository root for worktree isolation."))?;
    let metadata = directory.subdirectory(
        relative_common
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Git metadata path is not UTF-8."))?,
        false,
    )?;
    let mut content = metadata.read_optional("info/exclude")?.unwrap_or_default();
    if !content.lines().any(|line| line == ".kanto/worktrees/") {
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(".kanto/worktrees/\n");
        metadata.write_locked("info/exclude", &content, crate::projects::ExpectedFile::Any)?;
    }
    drop(lease);
    // The base captured above is the commit the isolation check and the baseline use.
    git(
        context,
        &directory,
        ".",
        &["worktree", "add", "-b", &branch, target, &base],
        &authority,
    )
    .await
    .map_err(|error| {
        let message = format!(
            "Checkout may remain at {target} on branch {branch}; inspect it before retrying. {error:#}"
        );
        error.context(message)
    })?;
    Ok(WorkerWorktree {
        path: relative,
        branch,
        base,
        owner: owner.to_owned(),
    })
}

pub(super) async fn exists(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    tree: &WorkerWorktree,
) -> anyhow::Result<bool> {
    let directory = project(context, request).await?;
    match directory.subdirectory(&tree.path, false) {
        Ok(_) => Ok(true),
        Err(error)
            if error.downcast_ref::<rustix::io::Errno>() == Some(&rustix::io::Errno::NOENT) =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

pub(super) async fn finish(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    tree: &WorkerWorktree,
) -> anyhow::Result<String> {
    crate::policy::access::require_effect(
        crate::policy::access::captured(request)?,
        crate::policy::access::Effect::HostCommand,
    )?;
    let directory = Arc::new(project(context, request).await?);
    let authority: LiveAuthority = if request.worktree.as_ref() == Some(tree) {
        authority(context, request, &tree.owner, directory.clone())
    } else {
        // Failed child admission never created a run to authorize. Its parent
        // may still clean up under the original live tool effect, not a new grant.
        let tool = crate::tools::dispatch::current_effect_authority().ok_or_else(|| {
            anyhow::anyhow!("Worktree cleanup requires its original parent effect.")
        })?;
        let owner = context.run_owner();
        Arc::new(move || {
            let tool = tool.clone();
            let owner = owner.clone();
            Box::pin(async move {
                let _owner = owner;
                tool().await
            })
        })
    };
    // A stopped/revoked worker leaves its checkout for inspection. Cleanup must
    // not start fresh repository programs under the old authority.
    authority().await?;
    let checkout = directory.subdirectory(&tree.path, false)?;
    let target = path(&checkout)?;
    let changed = !git(
        context,
        &directory,
        &tree.path,
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignored",
        ],
        &authority,
    )
    .await?
    .is_empty()
        || git(
            context,
            &directory,
            &tree.path,
            &["rev-parse", "HEAD"],
            &authority,
        )
        .await?
            != tree.base;
    let busy = crate::storage::db::queries::runs::children::worktree_in_use(
        context.database,
        &tree.owner,
        &tree.path,
    )
    .await?;
    if changed || busy {
        return Ok(format!(
            "Worktree kept at {}\nBranch: {}",
            target.display(),
            tree.branch
        ));
    }
    git(
        context,
        &directory,
        ".",
        &[
            "worktree",
            "remove",
            target
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("Worktree path is not UTF-8."))?,
        ],
        &authority,
    )
    .await?;
    if let Err(error) = git(
        context,
        &directory,
        ".",
        &["branch", "-d", &tree.branch],
        &authority,
    )
    .await
    {
        return Ok(format!(
            "Worktree removed at {}. Branch {} cleanup failed: {error:#}",
            target.display(),
            tree.branch
        ));
    }
    Ok(String::new())
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
