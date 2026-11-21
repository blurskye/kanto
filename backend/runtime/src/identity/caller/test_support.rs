//! Disposable fixtures only. Uses real stored users/sessions/resources; never
//! constructs a synthetic Principal, grants, custody or alternate lifecycle.
use super::AuthenticatedCaller;
use crate::resources::RuntimeResources;

pub async fn caller(
    resources: &RuntimeResources,
    principal: &str,
) -> anyhow::Result<AuthenticatedCaller> {
    let session = resources
        .store
        .identity()
        .issue_session(principal, i64::try_from(crate::storage::unix_timestamp()?)?)
        .await?;
    AuthenticatedCaller::from_session(resources.clone(), session.token).await
}
