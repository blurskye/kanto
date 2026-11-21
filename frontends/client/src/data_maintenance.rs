//! Typed maintenance calls on the existing captured authenticated transport.
use crate::connection::ClientError;
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use crate::service::{Deadline, ServiceConnection, Transport, UNARY_DEADLINE};
use kanto_contracts::data_maintenance::*;
macro_rules! operation {
    ($name:ident($($arg:ident:$ty:ty),*)->$result:ty,$path:literal)=>{
        #[cfg(any(feature="native-client",feature="browser-client",feature="iroh-client",feature="in-process-client"))]
        impl<T:Transport> ServiceConnection<T> {
            pub async fn $name(&self,$($arg:$ty),*)->Result<$result,ClientError> {
                self.json($path,serde_json::json!({$(stringify!($arg):$arg),*})).await
            }
        }
    };
}
operation!(storage_usage()->StorageUsageView,"/api/data-maintenance/usage");
operation!(load_retention()->RetentionPolicy,"/api/data-maintenance/retention");
operation!(
    save_retention(request: SaveRetentionRequest) -> RetentionPolicy,
    "/api/data-maintenance/retention/save"
);
operation!(
    preview_cleanup(request: CleanupPreviewRequest) -> CleanupPreview,
    "/api/data-maintenance/cleanup/preview"
);
operation!(
    apply_cleanup(request: ApplyCleanupRequest) -> CleanupResult,
    "/api/data-maintenance/cleanup/apply"
);
operation!(
    cancel_cleanup(request: ApplyCleanupRequest) -> CleanupResult,
    "/api/data-maintenance/cleanup/cancel"
);
/// A portable backup can be as large as `MAX_BACKUP_BYTES`, above the ordinary
/// response bound.
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: Transport> ServiceConnection<T> {
    pub async fn export_backup(
        &self,
        request: ExportRequest,
    ) -> Result<PortableBackup, ClientError> {
        self.json_with(
            "/api/data-maintenance/backup/export",
            serde_json::json!({"request":request}),
            Deadline::Unary(UNARY_DEADLINE),
            MAX_BACKUP_BYTES,
        )
        .await
    }
}
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: Transport> ServiceConnection<T> {
    pub async fn preview_import(
        &self,
        request: ImportPreviewRequest,
    ) -> Result<ImportPreview, ClientError> {
        let (kind, count) = match &request.backup.data {
            PortableData::AgentProfiles(items) => (ImportItemKind::AgentProfile, items.len()),
            PortableData::Transcripts(items) => (ImportItemKind::Transcript, items.len()),
        };
        let preview: ImportPreview = self
            .json(
                "/api/data-maintenance/import/preview",
                serde_json::json!({"request":request}),
            )
            .await?;
        let mut positions = std::collections::BTreeSet::new();
        if preview.id.is_empty()
            || preview.revision < 1
            || usize::from(preview.items) != count
            || preview.collisions.iter().any(|c| {
                c.key.preview_id != preview.id
                    || c.key.revision != preview.revision
                    || c.key.kind != kind
                    || usize::from(c.key.position) >= count
                    || !positions.insert(c.key.position)
            })
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(preview)
    }

    pub async fn apply_import(
        &self,
        mut request: ApplyImportRequest,
    ) -> Result<ImportResult, ClientError> {
        request.decisions = request
            .normalized_decisions()
            .ok_or(ClientError::InvalidRequest)?;
        match self.import_call(&request).await {
            Err(error)
                if !request.observe_only
                    && !error.definitely_rejected()
                    && error != ClientError::Conflict =>
            {
                request.observe_only = true;
                self.import_call(&request).await.or(Err(error))
            }
            other => other,
        }
    }

    async fn import_call(&self, request: &ApplyImportRequest) -> Result<ImportResult, ClientError> {
        let result: ImportResult = self
            .json(
                "/api/data-maintenance/import/apply",
                serde_json::json!({"request":request}),
            )
            .await?;
        if result.preview_id != request.preview_id
            || result.expected_revision != request.expected_revision
            || result.decisions != request.decisions
            || result.outcome != MaintenanceOutcome::Applied
            || !result.verified
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(result)
    }
}
operation!(diagnostics_bundle()->DiagnosticsView,"/api/data-maintenance/diagnostics");

#[cfg(all(test, feature = "in-process-client"))]
mod tests {
    use super::*;
    use crate::in_process::InProcessConnection;
    #[tokio::test]
    async fn typed_export_uses_bound_transport_without_asserted_principal() {
        let connection = InProcessConnection::from_dispatch(|path, body, streaming| {
            assert_eq!(path, "/api/data-maintenance/backup/export");
            assert_eq!(
                body,
                serde_json::json!({"request":{"scope":"agent_profiles"}})
            );
            assert!(!streaming);
            Box::pin(async { Err(ClientError::Unauthorized) })
        });
        assert!(connection
            .export_backup(ExportRequest {
                scope: BackupScope::AgentProfiles
            })
            .await
            .is_err());
    }
}
