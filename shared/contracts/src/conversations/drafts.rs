//! Canonical composer text, private to one runtime/principal/chat.
//! Editor state, attachments and runtime selections are deliberately absent.
use serde::{Deserialize, Serialize};

pub const MAX_COMPOSER_DRAFT_BYTES: usize = 256 * 1024;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ComposerDraft {
    pub chat_id: i64,
    pub revision: u64,
    pub text: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SaveComposerDraft {
    pub chat_id: i64,
    pub expected_revision: u64,
    pub text: String,
}

// Ordinary diagnostics must not print private composer contents.
impl std::fmt::Debug for ComposerDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ComposerDraft")
            .field("chat_id", &self.chat_id)
            .field("revision", &self.revision)
            .field("text_bytes", &self.text.len())
            .finish()
    }
}
impl std::fmt::Debug for SaveComposerDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SaveComposerDraft")
            .field("chat_id", &self.chat_id)
            .field("expected_revision", &self.expected_revision)
            .field("text_bytes", &self.text.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_bytes_and_no_caller_authority() {
        let request = SaveComposerDraft {
            chat_id: 0,
            expected_revision: 7,
            text: " \t\r\n雪 e\u{301} 👩‍💻\0\r\n".into(),
        };
        let json = serde_json::to_string(&request).unwrap();
        assert_eq!(
            serde_json::from_str::<SaveComposerDraft>(&json).unwrap(),
            request
        );
        assert!(serde_json::from_str::<SaveComposerDraft>(
            r#"{"chat_id":0,"expected_revision":0,"text":"","principal_id":"other"}"#
        )
        .is_err());
        assert!(!format!("{request:?}").contains('雪'));
    }
}
