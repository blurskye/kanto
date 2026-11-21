//! Typed Git calls through the selected transport. Backend owns all Git decisions.
use crate::connection::{ClientError, ClientSession, Reply};
use kanto_contracts::projects::git::*;
use std::{future::Future, sync::Arc};
mod operations;

pub trait GitConnection {
    fn git_query(
        &self,
        request: GitQueryRequest,
    ) -> impl Future<Output = Result<GitQueryResult, ClientError>>;
    fn git_preview(
        &self,
        request: GitPreviewRequest,
    ) -> impl Future<Output = Result<GitPreview, ClientError>>;
    fn git_apply(
        &self,
        request: GitApplyRequest,
    ) -> impl Future<Output = Result<GitApplyResult, ClientError>>;
}

/// Create a fresh selection when navigating chat/checkout, including A → B → A.
/// Clone to capture an operation; never recreate it just because a request rerenders.
#[derive(Clone)]
pub struct GitSelection {
    chat_id: Option<i64>,
    epoch: Arc<()>,
}
impl GitSelection {
    pub fn new(chat_id: Option<i64>) -> Self {
        Self {
            chat_id,
            epoch: Arc::new(()),
        }
    }
    pub fn chat_id(&self) -> Option<i64> {
        self.chat_id
    }
}
pub struct GitReply<T> {
    selection: GitSelection,
    reply: Reply<T>,
}
impl<T> GitReply<T> {
    pub fn into_current<C>(
        self,
        current: &ClientSession<C>,
        selection: &GitSelection,
    ) -> Result<T, ClientError> {
        if self.selection.chat_id != selection.chat_id
            || !Arc::ptr_eq(&self.selection.epoch, &selection.epoch)
        {
            return Err(ClientError::StaleContext);
        }
        self.reply.into_current(current)
    }
}
impl<C: GitConnection> ClientSession<C> {
    pub fn git_scope(&self, chat_id: Option<i64>) -> Result<GitScope, ClientError> {
        let context = self.context();
        if context.runtime_id.is_empty() || chat_id.is_some_and(|id| id <= 0) {
            return Err(ClientError::InvalidRequest);
        }
        Ok(GitScope {
            runtime_id: context.runtime_id.clone(),
            project_directory_id: context
                .project_directory_id
                .clone()
                .ok_or(ClientError::InvalidRequest)?,
            chat_id,
        })
    }
    pub async fn query_git(
        &self,
        selection: &GitSelection,
        query: GitQuery,
        expected_state: Option<String>,
    ) -> GitReply<GitQueryResult> {
        let chat_id = selection.chat_id;
        let result = async {
            let scope = self.git_scope(chat_id)?;
            if query == GitQuery::Context && expected_state.is_some() {
                return Err(ClientError::InvalidRequest);
            }
            if let GitQuery::Operations(query) = &query {
                if expected_state.is_some() || !operations::valid_query(query) {
                    return Err(ClientError::InvalidRequest);
                }
            }
            if let GitQuery::Graph { cursor, limit } = &query {
                if expected_state.is_some()
                    || !(1..=100).contains(limit)
                    || cursor
                        .as_ref()
                        .is_some_and(|c| c.skip > 100_000 || !history_guard_valid(&c.guard))
                {
                    return Err(ClientError::InvalidRequest);
                }
            }
            let result = self
                .connection()
                .git_query(GitQueryRequest {
                    scope: scope.clone(),
                    query: query.clone(),
                    expected_state,
                })
                .await?;
            validate_query_reply(&scope, &query, &result)?;
            if let GitQueryResult::Operations(result) = &result {
                if !operations::principal_matches(&self.context().principal_id, result) {
                    return Err(ClientError::InvalidResponse);
                }
            }
            Ok(result)
        }
        .await;
        GitReply {
            selection: selection.clone(),
            reply: self.reply(result),
        }
    }
    pub async fn preview_git(
        &self,
        selection: &GitSelection,
        operation: GitOperation,
    ) -> GitReply<GitPreview> {
        let chat_id = selection.chat_id;
        let result = async {
            let scope = self.git_scope(chat_id)?;
            let preview = self
                .connection()
                .git_preview(GitPreviewRequest {
                    scope: scope.clone(),
                    operation: operation.clone(),
                })
                .await?;
            if preview.scope != scope
                || preview.operation != operation
                || !operations::valid_id(&preview.request_id)
            {
                return Err(ClientError::InvalidResponse);
            }
            Ok(preview)
        }
        .await;
        GitReply {
            selection: selection.clone(),
            reply: self.reply(result),
        }
    }
    /// Does not retry uncertain acknowledgements and never saves editor content.
    pub async fn apply_git(
        &self,
        selection: &GitSelection,
        preview: GitPreview,
        confirmed: bool,
    ) -> GitReply<GitApplyResult> {
        let chat_id = selection.chat_id;
        let result = async {
            let scope = self.git_scope(chat_id)?;
            if scope != preview.scope {
                return Err(ClientError::StaleContext);
            }
            if !operations::valid_id(&preview.request_id) {
                return Err(ClientError::InvalidRequest);
            }
            let expected = preview.expected_state.clone();
            let request_id = preview.request_id.clone();
            let operation = preview.operation.clone();
            let result = self
                .connection()
                .git_apply(GitApplyRequest {
                    request_id: request_id.clone(),
                    scope: scope.clone(),
                    operation: preview.operation,
                    expected_state: preview.expected_state,
                    confirmation: confirmed.then_some(preview.confirmation),
                })
                .await?;
            if let GitApplyResult::Applied {
                previous_state,
                snapshot,
            } = &result
            {
                if previous_state != &expected || snapshot.scope != scope {
                    return Err(ClientError::InvalidResponse);
                }
            }
            if let GitApplyResult::Recorded { operation: record } = &result {
                if !operations::valid_record(&scope, record)
                    || record.request_id != request_id
                    || record.operation != operation
                    || record.preview_fingerprint != expected
                    || record.principal_id != self.context().principal_id
                {
                    return Err(ClientError::InvalidResponse);
                }
            }
            Ok(result)
        }
        .await;
        GitReply {
            selection: selection.clone(),
            reply: self.reply(result),
        }
    }
}

fn history_guard_valid(guard: &GitHistoryGuard) -> bool {
    guard.state.len() == 64
        && guard
            .state
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn validate_query_reply(
    scope: &GitScope,
    query: &GitQuery,
    result: &GitQueryResult,
) -> Result<(), ClientError> {
    let valid = match (query, result) {
        (GitQuery::Context, GitQueryResult::Context(view)) => context::valid_reply(scope, view),
        (GitQuery::Context, GitQueryResult::NoRepository { scope: returned }) => returned == scope,
        (GitQuery::Snapshot, GitQueryResult::Snapshot(snapshot)) => &snapshot.scope == scope,
        (GitQuery::Worktrees, GitQueryResult::Worktrees(worktrees)) => {
            worktrees.first().is_some_and(|worktree| worktree.main)
                && worktrees.iter().skip(1).all(|worktree| !worktree.main)
        }
        (GitQuery::Operations(query), GitQueryResult::Operations(result)) => {
            operations::valid_reply(scope, query, result)
        }
        (GitQuery::Graph { cursor, limit }, GitQueryResult::Graph(page)) => {
            let skip = cursor.as_ref().map_or(0, |c| c.skip);
            &page.scope == scope
                && history_guard_valid(&page.guard)
                && page.commits.len() <= usize::from(*limit)
                && cursor.as_ref().is_none_or(|c| c.guard == page.guard)
                && page.next_cursor.as_ref().is_none_or(|c| {
                    c.guard == page.guard
                        && c.skip <= 100_000
                        && !page.commits.is_empty()
                        && Some(c.skip) == skip.checked_add(page.commits.len() as u32)
                })
        }
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(ClientError::InvalidResponse)
    }
}

mod context;

#[cfg(test)]
mod graph_tests;

#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
mod transport {
    use super::*;
    use crate::service::{ServiceConnection, Transport};
    use serde_json::json;
    impl<T: Transport> GitConnection for ServiceConnection<T> {
        async fn git_query(&self, request: GitQueryRequest) -> Result<GitQueryResult, ClientError> {
            self.json("/api/projects/git/query", json!({"request":request}))
                .await
        }
        async fn git_preview(&self, request: GitPreviewRequest) -> Result<GitPreview, ClientError> {
            self.json("/api/projects/git/preview", json!({"request":request}))
                .await
        }
        async fn git_apply(&self, request: GitApplyRequest) -> Result<GitApplyResult, ClientError> {
            self.json("/api/projects/git/apply", json!({"request":request}))
                .await
        }
    }
}

#[cfg(all(
    test,
    any(
        feature = "native-client",
        feature = "browser-client",
        feature = "iroh-client",
        feature = "in-process-client"
    )
))]
mod contract_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_chat_and_session_acknowledgements_are_not_current() {
        fn session() -> ClientSession<()> {
            ClientSession::new(
                (),
                crate::connection::ResourceContext {
                    runtime_id: "machine".into(),
                    principal_id: "owner".into(),
                    project_directory_id: Some("project".into()),
                },
            )
        }
        let a = session();
        let selected = GitSelection::new(Some(1));
        let late = GitReply {
            selection: selected.clone(),
            reply: a.reply(Ok("applied")),
        };
        assert_eq!(
            late.into_current(&a, &GitSelection::new(Some(2))),
            Err(ClientError::StaleContext)
        );
        let late = GitReply {
            selection: selected.clone(),
            reply: a.reply(Ok("applied")),
        };
        assert_eq!(
            late.into_current(&a, &GitSelection::new(Some(1))),
            Err(ClientError::StaleContext)
        );
        let late = GitReply {
            selection: selected.clone(),
            reply: a.reply(Ok("applied")),
        };
        assert_eq!(
            late.into_current(&session(), &selected),
            Err(ClientError::StaleContext)
        );
    }
}
