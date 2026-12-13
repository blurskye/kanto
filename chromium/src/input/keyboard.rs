use super::Command;
use anyhow::{ensure, Result};
use serde_json::json;
use std::collections::HashSet;

const ALT: u8 = 1;
const CTRL: u8 = 2;
const META: u8 = 4;
const SHIFT: u8 = 8;

#[derive(Default)]
pub(super) struct Keyboard {
    pub(super) modifiers: u8,
    held: HashSet<String>,
}

impl Keyboard {
    pub(super) fn key(&mut self, down: bool, mask: u8, code: String, key: &str) -> Result<Command> {
        let repeat = down && self.held.contains(&code);
        if down && !repeat {
            ensure!(self.held.len() < 256, "Too many held input keys");
        }

        // Injector bits are Shift, Control, Alt, Meta, after the transition.
        self.modifiers = ((mask & 1) << 3) | (mask & CTRL) | ((mask & 4) >> 2) | ((mask & 8) >> 1);
        let text = if down && self.modifiers & (ALT | CTRL | META) == 0 {
            match key {
                "Enter" => "\r",
                key if key.chars().count() == 1 && !key.chars().any(char::is_control) => key,
                _ => "",
            }
        } else {
            ""
        };
        let kind = if !down {
            "keyUp"
        } else if text.is_empty() {
            "rawKeyDown"
        } else {
            "keyDown"
        };
        let location = match code.as_str() {
            "ShiftLeft" | "ControlLeft" | "AltLeft" | "MetaLeft" => 1,
            "ShiftRight" | "ControlRight" | "AltRight" | "MetaRight" => 2,
            _ => 0,
        };
        let mut params = json!({
            "type":kind, "code":code, "key":key, "text":text, "modifiers":self.modifiers,
            "windowsVirtualKeyCode":virtual_key(&code, key), "autoRepeat":repeat,
            "location":location, "isKeypad":code.starts_with("Numpad"),
        });
        if down {
            if cfg!(target_os = "macos") {
                if let Some(command) = mac_edit(&code, self.modifiers) {
                    params["commands"] = json!([command]);
                }
            }
            self.held.insert(code);
        } else {
            self.held.remove(&code);
        }
        Ok(("Input.dispatchKeyEvent", params))
    }
}

// Headless CDP bypasses the macOS menu that normally handles these shortcuts.
// Paste comes from the viewer as committed text.
fn mac_edit(code: &str, modifiers: u8) -> Option<&'static str> {
    const META_SHIFT: u8 = META | SHIFT;
    match (modifiers, code) {
        (META, "KeyA") => Some("selectAll"),
        (META, "KeyC") => Some("copy"),
        (META, "KeyX") => Some("cut"),
        (META, "KeyZ") => Some("undo"),
        (META_SHIFT, "KeyZ") => Some("redo"),
        (META, "Backspace") => Some("deleteToBeginningOfLine"),
        (META, "ArrowLeft") => Some("moveToBeginningOfLine"),
        (META, "ArrowRight") => Some("moveToEndOfLine"),
        (META, "ArrowUp") => Some("moveToBeginningOfDocument"),
        (META, "ArrowDown") => Some("moveToEndOfDocument"),
        (META_SHIFT, "ArrowLeft") => Some("moveToBeginningOfLineAndModifySelection"),
        (META_SHIFT, "ArrowRight") => Some("moveToEndOfLineAndModifySelection"),
        (META_SHIFT, "ArrowUp") => Some("moveToBeginningOfDocumentAndModifySelection"),
        (META_SHIFT, "ArrowDown") => Some("moveToEndOfDocumentAndModifySelection"),
        _ => None,
    }
}

// Blink uses this field for default editing and navigation on both platforms.
// Preserve unknown DOM keys even when there is no corresponding virtual key.
fn virtual_key(code: &str, key: &str) -> u8 {
    // With Num Lock off, Numpad1, for example, is an End key.
    let code = if code.starts_with("Numpad") && key.len() > 1 && key.is_ascii() {
        key
    } else {
        code
    };
    match *code.as_bytes() {
        [b'K', b'e', b'y', c @ b'A'..=b'Z'] | [b'D', b'i', b'g', b'i', b't', c @ b'0'..=b'9'] => {
            return c
        }
        [b'N', b'u', b'm', b'p', b'a', b'd', d @ b'0'..=b'9'] => return 96 + (d - b'0'),
        _ => {}
    }
    if let Some(n @ 1..=24) = code.strip_prefix('F').and_then(|s| s.parse::<u8>().ok()) {
        return 111 + n;
    }
    match code {
        "Backspace" | "NumpadBackspace" => 8,
        "Tab" => 9,
        "Clear" | "NumpadClear" => 12,
        "Enter" | "NumpadEnter" => 13,
        "ShiftLeft" | "ShiftRight" => 16,
        "ControlLeft" | "ControlRight" => 17,
        "AltLeft" | "AltRight" => 18,
        "Pause" => 19,
        "CapsLock" => 20,
        "Escape" => 27,
        "Space" => 32,
        "PageUp" => 33,
        "PageDown" => 34,
        "End" => 35,
        "Home" => 36,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "PrintScreen" => 44,
        "Insert" => 45,
        "Delete" => 46,
        "MetaLeft" => 91,
        "MetaRight" => 92,
        "ContextMenu" => 93,
        "NumpadMultiply" | "NumpadStar" => 106,
        "NumpadAdd" => 107,
        "NumpadComma" => 108,
        "NumpadSubtract" => 109,
        "NumpadDecimal" => 110,
        "NumpadDivide" => 111,
        "NumLock" => 144,
        "ScrollLock" => 145,
        "BrowserBack" => 166,
        "BrowserForward" => 167,
        "BrowserRefresh" => 168,
        "BrowserStop" => 169,
        "BrowserSearch" => 170,
        "BrowserFavorites" => 171,
        "BrowserHome" => 172,
        "AudioVolumeMute" => 173,
        "AudioVolumeDown" => 174,
        "AudioVolumeUp" => 175,
        "MediaTrackNext" => 176,
        "MediaTrackPrevious" => 177,
        "MediaStop" => 178,
        "MediaPlayPause" => 179,
        "Semicolon" => 186,
        "Equal" | "NumpadEqual" => 187,
        "Comma" => 188,
        "Minus" => 189,
        "Period" => 190,
        "Slash" => 191,
        "Backquote" => 192,
        "BracketLeft" => 219,
        "Backslash" | "IntlYen" => 220,
        "BracketRight" => 221,
        "Quote" => 222,
        "IntlBackslash" | "IntlRo" => 226,
        _ => 0,
    }
}
