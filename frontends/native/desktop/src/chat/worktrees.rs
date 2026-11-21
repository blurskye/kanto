//! The chat's worktree: the main checkout runs in the project folder; a linked worktree inside
//! the project keeps the chat's edits on their own branch. The choice is sent with each run and
//! saved there. The strip under the composer names the branch once it is known.
use super::*;
use kanto_client::projects::git::GitConnection;
use kanto_contracts::projects::git::{
    context::GitHeadState, GitApplyRequest, GitApplyResult, GitOperation, GitOperationState,
    GitPreviewRequest, GitQuery, GitQueryRequest, GitQueryResult, GitScope,
};

impl ChatView {
    fn git_scope(&self) -> Option<GitScope> {
        Some(GitScope {
            runtime_id: self.session.runtime_id.clone(),
            project_directory_id: self.project_folder.as_ref()?.0.clone(),
            chat_id: None,
        })
    }

    /// Lists the linked worktrees inside the project folder. Others are outside what the chat
    /// may touch, so they are not offered.
    pub(super) fn load_worktrees(&mut self, cx: &mut Context<Self>) {
        let (Some(scope), Some((_, root))) = (self.git_scope(), self.project_folder.clone()) else {
            return;
        };
        let connection = self.session.connection.clone();
        net::run(
            cx,
            async move {
                let result = connection
                    .git_query(GitQueryRequest {
                        scope,
                        query: GitQuery::Worktrees,
                        expected_state: None,
                    })
                    .await
                    .map_err(|error| error.to_string())?;
                let GitQueryResult::Worktrees(trees) = result else {
                    return Err("Couldn't list worktrees.".to_owned());
                };
                let prefix = format!("{}/", root.trim_end_matches('/'));
                Ok(trees
                    .into_iter()
                    .filter(|tree| !tree.main)
                    .filter_map(|tree| {
                        Some(Choice {
                            id: tree.path.strip_prefix(&prefix)?.to_owned(),
                            label: tree.branch.map_or_else(
                                || "Detached".to_owned(),
                                |branch| branch_name(&branch),
                            ),
                        })
                    })
                    .collect::<Vec<_>>())
            },
            |chat, result, cx| {
                match result {
                    Ok(trees) => chat.worktrees = Some(trees),
                    Err(message) => chat.show_notice(message, cx),
                }
                chat.sync_composer(cx);
            },
        );
    }

    pub(super) fn select_worktree(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        self.worktree = path;
        self.load_branch(cx);
        self.sync_composer(cx);
    }

    /// The branch the chat works on: the worktree's own branch, or the project folder's HEAD.
    /// It is kept with the folder and worktree it was read for, so a stale answer names nothing.
    pub(super) fn load_branch(&mut self, cx: &mut Context<Self>) {
        let (Some(scope), Some((folder, root))) = (self.git_scope(), self.project_folder.clone())
        else {
            return;
        };
        let worktree = self.worktree.clone();
        let connection = self.session.connection.clone();
        let epoch = self.epoch;
        let key = (folder, worktree.clone());
        net::run(
            cx,
            async move {
                let query = if worktree.is_some() {
                    GitQuery::Worktrees
                } else {
                    GitQuery::Context
                };
                let result = connection
                    .git_query(GitQueryRequest {
                        scope,
                        query,
                        expected_state: None,
                    })
                    .await
                    .map_err(|error| error.to_string())?;
                Ok::<_, String>(match (result, worktree) {
                    (GitQueryResult::Context(context), None) => match context.head {
                        GitHeadState::Attached { reference, .. }
                        | GitHeadState::Unborn { reference } => Some(branch_name(&reference)),
                        GitHeadState::Detached { object_id } => Some(format!(
                            "detached {}",
                            object_id.get(..7).unwrap_or(&object_id)
                        )),
                        GitHeadState::Unavailable => None,
                    },
                    (GitQueryResult::Worktrees(trees), Some(path)) => {
                        let full = format!("{}/{path}", root.trim_end_matches('/'));
                        trees
                            .into_iter()
                            .find(|tree| tree.path == full)
                            .and_then(|tree| tree.branch)
                            .map(|branch| branch_name(&branch))
                    }
                    _ => None,
                })
            },
            move |chat, result, cx| {
                if chat.epoch != epoch {
                    return;
                }
                // A failed read leaves the chip out rather than guessing; the chat still works.
                chat.branch = result.ok().flatten().map(|branch| (key, branch));
                chat.sync_composer(cx);
            },
        );
    }

    /// The branch the strip may name now: only one read for this folder and worktree.
    pub(super) fn known_branch(&self) -> Option<String> {
        let ((folder, worktree), branch) = self.branch.as_ref()?;
        (self.project_folder.as_ref().map(|(id, _)| id) == Some(folder)
            && *worktree == self.worktree)
            .then(|| branch.clone())
    }

    /// Adds `.kanto/worktrees/<branch>` on a new branch from the project's HEAD and picks it.
    pub(super) fn new_worktree(&mut self, branch: String, cx: &mut Context<Self>) {
        let Some(scope) = self.git_scope() else {
            return;
        };
        let connection = self.session.connection.clone();
        let epoch = self.epoch;
        let path = format!(".kanto/worktrees/{}", branch.replace('/', "-"));
        net::run(
            cx,
            async move {
                let context = connection
                    .git_query(GitQueryRequest {
                        scope: scope.clone(),
                        query: GitQuery::Context,
                        expected_state: None,
                    })
                    .await
                    .map_err(|error| error.to_string())?;
                let GitQueryResult::Context(context) = context else {
                    return Err("Couldn't read the project's Git state.".to_owned());
                };
                let commit = match context.head {
                    GitHeadState::Attached { object_id, .. }
                    | GitHeadState::Detached { object_id } => object_id,
                    _ => {
                        return Err("The project has no commit to start a worktree from.".to_owned())
                    }
                };
                let preview = connection
                    .git_preview(GitPreviewRequest {
                        scope,
                        operation: GitOperation::AddWorktree { branch, commit },
                    })
                    .await
                    .map_err(|error| error.to_string())?;
                let result = connection
                    .git_apply(GitApplyRequest {
                        request_id: preview.request_id,
                        scope: preview.scope,
                        operation: preview.operation,
                        expected_state: preview.expected_state,
                        confirmation: None,
                    })
                    .await
                    .map_err(|error| error.to_string())?;
                match result {
                    GitApplyResult::Applied { .. } => Ok(()),
                    GitApplyResult::Recorded { operation }
                        if operation.state == GitOperationState::Succeeded =>
                    {
                        Ok(())
                    }
                    GitApplyResult::Recorded { operation } => Err(operation.message),
                    GitApplyResult::Uncertain { message } => Err(message),
                }
            },
            move |chat, result, cx| {
                if chat.epoch != epoch {
                    return;
                }
                match result {
                    Ok(()) => {
                        chat.worktree = Some(path);
                        chat.load_worktrees(cx);
                        chat.load_branch(cx);
                    }
                    Err(message) => chat.show_notice(message, cx),
                }
                chat.sync_composer(cx);
            },
        );
    }
}

/// A branch reference without its `refs/heads/` prefix.
fn branch_name(reference: &str) -> String {
    reference
        .strip_prefix("refs/heads/")
        .unwrap_or(reference)
        .to_owned()
}
