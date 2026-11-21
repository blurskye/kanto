//! Durable project identity. Paths refer to the selected runtime, not the frontend.
pub mod git;
pub mod language;
pub mod terminal;
use serde::{Deserialize, Serialize};
pub mod editor;
pub mod file_tree;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectDirectory {
    pub id: String,
    pub label: String,
    pub path: String,
    #[serde(default)]
    pub record_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectTarget {
    Saved(i64),
    Registered(String),
    Directory(String),
    Create { title: String, path: String },
    Default,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSelection {
    pub record: Option<crate::conversations::sessions::StoredProject>,
    pub directory: Option<ProjectDirectory>,
}

/// A committed selection and the exact request it answered, before path resolution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenedProject {
    pub target: ProjectTarget,
    pub chat_id: Option<i64>,
    pub selection: ProjectSelection,
}

/// Both ends of an existing saved project-to-folder link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedProjectIdentity {
    pub project_id: i64,
    pub directory_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenameProject {
    pub project: SavedProjectIdentity,
    pub expected_title: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForgetProject {
    pub project: SavedProjectIdentity,
    pub expected_visible: bool,
}

impl ForgetProject {
    pub fn valid(&self) -> bool {
        self.expected_visible
            && self.project.project_id > 0
            && !self.project.directory_id.is_empty()
            && self.project.directory_id.len() <= 128
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForgottenProject {
    pub project: SavedProjectIdentity,
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveProjectBotCopyMethod {
    pub project: SavedProjectIdentity,
    pub expected_method: Option<crate::bots::CopyMethod>,
    pub method: Option<crate::bots::CopyMethod>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectBotCopyMethod {
    pub project: SavedProjectIdentity,
    pub method: Option<crate::bots::CopyMethod>,
}

/// A first file acquisition creates its chat without sending a message or running a model.
/// Repeating this exact request in the original session/device returns the same chat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareChatWorkspace {
    pub operation_id: String,
    pub chat_id: i64,
}

/// The actual authorized scratch location. This is never a selected user project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatWorkspace {
    pub chat_id: i64,
    pub directory_id: String,
    pub path: String,
}
