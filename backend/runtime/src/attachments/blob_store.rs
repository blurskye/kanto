//! Immutable payload storage backed by the local filesystem of the machine
//! that owns the installation. External object storage is not a supported
//! backend; a recorded external choice is refused instead of silently
//! redirecting custody to a new local root.

use crate::credentials::store::CredentialStore;
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[cfg(unix)]
pub mod files;
mod payloads;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobLocation {
    pub backend_id: String,
    pub object_key: String,
    pub stored_size: u64,
}

/// Content-addressed payloads kept in one owner-private directory. Every
/// write is atomic, every read revalidates the descriptor-relative path and
/// decompressed identity, and reads serve ranges without loading the whole
/// attachment.
#[derive(Clone)]
pub struct BlobStore {
    root: PathBuf,
    payloads: Arc<payloads::Payloads>,
    #[cfg(unix)]
    directory: Arc<std::fs::File>,
}

impl BlobStore {
    /// Opens (and creates) the local payload root with owner-only custody.
    pub fn new(root: impl Into<PathBuf>) -> anyhow::Result<Self> {
        let root = root.into();
        #[cfg(unix)]
        {
            let directory = Arc::new(files::root(&root)?);
            Ok(Self {
                root,
                directory,
                payloads: Default::default(),
            })
        }
        #[cfg(not(unix))]
        anyhow::bail!("Protected local blob storage is unavailable on this platform.")
    }

    /// Resolves the configured local payload root. A configured external
    /// backend fails closed with its recorded settings and credentials left
    /// untouched: attachments stored there are not reinterpreted as (or
    /// copied over) local files.
    pub fn from_effective_config(
        data_dir: &Path,
        credential_store: &CredentialStore,
    ) -> anyhow::Result<Self> {
        let kind = credential_store
            .effective_setting("KANTO_STORAGE_KIND", "storage.kind", "embedded")?
            .value;
        match kind.trim() {
            "embedded" | "" => {
                let default = data_dir.join("blobs").display().to_string();
                let root = credential_store
                    .effective_setting("KANTO_STORAGE_PATH", "storage.path", &default)?
                    .value;
                Self::new(root)
            }
            other => anyhow::bail!(
                "Object storage backend {other:?} is not supported: Kanto stores attachments only in local files on this machine. \
                 The recorded setting, credentials and object keys were preserved. Export those objects with a compatible tool, then \
                 remove the stored storage settings before saving a local storage path."
            ),
        }
    }

    pub(super) async fn attachment_file(
        &self,
        data_dir: &Path,
        key: Option<String>,
        inline: Vec<u8>,
        sha256: &str,
        size: u64,
    ) -> anyhow::Result<Arc<std::fs::File>> {
        self.payloads
            .get(self, data_dir, key, inline, sha256, size)
            .await
    }

    /// Publish a compressed file without holding its payload in memory.
    pub async fn put_file(
        &self,
        sha256: &str,
        mut file: std::fs::File,
    ) -> anyhow::Result<BlobLocation> {
        use std::io::Seek;
        validate_sha256(sha256)?;
        file.rewind()?;
        let stored_size = file.metadata()?.len();
        let object_key = object_key(sha256);
        self.resolve_key(&object_key)?;
        let root = self.directory.clone();
        let key = object_key.clone();
        tokio::task::spawn_blocking(move || files::put_reader(&root, &key, &mut file)).await??;
        Ok(BlobLocation {
            backend_id: "embedded".into(),
            object_key,
            stored_size,
        })
    }

    pub async fn put(&self, sha256: &str, bytes: Vec<u8>) -> anyhow::Result<BlobLocation> {
        validate_sha256(sha256)?;
        let store = self.clone();
        let hash = sha256.to_owned();
        tokio::task::spawn_blocking(move || store.put_blocking(&hash, &bytes)).await?
    }

    pub async fn get(&self, object_key: &str) -> anyhow::Result<Vec<u8>> {
        self.get_bounded(object_key, 64 * 1024 * 1024).await
    }

    pub async fn get_bounded(&self, object_key: &str, limit: usize) -> anyhow::Result<Vec<u8>> {
        self.resolve_key(object_key)?;
        #[cfg(unix)]
        {
            let root = self.directory.clone();
            let key = object_key.to_owned();
            tokio::task::spawn_blocking(move || files::read(&root, &key, limit)).await?
        }
        #[cfg(not(unix))]
        anyhow::bail!("Protected blob reads unavailable.")
    }

    /// The directory retained by this storage owner, including external local storage.
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub async fn delete(&self, object_key: &str) -> anyhow::Result<()> {
        self.resolve_key(object_key)?;
        #[cfg(unix)]
        {
            let root = self.directory.clone();
            let key = object_key.to_owned();
            tokio::task::spawn_blocking(move || files::delete(&root, &key)).await?
        }
        #[cfg(not(unix))]
        anyhow::bail!("Protected blob deletion unavailable.")
    }

    pub async fn health_check(&self) -> anyhow::Result<()> {
        let bytes = format!("kanto-storage-health-{}", std::process::id()).into_bytes();
        let hash = data_encoding::HEXLOWER.encode(&Sha256::digest(&bytes));
        let location = self.put(&hash, bytes.clone()).await?;
        let loaded = self.get(&location.object_key).await?;
        self.delete(&location.object_key).await?;
        if loaded != bytes {
            anyhow::bail!("local object storage returned different bytes")
        }
        Ok(())
    }

    fn put_blocking(&self, sha256: &str, bytes: &[u8]) -> anyhow::Result<BlobLocation> {
        let object_key = object_key(sha256);
        self.resolve_key(&object_key)?;
        #[cfg(unix)]
        files::put(&self.directory, &object_key, bytes)?;
        #[cfg(not(unix))]
        anyhow::bail!("Protected blob writes unavailable.");
        Ok(BlobLocation {
            backend_id: "embedded".into(),
            object_key,
            stored_size: bytes.len() as u64,
        })
    }

    fn resolve_key(&self, key: &str) -> anyhow::Result<PathBuf> {
        let hash = key
            .strip_prefix("sha256/")
            .and_then(|value| value.rsplit('/').next())
            .and_then(|value| value.strip_suffix(".zst"))
            .ok_or_else(|| anyhow::anyhow!("invalid embedded object key"))?;
        validate_sha256(hash)?;
        let expected = object_key(hash);
        if key != expected {
            anyhow::bail!("invalid embedded object key")
        }
        Ok(self.root.join(key))
    }
}

fn object_key(sha256: &str) -> String {
    format!("sha256/{}/{}/{}.zst", &sha256[..2], &sha256[2..4], sha256)
}

fn validate_sha256(value: &str) -> anyhow::Result<()> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        anyhow::bail!("invalid SHA-256 object identity")
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("kanto-blob-{name}-{:032x}", rand::random::<u128>()))
    }

    fn temporary_store(name: &str) -> BlobStore {
        BlobStore::new(temporary_root(name)).unwrap()
    }

    fn digest(bytes: &[u8]) -> String {
        data_encoding::HEXLOWER.encode(&Sha256::digest(bytes))
    }

    fn compressed_file(bytes: &[u8]) -> std::fs::File {
        use std::io::{Seek, Write};
        let path = std::env::temp_dir().join(format!(
            "kanto-blob-fixture-{:032x}.zst",
            rand::random::<u128>()
        ));
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        zstd::stream::copy_encode(bytes, &mut file, 3).unwrap();
        file.flush().unwrap();
        file.rewind().unwrap();
        // The store reads this open handle; the disposable path is unlinked
        // immediately so the fixture leaves no named temporary behind.
        std::fs::remove_file(&path).unwrap();
        file
    }

    #[tokio::test]
    async fn embedded_store_round_trips_and_deduplicates() {
        let store = temporary_store("round-trip");
        let bytes = b"stored once".to_vec();
        let hash = digest(&bytes);
        let first = store.put(&hash, bytes.clone()).await.unwrap();
        let second = store.put(&hash, bytes.clone()).await.unwrap();

        assert_eq!(first, second);
        assert_eq!(first.backend_id, "embedded");
        assert_eq!(store.get(&first.object_key).await.unwrap(), bytes);
    }

    #[test]
    fn object_keys_are_content_addressed() {
        let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let key = object_key(hash);
        assert_eq!(key, format!("sha256/01/23/{hash}.zst"));
        assert!(validate_sha256(hash).is_ok());
        assert!(validate_sha256("../../secret").is_err());
        assert!(validate_sha256(&hash.to_uppercase()).is_err());
    }

    #[tokio::test]
    async fn embedded_health_check_writes_reads_and_deletes() {
        temporary_store("health").health_check().await.unwrap();
    }

    /// A key recorded by an external backend is never reinterpreted as a
    /// local path or fabricated as an empty file. Prefix-less external keys
    /// are byte-identical to local keys, so this boundary is enforced at the
    /// blob store for every spelling it can see; row-level `backend_id`
    /// provenance is checked by the attachment service.
    #[tokio::test]
    async fn external_object_keys_are_never_reinterpreted_as_local_files() {
        let root = temporary_root("external-key");
        let store = BlobStore::new(&root).unwrap();
        let hash = "ab".repeat(32);
        let remote_key = format!("kanto/{}", object_key(&hash));

        assert!(store.get(&remote_key).await.is_err());
        assert!(store.delete(&remote_key).await.is_err());
        assert!(store
            .attachment_file(&root, Some(remote_key.clone()), Vec::new(), &hash, 0)
            .await
            .is_err());
        assert!(!root.join(&remote_key).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A published attachment keeps its identity across a store restart; ranged
    /// reads serve exact slices and the payload hash is rechecked before any
    /// bytes are handed out. Deletion removes only the addressed object.
    #[tokio::test]
    async fn restart_rereads_retained_payloads_and_deletes_one_object() {
        use std::io::Read;
        use std::os::unix::fs::FileExt;

        let installation = temporary_root("restart");
        let credential_store = CredentialStore::open_in(&installation).unwrap();
        let bytes: Vec<u8> = (0..256 * 1024).map(|i| (i % 251) as u8).collect();
        let hash = digest(&bytes);
        let second: Vec<u8> = b"second attachment".to_vec();
        let second_hash = digest(&second);

        let store = BlobStore::from_effective_config(&installation, &credential_store).unwrap();
        let location = store
            .put_file(&hash, compressed_file(&bytes))
            .await
            .unwrap();
        let kept = store
            .put_file(&second_hash, compressed_file(&second))
            .await
            .unwrap();
        drop(store);

        // A restart composes a fresh store over the retained local root.
        let reopened = BlobStore::from_effective_config(&installation, &credential_store).unwrap();
        let file = reopened
            .attachment_file(
                &installation,
                Some(location.object_key.clone()),
                Vec::new(),
                &hash,
                bytes.len() as u64,
            )
            .await
            .unwrap();
        let mut whole = Vec::new();
        file.try_clone().unwrap().read_to_end(&mut whole).unwrap();
        assert_eq!(whole, bytes, "restart rereads the verified payload");

        let mut head = [0u8; 4096];
        file.read_exact_at(&mut head, 0).unwrap();
        assert_eq!(&head[..], &bytes[..4096]);
        let offset = 100_000u64;
        let mut window = [0u8; 32 * 1024];
        file.read_exact_at(&mut window, offset).unwrap();
        assert_eq!(
            &window[..],
            &bytes[offset as usize..offset as usize + window.len()]
        );

        // The hash check is part of the read, not only the write.
        assert!(reopened
            .attachment_file(
                &installation,
                Some(location.object_key.clone()),
                Vec::new(),
                &second_hash,
                bytes.len() as u64,
            )
            .await
            .is_err());

        reopened.delete(&location.object_key).await.unwrap();
        assert!(reopened.get(&location.object_key).await.is_err());
        let retained = reopened
            .attachment_file(
                &installation,
                Some(kept.object_key.clone()),
                Vec::new(),
                &second_hash,
                second.len() as u64,
            )
            .await
            .unwrap();
        let mut kept_bytes = Vec::new();
        retained
            .try_clone()
            .unwrap()
            .read_to_end(&mut kept_bytes)
            .unwrap();
        assert_eq!(
            kept_bytes, second,
            "deleting one object leaves unrelated attachments intact"
        );

        std::fs::remove_dir_all(&installation).unwrap();
    }
}
