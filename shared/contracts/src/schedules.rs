//! User intent for machine-owned timed prompts. No authority or execution snapshot.
use crate::{
    hooks::HookOriginalOutcome,
    runs::access::AccessScope,
    tasks::{TaskExecutionStatus, TaskHandle, TaskLimits},
    workflows::Reference,
};
use serde::{Deserialize, Serialize};

pub const PAGE_SIZE: usize = 32;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScheduleSelection {
    Direct {
        provider_id: String,
        account_id: String,
        model_id: String,
    },
    /// Stable saved identity; display slugs never resolve authority.
    Pool {
        pool_id: String,
        alias_id: String,
        revision: i64,
    },
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AmbiguousTime {
    Earlier,
    Later,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GapTime {
    Skip,
    NextValid,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScheduleTiming {
    Once {
        at: i64,
        timezone: String,
    },
    Daily {
        timezone: String,
        hour: u8,
        minute: u8,
        ambiguous: AmbiguousTime,
        gap: GapTime,
    },
    /// Runs once for each settled root run in the saved project whose outcome is
    /// listed. There is no clock time; the pinned workflow runs on each occurrence.
    AfterProjectWork {
        outcomes: Vec<HookOriginalOutcome>,
    },
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OverlapPolicy {
    SkipWhileActive,
    QueueOne,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MissedPolicy {
    /// Only admit if observed within the explicitly selected tolerance.
    Skip { grace_seconds: u32 },
    /// Coalesce downtime into the most recent occurrence, never replay a backlog.
    Latest { within_seconds: u32 },
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ScheduleDefinition {
    pub name: String,
    pub prompt: String,
    pub project_directory_id: Option<String>,
    /// Existing durable Bot.id, distinct from agent profile.
    pub bot_id: Option<String>,
    pub agent_id: Option<String>,
    pub selection: ScheduleSelection,
    pub access_scope: AccessScope,
    pub timing: ScheduleTiming,
    pub overlap: OverlapPolicy,
    pub missed: MissedPolicy,
    pub limits: TaskLimits,
    pub paused: bool,
    /// Exact saved workflow version each occurrence runs. Absent for prompt
    /// schedules, whose stored definition bytes stay unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<ScheduledWorkflow>,
}
/// Immutable saved-version pin. Changing it means saving a new schedule revision.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ScheduledWorkflow {
    pub reference: Reference,
    pub args: serde_json::Value,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SaveSchedule {
    /// New schedules use a client-generated UUID, stable across a lost save ACK.
    pub id: String,
    /// Zero means create; conflicts never overwrite newer settings.
    pub expected_revision: i64,
    pub definition: ScheduleDefinition,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ScheduleMutation {
    pub id: String,
    pub expected_revision: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PauseSchedule {
    pub target: ScheduleMutation,
    pub paused: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunScheduleNow {
    pub target: ScheduleMutation,
    /// Stable across uncertain admission; never generate a new ID to retry.
    pub operation_id: String,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OccurrenceState {
    Queued,
    Admitting,
    CheckingAdmission,
    Submitted,
    Skipped,
    Blocked,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OccurrenceView {
    pub id: String,
    pub schedule_id: String,
    pub schedule_revision: i64,
    pub due_at: i64,
    pub observed_at: i64,
    pub manual: bool,
    /// Coalesced/omitted wall-clock days, not assistant turns.
    pub omitted: u32,
    pub state: OccurrenceState,
    /// Fixed safe reason, never upstream errors or transcript content.
    pub reason: Option<String>,
    pub work: Option<TaskHandle>,
    pub execution_status: Option<TaskExecutionStatus>,
    /// Durable terminal report high-water mark, linked to normal run inspection.
    pub result_through_message_id: Option<i64>,
    /// Root run whose settled outcome created this occurrence, for project-work triggers.
    pub source_run_id: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleView {
    pub id: String,
    pub revision: i64,
    pub definition: ScheduleDefinition,
    pub retired: bool,
    pub next_at: Option<i64>,
    pub last: Option<OccurrenceView>,
    pub support_reason: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SchedulePage {
    pub schedules: Vec<ScheduleView>,
    pub next_after: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OccurrencePage {
    pub occurrences: Vec<OccurrenceView>,
    pub next_before: Option<i64>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ResolveScheduleTime {
    /// ISO local date/time YYYY-MM-DDTHH:MM. Conversion issues no effects.
    pub local_datetime: String,
    pub timezone: String,
    pub ambiguous: AmbiguousTime,
    pub gap: GapTime,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolvedScheduleTime {
    pub request: ResolveScheduleTime,
    /// None means the explicit gap-skip policy omitted this local time.
    pub at: Option<i64>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleSupport {
    pub timezones: Vec<String>,
    pub iana_reason: Option<String>,
    pub pool_reason: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authority_is_not_public_intent() {
        for field in [
            "principal_id",
            "grants",
            "credentials",
            "instructions",
            "configuration",
        ] {
            let value = serde_json::json!({"id":"schedule", "expected_revision":0, field:"owner"});
            assert!(serde_json::from_value::<ScheduleMutation>(value).is_err());
        }
    }
    #[test]
    fn reference_identity_is_not_a_display_slug() {
        let value = ScheduleSelection::Pool {
            pool_id: "stable".into(),
            alias_id: "stable-alias".into(),
            revision: 4,
        };
        let encoded = serde_json::to_string(&value).unwrap();
        assert_eq!(
            serde_json::from_str::<ScheduleSelection>(&encoded).unwrap(),
            value
        );
        assert!(serde_json::from_str::<ScheduleSelection>(
            r#"{"kind":"direct","provider_id":"p","account_id":"a","model_id":"m","fallback":true}"#
        )
        .is_err());
    }
    #[test]
    fn project_work_trigger_keeps_its_outcome_filter_on_the_wire() {
        let timing = ScheduleTiming::AfterProjectWork {
            outcomes: vec![HookOriginalOutcome::Failed, HookOriginalOutcome::Unknown],
        };
        let encoded = serde_json::to_string(&timing).unwrap();
        assert_eq!(
            serde_json::from_str::<ScheduleTiming>(&encoded).unwrap(),
            timing
        );
    }
}
