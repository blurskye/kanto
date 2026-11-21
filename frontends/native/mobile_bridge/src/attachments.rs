//! Files the composer's "+" menu uploads into a chat's project directory.

use crate::api::AttachmentInfo;
use crate::machines::{self, describe};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use kanto_client::{attachments::AttachmentConnection, projects::ProjectConnection};
use kanto_contracts::{attachments::UploadAttachment, projects::PrepareChatWorkspace};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_OPERATION: AtomicU64 = AtomicU64::new(0);

/// Uploads one file to a chat. The chat's project directory is prepared first,
/// as the web's upload does.
pub(crate) async fn upload(
    machine_id: String,
    chat_id: i64,
    name: String,
    content_type: String,
    bytes: Vec<u8>,
) -> Result<AttachmentInfo, String> {
    let connection = machines::connection(&machine_id)?;
    let workspace = connection
        .prepare_chat_workspace(PrepareChatWorkspace {
            operation_id: format!("files-{}", operation_id()),
            chat_id,
        })
        .await
        .map_err(describe)?;
    let attachment = connection
        .upload_attachment(UploadAttachment {
            project_directory_id: workspace.directory_id,
            chat_id: Some(chat_id),
            name,
            content_type,
            data_base64: STANDARD.encode(bytes),
        })
        .await
        .map_err(describe)?;
    Ok(AttachmentInfo {
        id: attachment.file.id,
        name: attachment.file.name,
        content_type: attachment.file.content_type,
        size: attachment.file.size,
    })
}

pub(crate) async fn preview(
    machine_id: String,
    chat_id: i64,
    id: String,
    expanded: bool,
) -> Result<Option<Vec<u8>>, String> {
    let connection = machines::connection(&machine_id)?;
    let workspace = connection
        .chat_workspace(chat_id)
        .await
        .map_err(describe)?
        .ok_or("This chat has no project directory.")?;
    let preview = connection
        .attachment_preview(workspace.directory_id, id, expanded)
        .await
        .map_err(describe)?;
    preview
        .png_base64
        .map(|data| STANDARD.decode(data).map_err(|error| error.to_string()))
        .transpose()
}

/// The client and runtime check attachment ownership on every chunk read.
pub(crate) async fn chunk(
    machine_id: String,
    chat_id: i64,
    id: String,
    offset: u64,
) -> Result<crate::api::AttachmentChunk, String> {
    let connection = machines::connection(&machine_id)?;
    let workspace = connection
        .chat_workspace(chat_id)
        .await
        .map_err(describe)?
        .ok_or("This chat has no project directory.")?;
    let chunk = connection
        .attachment_chunk(workspace.directory_id, id, offset)
        .await
        .map_err(describe)?;
    let bytes = STANDARD.decode(chunk.data_base64).map_err(describe)?;
    if bytes.len() as u64 > chunk.total - offset || (bytes.is_empty() && offset < chunk.total) {
        return Err("The attachment download was incomplete.".into());
    }
    Ok(crate::api::AttachmentChunk {
        bytes,
        total: chunk.total,
    })
}

/// An id for one upload: the clock in nanoseconds plus a counter, so two
/// uploads in the same instant still differ.
pub(crate) fn operation_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    format!(
        "{nanos:x}-{}",
        NEXT_OPERATION.fetch_add(1, Ordering::Relaxed)
    )
}
