//! What needs the owner, across runs, bots, schedules and accounts. The runtime
//! computes every row, including quota, reset and sign-in; clients only poll.
//! A row names a thing (a secret by name, an account by id), never a credential value.
use crate::{connectors::ConnectorStatus, runs::questions::PendingQuestion, secrets::SecretState};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AttentionFeed {
    /// In display order: band first, then the one that has waited longest.
    pub rows: Vec<AttentionRow>,
    /// Rows that need the owner; what a badge shows.
    pub count: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AttentionRow {
    /// Stable across polls and devices; `kind:id`, such as `question:7`.
    pub event_id: String,
    pub kind: AttentionKind,
    pub bot_id: Option<String>,
    /// The project directory the thing belongs to, when it belongs to one.
    pub project_id: Option<String>,
    pub chat_id: Option<i64>,
    /// Unix seconds since the thing has waited. Zero when the runtime keeps no start time.
    pub since: i64,
    /// Someone marked this event seen. Informational rows that are seen leave the feed.
    pub seen: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AttentionKind {
    /// A run is paused on one tool call; the answer is Allow or Deny.
    BotAsk {
        ask_id: String,
        run_id: String,
        bot_name: String,
        action: String,
        command: Option<String>,
        scope: crate::bots::BotScope,
    },
    Question {
        question: PendingQuestion,
    },
    FailedRun {
        run_id: String,
        title: String,
        message: String,
        settled_at: i64,
    },
    Changes {
        target: crate::bots::BotChangeTarget,
        revision: String,
        files: u32,
        added: u32,
        removed: u32,
    },
    ConnectorDown {
        connection_id: String,
        status: ConnectorStatus,
        explanation: String,
    },
    /// A schedule cannot run: its saved settings are unsupported or its last occurrence was blocked.
    ScheduleBlocked {
        schedule_id: String,
        title: String,
        reason: String,
    },
    /// A scheduled run finished and left a report at `message_id` in its chat.
    ScheduleResult {
        occurrence_id: String,
        title: String,
        message_id: i64,
    },
    /// Named only. Never carries the value.
    SecretExpiring {
        name: String,
        expires_at: Option<i64>,
        state: SecretState,
    },
    AccountSignIn {
        account_id: String,
        label: String,
    },
    /// `window` is the window's own label; the row is on while it is at or above 90 %,
    /// or while the provider says ordinary use is off (then 100).
    QuotaLow {
        account_id: String,
        window: String,
        used_percent: f64,
        resets_at: Option<i64>,
    },
    ResetExpiring {
        account_id: String,
        benefit_id: String,
        expires_at: i64,
    },
}

impl AttentionKind {
    /// The kind's own tag, as `kind` carries it on the wire.
    pub fn name(&self) -> &'static str {
        match self {
            Self::BotAsk { .. } => "bot_ask",
            Self::Question { .. } => "question",
            Self::FailedRun { .. } => "failed_run",
            Self::ConnectorDown { .. } => "connector_down",
            Self::Changes { .. } => "changes",
            Self::ScheduleBlocked { .. } => "schedule_blocked",
            Self::ScheduleResult { .. } => "schedule_result",
            Self::SecretExpiring { .. } => "secret_expiring",
            Self::AccountSignIn { .. } => "account_sign_in",
            Self::QuotaLow { .. } => "quota_low",
            Self::ResetExpiring { .. } => "reset_expiring",
        }
    }
    /// Display band, top to bottom: a run is waiting (0), something broke (1),
    /// review (3), upkeep (4).
    pub fn band(&self) -> u8 {
        match self {
            Self::BotAsk { .. } | Self::Question { .. } => 0,
            Self::FailedRun { .. } | Self::ConnectorDown { .. } | Self::ScheduleBlocked { .. } => 1,
            Self::Changes { .. } => 2,
            Self::ScheduleResult { .. } => 3,
            Self::SecretExpiring { .. }
            | Self::AccountSignIn { .. }
            | Self::QuotaLow { .. }
            | Self::ResetExpiring { .. } => 4,
        }
    }
    /// Rows that a seen mark removes. The others wait for an answer or for the fact to change.
    pub fn informational(&self) -> bool {
        matches!(
            self,
            Self::FailedRun { .. }
                | Self::ScheduleResult { .. }
                | Self::ResetExpiring { .. }
                | Self::Changes { .. }
        )
    }
}

/// Event ids a person may mark seen. Anything else is not an attention event.
pub const SEEN_PREFIXES: [&str; 11] = [
    "changes:",
    "bot-ask:",
    "question:",
    "run-failed:",
    "connector:",
    "schedule-blocked:",
    "schedule-result:",
    "secret:",
    "account:",
    "quota:",
    "reset:",
];

pub fn valid_event_id(event_id: &str) -> bool {
    event_id.len() <= 256
        && !event_id.chars().any(char::is_control)
        && SEEN_PREFIXES.iter().any(|prefix| {
            event_id
                .strip_prefix(prefix)
                .is_some_and(|rest| !rest.is_empty())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_travel_with_their_kind_tag_and_no_value_field() {
        let row = AttentionRow {
            event_id: "secret:GITHUB_TOKEN".into(),
            kind: AttentionKind::SecretExpiring {
                name: "GITHUB_TOKEN".into(),
                expires_at: Some(9),
                state: SecretState::Configured,
            },
            bot_id: None,
            project_id: None,
            chat_id: None,
            since: 0,
            seen: false,
        };
        let json = serde_json::to_value(&row).unwrap();
        assert_eq!(json["kind"]["kind"], "secret_expiring");
        assert_eq!(json["kind"]["name"], "GITHUB_TOKEN");
        assert_eq!(serde_json::from_value::<AttentionRow>(json).unwrap(), row);
    }

    #[test]
    fn only_known_event_ids_can_be_marked_seen() {
        assert!(valid_event_id("run-failed:abc"));
        assert!(valid_event_id("quota:acct:weekly"));
        assert!(!valid_event_id("run-failed:"));
        assert!(!valid_event_id("anything:else"));
        assert!(!valid_event_id("question:7\n"));
    }

    #[test]
    fn answerable_kinds_are_not_informational() {
        let failed = AttentionKind::FailedRun {
            run_id: "r".into(),
            title: "t".into(),
            message: "m".into(),
            settled_at: 1,
        };
        let blocked = AttentionKind::ScheduleBlocked {
            schedule_id: "s".into(),
            title: "t".into(),
            reason: "m".into(),
        };
        assert!(failed.informational() && !blocked.informational());
    }
}
