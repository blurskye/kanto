//! The words for the chat and input choices. The graphical and native settings both show them.

use kanto_contracts::device_preferences::SendShortcut;

/// The words for one send shortcut choice.
pub fn send_shortcut_label(shortcut: SendShortcut) -> &'static str {
    match shortcut {
        SendShortcut::Enter => "Enter sends · Shift+Enter newline",
        SendShortcut::ControlEnter => "Ctrl+Enter sends · Enter newline",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_send_shortcut_names_the_key_that_sends() {
        assert_eq!(
            send_shortcut_label(SendShortcut::Enter),
            "Enter sends · Shift+Enter newline"
        );
        assert_eq!(
            send_shortcut_label(SendShortcut::ControlEnter),
            "Ctrl+Enter sends · Enter newline"
        );
    }
}
