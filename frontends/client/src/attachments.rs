//! Feature-specific operations on the captured authenticated authority.
use crate::connection::ClientError;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use kanto_contracts::attachments::*;
use std::future::Future;

pub trait AttachmentConnection {
    fn copy_attachment(
        &self,
        request: CopyAttachment,
    ) -> impl Future<Output = Result<Attachment, ClientError>>;
    fn attachment_preview(
        &self,
        project: String,
        id: String,
        expanded: bool,
    ) -> impl Future<Output = Result<AttachmentPreview, ClientError>>;
    fn start_attachment_upload(
        &self,
        request: UploadStart,
    ) -> impl Future<Output = Result<UploadProgress, ClientError>>;
    fn append_attachment_upload(
        &self,
        project: String,
        id: String,
        offset: u64,
        data: String,
    ) -> impl Future<Output = Result<UploadProgress, ClientError>>;
    fn finish_attachment_upload(
        &self,
        project: String,
        id: String,
    ) -> impl Future<Output = Result<Attachment, ClientError>>;
    fn cancel_attachment_upload(
        &self,
        project: String,
        id: String,
    ) -> impl Future<Output = Result<(), ClientError>>;

    fn upload_attachment(
        &self,
        request: UploadAttachment,
    ) -> impl Future<Output = Result<Attachment, ClientError>> {
        self.upload_attachment_progress(request, |_, _| true)
    }
    fn upload_attachment_progress(
        &self,
        request: UploadAttachment,
        progress: impl FnMut(u64, u64) -> bool,
    ) -> impl Future<Output = Result<Attachment, ClientError>> {
        async move {
            let data = request.data_base64;
            if data.len() % 4 != 0 || !data.is_ascii() {
                return Err(ClientError::InvalidRequest);
            }
            let padding = if data.ends_with("==") {
                2
            } else {
                usize::from(data.ends_with('='))
            };
            let size = (data.len() / 4 * 3)
                .checked_sub(padding)
                .ok_or(ClientError::InvalidRequest)? as u64;
            let mut parts = data.as_bytes().chunks(ATTACHMENT_CHUNK_BYTES / 3 * 4);
            self.upload_attachment_stream(
                UploadStart {
                    project_directory_id: request.project_directory_id,
                    chat_id: request.chat_id,
                    name: request.name,
                    content_type: request.content_type,
                    size,
                },
                move |_| {
                    std::future::ready(parts.next().map_or(Ok(Vec::new()), |part| {
                        STANDARD
                            .decode(part)
                            .map_err(|_| ClientError::InvalidRequest)
                    }))
                },
                progress,
            )
            .await
        }
    }
    /// One bounded read per acknowledgment. Empty bytes mean EOF; size zero in
    /// metadata permits sources (e.g. Android document providers) of unknown size.
    /// Returning false from progress cancels without retrying publication.
    fn upload_attachment_stream<R: Future<Output = Result<Vec<u8>, ClientError>>>(
        &self,
        request: UploadStart,
        mut read: impl FnMut(u64) -> R,
        mut progress: impl FnMut(u64, u64) -> bool,
    ) -> impl Future<Output = Result<Attachment, ClientError>> {
        async move {
            let size = request.size;
            let project = request.project_directory_id.clone();
            if !progress(0, size) {
                return Err(ClientError::InvalidRequest);
            }
            let started = self.start_attachment_upload(request).await?;
            if started.offset != 0 || started.id.len() > 80 || started.id.is_empty() {
                return Err(ClientError::InvalidResponse);
            }
            let id = started.id;
            let assembled = async {
                let mut offset = 0u64;
                loop {
                    if !progress(offset, size) {
                        return Err(ClientError::InvalidRequest);
                    }
                    let bytes = read(offset).await?;
                    if !progress(offset, size) {
                        return Err(ClientError::InvalidRequest);
                    }
                    if bytes.is_empty() {
                        break;
                    }
                    if bytes.len() > ATTACHMENT_CHUNK_BYTES {
                        return Err(ClientError::InvalidRequest);
                    }
                    let next = offset
                        .checked_add(bytes.len() as u64)
                        .ok_or(ClientError::InvalidRequest)?;
                    if size > 0 && next > size {
                        return Err(ClientError::InvalidRequest);
                    }
                    let ack = self
                        .append_attachment_upload(
                            project.clone(),
                            id.clone(),
                            offset,
                            STANDARD.encode(bytes),
                        )
                        .await?;
                    if ack.id != id || ack.offset != next {
                        return Err(ClientError::InvalidResponse);
                    }
                    offset = next;
                    if !progress(offset, size) {
                        return Err(ClientError::InvalidRequest);
                    }
                }
                if size > 0 && offset != size {
                    return Err(ClientError::InvalidResponse);
                }
                Ok(offset)
            }
            .await;
            let total = match assembled {
                Ok(total) => total,
                Err(error) => {
                    let _ = self.cancel_attachment_upload(project, id).await;
                    return Err(error);
                }
            };
            if !progress(total, total) {
                let _ = self.cancel_attachment_upload(project, id).await;
                return Err(ClientError::InvalidRequest);
            }
            let attachment = self.finish_attachment_upload(project.clone(), id).await?;
            if attachment.project_directory_id != project
                || attachment.retired
                || attachment.file.size != total
            {
                return Err(ClientError::InvalidResponse);
            }
            Ok(attachment)
        }
    }
    fn attachments(
        &self,
        project_directory_id: String,
    ) -> impl Future<Output = Result<Vec<Attachment>, ClientError>>;
    fn attachments_page(
        &self,
        project_directory_id: String,
        after: Option<String>,
    ) -> impl Future<Output = Result<Vec<Attachment>, ClientError>>;
    fn attachment_chunk(
        &self,
        project_directory_id: String,
        id: String,
        offset: u64,
    ) -> impl Future<Output = Result<AttachmentChunk, ClientError>>;
    fn retire_attachment(
        &self,
        project_directory_id: String,
        id: String,
    ) -> impl Future<Output = Result<(), ClientError>>;
    fn claim_attachment(
        &self,
        project_directory_id: String,
        id: String,
    ) -> impl Future<Output = Result<Attachment, ClientError>>;
}

#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use crate::service::{ServiceConnection, Transport};
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use serde_json::json;
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: Transport> AttachmentConnection for ServiceConnection<T> {
    async fn copy_attachment(&self, request: CopyAttachment) -> Result<Attachment, ClientError> {
        let view: Attachment = self
            .json("/api/attachments/copy", json!({"request":request}))
            .await?;
        if view.project_directory_id != request.target_directory_id
            || view.retired
            || view.file.id == request.id
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(view)
    }
    async fn attachment_preview(
        &self,
        project: String,
        id: String,
        expanded: bool,
    ) -> Result<AttachmentPreview, ClientError> {
        let preview: AttachmentPreview = self
            .json(
                "/api/attachments/preview",
                json!({"project_directory_id":project,"id":id,"expanded":expanded}),
            )
            .await?;
        let limit = if expanded {
            ATTACHMENT_EXPANDED_PREVIEW_BYTES
        } else {
            ATTACHMENT_PREVIEW_BYTES
        };
        if preview.id != id || preview.png_base64.as_ref().is_some_and(|p| p.len() > limit) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(preview)
    }
    async fn start_attachment_upload(
        &self,
        request: UploadStart,
    ) -> Result<UploadProgress, ClientError> {
        self.json("/api/attachments/start", json!({"request":request}))
            .await
    }
    async fn append_attachment_upload(
        &self,
        project: String,
        id: String,
        offset: u64,
        data: String,
    ) -> Result<UploadProgress, ClientError> {
        self.json(
            "/api/attachments/append",
            json!({"project_directory_id":project,"id":id,"offset":offset,"data_base64":data}),
        )
        .await
    }
    async fn finish_attachment_upload(
        &self,
        project: String,
        id: String,
    ) -> Result<Attachment, ClientError> {
        self.json(
            "/api/attachments/finish",
            json!({"project_directory_id":project,"id":id}),
        )
        .await
    }
    async fn cancel_attachment_upload(
        &self,
        project: String,
        id: String,
    ) -> Result<(), ClientError> {
        self.json(
            "/api/attachments/cancel",
            json!({"project_directory_id":project,"id":id}),
        )
        .await
    }
    async fn attachments(
        &self,
        project_directory_id: String,
    ) -> Result<Vec<Attachment>, ClientError> {
        let mut rows = Vec::new();
        let mut after = None;
        loop {
            let page = self
                .attachments_page(project_directory_id.clone(), after.clone())
                .await?;
            if page.is_empty() {
                return Ok(rows);
            }
            let next = page.last().unwrap().file.id.clone();
            if after.as_ref().is_some_and(|cursor| next <= *cursor) {
                return Err(ClientError::InvalidResponse);
            }
            after = Some(next);
            rows.extend(page);
        }
    }
    async fn attachments_page(
        &self,
        project_directory_id: String,
        after: Option<String>,
    ) -> Result<Vec<Attachment>, ClientError> {
        let rows: Vec<Attachment> = self
            .json(
                "/api/attachments/list",
                json!({"workspace_id":project_directory_id, "after": after}),
            )
            .await?;
        if rows
            .iter()
            .any(|a| a.project_directory_id != project_directory_id || a.retired)
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(rows)
    }
    async fn attachment_chunk(
        &self,
        project_directory_id: String,
        id: String,
        offset: u64,
    ) -> Result<AttachmentChunk, ClientError> {
        let a: AttachmentChunk = self
            .json(
                "/api/attachments/read",
                json!({"workspace_id":project_directory_id,"id":id,"offset":offset}),
            )
            .await?;
        if a.id != id
            || a.offset != offset
            || a.total < offset
            || a.data_base64.len() > ATTACHMENT_CHUNK_BYTES.div_ceil(3) * 4
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(a)
    }
    async fn retire_attachment(
        &self,
        project_directory_id: String,
        id: String,
    ) -> Result<(), ClientError> {
        self.json(
            "/api/attachments/retire",
            json!({"workspace_id":project_directory_id,"id":id}),
        )
        .await
    }
    async fn claim_attachment(
        &self,
        project_directory_id: String,
        id: String,
    ) -> Result<Attachment, ClientError> {
        let a: Attachment = self
            .json(
                "/api/attachments/claim",
                json!({"workspace_id":project_directory_id,"id":id}),
            )
            .await?;
        if a.file.id != id || a.project_directory_id != project_directory_id || a.retired {
            return Err(ClientError::InvalidResponse);
        }
        Ok(a)
    }
}

#[cfg(all(test, feature = "iroh-client"))]
mod tests {
    use super::*;
    #[test]
    fn upload_quanta_fit_the_actual_iroh_envelope() {
        use kanto_iroh_transport::{
            application::{ApplicationRequest, MAX_REQUEST_BYTES},
            ControlRequest, PROTOCOL_VERSION,
        };
        // Worst JSON byte-array expansion and the widest possible offset.
        let data = "z".repeat(ATTACHMENT_CHUNK_BYTES.div_ceil(3) * 4);
        let body = serde_json::to_vec(&json!({"project_directory_id":"p".repeat(256),"id":"i".repeat(80),"offset":u64::MAX,"data_base64":data})).unwrap();
        let request = ApplicationRequest {
            auth: ControlRequest {
                protocol_version: PROTOCOL_VERSION,
                device_id: "d".repeat(80),
                device_secret: [255; 32],
            },
            method: "POST".into(),
            path: "/api/attachments/append".into(),
            content_type: "application/json".into(),
            body,
        };
        assert!(kanto_iroh_transport::application::valid_request(&request));
        assert!(serde_json::to_vec(&request).unwrap().len() < MAX_REQUEST_BYTES);
    }
}
