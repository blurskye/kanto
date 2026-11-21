//! Typed advanced-settings operations over the captured selected transport.
use crate::connection::ClientError;
use kanto_contracts::providers::model_settings::*;
use std::future::Future;

pub trait ModelSettingsConnection {
    fn load_account_model_settings(
        &self,
        target: AccountModelSettingsTarget,
    ) -> impl Future<Output = Result<AccountModelSettingsView, ClientError>>;
    fn save_account_model_settings(
        &self,
        request: SaveAccountModelSettings,
    ) -> impl Future<Output = Result<AccountModelSettingsView, ClientError>>;
    fn load_model_settings(
        &self,
        target: ModelSettingsTarget,
    ) -> impl Future<Output = Result<ModelSettingsView, ClientError>>;
    fn save_model_settings(
        &self,
        request: SaveModelSettings,
    ) -> impl Future<Output = Result<ModelSettingsView, ClientError>>;
}
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: crate::service::Transport> ModelSettingsConnection
    for crate::service::ServiceConnection<T>
{
    async fn load_account_model_settings(
        &self,
        target: AccountModelSettingsTarget,
    ) -> Result<AccountModelSettingsView, ClientError> {
        let view: AccountModelSettingsView = self
            .json(
                "/api/app/model-settings/account/load",
                serde_json::json!({"target":target}),
            )
            .await?;
        if view.target != target || view.revision < 0 {
            return Err(ClientError::InvalidResponse);
        }
        Ok(view)
    }

    async fn save_account_model_settings(
        &self,
        request: SaveAccountModelSettings,
    ) -> Result<AccountModelSettingsView, ClientError> {
        let expected = request
            .expected_revision
            .checked_add(1)
            .filter(|_| request.expected_revision >= 0)
            .ok_or(ClientError::InvalidRequest)?;
        let view: AccountModelSettingsView = self
            .json(
                "/api/app/model-settings/account/save",
                serde_json::json!({"request":request}),
            )
            .await?;
        if view.target != request.target
            || view.revision != expected
            || view.settings != request.settings
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(view)
    }

    async fn load_model_settings(
        &self,
        target: ModelSettingsTarget,
    ) -> Result<ModelSettingsView, ClientError> {
        let view: ModelSettingsView = self
            .json(
                "/api/app/model-settings/load",
                serde_json::json!({"target":target}),
            )
            .await?;
        if view.target != target || view.revision < 0 {
            return Err(ClientError::InvalidResponse);
        }
        Ok(view)
    }
    async fn save_model_settings(
        &self,
        request: SaveModelSettings,
    ) -> Result<ModelSettingsView, ClientError> {
        let expected = request
            .expected_revision
            .checked_add(1)
            .ok_or(ClientError::InvalidRequest)?;
        let view: ModelSettingsView = self
            .json(
                "/api/app/model-settings/save",
                serde_json::json!({"request":request}),
            )
            .await?;
        if view.target != request.target || view.revision != expected {
            return Err(ClientError::InvalidResponse);
        }
        Ok(view)
    }
}

#[cfg(all(test, feature = "in-process-client"))]
mod tests {
    use super::*;
    use crate::in_process::{InProcessBody, InProcessConnection};
    #[tokio::test]
    async fn account_save_is_one_request_and_refuses_another_account_ack() {
        let target = AccountModelSettingsTarget {
            provider_id: "openai".into(),
            account_id: "selected".into(),
            catalog_revision: 9,
        };
        let settings = ModelSettings {
            thinking_enabled: Some(false),
            temperature: Some(0.into()),
            ..Default::default()
        };
        let connection = InProcessConnection::from_dispatch(|path, body, streaming| {
            assert_eq!(path, "/api/app/model-settings/account/save");
            assert!(!streaming);
            let request: SaveAccountModelSettings =
                serde_json::from_value(body["request"].clone()).unwrap();
            assert_eq!(request.target.account_id, "selected");
            assert_eq!(request.target.catalog_revision, 9);
            assert_eq!(request.expected_revision, 2);
            assert_eq!(request.settings.thinking_enabled, Some(false));
            let mut wrong = request.target;
            wrong.account_id = "other".into();
            let bytes = serde_json::to_vec(&AccountModelSettingsView {
                target: wrong,
                revision: 3,
                settings: request.settings,
            })
            .unwrap();
            Box::pin(async move { Ok(InProcessBody::from_bytes(bytes)) })
        });
        assert_eq!(
            connection
                .save_account_model_settings(SaveAccountModelSettings {
                    target,
                    expected_revision: 2,
                    settings,
                })
                .await,
            Err(ClientError::InvalidResponse)
        );
    }

    fn target() -> ModelSettingsTarget {
        ModelSettingsTarget {
            provider_id: "openai".into(),
            account_id: "account".into(),
            model_id: "discovered".into(),
            chat_id: Some(7),
            catalog_revision: 9,
        }
    }
    fn view() -> ModelSettingsView {
        ModelSettingsView {
            target: target(),
            revision: 1,
            capabilities: Default::default(),
            model_default: Default::default(),
            inheritance: Default::default(),
            chat_override: None,
            effective: Default::default(),
        }
    }
    #[tokio::test]
    async fn save_writes_null_inheritance_and_checks_exact_revision() {
        let connection = InProcessConnection::from_dispatch(|path, body, streaming| {
            assert_eq!(path, "/api/app/model-settings/save");
            assert!(!streaming);
            assert_eq!(body["request"]["settings"], serde_json::Value::Null);
            assert_eq!(body["request"]["expected_revision"], 0);
            let view = serde_json::to_vec(&view()).unwrap();
            Box::pin(async move { Ok(InProcessBody::from_bytes(view)) })
        });
        assert_eq!(
            connection
                .save_model_settings(SaveModelSettings {
                    target: target(),
                    expected_revision: 0,
                    scope: SettingsScope::Chat,
                    settings: None
                })
                .await
                .unwrap()
                .revision,
            1
        );
    }
    #[tokio::test]
    async fn mismatched_target_is_not_an_acknowledgement() {
        let connection = InProcessConnection::from_dispatch(|_, _, _| {
            let mut wrong = view();
            wrong.target.account_id = "other".into();
            let bytes = serde_json::to_vec(&wrong).unwrap();
            Box::pin(async move { Ok(InProcessBody::from_bytes(bytes)) })
        });
        assert_eq!(
            connection.load_model_settings(target()).await,
            Err(ClientError::InvalidResponse)
        );
        assert_eq!(
            connection
                .save_model_settings(SaveModelSettings {
                    target: target(),
                    expected_revision: 0,
                    scope: SettingsScope::Chat,
                    settings: None,
                })
                .await,
            Err(ClientError::InvalidResponse)
        );
    }
}
