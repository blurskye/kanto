//! Selected-machine configuration shared by its authorized administrators.
//! No provider credentials or device appearance settings belong in this snapshot.
use crate::conversations::sessions::DefaultRuntimeSelection;
use serde::{Deserialize, Serialize};
mod context_editor;
pub mod operations;
pub use context_editor::*;
mod chat_budget;
pub use chat_budget::OrdinaryChatBudget;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppPreferences {
    pub display_name: String,
    pub custom_instructions: String,
    pub composer_motion: bool,
    #[serde(default)]
    pub composer_stick_to_bottom: bool,
    #[serde(default = "default_true")]
    pub subagents_enabled: bool,
    #[serde(default)]
    pub compaction: CompactionMode,
    #[serde(default)]
    pub codemode: Codemode,
    #[serde(default)]
    pub context: ContextPreferences,
    #[serde(default)]
    pub editor: EditorPreferences,
    #[serde(default)]
    pub search: SearchSettings,
    /// Explicit installed instruction selection; grants/discovery never inject text.
    #[serde(default)]
    pub instruction_bundles: Vec<crate::extension_settings::ExtensionRef>,
    /// Explicit saved per-root limits; absence never grants unlimited spending.
    #[serde(default)]
    pub chat_budget: Option<OrdinaryChatBudget>,
    /// Bot defaults. A project's own copy method overrides `bots.copy_method`.
    #[serde(default)]
    pub bots: crate::bots::BotPreferences,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SearchSettings {
    pub mode: SearchMode,
    pub providers: Vec<String>,
    pub combine_model: Option<SearchModel>,
    /// Exact model ids, or a trailing * for a model family. Exact matches win.
    pub model_overrides: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    #[default]
    Single,
    Combined,
    Raw,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchModel {
    pub provider_id: String,
    pub model_id: String,
}

impl SearchSettings {
    pub fn valid(&self) -> bool {
        let id =
            |s: &str| !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control);
        self.providers.len() <= 32
            && self.providers.iter().all(|s| id(s))
            && self
                .providers
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                == self.providers.len()
            && self.model_overrides.len() <= 128
            && self
                .model_overrides
                .iter()
                .all(|(model, provider)| id(model) && id(provider))
            && self
                .combine_model
                .as_ref()
                .is_none_or(|m| id(&m.provider_id) && id(&m.model_id))
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Codemode {
    /// Normal tool calls only.
    Off,
    /// Normal tools plus `exec`, which runs JavaScript on QuickJS.
    On,
    /// Everything runs through `exec`; the model sees only that tool.
    #[default]
    Only,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompactionMode {
    #[default]
    Harness,
    /// Prefer the adapter's native operation; unsupported capability uses the harness.
    Native,
}
impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            display_name: String::new(),
            custom_instructions: String::new(),
            composer_motion: true,
            composer_stick_to_bottom: false,
            subagents_enabled: true,
            compaction: CompactionMode::Harness,
            codemode: Codemode::Only,
            context: ContextPreferences::default(),
            editor: EditorPreferences::default(),
            search: SearchSettings::default(),
            instruction_bundles: Vec::new(),
            chat_budget: None,
            bots: Default::default(),
        }
    }
}
#[cfg(test)]
mod tests;
fn default_true() -> bool {
    true
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredAgent {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub is_main_agent: bool,
    #[serde(default)]
    pub is_subagent: bool,
    pub description: String,
    pub icon: String,
    pub provider: String,
    pub model: String,
    pub default_thinking_variant: String,
    pub prompt: String,
    /// None inherits all available tools; an empty list disables tools.
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    #[serde(default)]
    pub tail: Option<TailFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<crate::providers::pools::ModelSelection>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TailFile {
    pub path: String,
    pub every_turns: u16,
}
impl Default for TailFile {
    fn default() -> Self {
        Self {
            path: "tail.md".into(),
            every_turns: 10,
        }
    }
}
impl TailFile {
    pub fn valid(&self) -> bool {
        (1..=1000).contains(&self.every_turns)
            && !self.path.is_empty()
            && self.path.len() <= 4096
            && !self.path.contains('\\')
            && !self.path.chars().any(char::is_control)
            && self
                .path
                .split('/')
                .all(|part| !matches!(part, "" | "." | ".."))
    }
}
pub fn valid_machine_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

/// Id of the built-in Sisyphus profile that a fresh install seeds.
pub const SISYPHUS_AGENT_ID: &str = "coding";
pub const REVIEWER_AGENT_ID: &str = "reviewer";

/// The main agent a run uses when it names none: Sisyphus while it is still a
/// main agent, otherwise the first main agent in list order. `agents` lists
/// `(id, is_main_agent)` in list order. None when no main agent is left.
pub fn default_main_agent_id<'a>(
    agents: impl IntoIterator<Item = (&'a str, bool)>,
) -> Option<&'a str> {
    let mut first = None;
    for (id, is_main) in agents {
        if !is_main {
            continue;
        }
        if id == SISYPHUS_AGENT_ID {
            return Some(id);
        }
        first = first.or(Some(id));
    }
    first
}

/// One coherent revision covers preferences, independent profile roles and defaults.
/// Revision zero is never a writable observation.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Configuration {
    pub revision: i64,
    /// A shared Kanto label, never an OS hostname or authorization identity.
    /// Omitted by older clients; the daemon preserves its current name on save.
    #[serde(default)]
    pub machine_name: Option<String>,
    pub preferences: AppPreferences,
    pub agents: Vec<StoredAgent>,
    pub default_runtime: Option<DefaultRuntimeSelection>,
}
