//! Named context-memory operations over the existing authenticated transport.
use crate::{
    connection::ClientError,
    service::{ServiceConnection, Transport},
};
pub mod original;
use kanto_contracts::memory::{MemoryIndexState, MemoryPage, MemorySettingsSnapshot};
macro_rules! operation {
    ($name:ident($($arg:ident: $ty:ty),*) -> $result:ty, $path:literal) => {
        impl<T: Transport> ServiceConnection<T> {
            pub async fn $name(&self, $($arg: $ty),*) -> Result<$result, ClientError> {
                self.json($path, serde_json::json!({$(stringify!($arg): $arg),*})).await
            }
        }
    };
}
fn valid_settings(value: &MemorySettingsSnapshot) -> bool {
    value.revision >= 0
        && (256..=8192).contains(&value.settings.context_budget_tokens)
        && value
            .settings
            .embedding_descriptor
            .as_ref()
            .is_none_or(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
}
impl<T: Transport> ServiceConnection<T> {
    pub async fn context_memory_settings(&self) -> Result<MemorySettingsSnapshot, ClientError> {
        let value = self
            .json("/api/settings/context/memory/load", serde_json::json!({}))
            .await?;
        if !valid_settings(&value) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(value)
    }
}
operation!(inspect_context_memories(chat_id: i64, query: String, after: Option<String>) -> MemoryPage, "/api/settings/context/memory/inspect");
operation!(context_memory_index(chat_id: i64) -> MemoryIndexState, "/api/settings/context/memory/index");
operation!(export_context_memory(chat_id: i64, after: Option<String>) -> String, "/api/settings/context/memory/export");
operation!(initialize_context_embedding(operation_id: String, revision: i64, descriptor_id: String) -> kanto_contracts::memory::EmbeddingInitialization, "/api/settings/context/memory/initialize-embedding");
operation!(inspect_context_embedding(operation_id: String) -> kanto_contracts::memory::EmbeddingInitialization, "/api/settings/context/memory/embedding-status");
operation!(load_context_memory_file() -> String, "/api/settings/context/memory/file/load");
operation!(save_context_memory_file(expected: String, text: String) -> (), "/api/settings/context/memory/file/save");
#[cfg(all(test, feature = "in-process-client"))]
mod tests {
    use super::*;
    #[tokio::test]
    async fn memory_save_requires_matching_revision_and_exact_settings_ack() {
        use kanto_contracts::memory::{operations::*, MemoryMode};
        use original::{reference, MemoryOperationsConnection};
        let connection = crate::in_process::InProcessConnection::from_dispatch(|path, body, _| {
            assert_eq!(path, SUBMIT);
            assert!(body.get("principal").is_none());
            let submitted: SubmitMemoryOperation =
                serde_json::from_value(body["submitted"].clone()).unwrap();
            let MemoryOperationIntent::Settings(mut request) = submitted.intent else {
                panic!("settings intent");
            };
            request.value.revision += 1;
            request.value.settings.mode = MemoryMode::Direct;
            let status = MemoryOperationStatus {
                reference: submitted.reference,
                expected_revision: Some(4),
                outcome: MemoryOperationOutcome::ConfirmedSettings(request.value),
            };
            let bytes = serde_json::to_vec(&status).unwrap();
            Box::pin(async move { Ok(crate::in_process::InProcessBody::from_bytes(bytes)) })
        });
        let value = MemorySettingsSnapshot {
            revision: 4,
            settings: Default::default(),
        };
        assert_eq!(value.settings.mode, MemoryMode::Off);
        let intent = MemoryOperationIntent::Settings(SaveMemorySettings {
            operation_id: "original-save".into(),
            value,
        });
        let submitted = SubmitMemoryOperation {
            reference: reference("a".repeat(32), &intent).unwrap(),
            intent,
        };
        assert!(matches!(
            connection.submit_memory_operation(submitted).await,
            Err(ClientError::InvalidResponse)
        ));
    }
}
