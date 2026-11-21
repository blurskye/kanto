//! Typed selected-runtime media calls. No provider credentials/SQL/agent loop.
use crate::connection::ClientError;
use kanto_contracts::media_settings::*;
use std::future::Future;
pub trait MediaSettingsConnection {
    fn media_choices(&self) -> impl Future<Output = Result<MediaChoices, ClientError>>;
    fn load_media_settings(&self) -> impl Future<Output = Result<MediaSettingsView, ClientError>>;
    fn save_media_settings(
        &self,
        request: SaveMediaSettings,
    ) -> impl Future<Output = Result<MediaSettingsView, ClientError>>;
    fn inspect_media_operation(
        &self,
        request: MediaOperationRequest,
    ) -> impl Future<Output = Result<MediaOperationView, ClientError>>;
    /// Runs one foreground operation to its settled state. Its id is never resent.
    fn start_media_operation(
        &self,
        request: MediaIntent,
    ) -> impl Future<Output = Result<MediaOperationView, ClientError>>;
    fn cancel_media_operation(
        &self,
        request: MediaOperationRequest,
    ) -> impl Future<Output = Result<MediaCancellation, ClientError>>;
    fn media_transcript(
        &self,
        request: MediaOperationRequest,
    ) -> impl Future<Output = Result<TranscriptionResult, ClientError>>;
}
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: crate::service::Transport> MediaSettingsConnection
    for crate::service::ServiceConnection<T>
{
    async fn media_choices(&self) -> Result<MediaChoices, ClientError> {
        let choices: MediaChoices = self
            .json("/api/settings/media/choices", serde_json::json!({}))
            .await?;
        if choices.choices.len() > 1000
            || choices.choices.iter().any(|c| {
                c.label.len() > 1024
                    || c.reason.as_ref().is_some_and(|s| s.len() > 2048)
                    || c.available && c.reason.is_some()
            })
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(choices)
    }
    async fn load_media_settings(&self) -> Result<MediaSettingsView, ClientError> {
        let view: MediaSettingsView = self
            .json("/api/settings/media/load", serde_json::json!({}))
            .await?;
        validate_view(&view)?;
        Ok(view)
    }
    async fn save_media_settings(
        &self,
        request: SaveMediaSettings,
    ) -> Result<MediaSettingsView, ClientError> {
        let expected = request
            .expected_revision
            .checked_add(1)
            .filter(|n| *n > 0)
            .ok_or(ClientError::InvalidRequest)?;
        let view: MediaSettingsView = self
            .json(
                "/api/settings/media/save",
                serde_json::json!({"request":request}),
            )
            .await?;
        validate_view(&view)?;
        if view.revision != expected || view.settings != request.settings {
            return Err(ClientError::InvalidResponse);
        }
        Ok(view)
    }
    async fn inspect_media_operation(
        &self,
        request: MediaOperationRequest,
    ) -> Result<MediaOperationView, ClientError> {
        let view: MediaOperationView = self
            .json("/api/media/inspect", serde_json::json!({"request":request}))
            .await?;
        validate_operation(&view, &request.operation_id)?;
        Ok(view)
    }
    async fn start_media_operation(
        &self,
        request: MediaIntent,
    ) -> Result<MediaOperationView, ClientError> {
        let view: MediaOperationView = self
            .json_with(
                "/api/media/start",
                serde_json::json!({"request":request}),
                // Video following alone may take 30 minutes. Keep the ordinary
                // deadline for settings reads, not this synchronous operation.
                crate::service::Deadline::Unary(std::time::Duration::from_secs(35 * 60)),
                crate::service::MAX_RESPONSE,
            )
            .await?;
        validate_operation(&view, &request.operation_id)?;
        Ok(view)
    }
    async fn cancel_media_operation(
        &self,
        request: MediaOperationRequest,
    ) -> Result<MediaCancellation, ClientError> {
        let receipt: MediaCancellation = self
            .json("/api/media/cancel", serde_json::json!({"request":request}))
            .await?;
        if receipt.operation_id != request.operation_id {
            return Err(ClientError::InvalidResponse);
        }
        if let Some(view) = &receipt.operation {
            validate_operation(view, &request.operation_id)?;
        }
        Ok(receipt)
    }
    async fn media_transcript(
        &self,
        request: MediaOperationRequest,
    ) -> Result<TranscriptionResult, ClientError> {
        let result: TranscriptionResult = self
            .json(
                "/api/media/transcript",
                serde_json::json!({"request":request}),
            )
            .await?;
        if result.text.len() > 512 * 1024
            || result.segments.len() > 10000
            || result.segments.iter().any(|s| s.end_ms < s.start_ms)
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(result)
    }
}
/// A reply must describe the operation that was asked for, at a real revision.
fn validate_operation(view: &MediaOperationView, id: &str) -> Result<(), ClientError> {
    if view.operation_id != id
        || view.revision <= 0
        || view.attachments.len() > 1
        || view.explanation.as_ref().is_some_and(|s| s.len() > 2048)
    {
        return Err(ClientError::InvalidResponse);
    }
    Ok(())
}
fn validate_view(view: &MediaSettingsView) -> Result<(), ClientError> {
    if view.revision < 0
        || serde_json::to_vec(view)
            .map_err(|_| ClientError::InvalidResponse)?
            .len()
            > 65536
    {
        return Err(ClientError::InvalidResponse);
    }
    Ok(())
}
#[cfg(all(test, feature = "in-process-client"))]
mod tests {
    use super::*;
    use crate::in_process::{InProcessBody, InProcessConnection};
    #[tokio::test]
    async fn cancellation_requires_its_exact_identity_even_before_admission() {
        for returned in ["media-original", "media-another"] {
            let connection = InProcessConnection::from_dispatch(move |path, _, streaming| {
                assert_eq!(path, "/api/media/cancel");
                assert!(!streaming);
                let bytes = serde_json::to_vec(&MediaCancellation {
                    operation_id: returned.into(),
                    operation: None,
                })
                .unwrap();
                Box::pin(async move { Ok(InProcessBody::from_bytes(bytes)) })
            });
            let result = connection
                .cancel_media_operation(MediaOperationRequest {
                    operation_id: "media-original".into(),
                })
                .await;
            if returned == "media-original" {
                assert!(result.unwrap().operation.is_none());
            } else {
                assert_eq!(result, Err(ClientError::InvalidResponse));
            }
        }
    }
    #[tokio::test]
    async fn settings_save_rejects_wrong_ack_without_replaying() {
        let c = InProcessConnection::from_dispatch(|path, body, streaming| {
            assert_eq!(path, "/api/settings/media/save");
            assert!(!streaming);
            assert!(body.get("principal_id").is_none());
            let bytes = serde_json::to_vec(&MediaSettingsView {
                revision: 7,
                settings: Default::default(),
            })
            .unwrap();
            Box::pin(async move { Ok(InProcessBody::from_bytes(bytes)) })
        });
        assert_eq!(
            c.save_media_settings(SaveMediaSettings {
                expected_revision: 0,
                settings: Default::default()
            })
            .await,
            Err(ClientError::InvalidResponse)
        );
    }
    #[tokio::test]
    async fn transcript_preserves_unicode_crlf_and_final_newline() {
        let c = InProcessConnection::from_dispatch(|path, body, streaming| {
            assert_eq!(path, "/api/media/transcript");
            assert_eq!(body, serde_json::json!({"request":{"operation_id":"one"}}));
            assert!(!streaming);
            let bytes = serde_json::to_vec(&TranscriptionResult {
                text: "日本語🦀\r\nfinal\n".into(),
                segments: vec![],
            })
            .unwrap();
            Box::pin(async move { Ok(InProcessBody::from_bytes(bytes)) })
        });
        assert_eq!(
            c.media_transcript(MediaOperationRequest {
                operation_id: "one".into()
            })
            .await
            .unwrap()
            .text,
            "日本語🦀\r\nfinal\n"
        );
    }
    #[tokio::test]
    async fn start_rejects_a_reply_for_another_operation() {
        let c = InProcessConnection::from_dispatch(|path, body, streaming| {
            assert_eq!(path, "/api/media/start");
            assert!(!streaming);
            assert!(body.get("principal_id").is_none());
            let bytes = serde_json::to_vec(&MediaOperationView {
                operation_id: "other".into(),
                revision: 1,
                kind: MediaKind::Speech,
                state: MediaState::Completed,
                attachments: vec![],
                explanation: None,
                usage: Default::default(),
                selection: kanto_contracts::providers::pools::ModelSelection::PoolAlias {
                    pool_id: "p".into(),
                    alias_id: "a".into(),
                    revision: 1,
                },
                provider_id: "openai".into(),
                account_id: "a".into(),
                model_id: "tts-1".into(),
                project_id: "project".into(),
                chat_id: None,
            })
            .unwrap();
            Box::pin(async move { Ok(InProcessBody::from_bytes(bytes)) })
        });
        let intent = MediaIntent {
            operation_id: "media-one".into(),
            project_id: Some("project".into()),
            chat_id: None,
            settings_revision: 0,
            selection: None,
            body: MediaBody::Speech {
                text: "hi".into(),
                options: Default::default(),
            },
        };
        assert_eq!(
            c.start_media_operation(intent).await,
            Err(ClientError::InvalidResponse)
        );
    }
}
