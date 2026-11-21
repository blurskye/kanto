//! Fixed protected-write routes over the existing authenticated selected transport.
use crate::connection::ClientError;
use kanto_contracts::secrets::*;
use std::future::Future;

pub trait SecretsConnection {
    fn list_secrets(
        &self,
        project_id: Option<String>,
        after: Option<String>,
    ) -> impl Future<Output = Result<SecretList, ClientError>>;
    fn save_secret(
        &self,
        request: SaveSecretRequest,
    ) -> impl Future<Output = Result<SecretView, ClientError>>;
    fn revoke_secret(
        &self,
        request: ChangeSecretRequest,
    ) -> impl Future<Output = Result<SecretView, ClientError>>;
    fn delete_secret(
        &self,
        request: ChangeSecretRequest,
    ) -> impl Future<Output = Result<SecretView, ClientError>>;
    fn secret_audit(
        &self,
        id: String,
        before: Option<i64>,
    ) -> impl Future<Output = Result<SecretAuditPage, ClientError>>;
}
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: crate::service::Transport> SecretsConnection for crate::service::ServiceConnection<T> {
    async fn list_secrets(
        &self,
        project_id: Option<String>,
        after: Option<String>,
    ) -> Result<SecretList, ClientError> {
        let page: SecretList = self
            .json(
                "/api/settings/secrets/list",
                serde_json::json!({"project_id":project_id,"after":after}),
            )
            .await?;
        let mut last = after.as_deref().unwrap_or("");
        if page.items.len() > 100 {
            return Err(ClientError::InvalidResponse);
        }
        for row in &page.items {
            validate_view(row)?;
            if row.definition.project_id != project_id || row.reference.id.as_str() <= last {
                return Err(ClientError::InvalidResponse);
            }
            last = &row.reference.id;
        }
        if page
            .next_after
            .as_deref()
            .is_some_and(|v| v != last || page.items.len() != 100)
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(page)
    }
    async fn save_secret(&self, request: SaveSecretRequest) -> Result<SecretView, ClientError> {
        let expected = request
            .expected_revision
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(ClientError::InvalidRequest)?;
        let id = request.id.clone();
        let definition = request.definition.clone();
        let body = serde_json::json!({"request":request});
        drop(request); // input stays in protected request memory, never a view/cache
        let view: SecretView = self.json("/api/settings/secrets/save", body).await?;
        validate_view(&view)?;
        if view.reference.id != id
            || view.reference.revision != expected
            || view.definition != definition
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(view)
    }
    async fn revoke_secret(&self, request: ChangeSecretRequest) -> Result<SecretView, ClientError> {
        retire(self, "/api/settings/secrets/revoke", request).await
    }
    async fn delete_secret(&self, request: ChangeSecretRequest) -> Result<SecretView, ClientError> {
        retire(self, "/api/settings/secrets/delete", request).await
    }
    async fn secret_audit(
        &self,
        id: String,
        before: Option<i64>,
    ) -> Result<SecretAuditPage, ClientError> {
        let page: SecretAuditPage = self
            .json(
                "/api/settings/secrets/audit",
                serde_json::json!({"id":id,"before":before}),
            )
            .await?;
        if page.entries.len() > 100 {
            return Err(ClientError::InvalidResponse);
        }
        let mut last = before.unwrap_or(i64::MAX);
        for row in &page.entries {
            if row.reference.id != id
                || row.reference.revision <= 0
                || row.sequence <= 0
                || row.sequence >= last
                || row.at < 0
            {
                return Err(ClientError::InvalidResponse);
            }
            last = row.sequence;
        }
        if page
            .next_before
            .is_some_and(|n| n != last || page.entries.len() != 100)
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(page)
    }
}
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
async fn retire<T: crate::service::Transport>(
    connection: &crate::service::ServiceConnection<T>,
    path: &'static str,
    request: ChangeSecretRequest,
) -> Result<SecretView, ClientError> {
    let revision = request
        .reference
        .revision
        .checked_add(1)
        .ok_or(ClientError::InvalidRequest)?;
    let view: SecretView = connection
        .json(path, serde_json::json!({"request":request}))
        .await?;
    validate_view(&view)?;
    if view.reference.id != request.reference.id
        || view.reference.revision != revision
        || view.state != SecretState::Revoked
    {
        return Err(ClientError::InvalidResponse);
    }
    Ok(view)
}
fn validate_view(view: &SecretView) -> Result<(), ClientError> {
    if view.reference.id.is_empty()
        || view.reference.revision <= 0
        || view.updated_at < 0
        || view.definition.consumers.len() > 32
    {
        Err(ClientError::InvalidResponse)
    } else {
        Ok(())
    }
}

#[cfg(all(test, feature = "in-process-client"))]
mod tests {
    use super::*;
    use crate::in_process::{InProcessBody, InProcessConnection};
    fn view() -> SecretView {
        SecretView {
            reference: SecretRef {
                id: "secret".into(),
                revision: 1,
            },
            definition: SecretDefinition {
                name: "Label".into(),
                project_id: None,
                expires_at: None,
                consumers: vec![SecretConsumer {
                    kind: SecretConsumerKind::ProxyPassword,
                    id: "proxy".into(),
                    slot: "password".into(),
                }],
            },
            source: SecretSource::Stored,
            state: SecretState::Configured,
            updated_at: 1,
        }
    }
    #[tokio::test]
    async fn protected_input_only_enters_write_route_and_ack_is_exact() {
        let c = InProcessConnection::from_dispatch(|path, body, streaming| {
            assert_eq!(path, "/api/settings/secrets/save");
            assert!(!streaming);
            assert_eq!(body["request"]["replacement"], "🔑\r\nvalue");
            assert!(body["request"].get("principal_id").is_none());
            let bytes = serde_json::to_vec(&view()).unwrap();
            Box::pin(async move { Ok(InProcessBody::from_bytes(bytes)) })
        });
        let request = SaveSecretRequest {
            id: "secret".into(),
            expected_revision: None,
            definition: view().definition,
            replacement: Some(SecretInput::new("🔑\r\nvalue".into())),
        };
        let response = c.save_secret(request).await.unwrap();
        assert!(!format!("{response:?}").contains("value"));
    }
    #[tokio::test]
    async fn wrong_resource_and_revision_are_not_matching_ack() {
        let c = InProcessConnection::from_dispatch(|_, _, _| {
            let mut wrong = view();
            wrong.reference.id = "other".into();
            let bytes = serde_json::to_vec(&wrong).unwrap();
            Box::pin(async move { Ok(InProcessBody::from_bytes(bytes)) })
        });
        assert_eq!(
            c.save_secret(SaveSecretRequest {
                id: "secret".into(),
                expected_revision: None,
                definition: view().definition,
                replacement: None
            })
            .await,
            Err(ClientError::InvalidResponse)
        );
    }
}
