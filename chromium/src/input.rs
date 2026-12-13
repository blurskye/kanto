//! Ordered human input from the headless browser relay. The runtime sets the
//! injector's area to the CSS viewport, even at high device scale factors.
mod keyboard;
mod packet;
#[cfg(test)]
mod tests;

use crate::cdp::Cdp;
use anyhow::Result;
use packet::Event;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Input {
    session: String,
    keyboard: keyboard::Keyboard,
    buttons: u8,
    click: Option<Click>,
}

struct Click {
    button: u8,
    x: f32,
    y: f32,
    at: Instant,
    count: u8,
}

// Indexed by DOM button number. Middle and right are reversed in `buttons`.
const BUTTONS: [(&str, u8); 5] = [
    ("left", 1),
    ("middle", 4),
    ("right", 2),
    ("back", 8),
    ("forward", 16),
];

type Command = (&'static str, Value);

impl Input {
    pub async fn dispatch(&mut self, cdp: &Cdp, session: &str, request: &Value) -> Result<Value> {
        let (seq, command) = self.translate(session, request, Instant::now())?;
        if let Some((method, params)) = command {
            if let Err(error) = cdp.call(Some(session), method, params).await {
                // A failed dispatch stops this relay. A later controller must
                // not inherit an unconfirmed press or a stuck modifier.
                *self = Self::default();
                return Err(error);
            }
        }
        Ok(json!({"seq": seq}))
    }

    fn translate(
        &mut self,
        session: &str,
        request: &Value,
        now: Instant,
    ) -> Result<(u32, Option<Command>)> {
        let (seq, event) = packet::decode(request)?;
        if self.session != session {
            *self = Self {
                session: session.to_owned(),
                ..Self::default()
            };
        }

        let command = match event {
            Event::Key {
                down,
                modifiers,
                code,
                key,
            } => Some(self.keyboard.key(down, modifiers, code, &key)?),
            // The injector emits a down/up pair per committed Unicode scalar.
            // Neither half changes the physical keys held across a paste or IME commit.
            Event::Text { down, text } => down.then(|| ("Input.insertText", json!({"text": text}))),
            Event::Move(x, y) => {
                let mut params = self.mouse("mouseMoved", x, y);
                if let Some((name, _)) = BUTTONS
                    .into_iter()
                    .find(|&(_, bit)| self.buttons & bit != 0)
                {
                    params["button"] = json!(name);
                }
                Some(("Input.dispatchMouseEvent", params))
            }
            Event::Button { x, y, button, down } => {
                let (name, bit) = BUTTONS[usize::from(button)];
                let (kind, count) = if down {
                    self.buttons |= bit;
                    ("mousePressed", self.press(button, x, y, now))
                } else {
                    self.buttons &= !bit;
                    let press = self.click.as_ref().filter(|c| c.button == button);
                    ("mouseReleased", press.map_or(1, |c| c.count))
                };
                let mut params = self.mouse(kind, x, y);
                params["button"] = json!(name);
                params["clickCount"] = json!(count);
                Some(("Input.dispatchMouseEvent", params))
            }
            Event::Wheel { x, y, dx, dy } => {
                let mut params = self.mouse("mouseWheel", x, y);
                params["deltaX"] = json!(dx);
                params["deltaY"] = json!(dy);
                Some(("Input.dispatchMouseEvent", params))
            }
            // CDP terminates each wheel gesture itself. A zero-delta event
            // here would fire a spurious wheel listener on the page.
            Event::PanEnd => None,
            Event::Leave => {
                // The injector sends button/key releases before leave. CDP has
                // no mouseLeave event, so move the pointer out of the viewport.
                *self = Self::default();
                Some((
                    "Input.dispatchMouseEvent",
                    self.mouse("mouseMoved", -1.0, -1.0),
                ))
            }
        };
        Ok((seq, command))
    }

    fn mouse(&self, kind: &str, x: f32, y: f32) -> Value {
        json!({
            "type": kind, "x": x, "y": y,
            "buttons": self.buttons, "modifiers": self.keyboard.modifiers,
        })
    }

    // The wire carries individual presses, but Chromium needs the same click
    // count on both halves of a double or triple click.
    fn press(&mut self, button: u8, x: f32, y: f32, at: Instant) -> u8 {
        let previous = self.click.as_ref().filter(|last| {
            last.button == button
                && last.count < 3
                && at.duration_since(last.at) <= Duration::from_millis(500)
                && (last.x - x).abs() <= 4.0
                && (last.y - y).abs() <= 4.0
        });
        let count = previous.map_or(1, |last| last.count + 1);
        self.click = Some(Click {
            button,
            x,
            y,
            at,
            count,
        });
        count
    }
}
