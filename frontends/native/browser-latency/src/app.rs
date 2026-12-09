//! Timing the desktop app itself. Input goes into the app's display through the same
//! virtual pointer and keyboard the runtime uses for the engine
//! (`kanto-browser-input`), so the app gets it the way it gets a person's. The app writes
//! its own trace (`KANTO_BROWSER_APP_TRACE`): when each input left it, when it drew each
//! picture, and where it shows the page. Times are CLOCK_MONOTONIC microseconds, the
//! clock this tool and the runtime stamp with.
use crate::report::Codec;
use anyhow::{Context as _, Result};
use kanto_contracts::browser::{BrowserInputEvent, FrameCopies};
use serde_json::{json, Value};
use std::{
    io::{BufRead as _, BufReader, Write as _},
    path::PathBuf,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

/// Where the desktop app runs.
#[derive(Clone)]
pub struct AppLink {
    /// The directory of the app's Wayland display (its compositor's `wayland-N` socket).
    pub display: PathBuf,
    /// The file the app was started with in `KANTO_BROWSER_APP_TRACE`.
    pub trace: PathBuf,
    /// The `kanto-browser-input` program.
    pub injector: PathBuf,
    /// Where the app shows the page, for an app that does not write it to its trace.
    pub area: Option<[i64; 6]>,
    /// The client is the web viewer: its driver opened the browser panel already, and
    /// its trace counts the keys the page got.
    pub web: bool,
}

/// The app display's pointer and keyboard.
pub struct Injector {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Injector {
    pub fn start(link: &AppLink) -> Result<Self> {
        let mut child = Command::new(&link.injector)
            .arg(&link.display)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .with_context(|| format!("{} did not start", link.injector.display()))?;
        let input = child.stdin.take().context("the input tool has no stdin")?;
        let output = BufReader::new(
            child
                .stdout
                .take()
                .context("the input tool has no stdout")?,
        );
        Ok(Self {
            child,
            input,
            output,
        })
    }

    /// Writes one line; true once the app's compositor has it.
    fn line(&mut self, line: &Value) -> bool {
        if writeln!(self.input, "{line}")
            .and_then(|()| self.input.flush())
            .is_err()
        {
            return false;
        }
        let mut answer = String::new();
        if self.output.read_line(&mut answer).unwrap_or(0) == 0 {
            return false;
        }
        serde_json::from_str::<Value>(&answer).is_ok_and(|answer| answer["ok"] == true)
    }

    pub fn event(&mut self, event: &BrowserInputEvent) -> bool {
        self.line(&json!({ "event": event }))
    }

    /// Where the page shows in the app's window, `[x, y, width, height, window width,
    /// window height]` in device pixels. The display puts a fraction f of the area at
    /// f x (width - 1), the app reads a pointer p as p / width of the page, and the engine
    /// puts that at its own x (width - 1): an area one pixel wider here makes the three
    /// agree, so the page pixel a check aims at is the one the page gets.
    pub fn area(&mut self, [x, y, width, height, window_width, window_height]: [i64; 6]) -> bool {
        self.line(&json!({ "area": {
            "x": x,
            "y": y,
            "width": width + 1,
            "height": height + 1,
            "windowWidth": window_width,
            "windowHeight": window_height,
        } }))
    }
}

impl Drop for Injector {
    fn drop(&mut self) {
        // Nothing stays held in the app after the checks.
        self.line(&json!({ "release": true }));
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The kind of an input, as the app's trace names it.
pub fn kind(event: &BrowserInputEvent) -> &'static str {
    match event {
        BrowserInputEvent::Move { .. } => "move",
        BrowserInputEvent::Button { down: true, .. } => "press",
        BrowserInputEvent::Button { down: false, .. } => "release",
        BrowserInputEvent::Wheel { .. } => "wheel",
        BrowserInputEvent::Key { down: true, .. } => "key",
        BrowserInputEvent::Key { down: false, .. } => "key_up",
        BrowserInputEvent::Text { .. } => "text",
    }
}

/// One picture the app drew.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drawn {
    pub captured: u64,
    pub received: u64,
    pub decoded: u64,
    pub taken: u64,
    pub drawn: u64,
    /// Decoded pictures a newer one replaced before this one was taken.
    pub skipped: Option<u64>,
}

/// How the client draws the live picture: its decoder and the copies from the
/// decoder's output to the texture its window draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Draw {
    pub decoder: String,
    pub hardware: Option<bool>,
    pub zero_copy: Option<bool>,
    pub copies: Option<FrameCopies>,
}

/// One live input the app sent.
struct Sent {
    /// When it left the app.
    at: u64,
    kind: String,
    /// The stamp it carried to the runtime, which the runtime's input trace knows it by.
    stamp: u64,
}

/// What the app's trace said so far. The web viewer's trace, written by the check's
/// Chromium driver, has the same lines.
#[derive(Default)]
pub struct AppTrace {
    /// The live inputs the app sent, in the order sent.
    inputs: Vec<Sent>,
    /// Every picture drawn, by when it was captured; a capture drawn twice keeps its
    /// first draw.
    pictures: Vec<Drawn>,
    pub area: Option<[i64; 6]>,
    /// The decoders the app said it ran, the one running now last.
    pub decoders: Vec<Codec>,
    /// How the app drew the picture, each time that changed; the one now last.
    pub draws: Vec<Draw>,
    /// The keys the web viewer's page got so far, as its driver counts them; None for a
    /// client that does not count.
    pub keys: Option<u64>,
}

impl AppTrace {
    /// Reads the trace; `wall_offset` is this machine's wall clock minus its monotonic
    /// clock, for a viewer that only knows the wall clock.
    pub fn read(path: &std::path::Path, wall_offset: i64) -> Self {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        Self::parse(&text, wall_offset)
    }

    fn parse(text: &str, wall_offset: i64) -> Self {
        let entries: Vec<Value> = text
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .collect();
        // A viewer that only knows the wall clock (the web viewer) says so on a line of
        // its own, and its own times move onto this machine's monotonic clock. The
        // engine's times (captured) are the runtime's and stay as they are.
        let wall = entries.iter().any(|entry| entry["clock"] == "wall");
        let local = |value: u64| {
            if wall {
                (value as i64 - wall_offset).max(0) as u64
            } else {
                value
            }
        };
        let mut trace = Self::default();
        for entry in &entries {
            let input = &entry["input"];
            if let (Some(kind), Some(sent)) = (input["kind"].as_str(), input["sent"].as_u64()) {
                trace.inputs.push(Sent {
                    at: local(sent),
                    kind: kind.to_owned(),
                    stamp: sent,
                });
            }
            let picture = &entry["picture"];
            let stamp = |name: &str| picture[name].as_u64();
            if let (Some(captured), Some(received), Some(decoded), Some(taken), Some(drawn)) = (
                stamp("captured"),
                stamp("received"),
                stamp("decoded"),
                stamp("taken"),
                stamp("drawn"),
            ) {
                trace.pictures.push(Drawn {
                    captured,
                    received: local(received),
                    decoded: local(decoded),
                    taken: local(taken),
                    drawn: local(drawn),
                    skipped: stamp("skipped"),
                });
            }
            if let Some(keys) = entry["keys"].as_u64() {
                trace.keys = Some(keys);
            }
            let area = &entry["area"];
            let place = |name: &str| area[name].as_i64();
            if let (Some(x), Some(y), Some(width), Some(height), Some(ww), Some(wh)) = (
                place("x"),
                place("y"),
                place("width"),
                place("height"),
                place("windowWidth"),
                place("windowHeight"),
            ) {
                trace.area = Some([x, y, width, height, ww, wh]);
            }
            let decoder = &entry["decoder"];
            if let Some(name) = decoder["name"].as_str() {
                trace.decoder(Codec {
                    name: name.to_owned(),
                    hardware: decoder["hardware"].as_bool(),
                    zero_copy: decoder["zero_copy"].as_bool(),
                    detail: decoder["detail"].as_str().unwrap_or_default().to_owned(),
                });
            }
            let draw = &entry["draw"];
            if let Some(name) = draw["decoder"].as_str() {
                let said = Draw {
                    decoder: name.to_owned(),
                    hardware: draw["hardware"].as_bool(),
                    zero_copy: draw["zero_copy"].as_bool(),
                    copies: serde_json::from_value(draw["copies"].clone()).ok(),
                };
                // The draw path names the decoder too, and whether it is zero-copy.
                trace.decoder(Codec {
                    name: said.decoder.clone(),
                    hardware: said.hardware,
                    zero_copy: said.zero_copy,
                    detail: String::new(),
                });
                if trace.draws.last() != Some(&said) {
                    trace.draws.push(said);
                }
            }
        }
        trace.inputs.sort_by_key(|sent| sent.at);
        trace
            .pictures
            .sort_by_key(|picture| (picture.captured, picture.drawn));
        trace.pictures.dedup_by_key(|picture| picture.captured);
        trace
    }

    /// Notes a decoder line. The same decoder said again keeps what it said before and
    /// did not say now; another one is a change of decoder.
    fn decoder(&mut self, said: Codec) {
        match self.decoders.last_mut() {
            Some(last) if last.name == said.name => {
                if said.hardware.is_some() {
                    last.hardware = said.hardware;
                }
                if said.zero_copy.is_some() {
                    last.zero_copy = said.zero_copy;
                }
                if !said.detail.is_empty() {
                    last.detail = said.detail;
                }
            }
            _ => self.decoders.push(said),
        }
    }

    pub fn drew_any(&self) -> bool {
        !self.pictures.is_empty()
    }

    /// Only the exact capture has known content and timing.
    pub fn drawn(&self, captured: u64) -> Option<Drawn> {
        let at = self
            .pictures
            .binary_search_by_key(&captured, |picture| picture.captured)
            .ok()?;
        Some(self.pictures[at])
    }

    pub fn drawn_between(&self, from: u64, to: u64) -> impl Iterator<Item = &Drawn> {
        self.pictures
            .iter()
            .filter(move |picture| (from..to).contains(&picture.drawn))
    }

    /// The trace can count newest-slot replacements, not GPU draw or scanout failures.
    pub fn skipped_between(&self, from: u64, to: u64) -> Option<u64> {
        let mut draws = self.drawn_between(from, to).peekable();
        draws.peek()?;
        draws.map(|picture| picture.skipped).sum()
    }

    /// The copies from the app's decoder to its window now, and the earlier ones.
    pub fn copies(&self) -> (Option<FrameCopies>, Vec<FrameCopies>) {
        let Some((current, earlier)) = self.draws.split_last() else {
            return (None, Vec::new());
        };
        let mut earlier: Vec<_> = earlier
            .iter()
            .filter_map(|draw| draw.copies.clone())
            .collect();
        earlier.dedup();
        if earlier.last() == current.copies.as_ref() {
            earlier.pop();
        }
        (current.copies.clone(), earlier)
    }

    /// The first input of `kind` the app sent at or after `stamp`, within a second: when
    /// it left the app and the stamp it carried to the runtime.
    pub fn sent_after(&self, kind: &str, stamp: u64) -> Option<(u64, u64)> {
        let at = self.inputs.partition_point(|sent| sent.at < stamp);
        self.inputs[at..]
            .iter()
            .take_while(|sent| sent.at < stamp + 1_000_000)
            .find(|sent| sent.kind == kind)
            .map(|sent| (sent.at, sent.stamp))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trace_matches_inputs_and_pictures_to_what_this_tool_sent_and_saw() {
        let trace = AppTrace::parse(
            concat!(
                "{\"area\":{\"x\":10,\"y\":20,\"width\":1280,\"height\":800,\"windowWidth\":2700,\"windowHeight\":960}}\n",
                "{\"decoder\":{\"name\":\"vaapi\",\"hardware\":true}}\n",
                "{\"input\":{\"kind\":\"key\",\"sent\":1000}}\n",
                "{\"input\":{\"kind\":\"move\",\"sent\":1500}}\n",
                "{\"input\":{\"kind\":\"key\",\"sent\":2000}}\n",
                "{\"picture\":{\"captured\":5000,\"received\":5100,\"decoded\":5200,\"taken\":5300,\"drawn\":5400}}\n",
                "{\"picture\":{\"captured\":5000,\"received\":5100,\"decoded\":5200,\"taken\":5300,\"drawn\":9000}}\n",
                "{\"picture\":{\"captured\":7000,\"received\":7100,\"decoded\":7200,\"taken\":7300,\"drawn\":7400}}\n",
                "{\"decoder\":{\"name\":\"openh264\",\"hardware\":false}}\n",
                "not json\n",
            ),
            123,
        );
        assert_eq!(trace.area, Some([10, 20, 1280, 800, 2700, 960]));
        assert_eq!(trace.sent_after("key", 900), Some((1000, 1000)));
        assert_eq!(trace.sent_after("key", 1001), Some((2000, 2000)));
        assert_eq!(trace.sent_after("move", 1600), None);
        // Keep the first draw and do not assign a different capture to a missing draw.
        assert_eq!(trace.drawn(5000).map(|p| p.drawn), Some(5400));
        assert_eq!(trace.drawn(6000), None);
        assert_eq!(trace.skipped_between(5000, 7401), None);
        assert_eq!(trace.drawn(8000), None);
        assert_eq!(trace.drawn_between(5000, 7401).count(), 2);
        assert_eq!(trace.drawn_between(5500, 9000).count(), 1);
        assert!(trace.drew_any());
        // A fallback while running is a change of decoder.
        let names: Vec<&str> = trace.decoders.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["vaapi", "openh264"]);
        assert_eq!(trace.decoders[1].hardware, Some(false));
    }

    #[test]
    fn a_wall_clock_trace_moves_onto_this_machines_clock_but_keeps_its_stamps() {
        // The web viewer's times are wall-clock microseconds; the engine's are not.
        let offset = 1_700_000_000_000_000;
        let trace = AppTrace::parse(
            concat!(
                "{\"clock\":\"wall\"}\n",
                "{\"decoder\":{\"name\":\"webcodecs\",\"hardware\":null,\"detail\":\"hardware likely\"}}\n",
                "{\"decoder\":{\"name\":\"webcodecs\"}}\n",
                "{\"input\":{\"kind\":\"wheel\",\"sent\":1700000000001000}}\n",
                "{\"picture\":{\"captured\":5000,\"received\":1700000000005100,\"decoded\":1700000000005200,\"taken\":1700000000005300,\"drawn\":1700000000005400}}\n",
            ),
            offset,
        );
        assert_eq!(
            trace.sent_after("wheel", 900),
            Some((1000, 1_700_000_000_001_000))
        );
        assert_eq!(
            trace.drawn(5000),
            Some(Drawn {
                captured: 5000,
                received: 5100,
                decoded: 5200,
                taken: 5300,
                drawn: 5400,
                skipped: None,
            })
        );
        assert_eq!(
            trace.decoders,
            [Codec {
                name: "webcodecs".into(),
                hardware: None,
                zero_copy: None,
                detail: "hardware likely".into(),
            }]
        );
    }

    #[test]
    fn draw_lines_say_the_viewer_leg_and_the_web_driver_counts_keys() {
        let trace = AppTrace::parse(
            concat!(
                "{\"decoder\":{\"name\":\"vaapi\",\"hardware\":true}}\n",
                "{\"draw\":{\"decoder\":\"vaapi\",\"hardware\":true,\"zero_copy\":true,\"copies\":{\"path\":\"dmabuf\",\"gpu_passes\":0,\"cpu_copies\":0,\"cpu_convert\":false}}}\n",
                "{\"draw\":{\"decoder\":\"vaapi\",\"hardware\":true,\"zero_copy\":true,\"copies\":{\"path\":\"dmabuf\",\"gpu_passes\":0,\"cpu_copies\":0,\"cpu_convert\":false}}}\n",
                "{\"picture\":{\"captured\":5000,\"received\":5100,\"decoded\":5200,\"taken\":5300,\"drawn\":5400,\"skipped\":2}}\n",
                "{\"picture\":{\"captured\":6000,\"received\":6100,\"decoded\":6200,\"taken\":6300,\"drawn\":6400,\"skipped\":1}}\n",
                "{\"draw\":{\"decoder\":\"vaapi\",\"hardware\":true,\"zero_copy\":false,\"copies\":{\"path\":\"planes\",\"gpu_passes\":0,\"cpu_copies\":2,\"cpu_convert\":false}}}\n",
                "{\"keys\":3}\n",
                "{\"keys\":9}\n",
            ),
            0,
        );
        // The same draw said twice is one; a change of path is another.
        assert_eq!(trace.draws.len(), 2);
        let (now, earlier) = trace.copies();
        assert_eq!(now.as_ref().map(|c| c.path.as_str()), Some("planes"));
        assert_eq!(now.map(|c| c.cpu_copies), Some(2));
        assert_eq!(earlier.len(), 1);
        assert_eq!(earlier[0].path, "dmabuf");
        // The decoder keeps its name and takes what the draw lines said last.
        assert_eq!(trace.decoders.len(), 1);
        assert_eq!(trace.decoders[0].zero_copy, Some(false));
        assert_eq!(trace.decoders[0].hardware, Some(true));
        assert_eq!(trace.skipped_between(5000, 6401), Some(3));
        assert_eq!(trace.skipped_between(6000, 7000), Some(1));
        assert_eq!(trace.keys, Some(9));
        // An app that counts no keys says nothing.
        assert_eq!(AppTrace::parse("{\"keys\":\"x\"}\n", 0).keys, None);
        // A draw line without copies (an older app) still names the decoder.
        let old = AppTrace::parse(
            "{\"draw\":{\"decoder\":\"openh264\",\"hardware\":false}}\n",
            0,
        );
        assert_eq!(old.copies(), (None, vec![]));
        assert_eq!(old.decoders[0].name, "openh264");
    }
}
