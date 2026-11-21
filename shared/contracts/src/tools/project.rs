//! Project tool arguments and factual, backend-produced result details.
use crate::attachments::StoredAttachment;
use serde::{Deserialize, Serialize};

/// Line offsets are one-based; a page never changes source text or line endings.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadFile {
    pub path: String,
    #[serde(default = "first_line")]
    pub offset: u64,
    #[serde(default = "read_lines")]
    pub limit: u32,
}
fn first_line() -> u64 {
    1
}
fn read_lines() -> u32 {
    2000
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchFiles {
    pub pattern: String,
    #[serde(default = "default_cwd")]
    pub path: String,
    pub include: Option<String>,
    #[serde(default = "default_search_results")]
    pub max_results: u32,
    #[serde(default)]
    pub case_insensitive: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindFiles {
    pub pattern: String,
    #[serde(default = "default_cwd")]
    pub path: String,
    #[serde(default = "default_find_results")]
    pub max_results: u32,
    /// How many directory levels to enter; 1 lists only what is directly under `path`.
    #[serde(default)]
    pub max_depth: Option<u32>,
}

fn default_search_results() -> u32 {
    200
}
fn default_find_results() -> u32 {
    500
}

/// `file_patch` takes one patch in Codex's apply_patch format.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditFiles {
    pub patch: String,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FileChangeKind {
    Created,
    #[default]
    Modified,
    Deleted,
}

/// Only confirmed published changes belong in this list, not planned edits.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    #[serde(default)]
    pub kind: FileChangeKind,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunCommand {
    pub command: String,
    #[serde(default = "default_cwd")]
    pub cwd: String,
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
    #[serde(default)]
    pub background: bool,
    #[serde(default)]
    pub notify: Option<JobNotify>,
}
impl RunCommand {
    pub fn timeout_seconds(&self) -> u64 {
        self.timeout_seconds
            .unwrap_or(if self.background { 3600 } else { 120 })
    }
}
fn default_cwd() -> String {
    ".".into()
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobNotify {
    #[default]
    Exit,
    Lines,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackgroundJob {
    pub id: String,
    pub chat_id: i64,
    pub started_by_run_id: String,
    pub command: String,
    pub cwd: String,
    pub notify: JobNotify,
    pub status: String,
    pub exit_code: Option<i32>,
    pub started_at: i64,
    pub ended_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JobOutput {
    /// Pass this offset to the next read; reads never consume shared output.
    pub next_offset: i64,
    pub job_id: String,
    pub status: String,
    pub exit_code: Option<i32>,
    pub output: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CommandStatus {
    Exited,
    TimedOut,
    Cancelled,
    OutputLimit,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommandOutcome {
    /// Backend-generated supervisor identity; never a model-selected unit/PID.
    pub scope: String,
    pub status: CommandStatus,
    /// Supervisor-reported shell status; ordinary exit codes pass through.
    /// Bubblewrap can encode a signalled command as 128 + signal.
    pub exit_code: Option<i32>,
    /// Known signal terminating the supervised launcher itself; not inferred
    /// from a 128+n exit code, which could also be an explicit shell exit.
    pub signal: Option<i32>,
    /// Retained byte counts, not a guess at bytes emitted after stopping capture.
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub output_lossy: bool,
    pub output_truncated: bool,
    /// False means process-tree settlement could not be confirmed.
    pub cleanup_confirmed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolRefusal {
    Reviewer {
        reason: String,
    },
    BwrapMissing,
    #[serde(rename = "SANDBOX_UNAVAILABLE")]
    SandboxUnavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProjectToolDetails {
    Refused {
        refusal: ToolRefusal,
    },
    /// A saved tool rule refused the call before any effect.
    BlockedByRule,
    /// The request may have acted, but its external effect is not confirmed.
    UnknownOutcome,
    FileEdits {
        files: Vec<FileChange>,
        omitted_files: usize,
    },
    Command(CommandOutcome),
    /// Files a tool stored as attachments of the project, such as generated media.
    Attachments {
        files: Vec<StoredAttachment>,
    },
}

impl ProjectToolDetails {
    pub fn reviewer_block(&self) -> Option<&str> {
        match self {
            Self::Refused {
                refusal: ToolRefusal::Reviewer { reason },
            } => Some(reason),
            _ => None,
        }
    }
}
