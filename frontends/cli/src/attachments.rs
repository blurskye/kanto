//! User-selected input custody and typed daemon attachment operations.
use crate::connection::Session;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use kanto_client::attachments::AttachmentConnection;
use kanto_contracts::attachments::*;
use kanto_platform::native_files::SelectedFile;
use std::path::PathBuf;
pub(crate) fn capture(paths: &[PathBuf]) -> anyhow::Result<Vec<SelectedFile>> {
    paths
        .iter()
        .map(|path| SelectedFile::capture(path))
        .collect()
}
pub(crate) async fn upload(
    session: &Session,
    project_directory: String,
    chat: Option<i64>,
    files: Vec<SelectedFile>,
) -> anyhow::Result<Vec<Attachment>> {
    let mut rows = Vec::new();
    for file in files {
        let request = UploadStart {
            project_directory_id: project_directory.clone(),
            chat_id: chat,
            name: file.name.clone(),
            content_type: "application/octet-stream".into(),
            size: file.size,
        };
        let file = std::sync::Arc::new(file);
        rows.push(
            session
                .connection()
                .upload_attachment_stream(
                    request,
                    move |offset| {
                        let file = file.clone();
                        async move {
                            tokio::task::spawn_blocking(move || file.read_chunk(offset))
                                .await
                                .map_err(|_| kanto_client::connection::ClientError::InvalidRequest)?
                                .map_err(|_| kanto_client::connection::ClientError::InvalidRequest)
                        }
                    },
                    |_, _| true,
                )
                .await?,
        );
    }
    Ok(rows)
}
pub(crate) async fn download(
    session: &Session,
    project_directory: String,
    id: String,
    output: &mut impl std::io::Write,
) -> anyhow::Result<()> {
    let mut offset = 0u64;
    let mut total = None;
    loop {
        let chunk = session
            .connection()
            .attachment_chunk(project_directory.clone(), id.clone(), offset)
            .await?;
        anyhow::ensure!(
            total.is_none_or(|n| n == chunk.total),
            "Attachment response changed."
        );
        total = Some(chunk.total);
        let data = STANDARD.decode(chunk.data_base64)?;
        anyhow::ensure!(
            data.len() <= ATTACHMENT_CHUNK_BYTES
                && offset
                    .checked_add(data.len() as u64)
                    .is_some_and(|end| end <= chunk.total),
            "Invalid attachment response."
        );
        anyhow::ensure!(
            !data.is_empty() || offset == chunk.total,
            "Incomplete attachment response."
        );
        output.write_all(&data)?;
        offset += data.len() as u64;
        if offset == chunk.total {
            return Ok(());
        }
    }
}
