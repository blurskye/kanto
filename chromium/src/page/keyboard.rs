//! Keyboard events go to the target's renderer. Text insertion (including IME
//! text) is separate from pressing a named key or a shortcut.
use super::Page;
use anyhow::{bail, ensure, Result};
use serde_json::{json, Value};

const ALT: u8 = 1;
const CTRL: u8 = 2;
const META: u8 = 4;
const SHIFT: u8 = 8;

struct Key {
    key: String,
    code: String,
    vk: u8,
    modifier: u8,
}

impl Key {
    fn parse(name: &str, modifiers: u8) -> Result<Self> {
        let lower = name.to_ascii_lowercase();
        let shifted = modifiers & SHIFT != 0;
        let (key, code, vk, modifier) = match lower.as_str() {
            "ctrl" | "control" => ("Control", "ControlLeft", 17, CTRL),
            "shift" => ("Shift", "ShiftLeft", 16, SHIFT),
            "alt" => ("Alt", "AltLeft", 18, ALT),
            "meta" | "cmd" | "command" => ("Meta", "MetaLeft", 91, META),
            "backspace" => ("Backspace", "Backspace", 8, 0),
            "tab" => ("Tab", "Tab", 9, 0),
            "enter" | "return" => ("Enter", "Enter", 13, 0),
            "esc" | "escape" => ("Escape", "Escape", 27, 0),
            "space" => (" ", "Space", 32, 0),
            "pageup" => ("PageUp", "PageUp", 33, 0),
            "pagedown" => ("PageDown", "PageDown", 34, 0),
            "end" => ("End", "End", 35, 0),
            "home" => ("Home", "Home", 36, 0),
            "left" | "arrowleft" => ("ArrowLeft", "ArrowLeft", 37, 0),
            "up" | "arrowup" => ("ArrowUp", "ArrowUp", 38, 0),
            "right" | "arrowright" => ("ArrowRight", "ArrowRight", 39, 0),
            "down" | "arrowdown" => ("ArrowDown", "ArrowDown", 40, 0),
            "insert" => ("Insert", "Insert", 45, 0),
            "delete" | "del" => ("Delete", "Delete", 46, 0),
            "browserstop" => ("BrowserStop", "BrowserStop", 169, 0),
            "minus" | "-" if !shifted => ("-", "Minus", 189, 0),
            "minus" | "-" | "_" => ("_", "Minus", 189, 0),
            "equal" if !shifted => ("=", "Equal", 187, 0),
            "equal" | "plus" | "+" => ("+", "Equal", 187, 0),
            _ => {
                let (key, code, vk) = match *name.as_bytes() {
                    [c] if c.is_ascii_alphabetic() => {
                        let upper = c.to_ascii_uppercase();
                        let key = if shifted {
                            upper
                        } else if modifiers != 0 {
                            c.to_ascii_lowercase()
                        } else {
                            c
                        };
                        (
                            char::from(key).to_string(),
                            format!("Key{}", char::from(upper)),
                            upper,
                        )
                    }
                    [c @ b'0'..=b'9'] => {
                        let key = if shifted {
                            b")!@#$%^&*("[usize::from(c - b'0')]
                        } else {
                            c
                        };
                        (char::from(key).to_string(), format!("Digit{name}"), c)
                    }
                    _ => {
                        let Some(n @ 1..=24) =
                            lower.strip_prefix('f').and_then(|s| s.parse::<u8>().ok())
                        else {
                            bail!("Unsupported key: {name}")
                        };
                        (format!("F{n}"), format!("F{n}"), 111 + n)
                    }
                };
                return Ok(Self {
                    key,
                    code,
                    vk,
                    modifier: 0,
                });
            }
        };
        Ok(Self {
            key: key.into(),
            code: code.into(),
            vk,
            modifier,
        })
    }

    fn event(&self, down: bool, modifiers: u8) -> Value {
        let text = if down && modifiers & (ALT | CTRL | META) == 0 {
            match self.key.as_str() {
                "Enter" => "\r",
                key if key.len() == 1 => key,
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
        json!({
            "type":kind, "key":self.key, "code":self.code,
            "windowsVirtualKeyCode":self.vk, "modifiers":modifiers, "text":text,
        })
    }
}

fn chord(combo: &str) -> Result<Vec<Key>> {
    let mut keys = Vec::new();
    let mut modifiers = 0;
    let mut rest = combo;
    loop {
        let (name, next) = if rest == "+" {
            ("+", None)
        } else if let Some((name, next)) = rest.split_once('+') {
            (name, Some(next))
        } else {
            (rest, None)
        };
        let key = Key::parse(name, modifiers)?;
        ensure!(key.modifier & modifiers == 0, "Repeated modifier");
        ensure!(
            next.is_none() || key.modifier != 0,
            "Expected a modifier before '+'"
        );
        modifiers |= key.modifier;
        keys.push(key);
        let Some(next) = next else { return Ok(keys) };
        rest = next;
    }
}

impl Page<'_> {
    pub(super) async fn press(&self, combo: &str) -> Result<()> {
        let keys = chord(combo)?;
        let mut modifiers = 0;
        let mut held = Vec::new();
        let mut outcome = Ok(());
        for key in &keys {
            modifiers |= key.modifier;
            held.push(key);
            if let Err(error) = self
                .call("Input.dispatchKeyEvent", key.event(true, modifiers))
                .await
            {
                outcome = Err(error);
                break;
            }
        }
        // Even a failed key dispatch should not leave a modifier held.
        for key in held.into_iter().rev() {
            modifiers &= !key.modifier;
            let released = self
                .call("Input.dispatchKeyEvent", key.event(false, modifiers))
                .await;
            outcome = outcome.and(released.map(|_| ()));
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_keys_and_shortcuts_do_not_insert_literal_key_names() {
        let backspace = chord("Backspace").unwrap()[0].event(true, 0);
        assert_eq!(backspace["type"], "rawKeyDown");
        assert_eq!(backspace["windowsVirtualKeyCode"], 8);
        assert_eq!(backspace["text"], "");
        let keys = chord("Ctrl+Shift+A").unwrap();
        let modifiers = keys[0].modifier | keys[1].modifier;
        let shortcut = keys[2].event(true, modifiers);
        assert_eq!(shortcut["modifiers"], 10);
        assert_eq!(shortcut["code"], "KeyA");
        assert_eq!(shortcut["text"], "");
        let letter = &chord("Shift+a").unwrap()[1];
        assert_eq!(letter.event(true, SHIFT)["text"], "A");
        assert_eq!(letter.event(false, SHIFT)["text"], "");
        assert_eq!(chord("Enter").unwrap()[0].event(true, 0)["text"], "\r");
    }

    #[test]
    fn malformed_chords_fail_before_sending_any_keys() {
        for combo in ["", "Ctrl+", "Ctrl+Control+a", "a+b", "Shift+Bogus", "F25"] {
            assert!(chord(combo).is_err(), "{combo}");
        }
        assert_eq!(chord("Ctrl++").unwrap()[1].key, "+");
    }
}
