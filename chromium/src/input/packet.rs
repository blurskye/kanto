//! Wire format: backend/browser-input/src/engine.rs. Validate the entire
//! packet before changing any held state or sending a command to the renderer.
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;

const MAX_DOM_TEXT: usize = 32;
const MAX_PACKET: usize = 9 + 2 * MAX_DOM_TEXT;

pub(super) enum Event {
    Move(f32, f32),
    Button {
        x: f32,
        y: f32,
        button: u8,
        down: bool,
    },
    Wheel {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
    PanEnd,
    Key {
        down: bool,
        modifiers: u8,
        code: String,
        key: String,
    },
    Text {
        down: bool,
        text: String,
    },
    Leave,
}

pub(super) fn decode(request: &Value) -> Result<(u32, Event)> {
    ensure!(request["op"] == "input", "Expected input request");
    let data = request["data"].as_array().context("Missing input data")?;
    ensure!(data.len() <= MAX_PACKET, "Oversized input packet");
    let mut bytes = [0; MAX_PACKET];
    for (byte, value) in bytes.iter_mut().zip(data) {
        *byte = value
            .as_u64()
            .and_then(|n| u8::try_from(n).ok())
            .context("Invalid input byte")?;
    }
    let mut packet = Packet(&bytes[..data.len()]);
    let op = packet.byte()?;
    // Keys carry the sequence before the two length-prefixed strings.
    let (seq, event) = if op == b'k' {
        let down = packet.down()?;
        let modifiers = packet.byte()?;
        ensure!(modifiers <= 15, "Invalid input modifiers");
        let seq = packet.sequence()?;
        let code = packet.string()?;
        let key = packet.string()?;
        ensure!(!key.is_empty(), "Missing input key");
        let event = if code.is_empty() {
            ensure!(
                modifiers == 0 && key.chars().count() == 1 && !key.chars().any(char::is_control),
                "Invalid committed text"
            );
            Event::Text { down, text: key }
        } else {
            ensure!(
                code.bytes().all(|b| b.is_ascii_alphanumeric()),
                "Invalid input code"
            );
            Event::Key {
                down,
                modifiers,
                code,
                key,
            }
        };
        (seq, event)
    } else {
        let event = match op {
            b'm' => Event::Move(packet.number()?, packet.number()?),
            b'b' => {
                let (x, y) = (packet.number()?, packet.number()?);
                let button = packet.byte()?;
                ensure!(
                    usize::from(button) < super::BUTTONS.len(),
                    "Invalid input button"
                );
                Event::Button {
                    x,
                    y,
                    button,
                    down: packet.down()?,
                }
            }
            b'w' => {
                let (x, y) = (packet.number()?, packet.number()?);
                let (dx, dy) = (packet.number()?, packet.number()?);
                match packet.byte()? {
                    0..=2 => Event::Wheel { x, y, dx, dy },
                    3 if dx == 0.0 && dy == 0.0 => Event::PanEnd,
                    _ => bail!("Invalid input wheel phase"),
                }
            }
            b'l' => Event::Leave,
            _ => bail!("Unknown input packet"),
        };
        (packet.sequence()?, event)
    };
    ensure!(packet.0.is_empty(), "Trailing input data");
    Ok((seq, event))
}

struct Packet<'a>(&'a [u8]);

impl Packet<'_> {
    fn byte(&mut self) -> Result<u8> {
        let (&byte, rest) = self.0.split_first().context("Truncated input packet")?;
        self.0 = rest;
        Ok(byte)
    }

    fn down(&mut self) -> Result<bool> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => bail!("Invalid input transition"),
        }
    }

    fn word(&mut self) -> Result<[u8; 4]> {
        let (word, rest) = self
            .0
            .split_first_chunk()
            .context("Truncated input packet")?;
        self.0 = rest;
        Ok(*word)
    }

    fn sequence(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.word()?))
    }

    fn number(&mut self) -> Result<f32> {
        let n = f32::from_le_bytes(self.word()?);
        ensure!(n.is_finite(), "Invalid input coordinate or delta");
        Ok(n)
    }

    fn string(&mut self) -> Result<String> {
        let len = usize::from(self.byte()?);
        ensure!(len <= MAX_DOM_TEXT, "Oversized input string");
        let (s, rest) = self
            .0
            .split_at_checked(len)
            .context("Truncated input string")?;
        self.0 = rest;
        Ok(std::str::from_utf8(s)
            .context("Invalid input string")?
            .to_owned())
    }
}
