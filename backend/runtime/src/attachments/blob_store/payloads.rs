//! Verified, disk-backed read windows. Cache capacity limits open resources,
//! never the number or size of attachments a user may store or send.
use super::*;
use anyhow::ensure;
use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Seek, Write},
};

type Key = (Option<String>, String, u64, String);
#[derive(Default)]
pub(super) struct Payloads {
    files: tokio::sync::Mutex<VecDeque<(Key, Arc<File>)>>,
}
impl Payloads {
    pub(super) async fn get(
        &self,
        store: &BlobStore,
        data_dir: &Path,
        key: Option<String>,
        inline: Vec<u8>,
        sha256: &str,
        size: u64,
    ) -> anyhow::Result<Arc<File>> {
        validate_sha256(sha256)?;
        ensure!(i64::try_from(size).is_ok(), "Invalid attachment metadata.");
        // Re-open/revalidate the backing object even on a cache hit. A replaced
        // path, symlink, changed object version or poisoned inline blob must not
        // be hidden by a previously valid decoded copy.
        let mut embedded = None;
        let version = match key.as_ref() {
            Some(key) => {
                use std::os::unix::fs::MetadataExt;
                store.resolve_key(key)?;
                let root = store.directory.clone();
                let key = key.clone();
                let file = tokio::task::spawn_blocking(move || files::open(&root, &key)).await??;
                let m = file.metadata()?;
                let version = format!(
                    "{}:{}:{}:{}:{}",
                    m.dev(),
                    m.ino(),
                    m.ctime(),
                    m.ctime_nsec(),
                    m.len()
                );
                embedded = Some(file);
                version
            }
            None => data_encoding::HEXLOWER.encode(&Sha256::digest(&inline)),
        };
        let identity = (key.clone(), sha256.to_owned(), size, version);
        {
            let mut cache = self.files.lock().await;
            if let Some(index) = cache.iter().position(|(k, _)| k == &identity) {
                let entry = cache.remove(index).expect("located entry");
                let file = entry.1.clone();
                cache.push_back(entry);
                return Ok(file);
            }
        }
        let directory = data_dir.join("attachment-staging");
        let bound = size
            .checked_add(size / 64)
            .and_then(|n| n.checked_add(65536))
            .ok_or_else(|| anyhow::anyhow!("Invalid attachment size."))?;
        let compressed = match key {
            Some(_) => {
                embedded.ok_or_else(|| anyhow::anyhow!("Missing verified blob descriptor."))?
            }
            None => {
                ensure!(
                    inline.len() as u64 <= bound,
                    "Compressed attachment exceeds its metadata."
                );
                let path = directory.clone();
                tokio::task::spawn_blocking(move || {
                    let mut file = files::temporary(&path)?;
                    file.write_all(&inline)?;
                    Ok::<_, anyhow::Error>(file)
                })
                .await??
            }
        };
        let expected_hash = sha256.to_owned();
        let file = tokio::task::spawn_blocking(move || {
            let mut compressed = compressed;
            ensure!(
                compressed.metadata()?.len() <= bound,
                "Compressed attachment exceeds its metadata."
            );
            compressed.rewind()?;
            let mut decoder = zstd::stream::read::Decoder::new(compressed)?;
            decoder.window_log_max(25)?; // Decoder working memory, not file size.
            let mut output = files::temporary(&directory)?;
            let mut hash = Sha256::new();
            let mut total = 0u64;
            let mut buffer = [0u8; 64 * 1024];
            loop {
                let n = decoder.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                total = total
                    .checked_add(n as u64)
                    .ok_or_else(|| anyhow::anyhow!("Invalid payload."))?;
                ensure!(total <= size, "Attachment payload exceeds its metadata.");
                hash.update(&buffer[..n]);
                output.write_all(&buffer[..n])?;
            }
            ensure!(
                total == size && data_encoding::HEXLOWER.encode(&hash.finalize()) == expected_hash,
                "Attachment payload integrity check failed."
            );
            output.rewind()?;
            Ok::<_, anyhow::Error>(Arc::new(output))
        })
        .await??;
        let mut cache = self.files.lock().await;
        if let Some((_, existing)) = cache.iter().find(|(k, _)| k == &identity) {
            return Ok(existing.clone());
        }
        if cache.len() == 4 {
            cache.pop_front();
        }
        cache.push_back((identity, file.clone()));
        Ok(file)
    }
}
