//! Explicit registered-model materialization through the SAME configured egress.
//! Fixed public origin/paths, no HF token/environment, provider account, script,
//! shell, automatic retries, inferred permission or alternate transport.
use super::{local_model, local_model_ready, model_at};
use crate::{
    configuration::network::CapturedHttpClient,
    resources::RuntimeLifecycle,
    storage::db::{queries::settings_context_memory as queries, Database},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
const REPOSITORY: &str = "Qdrant/all-MiniLM-L6-v2-onnx";
const MAX_REDIRECTS: usize = 5;
const FILES: [(&str, usize); 5] = [
    ("model.onnx", 256 * 1024 * 1024),
    ("tokenizer.json", 16 * 1024 * 1024),
    ("config.json", 1024 * 1024),
    ("special_tokens_map.json", 1024 * 1024),
    ("tokenizer_config.json", 1024 * 1024),
];
pub(super) fn now() -> anyhow::Result<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_secs()
        .try_into()?)
}
async fn get(
    client: &CapturedHttpClient,
    db: &Database,
    live: &crate::identity::caller::AuthenticatedCaller,
    operation: &str,
    url: String,
    bound: usize,
) -> anyhow::Result<Vec<u8>> {
    live.verify().await?;
    queries::initialization(db, live.principal().user_id(), operation).await?; // current enabled admin
                                                                               // Redirects are followed one hop at a time, so each hop goes through the captured
                                                                               // egress again and must stay on HTTPS. These requests carry no credentials.
    let mut url = url;
    let mut hops = 0;
    let mut response = loop {
        let response = client
            .request(reqwest::Method::GET, url.as_str())
            .timeout(Duration::from_secs(120))
            .send_with_final_guard(|| async { Ok(()) }, || live.verify())
            .await?;
        if !response.status().is_redirection() {
            break response.error_for_status()?;
        }
        hops += 1;
        anyhow::ensure!(
            hops <= MAX_REDIRECTS,
            "Embedding artifact has too many redirects."
        );
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| anyhow::anyhow!("Embedding artifact redirect has no location."))?;
        url = url::Url::parse(&url)?.join(location)?.to_string();
        anyhow::ensure!(
            url.starts_with("https://"),
            "Embedding artifact redirect is not HTTPS."
        );
    };
    anyhow::ensure!(
        response.url().scheme() == "https",
        "Embedding artifact redirect is not HTTPS."
    );
    if let Some(len) = response.content_length() {
        anyhow::ensure!(len <= bound as u64, "Embedding artifact exceeds bounds.");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        anyhow::ensure!(
            chunk.len() <= bound.saturating_sub(bytes.len()),
            "Embedding artifact exceeds bounds."
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
pub(super) async fn initialize(
    client: CapturedHttpClient,
    db: Database,
    live: crate::identity::caller::AuthenticatedCaller,
    operation: String,
    root: PathBuf,
    lifecycle: Arc<RuntimeLifecycle>,
) -> anyhow::Result<()> {
    // Already installed and verified means no GET; CPU validation is still
    // owned by this installed runtime's blocking effect lifecycle.
    if local_model_ready(&root) {
        let existing = root.clone();
        let task = lifecycle
            .spawn_blocking_effect(None, move || local_model(&existing).map(|_| ()))
            .ok_or_else(|| anyhow::anyhow!("Runtime stopped before model validation."))?;
        // An installed copy that no longer validates is replaced by the download below.
        if task.await.map_err(|_| UnknownInitialization)?.is_ok() {
            return Ok(());
        }
    }
    let metadata = get(
        &client,
        &db,
        &live,
        &operation,
        format!("https://huggingface.co/api/models/{REPOSITORY}/revision/main"),
        1024 * 1024,
    )
    .await?;
    let metadata: serde_json::Value = serde_json::from_slice(&metadata)?;
    let revision = metadata
        .get("sha")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Registered model revision is missing."))?
        .to_owned();
    anyhow::ensure!(
        !revision.is_empty()
            && revision.len() <= 128
            && revision.bytes().all(|v| v.is_ascii_hexdigit()),
        "Registered model revision is invalid."
    );
    let mut files = Vec::new();
    for (file, bound) in FILES {
        files.push((
            file,
            get(
                &client,
                &db,
                &live,
                &operation,
                format!("https://huggingface.co/{REPOSITORY}/resolve/{revision}/{file}"),
                bound,
            )
            .await?,
        ));
    }
    live.verify().await?;
    queries::initialization(&db, live.principal().user_id(), &operation).await?;
    // No installed canonical root/cache writes until ALL bounded bytes arrived
    // and current administrator authority was rechecked. Closure retains leases
    // even when the request or its async waiter disappears.
    let task = lifecycle
        .spawn_blocking_effect(None, move || install(&root, &revision, files))
        .ok_or_else(|| anyhow::anyhow!("Runtime stopped before model materialization."))?;
    task.await.map_err(|_| UnknownInitialization)??;
    Ok(())
}
#[derive(Debug)]
pub(super) struct UnknownInitialization;
impl std::fmt::Display for UnknownInitialization {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The owned model effect outcome is unknown.")
    }
}
impl std::error::Error for UnknownInitialization {}
fn directory(root: &Path, relative: &Path) -> anyhow::Result<PathBuf> {
    let canonical_root = root.canonicalize()?;
    let mut path = canonical_root.clone();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            anyhow::bail!("Unsafe registered model directory.");
        };
        path.push(name);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) => anyhow::ensure!(
                meta.is_dir() && !meta.file_type().is_symlink(),
                "Model directory is not installation-owned."
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::fs::create_dir(&path)?,
            Err(e) => return Err(e.into()),
        }
        anyhow::ensure!(
            path.canonicalize()?.starts_with(&canonical_root),
            "Model cache is outside its runtime."
        );
    }
    Ok(path)
}
fn atomic(path: &Path, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    let temporary = path.join(format!(".settings-{}", uuid::Uuid::new_v4()));
    let result = (|| -> anyhow::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path.join(name))?;
        std::fs::File::open(path)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}
fn install(root: &Path, revision: &str, files: Vec<(&str, Vec<u8>)>) -> anyhow::Result<()> {
    let repo = Path::new("embedding-models/models--Qdrant--all-MiniLM-L6-v2-onnx");
    let snapshot = directory(root, &repo.join("snapshots").join(revision))?;
    for (name, bytes) in files {
        atomic(&snapshot, name, &bytes)?;
    }
    // Check the new files before refs/main points at them, so a bad download never
    // becomes the installed model.
    model_at(root, &snapshot)?;
    let refs = directory(root, &repo.join("refs"))?;
    atomic(&refs, "main", revision.as_bytes())?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installation_rejects_symlinked_runtime_cache_and_never_follows_it() {
        #[cfg(unix)]
        {
            let root =
                std::env::temp_dir().join(format!("kanto-cache-owner-{}", uuid::Uuid::new_v4()));
            let other = root.join("other");
            std::fs::create_dir_all(&other).unwrap();
            std::os::unix::fs::symlink(&other, root.join("embedding-models")).unwrap();
            assert!(directory(&root, Path::new("embedding-models/refs")).is_err());
            assert!(!other.join("refs").exists());
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}
