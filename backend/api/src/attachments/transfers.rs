//! Thin ingress for the runtime-owned transfer assembler.
use super::*;

#[post("/api/attachments/start", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn start_upload(request: UploadStart) -> Result<UploadProgress, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let resources = crate::resources::current().map_err(public_error)?;
        resources
            .store
            .attachment_uploads
            .start(
                &resources.store.database,
                &resources.data_dir,
                &principal,
                request,
            )
            .await
            .map_err(public_error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated client transport")
}
#[post("/api/attachments/append", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn append_upload(
    project_directory_id: String,
    id: String,
    offset: u64,
    data_base64: String,
) -> Result<UploadProgress, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let resources = crate::resources::current().map_err(public_error)?;
        resources
            .store
            .attachment_uploads
            .append(
                &resources.store.database,
                &principal,
                &project_directory_id,
                &id,
                offset,
                &data_base64,
            )
            .await
            .map_err(public_error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated client transport")
}
#[post("/api/attachments/finish", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn finish_upload(
    project_directory_id: String,
    id: String,
) -> Result<Attachment, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let resources = crate::resources::current().map_err(public_error)?;
        resources
            .store
            .attachment_uploads
            .finish(
                &resources.store.database,
                &resources.data_dir,
                &resources.handles.blobs,
                &principal,
                &project_directory_id,
                &id,
            )
            .await
            .map_err(public_error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated client transport")
}
#[post("/api/attachments/cancel", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn cancel_upload(project_directory_id: String, id: String) -> Result<(), ServerFnError> {
    #[cfg(feature = "server")]
    {
        let resources = crate::resources::current().map_err(public_error)?;
        resources
            .store
            .attachment_uploads
            .cancel(
                &resources.store.database,
                &principal,
                &project_directory_id,
                &id,
            )
            .await
            .map_err(public_error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated client transport")
}
