//! Runtime-owned ephemeral transfers. Bytes are spooled to owner-private,
//! anonymous files; memory is bounded by chunks, not an arbitrary file limit.
use super::{blob_store::files, blob_store::BlobStore, service, Failure};
use crate::{identity::Principal, storage::db::Database};
use anyhow::ensure;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use kanto_contracts::attachments::*;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::Write,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const LIFETIME: Duration = Duration::from_secs(10 * 60);
pub struct Uploads {
    // All map access runs on blocking workers: append holds this lock during disk IO.
    pending: Arc<Mutex<HashMap<String, Pending>>>,
    permits: Arc<tokio::sync::Semaphore>,
    cleanup: Mutex<Option<tokio::task::JoinHandle<()>>>,
}
struct Pending {
    owner: String,
    metadata: UploadStart,
    file: File,
    hash: Sha256,
    offset: u64,
    touched: Instant,
    _permit: tokio::sync::OwnedSemaphorePermit,
}
impl Default for Uploads {
    fn default() -> Self {
        Self {
            pending: Default::default(),
            permits: Arc::new(tokio::sync::Semaphore::new(4)),
            cleanup: Mutex::new(None),
        }
    }
}
fn entries(
    pending: &Mutex<HashMap<String, Pending>>,
) -> anyhow::Result<std::sync::MutexGuard<'_, HashMap<String, Pending>>> {
    let mut entries = pending.lock().map_err(|_| Failure::Invalid)?;
    entries.retain(|_, p| p.touched.elapsed() < LIFETIME);
    Ok(entries)
}
impl Drop for Uploads {
    fn drop(&mut self) {
        if let Some(task) = self.cleanup.get_mut().unwrap().take() {
            task.abort();
        }
    }
}
impl Uploads {
    fn start_cleanup(&self) {
        let mut cleanup = self.cleanup.lock().unwrap();
        if cleanup.is_some() {
            return;
        }
        let state = Arc::downgrade(&self.pending);
        *cleanup = Some(tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let Some(state) = state.upgrade() else {
                    break;
                };
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = entries(&state).map(drop);
                })
                .await;
            }
        }));
    }

    pub async fn start(
        &self,
        database: &Database,
        data_dir: &Path,
        principal: &Principal,
        metadata: UploadStart,
    ) -> anyhow::Result<UploadProgress> {
        service::authorize(database, principal, &metadata.project_directory_id).await?;
        ensure!(
            i64::try_from(metadata.size).is_ok()
                && !metadata.name.trim().is_empty()
                && metadata.name.len() <= 4096
                && !metadata.name.chars().any(char::is_control)
                && metadata.content_type.len() <= 127
                && !metadata.content_type.chars().any(char::is_control)
                && metadata.chat_id.is_none_or(|id| id > 0),
            Failure::Invalid
        );
        self.start_cleanup();
        let state = self.pending.clone();
        let permits = self.permits.clone();
        let owner = principal.user_id().to_owned();
        let directory = data_dir.join("attachment-staging");
        tokio::task::spawn_blocking(move || {
            let permit = {
                let _entries = entries(&state)?;
                permits.try_acquire_owned()?
            };
            let file = files::temporary(&directory)?;
            let id = format!("upload_{:032x}", rand::random::<u128>());
            entries(&state)?.insert(
                id.clone(),
                Pending {
                    owner,
                    metadata,
                    file,
                    hash: Sha256::new(),
                    offset: 0,
                    touched: Instant::now(),
                    _permit: permit,
                },
            );
            Ok(UploadProgress { id, offset: 0 })
        })
        .await?
    }
    pub async fn append(
        &self,
        database: &Database,
        principal: &Principal,
        project: &str,
        id: &str,
        offset: u64,
        data: &str,
    ) -> anyhow::Result<UploadProgress> {
        service::authorize(database, principal, project).await?;
        ensure!(
            data.len() <= ATTACHMENT_CHUNK_BYTES.div_ceil(3) * 4,
            Failure::Invalid
        );
        let chunk = STANDARD.decode(data).map_err(|_| Failure::Invalid)?;
        ensure!(
            !chunk.is_empty() && chunk.len() <= ATTACHMENT_CHUNK_BYTES,
            Failure::Invalid
        );
        let state = self.pending.clone();
        let owner = principal.user_id().to_owned();
        let project = project.to_owned();
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || {
            let mut entries = entries(&state)?;
            let pending = entries.get_mut(&id).ok_or(Failure::Forbidden)?;
            ensure!(
                pending.owner == owner && pending.metadata.project_directory_id == project,
                Failure::Forbidden
            );
            let end = offset
                .checked_add(chunk.len() as u64)
                .ok_or(Failure::Invalid)?;
            ensure!(
                offset == pending.offset
                    && i64::try_from(end).is_ok()
                    && (pending.metadata.size == 0 || end <= pending.metadata.size),
                Failure::Invalid
            );
            // A partial disk write is not resumable at an acknowledged offset.
            // Drop the whole transfer instead of accepting a corrupted retry.
            if let Err(error) = pending.file.write_all(&chunk) {
                entries.remove(&id);
                return Err(error.into());
            }
            pending.hash.update(&chunk);
            pending.offset = end;
            pending.touched = Instant::now();
            Ok(UploadProgress { id, offset: end })
        })
        .await?
    }
    pub async fn finish(
        &self,
        database: &Database,
        data_dir: &Path,
        blobs: &BlobStore,
        principal: &Principal,
        project: &str,
        id: &str,
    ) -> anyhow::Result<Attachment> {
        service::authorize(database, principal, project).await?;
        let state = self.pending.clone();
        let owner = principal.user_id().to_owned();
        let project = project.to_owned();
        let id = id.to_owned();
        let mut pending = tokio::task::spawn_blocking(move || {
            let mut entries = entries(&state)?;
            let pending = entries.get(&id).ok_or(Failure::Forbidden)?;
            ensure!(
                pending.owner == owner && pending.metadata.project_directory_id == project,
                Failure::Forbidden
            );
            ensure!(
                pending.metadata.size == 0 || pending.offset == pending.metadata.size,
                Failure::Invalid
            );
            Ok::<_, anyhow::Error>(entries.remove(&id).ok_or(Failure::Forbidden)?)
        })
        .await??;
        pending.metadata.size = pending.offset;
        let hash = data_encoding::HEXLOWER.encode(&pending.hash.finalize());
        // The permit and anonymous spool live through publication. Restart,
        // cancellation and expiry close their descriptors without visible files.
        service::publish(
            database,
            data_dir,
            blobs,
            principal,
            pending.metadata,
            pending.file,
            hash,
            None,
        )
        .await
    }
    pub async fn cancel(
        &self,
        database: &Database,
        principal: &Principal,
        project: &str,
        id: &str,
    ) -> anyhow::Result<()> {
        service::authorize(database, principal, project).await?;
        let state = self.pending.clone();
        let owner = principal.user_id().to_owned();
        let project = project.to_owned();
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || {
            let mut entries = entries(&state)?;
            let pending = entries.get(&id).ok_or(Failure::Forbidden)?;
            ensure!(
                pending.owner == owner && pending.metadata.project_directory_id == project,
                Failure::Forbidden
            );
            entries.remove(&id);
            Ok(())
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn fixture() -> (Database, Principal, String) {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        crate::identity::IdentityService::new(database.clone())
            .migrate()
            .await
            .unwrap();
        crate::projects::Projects::new(database.clone())
            .migrate()
            .await
            .unwrap();
        crate::storage::db::queries::conversations::migrate_chat_core(&database)
            .await
            .unwrap();
        crate::storage::db::queries::projects::migrate(&database)
            .await
            .unwrap();
        crate::storage::db::migrations::projects::migrate(&database)
            .await
            .unwrap();
        let pool = database.sqlite_pool().expect("sqlite fixture");
        sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('owner','owner','admin',true,1,1)").execute(pool).await.unwrap();
        (
            database,
            Principal::verified("owner".into(), "admin".into()),
            "project".into(),
        )
    }
    #[tokio::test]
    async fn expiry_closes_anonymous_spools_and_recovers_permits() {
        let root =
            std::env::temp_dir().join(format!("kanto-transfer-{:032x}", rand::random::<u128>()));
        let uploads = Uploads::default();
        uploads.pending.lock().unwrap().insert(
            "expired".into(),
            Pending {
                owner: "owner".into(),
                metadata: UploadStart {
                    project_directory_id: "project".into(),
                    chat_id: None,
                    name: "a".into(),
                    content_type: "text/plain".into(),
                    size: 1,
                },
                file: files::temporary(&root).unwrap(),
                hash: Sha256::new(),
                offset: 0,
                touched: Instant::now() - LIFETIME,
                _permit: uploads.permits.clone().try_acquire_owned().unwrap(),
            },
        );
        assert_eq!(uploads.permits.available_permits(), 3);
        uploads.start_cleanup();
        tokio::time::timeout(Duration::from_secs(5), async {
            while uploads.permits.available_permits() != 4 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(uploads.pending.lock().unwrap().is_empty());
        assert_eq!(uploads.permits.available_permits(), 4);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        std::fs::remove_dir(root).unwrap();
    }
    #[tokio::test]
    async fn contended_upload_operations_do_not_block_the_executor() {
        let (db, principal, _) = fixture().await;
        let root =
            std::env::temp_dir().join(format!("kanto-upload-lock-{:032x}", rand::random::<u128>()));
        std::fs::create_dir(&root).unwrap();
        let project = crate::projects::Projects::new(db.clone())
            .register(&principal, root.to_str().unwrap())
            .await
            .unwrap()
            .id;
        let uploads = Uploads::default();
        let metadata = UploadStart {
            project_directory_id: project.clone(),
            chat_id: None,
            name: "file".into(),
            content_type: "text/plain".into(),
            size: 1,
        };
        let upload = uploads
            .start(&db, &root, &principal, metadata.clone())
            .await
            .unwrap();
        let blobs = BlobStore::new(root.join("blobs")).unwrap();
        let state = uploads.pending.clone();
        let (locked_tx, locked_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let holder = tokio::task::spawn_blocking(move || {
            let _entries = state.lock().unwrap();
            locked_tx.send(()).unwrap();
            // A timeout also lets the unfixed implementation finish rather than hang.
            let _ = release_rx.recv_timeout(Duration::from_secs(2));
        });
        locked_rx.await.unwrap();
        let started = Instant::now();
        let ((start, finish, cancel), elapsed) = tokio::join!(
            async {
                tokio::join!(
                    uploads.start(&db, &root, &principal, metadata),
                    uploads.finish(&db, &root, &blobs, &principal, &project, &upload.id),
                    uploads.cancel(&db, &principal, &project, &upload.id),
                )
            },
            async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let elapsed = started.elapsed();
                let _ = release_tx.send(());
                elapsed
            },
        );
        holder.await.unwrap();
        assert!(
            elapsed < Duration::from_secs(1),
            "Executor stalled for {elapsed:?}"
        );
        assert!(start.is_ok());
        assert!(finish.is_err(), "Incomplete uploads cannot finish");
        assert!(cancel.is_ok());
        drop(uploads);
        drop(blobs);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn unknown_project_cannot_allocate() {
        let (db, principal, project) = fixture().await;
        let uploads = Uploads::default();
        let root = std::env::temp_dir().join(format!(
            "kanto-forbidden-transfer-{:032x}",
            rand::random::<u128>()
        ));
        assert!(uploads
            .start(
                &db,
                &root,
                &principal,
                UploadStart {
                    project_directory_id: project,
                    chat_id: None,
                    name: "file".into(),
                    content_type: "application/octet-stream".into(),
                    size: 1,
                }
            )
            .await
            .is_err());
        assert!(entries(&uploads.pending).unwrap().is_empty());
        assert!(!root.exists());
    }
}
