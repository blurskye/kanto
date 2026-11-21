//! Durable bots. A bot is a persistent teammate: its own identity, its own
//! standing instructions and its own threads. The agent it runs on is only the
//! model-facing power source, so one bot outlives any single agent revision.
use crate::providers::pools::ModelSelection;
use serde::{Deserialize, Serialize};

/// What a bot must ask about before acting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BotScope {
    Project(String),
    AllProjects,
    Commands,
    Secret(String),
    Messages,
}

impl BotScope {
    pub fn key(&self) -> String {
        match self {
            Self::Project(id) => format!("project:{id}"),
            Self::AllProjects => "project:*".into(),
            Self::Commands => "commands".into(),
            Self::Secret(name) => format!("secret:{name}"),
            Self::Messages => "messages".into(),
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "project:*" => Some(Self::AllProjects),
            "commands" => Some(Self::Commands),
            "messages" => Some(Self::Messages),
            _ => match key.split_once(':') {
                Some(("project", id)) if !id.is_empty() => Some(Self::Project(id.into())),
                Some(("secret", name)) if !name.is_empty() => Some(Self::Secret(name.into())),
                _ => None,
            },
        }
    }
}

impl Serialize for BotScope {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.key())
    }
}

impl<'de> Deserialize<'de> for BotScope {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let key = String::deserialize(deserializer)?;
        Self::from_key(&key).ok_or_else(|| serde::de::Error::custom("unknown bot scope"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotAsk {
    pub id: String,
    pub run_id: String,
    pub bot_id: String,
    pub chat_id: i64,
    pub call_id: Option<String>,
    pub scope: BotScope,
    pub action: String,
    pub command: Option<String>,
    pub created_at: i64,
    pub answer: Option<BotAskAnswer>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotAskAnswer {
    Allowed,
    DeniedByYou,
    Stopped,
}

impl BotAsk {
    pub const fn lead(&self) -> &'static str {
        match self.answer {
            Some(answer) => answer.lead(),
            None => "Waiting for your OK",
        }
    }
}

impl BotAskAnswer {
    pub const fn lead(self) -> &'static str {
        match self {
            Self::Allowed => "You allowed",
            Self::DeniedByYou => "You denied",
            Self::Stopped => "Not answered, the run stopped",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToolWaiting {
    BotAsk { ask_id: String },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct AnswerBotAsk {
    pub allow: bool,
}

/// Where a bot's commands and file tools run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EngineConfig {
    /// This computer, as the signed-in user.
    #[default]
    Host,
    /// This computer inside a sandbox: only granted projects and the bot's own
    /// home folder keep changes.
    Sandbox {
        #[serde(default)]
        network: bool,
    },
    /// A rootless container on this computer.
    Container {
        image: String,
        #[serde(default)]
        network: bool,
    },
    /// A virtual machine with its own disk.
    VirtualMachine {
        image: VmImage,
        cpus: u8,
        memory_mb: u32,
    },
    /// Another computer, reached over ssh with a saved key.
    Remote {
        host: String,
        port: u16,
        user: String,
        key_secret: String,
    },
}

/// The disk image a virtual machine starts from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VmImage {
    /// An image file the user chose.
    Path(String),
    Debian,
    Arch,
}

impl EngineConfig {
    /// The stable key for this engine. It matches the `kind` tag in stored JSON.
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Sandbox { .. } => "sandbox",
            Self::Container { .. } => "container",
            Self::VirtualMachine { .. } => "virtual_machine",
            Self::Remote { .. } => "remote",
        }
    }
    /// Plain name for the editor, the bot list and status lines.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Host => "This computer",
            Self::Sandbox { .. } => "Sandbox (bwrap)",
            Self::Container { .. } => "Container",
            Self::VirtualMachine { .. } => "Virtual machine",
            Self::Remote { .. } => "Remote computer",
        }
    }
    /// The one line a bot's prompt gets about where its commands run.
    pub const fn prompt_line(&self) -> Option<&'static str> {
        match self {
            Self::Host => Some("Your commands run on this computer."),
            Self::Sandbox { .. } => None,
            Self::Container { .. } => Some("Your commands run in a container on this computer."),
            Self::VirtualMachine { .. } => Some("Your commands run in a virtual machine."),
            Self::Remote { .. } => Some("Your commands run on another computer."),
        }
    }
}

/// Whether a bot works in the project folder itself or in its own copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantMode {
    Live,
    Copy,
}

impl GrantMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Copy => "copy",
        }
    }
}

/// How a bot's copy of a project is made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyMethod {
    /// A git worktree on the bot's own branch; plain folders fall back to a copy.
    #[default]
    Worktree,
    /// Every file that is not ignored by `.gitignore`.
    PlainCopy,
}

impl CopyMethod {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Worktree => "worktree",
            Self::PlainCopy => "plain_copy",
        }
    }
    pub fn from_key(value: &str) -> Self {
        match value {
            "plain_copy" => Self::PlainCopy,
            _ => Self::Worktree,
        }
    }
}

/// Bot defaults kept with the machine configuration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BotPreferences {
    /// Used for every project that does not set its own copy method.
    pub copy_method: CopyMethod,
}

/// One project a bot may use, and whether it works live or in a copy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectGrant {
    pub project_id: String,
    pub mode: GrantMode,
}

/// Which projects a bot may touch. Empty grants reach nothing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotProjects {
    /// Exactly these projects.
    Some(Vec<ProjectGrant>),
    /// Every current and future project; `copy` decides live or copy for all.
    All { copy: bool },
}

impl Default for BotProjects {
    fn default() -> Self {
        Self::Some(Vec::new())
    }
}

/// Keep only asks for scopes this bot still has.
pub fn kept_asks(asks: &[BotScope], projects: &BotProjects, secrets: &[String]) -> Vec<BotScope> {
    asks.iter()
        .filter(|scope| match scope {
            BotScope::Project(id) => match projects {
                BotProjects::Some(grants) => grants.iter().any(|grant| &grant.project_id == id),
                BotProjects::All { .. } => false,
            },
            BotScope::AllProjects => matches!(projects, BotProjects::All { .. }),
            BotScope::Secret(name) => secrets.contains(name),
            BotScope::Commands | BotScope::Messages => true,
        })
        .cloned()
        .collect()
}

/// What one bot changed in its own copy of one project, not yet in the project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotChange {
    pub bot_id: String,
    pub project_id: String,
    /// The bot's copy folder.
    pub path: String,
    /// What the copy is: a git worktree or a plain folder copy.
    pub method: CopyMethod,
    /// The bot's branch, for a worktree copy.
    pub branch: Option<String>,
    pub files: u32,
    pub added: u32,
    pub removed: u32,
    /// The first six changed files.
    pub paths: Vec<String>,
    /// The bot's newest chat in this project.
    pub chat_id: Option<i64>,
    /// Unix seconds of the newest change.
    pub updated_at: i64,
}

/// Which bot copy to discard or merge.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotChangeTarget {
    pub bot_id: String,
    pub project_id: String,
}

/// A durable teammate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bot {
    pub id: String,
    pub name: String,
    /// Bounded raster avatar data URL, or a legacy/default icon label.
    pub icon: String,
    /// Draws the generated face when `icon` is not a picture; New look rolls a fresh one.
    #[serde(default)]
    pub avatar_seed: String,
    /// The bot's own standing instructions, layered under the agent prompt.
    pub instructions: String,
    /// The agent that powers this bot (custom instructions + default model).
    pub agent_id: String,
    /// An exact override. With no override or provider/model pin, follow the agent.
    #[serde(default)]
    pub model_selection: Option<ModelSelection>,
    pub provider: String,
    pub model: String,
    pub thinking_variant: String,
    /// Where this bot's commands and file tools run.
    #[serde(default)]
    pub engine: EngineConfig,
    #[serde(default)]
    pub ask_first: Vec<BotScope>,
    /// Saved secret names this bot's runs may use. Values are never stored here.
    #[serde(default)]
    pub secrets: Vec<String>,
    #[serde(default)]
    pub projects: BotProjects,
    /// Increases on every saved edit; never derived from a timestamp.
    /// Legacy run snapshots without a revision cannot be used for an update.
    #[serde(default)]
    pub revision: i64,
    pub created_at: i64,
}

impl Bot {
    /// The prompt block a bot contributes to its own runs.
    pub fn prompt(&self) -> String {
        let mut prompt = format!(
            "You are {}, a durable teammate the user keeps.",
            self.name.trim()
        );
        if let Some(line) = self.engine.prompt_line() {
            prompt.push_str("\n\n");
            prompt.push_str(line);
        }
        if !self.instructions.trim().is_empty() {
            prompt.push_str("\n\nYour standing instructions:\n");
            prompt.push_str(&self.instructions);
        }
        prompt
    }
}

/// Everything a create page collects; the runtime owns the identity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewBot {
    pub name: String,
    #[serde(default)]
    pub icon: String,
    /// Draws the generated face when `icon` is not a picture; New look rolls a fresh one.
    #[serde(default)]
    pub avatar_seed: String,
    #[serde(default)]
    pub instructions: String,
    pub agent_id: String,
    #[serde(default)]
    pub model_selection: Option<ModelSelection>,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub thinking_variant: String,
    #[serde(default)]
    pub engine: EngineConfig,
    #[serde(default)]
    pub ask_first: Vec<BotScope>,
    /// Saved secret names the bot may use, by name. Values are never sent here.
    #[serde(default)]
    pub secrets: Vec<String>,
    #[serde(default)]
    pub projects: BotProjects,
}

/// Replace a bot's editable fields only if they still match the opened version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateBot {
    pub id: String,
    pub expected_revision: i64,
    pub draft: NewBot,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bot_scopes_round_trip_through_their_keys() {
        let scopes = vec![
            BotScope::Project("lab".into()),
            BotScope::AllProjects,
            BotScope::Commands,
            BotScope::Secret("GITHUB_TOKEN".into()),
            BotScope::Messages,
        ];
        let keys = serde_json::json!([
            "project:lab",
            "project:*",
            "commands",
            "secret:GITHUB_TOKEN",
            "messages"
        ]);
        assert_eq!(serde_json::to_value(&scopes).unwrap(), keys);
        assert_eq!(
            serde_json::from_value::<Vec<BotScope>>(keys).unwrap(),
            scopes
        );
    }

    #[test]
    fn kept_asks_follow_current_grants_and_secret_names() {
        let asks = [
            BotScope::Project("lab".into()),
            BotScope::AllProjects,
            BotScope::Secret("KEY".into()),
            BotScope::Commands,
            BotScope::Messages,
        ];
        let projects = BotProjects::Some(vec![ProjectGrant {
            project_id: "lab".into(),
            mode: GrantMode::Live,
        }]);
        assert_eq!(
            kept_asks(&asks, &projects, &["KEY".into()]),
            [
                asks[0].clone(),
                asks[2].clone(),
                BotScope::Commands,
                BotScope::Messages
            ]
        );
        assert_eq!(
            kept_asks(&asks, &BotProjects::All { copy: false }, &[]),
            [
                BotScope::AllProjects,
                BotScope::Commands,
                BotScope::Messages
            ]
        );
        assert_eq!(
            kept_asks(&asks, &BotProjects::default(), &[]),
            [BotScope::Commands, BotScope::Messages]
        );
    }

    #[test]
    fn bot_updates_require_a_revision_but_creation_does_not() {
        let draft = serde_json::json!({"name":"Teammate", "agent_id":"agent"});
        assert!(serde_json::from_value::<NewBot>(draft.clone()).is_ok());
        assert!(serde_json::from_value::<UpdateBot>(serde_json::json!({
            "id":"bot", "draft":draft
        }))
        .is_err());
        let update: UpdateBot = serde_json::from_value(serde_json::json!({
            "id":"bot", "expected_revision":7, "draft":draft
        }))
        .unwrap();
        assert_eq!(update.expected_revision, 7);
        assert!(update.draft.ask_first.is_empty());
        assert!(serde_json::from_value::<UpdateBot>(serde_json::json!({
            "id":"bot", "expected_revision":7, "draft":draft, "principal_id":"other"
        }))
        .is_err());
    }

    #[test]
    fn the_face_seed_defaults_to_empty_and_travels_with_the_draft() {
        let draft = serde_json::json!({"name":"Teammate", "agent_id":"agent"});
        assert_eq!(
            serde_json::from_value::<NewBot>(draft).unwrap().avatar_seed,
            ""
        );
        let draft =
            serde_json::json!({"name":"Teammate", "agent_id":"agent", "avatar_seed":"juno"});
        let new: NewBot = serde_json::from_value(draft).unwrap();
        assert_eq!(serde_json::to_value(&new).unwrap()["avatar_seed"], "juno");
    }

    #[test]
    fn a_bot_prompt_carries_its_own_instructions() {
        let bot = Bot {
            id: "bot_1".into(),
            name: "Researcher".into(),
            icon: "🔭".into(),
            avatar_seed: "scout".into(),
            instructions: "Cite primary sources.".into(),
            agent_id: "coding".into(),
            model_selection: None,
            provider: "p".into(),
            model: "m".into(),
            thinking_variant: String::new(),
            engine: EngineConfig::Host,
            ask_first: vec![],
            secrets: Vec::new(),
            projects: BotProjects::default(),
            revision: 1,
            created_at: 0,
        };
        assert!(bot.prompt().contains("You are Researcher"));
        assert!(bot.prompt().contains("Cite primary sources."));
        assert!(bot.prompt().contains("Your commands run on this computer."));
    }

    #[test]
    fn engine_defaults_to_this_computer_and_round_trips_every_variant() {
        let draft = serde_json::json!({"name":"Teammate", "agent_id":"agent"});
        let new: NewBot = serde_json::from_value(draft).unwrap();
        assert_eq!(new.engine, EngineConfig::Host);
        let variants = [
            EngineConfig::Host,
            EngineConfig::Sandbox { network: false },
            EngineConfig::Container {
                image: "docker.io/library/debian:stable".into(),
                network: true,
            },
            EngineConfig::VirtualMachine {
                image: VmImage::Path("/images/disk.qcow2".into()),
                cpus: 2,
                memory_mb: 2048,
            },
            EngineConfig::VirtualMachine {
                image: VmImage::Arch,
                cpus: 1,
                memory_mb: 1024,
            },
            EngineConfig::Remote {
                host: "build.example".into(),
                port: 22,
                user: "kanto".into(),
                key_secret: "build-key".into(),
            },
        ];
        for engine in variants {
            let json = serde_json::to_string(&engine).unwrap();
            assert_eq!(serde_json::from_str::<EngineConfig>(&json).unwrap(), engine);
            assert!(!engine.label().is_empty());
            // The stable key is the serialized tag, so stored settings and kinds agree.
            let tag = serde_json::to_value(&engine).unwrap()["kind"].clone();
            assert_eq!(tag, engine.kind());
        }
        assert_eq!(
            serde_json::to_value(EngineConfig::Sandbox { network: false }).unwrap(),
            serde_json::json!({"kind":"sandbox","network":false})
        );
        assert_eq!(
            serde_json::to_value(EngineConfig::VirtualMachine {
                image: VmImage::Debian,
                cpus: 2,
                memory_mb: 2048,
            })
            .unwrap(),
            serde_json::json!({"kind":"virtual_machine","image":"debian","cpus":2,"memory_mb":2048})
        );
    }

    #[test]
    fn sandbox_has_no_caption() {
        assert_eq!(EngineConfig::Sandbox { network: false }.prompt_line(), None);
        assert_eq!(EngineConfig::Sandbox { network: true }.prompt_line(), None);
        assert_eq!(
            EngineConfig::Sandbox { network: false }.label(),
            "Sandbox (bwrap)"
        );
    }

    #[test]
    fn project_grants_round_trip_and_default_to_none() {
        assert_eq!(BotProjects::default(), BotProjects::Some(Vec::new()));
        let grants = BotProjects::Some(vec![ProjectGrant {
            project_id: "proj".into(),
            mode: GrantMode::Copy,
        }]);
        let json = serde_json::to_string(&grants).unwrap();
        assert_eq!(json, r#"{"some":[{"project_id":"proj","mode":"copy"}]}"#);
        assert_eq!(serde_json::from_str::<BotProjects>(&json).unwrap(), grants);
        assert_eq!(
            serde_json::to_string(&BotProjects::All { copy: true }).unwrap(),
            r#"{"all":{"copy":true}}"#
        );
        let draft: NewBot =
            serde_json::from_value(serde_json::json!({"name":"Teammate", "agent_id":"agent"}))
                .unwrap();
        assert_eq!(draft.projects, BotProjects::default());
    }

    #[test]
    fn copy_method_keys_round_trip_and_default_to_worktree() {
        assert_eq!(CopyMethod::default(), CopyMethod::Worktree);
        assert_eq!(
            CopyMethod::from_key(CopyMethod::PlainCopy.key()),
            CopyMethod::PlainCopy
        );
        assert_eq!(CopyMethod::from_key(""), CopyMethod::Worktree);
        assert_eq!(BotPreferences::default().copy_method, CopyMethod::Worktree);
    }
}
