//! Bounded transcript projections. Provider-native history never travels to the view.
use super::sessions::StoredMessage;
use serde::{Deserialize, Serialize};

pub const PAGE_SIZE: u16 = 20;
pub const CONTENT_CHARS: u32 = 4096;
pub const INLINE_PRESENTATION_CHARS: usize = 16_384;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptRequest {
    pub chat_id: i64,
    /// Exclusive backwards keyset cursor; None starts at the snapshot's tail.
    pub before: Option<i64>,
    pub through: i64,
    pub limit: u16,
}
impl TranscriptRequest {
    pub fn valid(&self) -> bool {
        self.chat_id > 0
            && self.through >= 0
            && self.before.is_none_or(|id| id > 0)
            && (1..=PAGE_SIZE).contains(&self.limit)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptEntry {
    pub message: StoredMessage,
    pub content_chars: u64,
    /// Safe correlation ID only; not the surrounding native provider payload.
    pub tool_call_id: Option<String>,
    pub presentation_deferred: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_limit: Option<UsageLimitNotice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_run: Option<FailedRunNotice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedRunNotice {
    pub run_id: String,
    /// The stored turn remains eligible; admission still checks current authority and inputs.
    pub retry_allowed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageLimitNotice {
    pub run_id: String,
    pub state: crate::runs::UsageLimitResume,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptPage {
    /// Current authoritative chat project; included on initial/refresh pages.
    #[serde(default)]
    pub project: Option<crate::projects::ProjectSelection>,
    pub entries: Vec<TranscriptEntry>,
    pub next_before: Option<i64>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentRequest {
    pub chat_id: i64,
    pub message_id: i64,
    /// Unicode scalar offset, matching SQL substring semantics (not UTF-8 bytes).
    pub offset: u32,
}
impl ContentRequest {
    pub fn valid(&self) -> bool {
        self.chat_id > 0 && self.message_id > 0 && self.offset <= i32::MAX as u32 - CONTENT_CHARS
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentPage {
    pub text: String,
    pub total_chars: u64,
}
impl ContentPage {
    /// Every supported transport must expose the same complete bounded range.
    /// Empty/short nonterminal chunks are gaps, not an end-of-message signal.
    pub fn valid_for(&self, request: &ContentRequest) -> bool {
        request.valid()
            && self.text.chars().count() as u64
                == self
                    .total_chars
                    .saturating_sub(u64::from(request.offset))
                    .min(u64::from(CONTENT_CHARS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scalar_ranges_reject_short_pages_and_preserve_unicode() {
        let request = ContentRequest {
            chat_id: 7,
            message_id: 41,
            offset: 4096,
        };
        assert!(ContentPage {
            text: "中文🙂é".into(),
            total_chars: 4100
        }
        .valid_for(&request));
        assert!(!ContentPage {
            text: "中文🙂".into(),
            total_chars: 4100
        }
        .valid_for(&request));
        assert!(!ContentPage {
            text: String::new(),
            total_chars: 4100
        }
        .valid_for(&request));
        assert!(!ContentPage {
            text: "x".repeat(4097),
            total_chars: 8193
        }
        .valid_for(&request));
        assert!(ContentPage {
            text: String::new(),
            total_chars: 10
        }
        .valid_for(&request));
    }
}
