//! The insert request between the GTK host and its WebKit web process extension.
//! The host sends `INSERT_TEXT_MESSAGE` to the page with the payload
//! `(editor_id, expected_value, text)`. The extension replies with one string: an
//! `InsertOutcome` word.

/// Name of the request, and of its reply.
pub const INSERT_TEXT_MESSAGE: &str = "kanto.insert-text";

/// Composer editors are `chat-message-editor-<owner>`; reject anything longer.
pub const MAX_EDITOR_ID_BYTES: usize = 256;

/// Same bound as the composer's dictation insertion.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;

/// What the page confirmed. `Unconfirmed` may also have written text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertOutcome {
    /// The focused element was the requested textarea and took the text.
    Inserted,
    /// Another element, or none, had focus. Nothing was written.
    NotFocused,
    /// An edit was dispatched but its result could not be confirmed. Do not retry.
    Unconfirmed,
    /// The requested editor is not an editable textarea, the request was
    /// malformed, or the edit command refused the text. Nothing was written.
    Refused,
}

impl InsertOutcome {
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Inserted => "inserted",
            Self::NotFocused => "not_focused",
            Self::Unconfirmed => "unconfirmed",
            Self::Refused => "refused",
        }
    }

    pub fn from_wire(word: &str) -> Option<Self> {
        match word {
            "inserted" => Some(Self::Inserted),
            "not_focused" => Some(Self::NotFocused),
            "unconfirmed" => Some(Self::Unconfirmed),
            "refused" => Some(Self::Refused),
            _ => None,
        }
    }
}

/// Bounds for both sides of the message. The extension checks them again because
/// the request crosses a process boundary.
pub fn is_valid_request(editor_id: &str, expected_value: &str, text: &str) -> bool {
    (1..=MAX_EDITOR_ID_BYTES).contains(&editor_id.len())
        && (1..=MAX_TEXT_BYTES).contains(&text.len())
        && expected_value.len() <= MAX_TEXT_BYTES
        && !text.contains('\0')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcome_words_round_trip() {
        for outcome in [
            InsertOutcome::Inserted,
            InsertOutcome::NotFocused,
            InsertOutcome::Unconfirmed,
            InsertOutcome::Refused,
        ] {
            assert_eq!(InsertOutcome::from_wire(outcome.as_wire()), Some(outcome));
        }
        assert_eq!(InsertOutcome::from_wire("ok"), None);
    }

    #[test]
    fn requests_are_bounded_and_nul_free() {
        assert!(is_valid_request("chat-message-editor-1", "", "text"));
        assert!(!is_valid_request("", "", "text"));
        assert!(!is_valid_request(
            &"x".repeat(MAX_EDITOR_ID_BYTES + 1),
            "",
            "text"
        ));
        assert!(!is_valid_request("editor", "", ""));
        assert!(!is_valid_request(
            "editor",
            "",
            &"x".repeat(MAX_TEXT_BYTES + 1)
        ));
        assert!(!is_valid_request("editor", "", "a\0b"));
        assert!(!is_valid_request(
            "editor",
            &"x".repeat(MAX_TEXT_BYTES + 1),
            "text"
        ));
    }
}
