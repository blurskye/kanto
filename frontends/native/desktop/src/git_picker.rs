//! The branch and worktree list under the editor's status bar. A pick checks that branch out in
//! the editor's folder. Git decides whether the checkout can happen: a checkout that would
//! overwrite local changes is refused, and Git's own message is shown here.

use crate::{
    dropdown, icons, net,
    theme::{px, Theme, TEXT_SMALL},
};
use gpui::{div, prelude::*, ClickEvent, Context, EventEmitter, Window};
use kanto_client::{native::NativeConnection, projects::git::GitConnection};
use kanto_contracts::projects::git::{
    GitApplyRequest, GitApplyResult, GitHistoryPage, GitOperation, GitOperationState,
    GitPreviewRequest, GitQuery, GitQueryRequest, GitQueryResult, GitRef, GitScope, GitWorktree,
};

/// Told to the owner after a checkout succeeds, so it can show the new branch.
pub enum GitPickerEvent {
    Switched,
}

/// The local branches and the worktrees of one project's repository.
pub struct GitPicker {
    connection: NativeConnection,
    scope: GitScope,
    /// The local branches, or `None` until a load succeeds.
    branches: Option<Vec<GitRef>>,
    /// The short name of the branch checked out in the folder, if it is on one.
    current: Option<String>,
    /// The worktrees, the main one first.
    worktrees: Option<Vec<GitWorktree>>,
    /// The last failure in plain words, or Git's refusal of a checkout.
    message: Option<String>,
    /// A checkout is running.
    busy: bool,
}

impl EventEmitter<GitPickerEvent> for GitPicker {}

impl GitPicker {
    pub fn new(connection: NativeConnection, scope: GitScope) -> Self {
        Self {
            connection,
            scope,
            branches: None,
            current: None,
            worktrees: None,
            message: None,
            busy: false,
        }
    }

    /// Reads the branches, the checked-out branch and the worktrees.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        let connection = self.connection.clone();
        let scope = self.scope.clone();
        net::run(
            cx,
            async move {
                let graph = connection
                    .git_query(GitQueryRequest {
                        scope: scope.clone(),
                        query: GitQuery::Graph {
                            cursor: None,
                            limit: 1,
                        },
                        expected_state: None,
                    })
                    .await
                    .map_err(|error| error.to_string())?;
                let worktrees = connection
                    .git_query(GitQueryRequest {
                        scope,
                        query: GitQuery::Worktrees,
                        expected_state: None,
                    })
                    .await
                    .map_err(|error| error.to_string())?;
                match (graph, worktrees) {
                    (GitQueryResult::Graph(graph), GitQueryResult::Worktrees(worktrees)) => {
                        Ok((graph, worktrees))
                    }
                    _ => Err("Git answered with something unexpected.".to_owned()),
                }
            },
            |picker, result, cx| {
                match result {
                    Ok((graph, worktrees)) => picker.show(graph, worktrees),
                    Err(message) => picker.message = Some(message),
                }
                cx.notify();
            },
        );
    }

    fn show(&mut self, graph: GitHistoryPage, worktrees: Vec<GitWorktree>) {
        self.current = graph
            .head_ref
            .as_deref()
            .and_then(|name| name.strip_prefix("refs/heads/"))
            .map(str::to_owned);
        self.branches = Some(
            graph
                .refs
                .into_iter()
                .filter(|reference| reference.name.starts_with("refs/heads/"))
                .collect(),
        );
        self.worktrees = Some(worktrees);
        self.message = None;
    }

    /// Checks the branch out in the editor's folder. Git's refusal stays in the list as its message.
    fn checkout(&mut self, branch: String, object_id: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.message = None;
        cx.notify();
        let connection = self.connection.clone();
        let scope = self.scope.clone();
        let operation = GitOperation::SwitchBranch { branch, object_id };
        net::run(
            cx,
            async move {
                let preview = connection
                    .git_preview(GitPreviewRequest { scope, operation })
                    .await
                    .map_err(|error| error.to_string())?;
                connection
                    .git_apply(GitApplyRequest {
                        request_id: preview.request_id,
                        scope: preview.scope,
                        operation: preview.operation,
                        expected_state: preview.expected_state,
                        confirmation: None,
                    })
                    .await
                    .map_err(|error| error.to_string())
            },
            |picker, result, cx| {
                picker.busy = false;
                match result {
                    Ok(GitApplyResult::Applied { .. }) => {
                        cx.emit(GitPickerEvent::Switched);
                        picker.load(cx);
                    }
                    Ok(GitApplyResult::Recorded { operation }) => {
                        if operation.state == GitOperationState::Succeeded {
                            cx.emit(GitPickerEvent::Switched);
                            picker.load(cx);
                        } else {
                            picker.message = Some(operation.message);
                        }
                    }
                    Ok(GitApplyResult::Uncertain { message }) | Err(message) => {
                        picker.message = Some(message);
                    }
                }
                cx.notify();
            },
        );
    }
}

impl Render for GitPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let mut list = div().flex_none().flex().flex_col();
        if let Some(worktrees) = &self.worktrees {
            list = list.child(dropdown::section("Worktrees", theme));
            for worktree in worktrees {
                let name = if worktree.main {
                    "Main checkout".to_owned()
                } else {
                    folder_name(&worktree.path).to_owned()
                };
                let branch = worktree.branch.as_deref().map(local_branch_name);
                let here = branch.is_some() && branch == self.current.as_deref();
                let branch = branch.unwrap_or("detached").to_owned();
                list = list.child(
                    dropdown::item(theme)
                        .child(dropdown::row_icon(icons::FORK, theme))
                        .child(dropdown::label(name, Some(branch.into()), theme))
                        .when(here, |row| row.child(dropdown::row_check(theme))),
                );
            }
        }
        match &self.branches {
            None => {}
            Some(branches) => {
                list = list.child(dropdown::section("Branches", theme));
                if branches.is_empty() {
                    list = list.child(
                        dropdown::item(theme)
                            .text_color(theme.muted)
                            .child("No local branches"),
                    );
                }
                for (index, reference) in branches.iter().enumerate() {
                    let name = local_branch_name(&reference.name).to_owned();
                    let current = self.current.as_deref() == Some(name.as_str());
                    let label = dropdown::label(name.clone(), None, theme);
                    if current || self.busy {
                        list = list.child(
                            dropdown::item(theme)
                                .child(dropdown::row_icon(icons::BRANCH, theme))
                                .child(label)
                                .when(current, |row| row.child(dropdown::row_check(theme))),
                        );
                    } else {
                        let object_id = reference.object_id.clone();
                        list = list.child(
                            dropdown::row(("git-branch", index), theme)
                                .child(dropdown::row_icon(icons::BRANCH, theme))
                                .child(label)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.checkout(name.clone(), object_id.clone(), cx);
                                })),
                        );
                    }
                }
            }
        }
        let linked = self
            .worktrees
            .iter()
            .flatten()
            .any(|worktree| !worktree.main);
        let notes = [
            self.busy
                .then(|| ("Switching branch…".to_owned(), theme.muted)),
            self.message.clone().map(|message| (message, theme.danger)),
            linked.then(|| {
                (
                    "Switching is off while this project has linked worktrees.".to_owned(),
                    theme.muted,
                )
            }),
        ];
        let mut notes = notes.into_iter().flatten().peekable();
        if notes.peek().is_some() {
            list = list.child(dropdown::separator(theme));
        }
        for (note, color) in notes {
            list = list.child(
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(TEXT_SMALL))
                    .text_color(color)
                    .child(note),
            );
        }
        list
    }
}

/// The last folder of a worktree's path, which names it in the list.
fn folder_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
}

fn local_branch_name(reference: &str) -> &str {
    reference.strip_prefix("refs/heads/").unwrap_or(reference)
}

#[cfg(test)]
mod tests {
    use super::{folder_name, local_branch_name};

    #[test]
    fn branch_names_strip_exactly_one_namespace() {
        assert_eq!(local_branch_name("refs/heads/topic"), "topic");
        assert_eq!(
            local_branch_name("refs/heads/refs/heads/topic"),
            "refs/heads/topic"
        );
    }

    #[test]
    fn a_worktree_is_named_by_its_last_folder() {
        assert_eq!(folder_name("/home/me/repo-topic"), "repo-topic");
        assert_eq!(folder_name("/home/me/repo-topic/"), "repo-topic");
        assert_eq!(folder_name("C:\\work\\repo"), "repo");
        assert_eq!(folder_name("/"), "/");
    }
}
