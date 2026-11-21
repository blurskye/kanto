//! Applies the reviewed branch switch and linked worktree creation.

use super::*;

pub async fn apply<A, F>(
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
    operations::apply(resources, runtime, principal, request, authority).await
}

impl<'a, A, F> Workbench<'a, A>
where
    A: Fn() -> F + Send + Sync + 'static,
    F: Future<Output = Result<()>> + Send,
{
    pub(super) async fn effect(&self, preview: &GitPreview) -> Result<()> {
        self.require_standalone_mutation().await?;
        match &preview.operation {
            GitOperation::AddWorktree { branch, commit } => {
                self.require_reference_hooks_absent()?;
                let path = worktree_path(branch);
                // Keep chat worktrees out of the main checkout's changes.
                let exclude = self.common_dir().join("info/exclude");
                let exclude = quote(exclude.to_str().context("Git directory must be UTF-8")?);
                let add = self.invocation(&[
                    "worktree".into(),
                    "add".into(),
                    "-b".into(),
                    branch.clone(),
                    self.root
                        .join(&path)
                        .to_str()
                        .context("Project path must be UTF-8")?
                        .into(),
                    commit.clone(),
                ])?;
                let result = self.command_observed(format!(
                    "mkdir -p \"$(dirname {exclude})\" && {{ grep -qxF '.kanto/worktrees/' {exclude} 2>/dev/null || printf '%s\\n' '.kanto/worktrees/' >> {exclude}; }} && {add}"
                ), None).await?;
                super::operations::checked_command(result)?;
            }
            GitOperation::SwitchBranch { branch, object_id } => {
                self.require_reference_hooks_absent()?;
                let target = self.invocation(&[
                    "rev-parse".into(),
                    "--verify".into(),
                    format!("refs/heads/{branch}"),
                ])?;
                let switch = self.invocation(&[
                    "switch".into(),
                    "--no-guess".into(),
                    "--no-overwrite-ignore".into(),
                    branch.clone(),
                ])?;
                // This check runs after supervisor preflight, in the same shell as the effect.
                let result = self.command_observed(format!(
                    "if test \"$({target})\" != {}; then printf '%s\\n' 'Branch tip changed since preview; refresh before switching.' >&2; exit 1; fi; {switch}",
                    quote(object_id),
                ), None).await?;
                // Git refuses before it moves HEAD or writes a file, so its message is a known
                // outcome. Any other failure stays unknown, as it is for every other operation.
                if result.outcome.status == kanto_contracts::tools::project::CommandStatus::Exited
                    && result.outcome.cleanup_confirmed
                    && result.outcome.exit_code.is_some_and(|code| code != 0)
                    && !result.outcome.output_lossy
                    && !result.outcome.output_truncated
                {
                    return Err(super::operations::observed_outcome(
                        GitOperationState::Failed,
                        format!("Git did not switch to {branch}: {}", result.stderr.trim()),
                    ));
                }
                super::operations::checked_command(result)?;
                let head = self.fixed(&["rev-parse", "--verify", "HEAD"]).await?;
                let reference = self
                    .fixed(&["rev-parse", "--verify", &format!("refs/heads/{branch}")])
                    .await?;
                if head.trim() != object_id || reference.trim() != object_id {
                    return Err(super::operations::observed_outcome(
                        GitOperationState::Failed,
                        "Branch tip changed while switching; inspect HEAD and refresh before retrying.",
                    ));
                }
            }
        }
        Ok(())
    }
}
