//! Durable execution-tree inspection; views do not own these workers.
use super::{RunLifecycleState, RunPhase};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerTree {
    pub root_run_id: Option<String>,
    /// The conversation named in worker updates, even when inspecting a child chat.
    pub root_chat_id: Option<i64>,
    pub workers: Vec<Worker>,
    pub more: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Worker {
    pub run_id: String,
    pub root_run_id: String,
    pub chat_id: i64,
    pub parent_run_id: Option<String>,
    pub depth: i64,
    pub agent_id: Option<String>,
    pub name: String,
    pub bot_id: Option<String>,
    pub provider_id: Option<String>,
    pub model_id: Option<String>,
    pub status: RunLifecycleState,
    pub phase: RunPhase,
    /// Unix seconds when the run record was created, not when it began executing.
    pub created_at: Option<i64>,
    /// Unix seconds of the first recorded run start, not a provider request time.
    pub started_at: Option<i64>,
    /// Unix seconds of the recorded terminal outcome, absent when not recorded.
    pub ended_at: Option<i64>,
    pub assignment: String,
    #[serde(default)]
    pub assignment_truncated: bool,
    pub error: Option<String>,
}

/// A human turn in a worker's existing conversation. Reuse the operation ID
/// when reconciling a lost response, including after the worker has settled.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkerChatTurn {
    pub chat_id: i64,
    pub operation_id: String,
    pub action: WorkerChatAction,
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkerChatAction {
    Send { text: String },
    Retry { run_id: String },
}

impl WorkerChatTurn {
    pub fn valid(&self) -> bool {
        self.chat_id > 0
            && crate::operation_id::valid(&self.operation_id)
            && match &self.action {
                WorkerChatAction::Send { text } => !text.trim().is_empty() && text.len() <= 8192,
                WorkerChatAction::Retry { run_id } => super::valid_run_id(run_id),
            }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkerChatOutcome {
    NotObserved,
    Steered {
        chat_id: i64,
        run_id: String,
    },
    Started {
        chat_id: i64,
        run_id: String,
        user_message_id: i64,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(status: &str, phase: &str) -> serde_json::Value {
        serde_json::json!({
            "run_id": "run-1",
            "root_run_id": "run-1",
            "chat_id": 1,
            "parent_run_id": null,
            "depth": 0,
            "agent_id": null,
            "name": "Worker",
            "bot_id": null,
            "provider_id": null,
            "model_id": null,
            "status": status,
            "phase": phase,
            "assignment": "assignment",
            "error": null
        })
    }

    #[test]
    fn worker_turn_forms_and_receipt_round_trip() {
        let request = serde_json::json!({
            "chat_id": 42, "operation_id": "try-that-task",
            "action": {"type": "retry", "run_id": "failed-worker"}
        });
        let turn: WorkerChatTurn = serde_json::from_value(request).unwrap();
        assert!(turn.valid());
        assert!(!turn.read_only);
        assert_eq!(
            turn.action,
            WorkerChatAction::Retry {
                run_id: "failed-worker".into()
            }
        );
        let outcome = WorkerChatOutcome::Started {
            chat_id: 42,
            run_id: "new-attempt".into(),
            user_message_id: 76,
        };
        let encoded = serde_json::to_value(&outcome).unwrap();
        assert_eq!(encoded["type"], "started");
        assert_eq!(
            serde_json::from_value::<WorkerChatOutcome>(encoded).unwrap(),
            outcome
        );
        let invalid = WorkerChatTurn {
            action: WorkerChatAction::Send { text: " ".into() },
            ..turn
        };
        assert!(!invalid.valid());
    }

    #[test]
    fn worker_status_and_phase_decode_to_the_shared_typed_owner() {
        let worker: Worker = serde_json::from_value(wire("cancelling", "tool")).unwrap();
        assert_eq!(worker.status, RunLifecycleState::Cancelling);
        assert!(worker.status.is_active());
        assert_eq!(worker.phase, RunPhase::Tool);

        let encoded = serde_json::to_value(&worker).unwrap();
        assert_eq!(encoded["status"], "cancelling");
        assert_eq!(encoded["phase"], "tool");
    }

    #[test]
    fn worker_requires_its_root_run_id() {
        let mut value = wire("queued", "queued");
        let worker: Worker = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(worker.root_run_id, "run-1");
        value.as_object_mut().unwrap().remove("root_run_id");
        assert!(serde_json::from_value::<Worker>(value).is_err());
    }

    #[test]
    fn worker_rejects_unknown_lifecycle_and_phase_spellings() {
        assert!(serde_json::from_value::<Worker>(wire("sideways", "queued")).is_err());
        assert!(serde_json::from_value::<Worker>(wire("queued", "sideways")).is_err());
    }
}
