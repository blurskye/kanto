//! The run list across chats for a time window. It reads stored runs only and never
//! starts or changes one.
use crate::identity::Principal;
use crate::storage::db::{queries::runs::history, Database};
use kanto_contracts::runs::history::{RunListRequest, RunPage};

#[derive(Debug)]
pub enum Failure {
    Invalid(&'static str),
    Forbidden,
    Unavailable,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Invalid(reason) => reason,
            Self::Forbidden => "Run access is not authorized.",
            Self::Unavailable => "Runs are unavailable.",
        })
    }
}

impl std::error::Error for Failure {}

/// Newest-first runs this administrator may see that overlap the window. `next_before`
/// continues the same window; it is `None` once the oldest run has been returned.
pub async fn list(
    database: &Database,
    principal: &Principal,
    request: RunListRequest,
) -> Result<RunPage, Failure> {
    if let Some(reason) = request.invalid() {
        return Err(Failure::Invalid(reason));
    }
    if !principal.is_admin() {
        return Err(Failure::Forbidden);
    }
    let (runs, more) = history::page(
        database,
        principal.user_id(),
        request.from,
        request.to,
        request.before,
        i64::from(request.limit),
    )
    .await
    .map_err(|_| Failure::Unavailable)?;
    let next_before = runs.last().filter(|_| more).map(|run| run.created_at);
    Ok(RunPage { runs, next_before })
}
