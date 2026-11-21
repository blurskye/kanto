//! Durable Git operation facts. An admission is not an atomic Git/SQLite commit.
use super::{GitOperation, GitScope};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum GitOperationsQuery {
    List { before: Option<i64>, limit: u16 },
    Get { request_id: String },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GitWaitReason {
    Conflicts,
    EmptyCommit,
    Edit,
    Credentials,
    Signing,
    Hook,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GitOperationState {
    /// Admitted before effects. No settlement yet; NOT proof a process is alive.
    EffectInFlight,
    /// Effect owner observed success; an after-snapshot may still be unavailable.
    Succeeded,
    /// Observed failure, not a claim that partial effects were rolled back.
    Failed,
    /// An observed sequencer/helper wait, never inferred from exit 1 alone.
    Waiting(GitWaitReason),
    /// Process cancellation was observed; this is not Git sequence abort.
    Cancelled,
    /// Git sequence abort was observed; not a generic promise to recover edits.
    Aborted,
    /// Git forgot sequence state; files/history may retain changes.
    Quit,
    /// Effect/settlement could not be proved. Must not be replayed automatically.
    Unknown,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitOperationRecord {
    pub sequence: i64,
    pub request_id: String,
    pub scope: GitScope,
    pub principal_id: String,
    pub operation: GitOperation,
    pub preview_fingerprint: String,
    pub summary: String,
    pub state: GitOperationState,
    pub message: String,
    pub admitted_at: i64,
    pub updated_at: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GitOperationsResult {
    Page {
        scope: GitScope,
        records: Vec<GitOperationRecord>,
        next_before: Option<i64>,
    },
    Record {
        scope: GitScope,
        request_id: String,
        record: Option<GitOperationRecord>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_apply_identity_is_not_a_retry_default() {
        let request = serde_json::json!({"scope":{"runtime_id":"r","project_directory_id":"p","chat_id":null},
            "operation":{"SwitchBranch":{"branch":"topic","object_id":"a"}},"expected_state":"state","confirmation":null});
        assert!(serde_json::from_value::<super::super::GitApplyRequest>(request).is_err());
    }
    #[test]
    fn waits_cancel_abort_quit_and_unknown_round_trip_distinctly() {
        let states = [
            GitOperationState::EffectInFlight,
            GitOperationState::Waiting(GitWaitReason::Conflicts),
            GitOperationState::Cancelled,
            GitOperationState::Aborted,
            GitOperationState::Quit,
            GitOperationState::Unknown,
        ];
        for (i, state) in states.iter().enumerate() {
            let bytes = serde_json::to_vec(state).unwrap();
            assert_eq!(
                &serde_json::from_slice::<GitOperationState>(&bytes).unwrap(),
                state
            );
            for other in &states[i + 1..] {
                assert_ne!(&bytes, &serde_json::to_vec(other).unwrap());
            }
        }
    }
}
