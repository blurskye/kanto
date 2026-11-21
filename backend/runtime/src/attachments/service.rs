use crate::attachments::blob_store;
use crate::attachments::codec;
use crate::attachments::Failure;
use crate::identity::Principal;
use crate::storage::db::{Database, Transaction};
use anyhow::ensure;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use kanto_contracts::attachments::{
    Attachment, AttachmentChunk, AttachmentPreview, StoredAttachment, UploadAttachment,
    ATTACHMENT_CHUNK_BYTES,
};
use sha2::{Digest, Sha256};
use std::path::Path;
pub(crate) static WORKERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
/// Native image input is read whole and base64-encoded for the model, so its size is bounded first.
const NATIVE_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
/// Text pages fit the model's 24,000-character tool budget with room for the continuation marker.
const TEXT_PAGE_BYTES: usize = 20 * 1024;
pub async fn authorize(
    database: &Database,
    principal: &Principal,
    project_directory: &str,
) -> anyhow::Result<()> {
    ensure!(
        !project_directory.is_empty() && project_directory.len() <= 256,
        Failure::Invalid
    );
    ensure!(
        crate::identity::IdentityService::new(database.clone())
            .user_role(principal.user_id())
            .await?
            .as_deref()
            == Some("admin"),
        Failure::Forbidden
    );
    crate::projects::Projects::new(database.clone())
        .authorize(principal, project_directory)
        .await
        .map_err(|_| Failure::Forbidden)?;
    Ok(())
}

/// One authorized attachment in the caller's frozen project scope. Hidden or
/// other-principal ids fail closed rather than returning another scope's row.
pub async fn scoped(
    database: &Database,
    principal: &Principal,
    project_directory: &str,
    id: &str,
) -> anyhow::Result<Attachment> {
    authorize(database, principal, project_directory).await?;
    crate::storage::db::queries::attachments::scoped_attachment(
        database,
        principal.user_id(),
        project_directory,
        id,
    )
    .await
}

/// First page of the caller's scoped attachments, oldest id first.
pub async fn list(
    database: &Database,
    principal: &Principal,
    project_directory: &str,
    after: Option<&str>,
) -> anyhow::Result<Vec<Attachment>> {
    authorize(database, principal, project_directory).await?;
    crate::storage::db::queries::attachments::list_scoped_attachment_page(
        database,
        principal.user_id(),
        project_directory,
        after,
    )
    .await
}

/// Retire one attachment inside the caller's scope. The query predicate repeats
/// the principal and directory so a stale admission cannot retire another owner.
pub async fn retire(
    database: &Database,
    principal: &Principal,
    project_directory: &str,
    id: &str,
) -> anyhow::Result<()> {
    authorize(database, principal, project_directory).await?;
    crate::storage::db::queries::attachments::retire_scoped_attachment(
        database,
        principal.user_id(),
        project_directory,
        id,
    )
    .await
}
pub async fn upload(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    principal: &Principal,
    request: UploadAttachment,
    run: Option<&str>,
) -> anyhow::Result<Attachment> {
    authorize(database, principal, &request.project_directory_id).await?;
    ensure!(
        request.name.len() <= 4096 && request.content_type.len() <= 127,
        Failure::Invalid
    );
    ensure!(request.chat_id.is_none_or(|id| id > 0), Failure::Invalid);
    let prepared = stage(database, data_dir, blobs, principal, &request).await?;
    publish_prepared(database, principal, prepared, run).await
}

/// Decodes and stores one upload without publishing it. It waits for a worker permit
/// rather than failing, since generated media is already paid for. The permit is taken
/// before decoding, so waiting requests hold no decoded bytes. Nothing is visible to any
/// scope until a publication writer inserts it.
pub(crate) async fn stage(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    principal: &Principal,
    request: &UploadAttachment,
) -> anyhow::Result<Prepared> {
    let _permit = WORKERS.acquire().await?;
    let bytes = STANDARD
        .decode(&request.data_base64)
        .map_err(|_| Failure::Invalid)?;
    let size = bytes.len() as u64;
    let sha256 = data_encoding::HEXLOWER.encode(&Sha256::digest(&bytes));
    let directory = data_dir.join("attachment-staging");
    let file = tokio::task::spawn_blocking(move || {
        use std::io::{Seek, Write};
        let mut file = blob_store::files::temporary(&directory)?;
        file.write_all(&bytes)?;
        file.rewind()?;
        Ok::<_, anyhow::Error>(file)
    })
    .await??;
    prepare(
        database,
        data_dir,
        blobs,
        principal,
        kanto_contracts::attachments::UploadStart {
            project_directory_id: request.project_directory_id.clone(),
            chat_id: request.chat_id,
            name: request.name.clone(),
            content_type: request.content_type.clone(),
            size,
        },
        file,
        sha256,
    )
    .await
}

/// Validated metadata and stored bytes for one attachment. Nothing is visible to any
/// scope until a caller inserts it in its own transaction.
pub(crate) struct Prepared {
    pub(crate) attachment: Attachment,
    pub(crate) location: blob_store::BlobLocation,
}

/// Checks the upload and stores its compressed bytes. Callers commit the metadata.
/// Size limits for model input apply where a run reads the file, not here.
pub(crate) async fn prepare(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    principal: &Principal,
    request: kanto_contracts::attachments::UploadStart,
    mut file: std::fs::File,
    sha256: String,
) -> anyhow::Result<Prepared> {
    authorize(database, principal, &request.project_directory_id).await?;
    ensure!(
        i64::try_from(request.size).is_ok() && file.metadata()?.len() == request.size,
        Failure::Invalid
    );
    let name = codec::clean_name(&request.name);
    ensure!(!name.chars().any(char::is_control), Failure::Invalid);
    let content_type = codec::clean_content_type(&request.content_type, &name);
    ensure!(
        !content_type.chars().any(char::is_control),
        Failure::Invalid
    );
    let a = Attachment {
        file: StoredAttachment {
            id: format!("att_{:032x}", rand::random::<u128>()),
            name,
            content_type,
            size: request.size,
        },
        project_directory_id: request.project_directory_id,
        chat_id: request.chat_id,
        sha256,
        retired: false,
    };
    let directory = data_dir.join("attachment-staging");
    let compressed = tokio::task::spawn_blocking(move || {
        use std::io::Seek;
        file.rewind()?;
        let mut compressed = blob_store::files::temporary(&directory)?;
        zstd::stream::copy_encode(file, &mut compressed, 3)?;
        compressed.rewind()?;
        Ok::<_, anyhow::Error>(compressed)
    })
    .await??;
    let location = blobs.put_file(&a.sha256, compressed).await?;
    Ok(Prepared {
        attachment: a,
        location,
    })
}

/// Stores a file as a new attachment and commits its scope. `run` names the run that
/// produced it, so that run may refer to it again.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn publish(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    principal: &Principal,
    request: kanto_contracts::attachments::UploadStart,
    file: std::fs::File,
    sha256: String,
    run: Option<&str>,
) -> anyhow::Result<Attachment> {
    let prepared = prepare(database, data_dir, blobs, principal, request, file, sha256).await?;
    publish_prepared(database, principal, prepared, run).await
}

/// Commits a staged attachment with its scope. The caller's admin role and project grant
/// are read in this same writer, after every wait, so a grant revoked since staging
/// publishes nothing.
pub(crate) async fn publish_prepared(
    database: &Database,
    principal: &Principal,
    prepared: Prepared,
    run: Option<&str>,
) -> anyhow::Result<Attachment> {
    let mut tx = database.write_transaction().await?;
    crate::storage::db::queries::credentials::named::authorize(
        &mut tx,
        principal.user_id(),
        Some(prepared.attachment.project_directory_id.as_str()),
        true,
    )
    .await?;
    insert_prepared_in(&mut tx, principal.user_id(), &prepared, run).await?;
    tx.commit().await?;
    Ok(prepared.attachment)
}

/// Inserts a staged attachment's metadata and scope in the caller's writer. The caller
/// reads its own original proof in that writer before it calls this.
pub(crate) async fn insert_prepared_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    prepared: &Prepared,
    run: Option<&str>,
) -> anyhow::Result<()> {
    crate::storage::db::queries::attachments::insert_scoped_attachment_in(
        tx,
        principal,
        &prepared.attachment,
        crate::storage::db::queries::attachments::BlobPointer {
            backend_id: &prepared.location.backend_id,
            object_key: &prepared.location.object_key,
            stored_size: prepared.location.stored_size,
        },
        run,
    )
    .await
}

/// Publishes a file a run wrote to disk, such as a browser screenshot. Its hash is
/// computed here, and the caller removes the file afterwards.
pub(crate) async fn publish_file(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    principal: &Principal,
    request: kanto_contracts::attachments::UploadStart,
    file: std::fs::File,
    run: Option<&str>,
) -> anyhow::Result<Attachment> {
    let (file, sha256) = tokio::task::spawn_blocking(move || {
        use std::io::{Read, Seek};
        let mut file = file;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        file.rewind()?;
        Ok::<_, anyhow::Error>((file, data_encoding::HEXLOWER.encode(&hasher.finalize())))
    })
    .await??;
    publish(
        database, data_dir, blobs, principal, request, file, sha256, run,
    )
    .await
}

async fn payload_file(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    a: &Attachment,
) -> anyhow::Result<std::sync::Arc<std::fs::File>> {
    let (_, _, size, inline, key, backend_id) =
        crate::storage::db::queries::attachments::attachment_payload_metadata(database, &a.file.id)
            .await?
            .ok_or(Failure::Forbidden)?;
    ensure_local_payload(&backend_id, key.as_deref())?;
    ensure!(size >= 0 && size as u64 == a.file.size, Failure::Invalid);
    blobs
        .attachment_file(data_dir, key, inline, &a.sha256, a.file.size)
        .await
}

/// A native image above the model's input bound cannot be sent with a message. Stored
/// images may be larger, so only a selected one is refused here.
fn ensure_sendable_image(attachment: &Attachment, selected: bool) -> anyhow::Result<()> {
    ensure!(
        !(selected && attachment.file.is_image() && attachment.file.size > NATIVE_IMAGE_BYTES),
        "Image attachments above 20 MiB cannot be sent to the model; attach a smaller image."
    );
    Ok(())
}

/// A key recorded by the retired external object-store backend (or any other
/// non-local provenance) must never resolve through the local blob root:
/// prefix-less remote keys can be byte-identical to local content-addressed
/// keys. Inline rows and legacy rows without provenance stay readable through
/// their own bytes.
fn ensure_local_payload(backend_id: &str, key: Option<&str>) -> anyhow::Result<()> {
    ensure!(
        key.is_none() || backend_id.is_empty() || backend_id == "embedded",
        "Attachment payload was stored by the retired external backend '{backend_id}'; export or re-upload it before reading it as a local file."
    );
    Ok(())
}

async fn range(
    file: std::sync::Arc<std::fs::File>,
    offset: u64,
    limit: usize,
) -> anyhow::Result<Vec<u8>> {
    tokio::task::spawn_blocking(move || {
        use std::os::unix::fs::FileExt;
        let size = file.metadata()?.len();
        ensure!(offset <= size, Failure::Invalid);
        let length = (size - offset).min(limit as u64) as usize;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(length)?;
        bytes.resize(length, 0);
        file.read_exact_at(&mut bytes, offset)?;
        Ok(bytes)
    })
    .await?
}
pub async fn read(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    principal: &Principal,
    project_directory: &str,
    id: &str,
    offset: u64,
) -> anyhow::Result<AttachmentChunk> {
    authorize(database, principal, project_directory).await?;
    let _permit = WORKERS.acquire().await?;
    let a = {
        crate::storage::db::queries::attachments::scoped_attachment(
            database,
            principal.user_id(),
            project_directory,
            id,
        )
        .await?
    };
    ensure!(!a.retired, Failure::Forbidden);
    ensure!(offset <= a.file.size, Failure::Invalid);
    let bytes = range(
        payload_file(database, data_dir, blobs, &a).await?,
        offset,
        ATTACHMENT_CHUNK_BYTES,
    )
    .await?;
    Ok(AttachmentChunk {
        id: id.into(),
        offset,
        total: a.file.size,
        data_base64: STANDARD.encode(bytes),
    })
}
pub async fn preview(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    principal: &Principal,
    project_directory: &str,
    id: &str,
    expanded: bool,
) -> anyhow::Result<AttachmentPreview> {
    authorize(database, principal, project_directory).await?;
    let a = crate::storage::db::queries::attachments::scoped_attachment(
        database,
        principal.user_id(),
        project_directory,
        id,
    )
    .await?;
    ensure!(!a.retired, Failure::Forbidden);
    let png_base64 = if a.file.size > super::preview::MAX_INPUT_BYTES {
        None
    } else if a.file.is_image() {
        let _permit = WORKERS.acquire().await?;
        super::preview::render(
            payload_file(database, data_dir, blobs, &a).await?,
            if expanded { 2048 } else { 256 },
        )
        .await
    } else if a.file.is_video() {
        let _permit = WORKERS.acquire().await?;
        super::preview::video::render(
            payload_file(database, data_dir, blobs, &a).await?,
            &a.file.content_type,
            &a.sha256,
            expanded,
        )
        .await
    } else {
        None
    };
    Ok(AttachmentPreview {
        id: id.into(),
        png_base64,
    })
}
pub async fn claim(
    database: &Database,
    principal: &Principal,
    project_directory: &str,
    id: &str,
) -> anyhow::Result<Attachment> {
    authorize(database, principal, project_directory).await?;
    let hash = id.strip_prefix("att_").ok_or(Failure::Invalid)?;
    ensure!(
        matches!(hash.len(), 32 | 64) && hash.bytes().all(|v| v.is_ascii_hexdigit()),
        Failure::Invalid
    );
    match crate::storage::db::queries::attachments::scoped_attachment(
        database,
        principal.user_id(),
        project_directory,
        id,
    )
    .await
    {
        Ok(attachment) => {
            ensure!(!attachment.retired, Failure::Forbidden);
            return Ok(attachment);
        }
        Err(error)
            if hash.len() == 64
                && matches!(error.downcast_ref::<Failure>(), Some(Failure::Forbidden)) => {}
        Err(error) => return Err(error),
    }
    // Only unscoped legacy IDs can acquire a new scope. The insert cannot take
    // over an existing ID, even when the caller cannot see its scope.
    crate::storage::db::queries::attachments::claim_legacy_attachment(
        database,
        principal.user_id(),
        project_directory,
        id,
        hash,
    )
    .await?;
    crate::storage::db::queries::attachments::scoped_attachment(
        database,
        principal.user_id(),
        project_directory,
        id,
    )
    .await
}
/// Called before chat/run effects. Historical attachment references are explicitly
/// reauthorized; a shared chat or guessed content hash grants no private payload.
pub async fn freeze(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    principal: &Principal,
    request: &crate::runs::context::AdmittedRunRequest,
) -> anyhow::Result<Vec<Attachment>> {
    let mut ids = request.attachment_ids.clone();
    if request.chat_id > 0 {
        ids.extend(crate::runs::context::attachment_ids(database, request).await?);
    }
    let mut seen = std::collections::BTreeSet::new();
    ids.retain(|id| seen.insert(id.clone()));
    ensure!(ids.iter().all(|id| id.len() <= 80), Failure::Invalid);
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let project_directory = request
        .project_directory_id
        .as_deref()
        .ok_or(Failure::Forbidden)?;
    authorize(database, principal, project_directory).await?;
    let mut rows = Vec::new();
    for id in ids {
        let original_project;
        let scope = if request.attachment_ids.contains(&id) {
            project_directory
        } else {
            original_project = crate::storage::db::queries::attachments::historical_project(
                database,
                principal.user_id(),
                &id,
            )
            .await?;
            authorize(database, principal, &original_project).await?;
            &original_project
        };
        let a = crate::storage::db::queries::attachments::scoped_attachment(
            database,
            principal.user_id(),
            scope,
            &id,
        )
        .await?;
        if a.retired {
            // An old reference to a deleted Saved file must not block later messages.
            // Only a file selected for this message fails the turn.
            ensure!(!request.attachment_ids.contains(&id), Failure::Forbidden);
            continue;
        }
        // Stored images may exceed the model input bound. A selected one is refused now,
        // before the run starts.
        ensure_sendable_image(&a, request.attachment_ids.contains(&id))?;
        // Only a newly selected attachment is checked now, and binary inputs are
        // references: their bytes are verified when a tool actually reads them.
        if request.attachment_ids.contains(&id) && (a.file.is_image() || a.file.is_text()) {
            let _permit = WORKERS.acquire().await?;
            let file = payload_file(database, data_dir, blobs, &a).await?;
            let bytes = range(file.clone(), 0, 12).await?;
            let text_valid = if a.file.is_text() {
                tokio::task::spawn_blocking(move || codec::validate_text(&file)).await??
            } else {
                true
            };
            let valid = match a.file.content_type.as_str() {
                "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                "image/jpeg" => bytes.starts_with(&[0xff, 0xd8, 0xff]),
                "image/gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
                "image/webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
                _ if a.file.is_text() => text_valid,
                // Binary files are retained exactly, not mislabeled as model-native media.
                _ => true,
            };
            ensure!(valid, Failure::Invalid);
        }
        rows.push(a);
    }
    Ok(rows)
}
/// The stored bytes of one attachment a run may read. A frozen attachment comes from the
/// run's manifest and stays readable after retirement, because retirement only hides
/// future reads and admissions. With `produced_by`, the root of that run may also name
/// an attachment it produced in the same project; retired produced attachments are refused.
async fn run_source(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    request: &crate::runs::context::AdmittedRunRequest,
    produced_by: Option<&str>,
    id: &str,
) -> anyhow::Result<(Attachment, std::sync::Arc<std::fs::File>)> {
    let principal = request
        .execution_principal
        .as_deref()
        .ok_or(Failure::Forbidden)?;
    let project_directory = request
        .project_directory_id
        .as_deref()
        .ok_or(Failure::Forbidden)?;
    let mut frozen = request.attachments.iter().find(|a| a.file.id == id);
    let steered;
    if frozen.is_none() {
        if let Some(run) = produced_by {
            steered = crate::storage::db::queries::tasks::steering::applied_attachment(
                database, run, principal, id,
            )
            .await?;
            frozen = steered
                .as_ref()
                .filter(|file| file.project_directory_id == project_directory);
        }
    }
    ensure!(
        crate::identity::IdentityService::new(database.clone())
            .user_role(principal)
            .await?
            .as_deref()
            == Some("admin"),
        Failure::Forbidden
    );
    let a = match (frozen, produced_by) {
        (Some(frozen), _) => {
            let stored = crate::storage::db::queries::attachments::scoped_attachment(
                database,
                principal,
                &frozen.project_directory_id,
                id,
            )
            .await?;
            let owner = Principal::verified(principal.into(), "admin".into());
            authorize(database, &owner, &frozen.project_directory_id).await?;
            ensure!(
                stored.file == frozen.file && stored.sha256 == frozen.sha256,
                Failure::Forbidden
            );
            frozen.clone()
        }
        (None, Some(run)) => {
            let produced = crate::storage::db::queries::attachments::run_produced_attachment(
                database,
                principal,
                project_directory,
                run,
                id,
            )
            .await?
            .ok_or(Failure::Forbidden)?;
            ensure!(!produced.retired, Failure::Forbidden);
            produced
        }
        (None, None) => return Err(Failure::Forbidden.into()),
    };
    let _permit = WORKERS.acquire().await?;
    let file = payload_file(database, data_dir, blobs, &a).await?;
    Ok((a, file))
}

async fn run_file(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    request: &crate::runs::context::AdmittedRunRequest,
    id: &str,
) -> anyhow::Result<std::sync::Arc<std::fs::File>> {
    Ok(run_source(database, data_dir, blobs, request, None, id)
        .await?
        .1)
}

/// An attachment a run may send to a browser file chooser: one in its manifest, or one
/// its root produced in the same project. Other attachments never match.
pub async fn run_upload_file(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    request: &crate::runs::context::AdmittedRunRequest,
    run: &str,
    id: &str,
) -> anyhow::Result<(Attachment, std::sync::Arc<std::fs::File>)> {
    run_source(database, data_dir, blobs, request, Some(run), id).await
}

/// A scoped attachment for one person's browser file chooser, in the chosen project.
pub async fn scoped_upload_file(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    principal: &Principal,
    project_directory: &str,
    id: &str,
) -> anyhow::Result<(Attachment, std::sync::Arc<std::fs::File>)> {
    let a = scoped(database, principal, project_directory, id).await?;
    ensure!(!a.retired, Failure::Forbidden);
    let _permit = WORKERS.acquire().await?;
    let file = payload_file(database, data_dir, blobs, &a).await?;
    Ok((a, file))
}

pub async fn run_bytes(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    request: &crate::runs::context::AdmittedRunRequest,
    id: &str,
) -> anyhow::Result<Vec<u8>> {
    let file = run_file(database, data_dir, blobs, request, id).await?;
    let size = usize::try_from(file.metadata()?.len())?;
    ensure!(
        (size as u64) <= NATIVE_IMAGE_BYTES,
        "Image attachment exceeds the 20 MiB native input limit."
    );
    range(file, 0, size).await
}
/// Exact bounded bytes for binary-aware tools, never an implicit transcription.
pub async fn run_base64(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    request: &crate::runs::context::AdmittedRunRequest,
    run: Option<&str>,
    id: &str,
    offset: u64,
) -> anyhow::Result<String> {
    let (_, file) = run_source(database, data_dir, blobs, request, run, id).await?;
    let total = file.metadata()?.len();
    let bytes = range(file, offset, 16 * 1024).await?;
    let end = offset + bytes.len() as u64;
    Ok(serde_json::json!({
        "attachment_id": id, "encoding": "base64", "offset": offset,
        "total": total, "next_offset": end, "eof": end == total,
        "data": STANDARD.encode(bytes),
    })
    .to_string())
}

pub async fn run_text(
    database: &Database,
    data_dir: &Path,
    blobs: &blob_store::BlobStore,
    request: &crate::runs::context::AdmittedRunRequest,
    run: Option<&str>,
    id: &str,
    offset: u64,
) -> anyhow::Result<String> {
    let (a, file) = run_source(database, data_dir, blobs, request, run, id).await?;
    ensure!(a.file.is_text(), "Binary attachment: request encoding base64 for exact bytes. Native media understanding is not implied.");
    let total = file.metadata()?.len();
    let bytes = range(file, offset, TEXT_PAGE_BYTES).await?;
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(error) if error.error_len().is_none() && offset + (bytes.len() as u64) < total => {
            std::str::from_utf8(&bytes[..error.valid_up_to()])?
        }
        Err(_) => return Err(Failure::Invalid.into()),
    };
    let end = offset + text.len() as u64;
    let mut result = text.to_owned();
    if end < total {
        result.push_str(&format!(
            "\n[More attachment text available; next byte offset {end}]"
        ));
    }
    Ok(result)
}

#[cfg(test)]
mod provenance_tests {
    use super::ensure_local_payload;

    #[test]
    fn legacy_inline_and_embedded_rows_resolve_locally() {
        assert!(ensure_local_payload("", None).is_ok());
        assert!(ensure_local_payload("", Some("objects/abc")).is_ok());
        assert!(ensure_local_payload("embedded", None).is_ok());
        assert!(ensure_local_payload("embedded", Some("objects/abc")).is_ok());
    }

    #[test]
    fn external_provenance_is_refused_even_with_a_prefix_less_key() {
        let error = ensure_local_payload("s3:bucket", Some("objects/abc")).unwrap_err();
        assert!(error.to_string().contains("s3:bucket"), "{error}");
        let error = ensure_local_payload("s3", Some("objects/abc")).unwrap_err();
        assert!(error.to_string().contains("s3"), "{error}");
    }
}

#[cfg(test)]
mod sendable_tests {
    use super::*;

    fn image(size: u64) -> Attachment {
        Attachment {
            file: StoredAttachment {
                id: "att_image".into(),
                name: "photo.png".into(),
                content_type: "image/png".into(),
                size,
            },
            project_directory_id: "dir-a".into(),
            chat_id: None,
            sha256: "ab".repeat(32),
            retired: false,
        }
    }

    #[test]
    fn only_a_selected_image_over_the_model_bound_is_refused() {
        assert!(ensure_sendable_image(&image(NATIVE_IMAGE_BYTES + 1), true).is_err());
        assert!(ensure_sendable_image(&image(NATIVE_IMAGE_BYTES), true).is_ok());
        // Stored but not selected: the file stays available; only a send is refused.
        assert!(ensure_sendable_image(&image(NATIVE_IMAGE_BYTES + 1), false).is_ok());
    }
}

/// Explicit per-output save. Both source custody and destination grant are
/// checked again inside the original caller's writer. No chat/project move occurs.
pub async fn copy(
    resources: &crate::resources::RuntimeResources,
    caller: &crate::identity::caller::AuthenticatedCaller,
    request: kanto_contracts::attachments::CopyAttachment,
) -> anyhow::Result<Attachment> {
    ensure!(caller.runtime_matches(resources), Failure::Forbidden);
    let database = &resources.store.database;
    let principal = caller.principal();
    authorize(database, principal, &request.source_directory_id).await?;
    authorize(database, principal, &request.target_directory_id).await?;
    ensure!(
        request.source_directory_id != request.target_directory_id && !request.id.is_empty(),
        Failure::Invalid
    );
    let projects = crate::projects::Projects::new(database.clone());
    #[cfg(unix)]
    {
        projects
            .frozen_root(principal.user_id(), &request.source_directory_id)
            .await?;
        projects
            .frozen_root(principal.user_id(), &request.target_directory_id)
            .await?;
    }
    #[cfg(not(unix))]
    anyhow::bail!("Project file access is unavailable on this platform.");
    let id = format!(
        "att_{}",
        data_encoding::HEXLOWER.encode(&Sha256::digest(format!(
            "{}\0{}\0{}",
            principal.user_id(),
            request.id,
            request.target_directory_id
        )))
    );
    let mut tx = database.write_transaction().await?;
    caller.verify_in_transaction(&mut tx).await?;
    let copied = crate::storage::db::queries::attachments::copy_in(
        &mut tx,
        principal.user_id(),
        &request,
        &id,
    )
    .await?;
    caller.verify_in_transaction(&mut tx).await?;
    tx.commit().await?;
    Ok(copied)
}
