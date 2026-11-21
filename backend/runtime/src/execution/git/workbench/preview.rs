//! Builds exact mutation previews and binds apply requests to their reviewed evidence.

use super::*;

pub async fn preview<A, F>(
    resources: &RuntimeResources,
    runtime: &str,
    principal: &Principal,
    request: GitPreviewRequest,
    authority: A,
) -> Result<GitPreview>
where
    A: Fn() -> F + Send + Sync + 'static,
    F: Future<Output = Result<()>> + Send,
{
    let mut bench =
        Workbench::open(resources, runtime, principal, request.scope, authority).await?;
    bench.standalone_write = true;
    let snapshot = bench.snapshot().await?;
    let mut preview = bench.preview(&snapshot, request.operation).await?;
    ensure!(
        bench.snapshot().await?.state == snapshot.state,
        "Git changed during preview. Review again."
    );
    // Mint once for a deliberately prepared intent, never in apply/retry.
    preview.request_id = uuid::Uuid::new_v4().to_string();
    ensure!(
        serde_json::to_vec(&preview)?.len() <= EVIDENCE_LIMIT,
        "Full Git preview exceeds its exact response bound."
    );
    Ok(preview)
}

impl<'a, A, F> Workbench<'a, A>
where
    A: Fn() -> F + Send + Sync + 'static,
    F: Future<Output = Result<()>> + Send,
{
    pub(super) fn require_no_attributes(&self, snapshot: &GitSnapshot) -> Result<()> {
        ensure!(
            !self.root.join(".git/info/attributes").exists(),
            "Repository attributes are not supported for branch switches and new worktrees."
        );
        let mut candidates = BTreeSet::from([".gitattributes".to_owned()]);
        for entry in &snapshot.working {
            let mut parent = std::path::Path::new(&entry.path).parent();
            while let Some(path) = parent.filter(|p| !p.as_os_str().is_empty()) {
                candidates.insert(
                    path.join(".gitattributes")
                        .to_str()
                        .context("Attribute path must be UTF-8")?
                        .to_owned(),
                );
                parent = path.parent();
            }
        }
        for path in candidates {
            ensure!(self.open_file(&path)?.is_none(), "Git attribute files are not supported for branch switches and new worktrees, even when they are ignored.");
        }
        Ok(())
    }
    /// Branch switches and worktrees run no executable repository hook.
    pub(super) fn require_reference_hooks_absent(&self) -> Result<()> {
        let hooks = self.root.join(".git/hooks");
        if !hooks.exists() {
            return Ok(());
        }
        for entry in std::fs::read_dir(hooks)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name
                .to_str()
                .context("Hook filenames must be UTF-8 in this guarded core.")?;
            if name.ends_with(".sample") || !entry.file_type()?.is_file() {
                continue;
            }
            let file = self
                .open_file(&format!(".git/hooks/{name}"))?
                .context("Hook changed during inspection.")?;
            ensure!(file.metadata()?.permissions().mode() & 0o111 == 0, "Executable repository hooks require an authorized helper workflow and are unsupported; no ref operation silently bypasses them.");
        }
        Ok(())
    }
    pub(super) async fn preview(
        &self,
        snapshot: &GitSnapshot,
        operation: GitOperation,
    ) -> Result<GitPreview> {
        self.require_standalone_mutation().await?;
        ensure!(
            !self.root.join(".git/worktrees").exists(),
            "Mutations with linked worktrees require a common-directory lease and are unsupported."
        );
        self.require_no_attributes(snapshot)?;
        ensure!(snapshot.active_operations.is_empty() && snapshot.index.iter().all(|e| e.stage == 0), "Finish the active Git operation/conflicts through a supported client first; no auto-resolution.");
        ensure!(
            snapshot.working.iter().all(|e| e.unavailable.is_none()),
            "Exact saved-file state is unavailable; mutation is disabled, not silently guessed."
        );
        let summary = match &operation {
            GitOperation::SwitchBranch { branch, object_id } => {
                self.require_reference_hooks_absent()?;
                let reference = branch_ref(branch)?;
                ensure!(
                    snapshot.head_ref.as_deref() != Some(reference.as_str()),
                    "Already on {branch}; nothing to switch."
                );
                let entry = snapshot
                    .refs
                    .iter()
                    .find(|r| r.name == reference)
                    .context("Branch does not exist; refresh the branch list.")?;
                ensure!(
                    entry.object_id == *object_id,
                    "Branch moved since it was shown; refresh the branch list."
                );
                format!(
                    "Switch the checked-out branch from {} to {branch}; Git refuses if local changes would be overwritten",
                    snapshot.head_ref.as_deref().unwrap_or("a detached HEAD")
                )
            }
            GitOperation::AddWorktree { branch, commit } => {
                self.require_reference_hooks_absent()?;
                let reference = branch_ref(branch)?;
                ensure!(
                    !snapshot.refs.iter().any(|r| r.name == reference),
                    "A branch named {branch} already exists."
                );
                self.commit(commit).await?;
                let path = worktree_path(branch);
                ensure!(
                    self.directory.subdirectory(&path, false).is_err(),
                    "{path} already exists."
                );
                format!("Add worktree {path} on new branch {branch}")
            }
        };
        let mut preview = GitPreview {
            request_id: String::new(),
            scope: self.scope.clone(),
            operation,
            expected_state: snapshot.state.clone(),
            summary,
            requires_confirmation: false,
            confirmation: String::new(),
            notices: vec!["Git operates only on saved disk/index bytes. Unsaved editor buffers/Undo are separate and must be retained.".into(), "No hooks, signing, clean filters or network operations. External host processes are not confined by the cooperative project lease.".into()],
        };
        // expected_state is an opaque operation-preview binding, NOT the broad
        // snapshot.state used by layered queries. Existing clients echo it for
        // every apply, independently of explicit consequential confirmation.
        preview.expected_state = preview_binding(&snapshot.state, &preview)?;
        preview.confirmation = hash(&serde_json::to_vec(&(
            "kanto-git-confirm-v1",
            &preview.expected_state,
        ))?);
        ensure!(
            serde_json::to_vec(&preview)?.len() <= EVIDENCE_LIMIT,
            "Full Git preview exceeds its exact response bound."
        );
        Ok(preview)
    }
}

pub(super) fn preview_binding(state: &str, preview: &GitPreview) -> Result<String> {
    let mut evidence = preview.clone();
    evidence.expected_state = state.into();
    evidence.request_id.clear();
    evidence.confirmation.clear();
    Ok(hash(&serde_json::to_vec(&(
        "kanto-git-preview-v1",
        evidence,
    ))?))
}
pub(super) fn require_preview(request: &GitApplyRequest, preview: &GitPreview) -> Result<()> {
    ensure!(
        request.scope == preview.scope
            && request.operation == preview.operation
            && request.expected_state == preview.expected_state,
        "Git preview evidence is stale or changed. No operation started; review again."
    );
    if preview.requires_confirmation {
        ensure!(
            request.confirmation.as_deref() == Some(preview.confirmation.as_str()),
            "Confirm the exact consequential Git preview before applying."
        );
    }
    Ok(())
}
