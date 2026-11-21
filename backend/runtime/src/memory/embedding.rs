//! Registered embedding backends. Chat providers remain authoritative for chat only.
pub use kanto_contracts::memory::{EmbeddingDescriptor, LOCAL_MINILM_DIMENSIONS, LOCAL_MINILM_ID};
use std::path::Path;
mod download;
pub mod provider;
use crate::identity::caller::AuthenticatedCaller;
pub use crate::storage::db::queries::settings_context_memory::EmbeddingRevisionConflict;

/// The single registered embedding descriptor, with its readiness probed on disk.
pub fn descriptor(data_dir: &Path) -> EmbeddingDescriptor {
    EmbeddingDescriptor {
        id: LOCAL_MINILM_ID.into(),
        label: "All MiniLM L6 v2".into(),
        source: "Local · FastEmbed".into(),
        dimensions: LOCAL_MINILM_DIMENSIONS,
        ready: local_model_ready(data_dir),
        provider: None,
    }
}

pub fn dimensions(descriptor_id: &str) -> Option<usize> {
    (descriptor_id == LOCAL_MINILM_ID).then_some(LOCAL_MINILM_DIMENSIONS)
}

/// One loaded model per installed runtime, replaced when its snapshot changes.
#[derive(Default)]
pub(crate) struct LocalModel {
    loaded: std::sync::Mutex<Option<(std::path::PathBuf, fastembed::TextEmbedding)>>,
}

impl LocalModel {
    pub(crate) fn embed(
        &self,
        data_dir: &Path,
        descriptor_id: &str,
        texts: Vec<String>,
    ) -> anyhow::Result<Vec<Vec<f32>>> {
        if descriptor_id != LOCAL_MINILM_ID {
            anyhow::bail!("Embedding descriptor is not registered.")
        }
        if texts.is_empty() || texts.len() > 128 {
            anyhow::bail!("Embedding batch must contain between 1 and 128 texts.")
        }
        if texts
            .iter()
            .any(|text| text.trim().is_empty() || text.len() > 64 * 1024)
        {
            anyhow::bail!("Embedding text is empty or too long.")
        }
        let root = snapshot(data_dir)?.canonicalize()?;
        let mut loaded = self
            .loaded
            .lock()
            .map_err(|_| anyhow::anyhow!("Local embedding model lock is poisoned."))?;
        if loaded.as_ref().is_none_or(|(path, _)| path != &root) {
            *loaded = Some((root.clone(), model_at(data_dir, &root)?));
        }
        let embeddings = loaded.as_mut().unwrap().1.embed(texts, None)?;
        if embeddings.is_empty()
            || embeddings.iter().any(|vector| {
                vector.len() != LOCAL_MINILM_DIMENSIONS || !vector.iter().all(|v| v.is_finite())
            })
        {
            anyhow::bail!("Embedding model returned an invalid vector batch.")
        }
        Ok(embeddings)
    }
}

fn local_model(data_dir: &Path) -> anyhow::Result<fastembed::TextEmbedding> {
    model_at(data_dir, &snapshot(data_dir)?)
}

/// Loads one snapshot folder of the model cache, so a new download is checked
/// before the refs file points at it.
pub(super) fn model_at(data_dir: &Path, root: &Path) -> anyhow::Result<fastembed::TextEmbedding> {
    let read = |file: &str, bound: u64| -> anyhow::Result<Vec<u8>> {
        let cache = data_dir.join("embedding-models").canonicalize()?;
        let path = root.join(file).canonicalize()?;
        anyhow::ensure!(
            path.starts_with(cache) && path.metadata()?.len() <= bound,
            "Local embedding artifact is outside its installation or exceeds bounds."
        );
        Ok(std::fs::read(path)?)
    };
    let model_name = fastembed::EmbeddingModel::AllMiniLML6V2;
    let mut model = fastembed::UserDefinedEmbeddingModel::new(
        read("model.onnx", 256 * 1024 * 1024)?,
        fastembed::TokenizerFiles {
            tokenizer_file: read("tokenizer.json", 16 * 1024 * 1024)?,
            config_file: read("config.json", 1024 * 1024)?,
            special_tokens_map_file: read("special_tokens_map.json", 1024 * 1024)?,
            tokenizer_config_file: read("tokenizer_config.json", 1024 * 1024)?,
        },
    );
    model.pooling = fastembed::TextEmbedding::get_default_pooling_method(&model_name);
    model.quantization = fastembed::TextEmbedding::get_quantization_mode(&model_name);
    // User-defined loading takes bytes and cannot retrieve missing model files.
    // No process-global model from another data root is used.
    Ok(fastembed::TextEmbedding::try_new_from_user_defined(
        model,
        Default::default(),
    )?)
}
fn snapshot(data_dir: &Path) -> anyhow::Result<std::path::PathBuf> {
    let repo = data_dir.join("embedding-models/models--Qdrant--all-MiniLM-L6-v2-onnx");
    let revision = std::fs::read_to_string(repo.join("refs/main"))?;
    let revision = revision.trim();
    anyhow::ensure!(
        !revision.is_empty()
            && revision.len() <= 128
            && revision.bytes().all(|c| c.is_ascii_hexdigit()),
        "Local embedding snapshot identity is invalid."
    );
    Ok(repo.join("snapshots").join(revision))
}
fn local_model_ready(data_dir: &Path) -> bool {
    let Ok(root) = snapshot(data_dir) else {
        return false;
    };
    let Ok(cache) = data_dir.join("embedding-models").canonicalize() else {
        return false;
    };
    [
        "model.onnx",
        "tokenizer.json",
        "config.json",
        "special_tokens_map.json",
        "tokenizer_config.json",
    ]
    .iter()
    .all(|file| {
        root.join(file)
            .canonicalize()
            .is_ok_and(|p| p.starts_with(&cache) && p.is_file())
    })
}

/// The installed runtime's SAME lifecycle owns explicit model initialization.
/// Accepted identity is durable before the network/cache effect; disconnect does
/// not restart it and unresolved restart outcomes remain single-flight.
pub async fn initialize_for_settings(
    database: crate::storage::db::Database,
    data_dir: std::path::PathBuf,
    live: AuthenticatedCaller,
    custody: crate::credentials::CredentialCustody,
    lifecycle: std::sync::Arc<crate::resources::RuntimeLifecycle>,
    operation_id: String,
    revision: i64,
    descriptor_id: String,
) -> anyhow::Result<kanto_contracts::memory::EmbeddingInitialization> {
    use crate::storage::db::queries::settings_context_memory as queries;
    live.require_resources(&database, live.principal().user_id(), &custody)?;
    anyhow::ensure!(
        std::sync::Arc::ptr_eq(live.owner(), &lifecycle) && live.resources().data_dir == data_dir,
        "Memory initialization belongs to another runtime."
    );
    live.verify().await?;
    let principal = live.principal().clone();
    anyhow::ensure!(
        principal.is_admin() && dimensions(&descriptor_id).is_some(),
        "Embedding initialization requires a registered descriptor and administrator."
    );
    anyhow::ensure!(
        std::env::var_os("HF_HOME").is_none(),
        "HF_HOME override is not supported for runtime-owned model initialization."
    );
    let db = database.clone();
    let id = operation_id.clone();
    let actor = principal.clone();
    let owner = lifecycle.clone();
    let (accepted, response) = tokio::sync::oneshot::channel();
    // Own the operation before committing its claim. Dropping the request cannot
    // leave an accepted initialization without a task to start or settle it.
    let task = lifecycle.spawn(crate::resources::OwnedWork::Effect, None, async move {
        match queries::claim_initialization(&db, actor.user_id(), &id, revision, &descriptor_id)
            .await
        {
            Ok(start) => {
                let _ = accepted.send(Ok(()));
                if !start {
                    return;
                }
            }
            Err(error) => {
                let _ = accepted.send(Err(error));
                return;
            }
        }
        let outcome = async {
            let transport =
                crate::configuration::network::NetworkSettings::new(db.clone(), custody)
                    .http_client(actor.user_id(), None, &Default::default(), download::now()?)
                    .await?;
            live.verify().await?;
            queries::start_initialization(&db, actor.user_id(), &id).await?;
            download::initialize(transport, db.clone(), live, id.clone(), data_dir, owner).await
        }
        .await;
        let state = match outcome {
            Ok(()) => "completed",
            Err(error) if error.is::<download::UnknownInitialization>() => "unknown",
            Err(_) => "failed",
        };
        let _ = queries::settle_initialization(&db, &id, state).await;
    });
    anyhow::ensure!(
        task.is_some(),
        "Runtime stopped before embedding initialization."
    );
    drop(task);
    response
        .await
        .map_err(|_| anyhow::anyhow!("Embedding initialization stopped."))??;
    queries::initialization(&database, principal.user_id(), &operation_id).await
}
/// Parent calls once during installed-runtime recovery, before serving requests.
/// No network effect is resumed from an incomplete initialization record.
pub async fn recover_initializations(
    database: &crate::storage::db::Database,
) -> anyhow::Result<u64> {
    crate::storage::db::queries::settings_context_memory::recover_initializations(database).await
}
/// Parent calls once during installed-runtime recovery, before serving requests.
/// Leases held by a stopped runtime return to pending.
pub async fn recover_embedding_jobs(
    database: &crate::storage::db::Database,
) -> anyhow::Result<u64> {
    let provider =
        crate::storage::db::queries::memory::provider_embeddings::recover(database).await?;
    Ok(provider
        + crate::storage::db::queries::memory::requeue_leased_embedding_jobs(database).await?)
}
pub async fn inspect_initialization(
    database: &crate::storage::db::Database,
    data_dir: &Path,
    principal: &crate::identity::Principal,
    operation_id: &str,
    lifecycle: &std::sync::Arc<crate::resources::RuntimeLifecycle>,
) -> anyhow::Result<kanto_contracts::memory::EmbeddingInitialization> {
    use crate::storage::db::queries::settings_context_memory as queries;
    let value = queries::initialization(database, principal.user_id(), operation_id).await?;
    let verified = if matches!(value.state.as_str(), "accepted" | "running" | "unknown")
        && local_model_ready(data_dir)
    {
        let root = data_dir.to_path_buf();
        match lifecycle.spawn_blocking_effect(None, move || local_model(&root).is_ok()) {
            Some(task) => task.await.unwrap_or(false),
            None => false,
        }
    } else {
        false
    };
    if verified {
        // Offline artifact verification reconciles the SAME operation. It does
        // not repeat GETs, inference or model initialization on the network.
        queries::settle_initialization(database, operation_id, "completed").await?;
        return queries::initialization(database, principal.user_id(), operation_id).await;
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_model_is_not_ready_and_offline_embedding_never_initializes_or_downloads() {
        let root =
            std::env::temp_dir().join(format!("kanto-missing-embedding-{}", uuid::Uuid::new_v4()));
        assert!(!descriptor(&root).ready);
        assert!(LocalModel::default()
            .embed(&root, LOCAL_MINILM_ID, vec!["exact 日本語".into()])
            .is_err());
        assert!(
            !root.exists(),
            "offline retrieval must not create/download a model"
        );
    }
    #[test]
    fn descriptor_identity_includes_dimensions() {
        assert_eq!(LOCAL_MINILM_ID, "local-all-minilm-l6-v2");
        assert_eq!(LOCAL_MINILM_DIMENSIONS, 384);
    }
}
