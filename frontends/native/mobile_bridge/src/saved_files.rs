//! Bounded Saved pages and explicit reads in an authorized project directory.

use crate::api::{AttachmentChunk, AttachmentInfo, SavedFilePage, SavedFileRow};
use crate::machines::{self, describe};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use kanto_client::{
    attachments::AttachmentConnection,
    connection::ClientError,
    conversations::{drafts::ComposerDraftConnection, ConversationConnection},
    projects::ProjectConnection,
};
use kanto_contracts::{
    attachments::{Attachment, AttachmentPreview, CopyAttachment},
    conversations::transcript::TranscriptRequest,
};
use kanto_frontend_shared::presentation::saved_files::{kind_label, size_label};

pub(crate) async fn list(
    machine_id: String,
    directory_id: String,
    after: Option<String>,
) -> Result<SavedFilePage, String> {
    if directory_id.trim().is_empty() || directory_id == "auto" {
        return Err("Choose a project first.".into());
    }
    if after
        .as_ref()
        .is_some_and(|id| id.is_empty() || id.len() > 80)
    {
        return Err(describe(ClientError::InvalidRequest));
    }
    let connection = machines::connection(&machine_id)?;
    let rows = connection
        .attachments_page(directory_id.clone(), after.clone())
        .await
        .map_err(describe)?;
    page(&directory_id, after.as_deref(), rows).map_err(describe)
}

fn page(
    directory_id: &str,
    after: Option<&str>,
    rows: Vec<Attachment>,
) -> Result<SavedFilePage, ClientError> {
    if rows.len() > 256
        || rows.iter().any(|row| {
            row.project_directory_id != directory_id
                || row.retired
                || row.file.id.is_empty()
                || row.file.id.len() > 80
        })
        || rows
            .first()
            .is_some_and(|row| after.is_some_and(|cursor| row.file.id.as_str() <= cursor))
        || rows
            .windows(2)
            .any(|rows| rows[0].file.id >= rows[1].file.id)
    {
        return Err(ClientError::InvalidResponse);
    }
    // End of the cursor is proven by an empty page.
    let next_after = rows.last().map(|row| row.file.id.clone());
    Ok(SavedFilePage {
        directory_id: directory_id.to_owned(),
        next_after,
        rows: rows
            .into_iter()
            .map(|row| SavedFileRow {
                directory_id: row.project_directory_id,
                kind: kind_label(&row.file.content_type).to_owned(),
                size_label: size_label(row.file.size),
                image_preview: row.file.is_image(),
                file: AttachmentInfo {
                    id: row.file.id,
                    name: row.file.name,
                    content_type: row.file.content_type,
                    size: row.file.size,
                },
            })
            .collect(),
    })
}

pub(crate) async fn attach(
    machine_id: String,
    chat_id: i64,
    expected_revision: i64,
    directory_id: String,
    id: String,
    copy_to_chat: bool,
) -> Result<AttachmentInfo, String> {
    let connection = machines::connection(&machine_id)?;
    attach_to_draft(
        &connection,
        chat_id,
        expected_revision,
        directory_id,
        id,
        copy_to_chat,
    )
    .await
}

async fn attach_to_draft(
    connection: &(impl AttachmentConnection
          + ComposerDraftConnection
          + ConversationConnection
          + ProjectConnection),
    chat_id: i64,
    expected_revision: i64,
    directory_id: String,
    id: String,
    copy_to_chat: bool,
) -> Result<AttachmentInfo, String> {
    let problem = |_| "Couldn't attach the file. Try again.".to_owned();
    if chat_id <= 0 || id.is_empty() || id.len() > 80 {
        return Err(problem(ClientError::InvalidRequest));
    }
    let draft = connection
        .load_composer_draft(chat_id)
        .await
        .map_err(problem)?;
    if i64::try_from(draft.revision).ok() != Some(expected_revision) {
        return Err("The draft changed. Reopen the chat.".into());
    }
    let project = connection
        .transcript_page(TranscriptRequest {
            chat_id,
            before: None,
            through: 0,
            limit: 1,
        })
        .await
        .map_err(problem)?
        .project
        .ok_or_else(|| problem(ClientError::InvalidResponse))?;
    let target_directory_id = match (project.directory, project.record) {
        (Some(directory), _) => directory.id,
        // The separate workspace read only looks up a chat's scratch folder.
        (None, None) => {
            connection
                .chat_workspace(chat_id)
                .await
                .map_err(problem)?
                .ok_or_else(|| problem(ClientError::Conflict))?
                .directory_id
        }
        (None, Some(_)) => return Err(problem(ClientError::Conflict)),
    };
    let attachment = if target_directory_id == directory_id {
        connection.claim_attachment(directory_id, id).await
    } else if copy_to_chat {
        connection
            .copy_attachment(CopyAttachment {
                source_directory_id: directory_id,
                id,
                target_directory_id,
            })
            .await
    } else {
        return Err(problem(ClientError::Conflict));
    }
    .map_err(problem)?;
    let file = attachment.file;
    if file.id.is_empty() || file.id.len() > 80 {
        return Err(problem(ClientError::InvalidResponse));
    }
    Ok(AttachmentInfo {
        id: file.id,
        name: file.name,
        content_type: file.content_type,
        size: file.size,
    })
}

pub(crate) async fn retire(
    machine_id: String,
    directory_id: String,
    id: String,
) -> Result<String, String> {
    machines::connection(&machine_id)?
        .retire_attachment(directory_id, id.clone())
        .await
        .map_err(|_| "Couldn't remove the file. Try again.".to_owned())?;
    // The existing RPC acknowledges this exact request with an empty reply.
    Ok(id)
}

pub(crate) async fn preview(
    machine_id: String,
    directory_id: String,
    id: String,
    expanded: bool,
) -> Result<Option<Vec<u8>>, String> {
    let connection = machines::connection(&machine_id)?;
    decode_preview(
        connection
            .attachment_preview(directory_id, id, expanded)
            .await,
    )
    .map_err(describe)
}

fn decode_preview(
    preview: Result<AttachmentPreview, ClientError>,
) -> Result<Option<Vec<u8>>, ClientError> {
    preview?
        .png_base64
        .map(|data| {
            STANDARD
                .decode(data)
                .map_err(|_| ClientError::InvalidResponse)
        })
        .transpose()
}

pub(crate) async fn chunk(
    machine_id: String,
    directory_id: String,
    id: String,
    offset: u64,
) -> Result<AttachmentChunk, String> {
    let chunk = machines::connection(&machine_id)?
        .attachment_chunk(directory_id, id, offset)
        .await
        .map_err(describe)?;
    let bytes = STANDARD
        .decode(chunk.data_base64)
        .map_err(|_| describe(ClientError::InvalidResponse))?;
    if bytes.len() as u64 > chunk.total - offset || (bytes.is_empty() && offset < chunk.total) {
        return Err(describe(ClientError::InvalidResponse));
    }
    Ok(AttachmentChunk {
        bytes,
        total: chunk.total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::attachments::StoredAttachment;

    #[tokio::test]
    async fn attaching_a_saved_file_claims_its_id_or_copies_only_when_requested() {
        use kanto_client::in_process::{InProcessBody, InProcessConnection};
        use serde_json::json;

        for (source, copy, id) in [("here", false, "original"), ("there", true, "copy")] {
            let connection = InProcessConnection::from_dispatch(move |path, body, _| {
                let view = match path {
                    "/api/conversations/transcript" => {
                        assert_eq!(body["request"]["chat_id"], 7);
                        assert_eq!(body["request"]["through"], 0);
                        json!({
                            "project":{
                                "record":{"id":1,"title":"Here"},
                                "directory":{"id":"here","label":"Here","path":"here","record_id":1}
                            },
                            "entries":[]
                        })
                    }
                    "/api/conversations/draft/load" => {
                        assert_eq!(body, json!({"chat_id":7}));
                        json!({"chat_id":7,"revision":4,"text":"Keep this text"})
                    }
                    "/api/attachments/claim" | "/api/attachments/copy" => {
                        if copy {
                            assert_eq!(path, "/api/attachments/copy");
                            assert_eq!(
                                body["request"],
                                json!({"source_directory_id":"there","id":"original","target_directory_id":"here"})
                            );
                        } else {
                            assert_eq!(path, "/api/attachments/claim");
                            assert_eq!(body, json!({"workspace_id":"here","id":"original"}));
                        }
                        json!({
                            "file":{"id":id,"name":"note.txt","content_type":"text/plain","size":5},
                            "workspace_id":"here","sha256":"hash","retired":false
                        })
                    }
                    _ => panic!("unexpected call: {path}"),
                };
                Box::pin(
                    async move { Ok(InProcessBody::from_bytes(view.to_string().into_bytes())) },
                )
            });
            let attach = |revision, copy_to_chat| {
                attach_to_draft(
                    &connection,
                    7,
                    revision,
                    source.into(),
                    "original".into(),
                    copy_to_chat,
                )
            };
            assert!(attach(3, copy).await.is_err());
            if copy {
                assert_eq!(
                    attach(4, false).await.unwrap_err(),
                    "Couldn't attach the file. Try again."
                );
            }
            assert_eq!(attach(4, copy).await.unwrap().id, id);
        }
    }

    #[test]
    fn saved_pages_keep_the_directory_and_file_identity() {
        let file = |directory_id: &str, id: &str| Attachment {
            project_directory_id: directory_id.to_owned(),
            file: StoredAttachment {
                id: id.to_owned(),
                name: "notes.png".into(),
                content_type: "image/png".into(),
                size: 42,
            },
            chat_id: None,
            sha256: String::new(),
            retired: false,
        };
        let a = page("a", None, vec![file("a", "first")]).unwrap();
        let b = page("b", None, vec![file("b", "second")]).unwrap();
        assert_eq!(a.next_after.as_deref(), Some("first"));
        assert_eq!(b.next_after.as_deref(), Some("second"));
        assert_eq!(
            (&*a.rows[0].directory_id, &*a.rows[0].file.id),
            ("a", "first")
        );
        assert_eq!(
            (&*b.rows[0].directory_id, &*b.rows[0].file.id),
            ("b", "second")
        );
        assert!(page("a", None, vec![file("b", "second")]).is_err());
    }

    #[test]
    fn denied_preview_is_not_an_empty_success() {
        assert_eq!(
            decode_preview(Err(ClientError::Forbidden)),
            Err(ClientError::Forbidden)
        );
    }
}
