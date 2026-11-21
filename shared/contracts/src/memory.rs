//! Durable memory wire contracts: records, settings and the requests that create
//! or change them. Storage, embedding and prompt assembly belong to the runtime.
use crate::providers::pools::ModelSelection;
use serde::{Deserialize, Serialize};
pub mod operations;

/// Largest memory file accepted by the settings editor, in bytes.
pub const MAX_FILE_BYTES: usize = 256 * 1024;

/// Registered local embedding descriptor identity.
pub const LOCAL_MINILM_ID: &str = "local-all-minilm-l6-v2";
pub const LOCAL_MINILM_DIMENSIONS: usize = 384;

/// Exact provider/account/model and explicit consent to send owned memory text.
/// The revision is the Settings revision at which this space was selected.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderEmbeddingConsent {
    pub provider_id: String,
    pub account_id: String,
    pub model_id: String,
    pub protocol: crate::providers::catalog::ModelProtocol,
    pub dimensions: usize,
    pub consented_revision: i64,
}

/// Client-crossing view of a registered embedding backend.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EmbeddingDescriptor {
    pub id: String,
    pub label: String,
    pub source: String,
    pub dimensions: usize,
    pub ready: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderEmbeddingConsent>,
}

/// Client-crossing view of the configured semantic index backend.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VectorBackendStatus {
    pub kind: String,
    pub label: String,
    pub configured: bool,
    pub source: String,
}

/// Who handles memory for the chat. `File` keeps one markdown file per user, which
/// every chat loads, and the main agent edits it. `Direct` keeps records that the
/// main agent searches and edits, with the pinned records as the profile. `Agent`
/// hands the records to a dedicated memory agent that the main agent asks and tells.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryMode {
    #[default]
    Off,
    File,
    Direct,
    Agent,
}

impl MemoryMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::File => "file",
            Self::Direct => "direct",
            Self::Agent => "agent",
        }
    }

    /// Whether any memory operation runs in this mode.
    pub const fn enabled(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Whether memory records take part: search, profile and embeddings. File
    /// mode is one markdown file and never reads or writes the records.
    pub const fn uses_records(self) -> bool {
        matches!(self, Self::Direct | Self::Agent)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    Fact,
    Preference,
    Lesson,
    Decision,
}

impl MemoryKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fact => "Fact",
            Self::Preference => "Preference",
            Self::Lesson => "Lesson",
            Self::Decision => "Decision",
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fact => "fact",
            Self::Preference => "preference",
            Self::Lesson => "lesson",
            Self::Decision => "decision",
        }
    }
}

/// A forgotten memory keeps its last version with empty content; history is
/// never rewritten.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryLifecycle {
    Active,
    Deleted,
}

impl MemoryLifecycle {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Deleted => "deleted",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryScope {
    /// Only the chat it was saved in.
    Session,
    /// Every chat in the project it was saved from.
    #[serde(rename = "workspace")]
    Project,
    /// Every chat of the user who saved it.
    User,
}

impl MemoryScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Project => "workspace",
            Self::User => "user",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemorySource {
    pub source_type: String,
    pub chat_id: i64,
    #[serde(default)]
    pub call_id: Option<String>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredMemory {
    pub id: String,
    pub version: u64,
    pub scope: MemoryScope,
    /// Chat for session scope, project for project scope, and 0 for user scope.
    pub scope_id: i64,
    /// Principal that owns a user-scope memory; empty for other scopes.
    pub owner_id: String,
    pub title: String,
    /// Lowercase path such as `personal/health`; empty at the top level.
    pub folder: String,
    pub kind: MemoryKind,
    /// Plain sentence saying when a preference or lesson applies.
    pub when: Option<String>,
    pub content: String,
    /// Pinned memories are included in every run's profile.
    pub pinned: bool,
    pub lifecycle: MemoryLifecycle,
    pub provenance: String,
    pub sources: Vec<MemorySource>,
    #[serde(default)]
    pub desired_embedding_space: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemorySettings {
    pub mode: MemoryMode,
    /// Model the memory agent runs on; None uses the chat's own model.
    #[serde(default)]
    pub agent_model: Option<ModelSelection>,
    /// Approximate token budget for the profile added to each run.
    pub context_budget_tokens: u32,
    #[serde(default)]
    pub embedding_descriptor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_embedding: Option<ProviderEmbeddingConsent>,
}

impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            mode: MemoryMode::Off,
            agent_model: None,
            context_budget_tokens: 2_000,
            embedding_descriptor: None,
            provider_embedding: None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RememberMemoryRequest {
    pub chat_id: i64,
    pub title: String,
    pub folder: String,
    pub kind: MemoryKind,
    #[serde(default)]
    pub when: Option<String>,
    pub content: String,
    #[serde(default)]
    pub pinned: bool,
    /// None saves to the user scope.
    #[serde(default)]
    pub scope: Option<MemoryScope>,
    pub mutation_id: String,
    #[serde(default)]
    pub call_id: Option<String>,
    #[serde(default)]
    pub provenance: Option<String>,
}

/// Full replacement of the editable fields; the scope never changes.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UpdateMemoryRequest {
    pub chat_id: i64,
    pub id: String,
    pub expected_version: u64,
    pub title: String,
    pub folder: String,
    pub kind: MemoryKind,
    #[serde(default)]
    pub when: Option<String>,
    pub content: String,
    pub pinned: bool,
    pub mutation_id: String,
    #[serde(default)]
    pub provenance: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemorySettingsSnapshot {
    pub revision: i64,
    pub settings: crate::memory::MemorySettings,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryIndexState {
    #[serde(default)]
    pub unknown: u64,
    pub pending: u64,
    pub leased: u64,
    pub failed: u64,
    pub committed: u64,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingInitializationState {
    Accepted,
    Running,
    Completed,
    Failed,
    Unknown,
}
impl EmbeddingInitializationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
    pub fn from_stored(value: &str) -> Option<Self> {
        Some(match value {
            "accepted" => Self::Accepted,
            "running" => Self::Running,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "unknown" => Self::Unknown,
            _ => return None,
        })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EmbeddingInitialization {
    pub operation_id: String,
    pub descriptor_id: String,
    pub state: EmbeddingInitializationState,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryPage {
    pub records: Vec<crate::memory::StoredMemory>,
    pub more: bool,
}
