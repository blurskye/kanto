//! The live picture and sound of a session's hidden display. wf-recorder encodes the
//! display as H.264, on the GPU through VA-API when it can and in software otherwise;
//! parec records the session's null sink as raw 48 kHz stereo. Both stop on drop.
use anyhow::{bail, ensure, Context, Result};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    process::{Child, Command},
    sync::Notify,
    task::JoinHandle,
};

/// cage's only output.
const OUTPUT: &str = "HEADLESS-1";
/// 20 ms of 48 kHz stereo s16le.
const SOUND_CHUNK: usize = 3840;
/// The largest FLV tag accepted from the recorder.
const MAX_TAG: usize = 16 * 1024 * 1024;
/// How long a GPU recorder may take to send its first picture before software takes over.
const FIRST_PICTURE: Duration = Duration::from_secs(3);

pub(crate) enum Packet {
    /// The H.264 decoder configuration (avcC).
    Config(Vec<u8>),
    Picture {
        key: bool,
        hidden: bool,
        data: Vec<u8>,
    },
    Sound(Vec<u8>),
}

pub(crate) type Sink = Arc<dyn Fn(Packet) + Send + Sync>;

struct Tools {
    recorder: PathBuf,
    randr: PathBuf,
    parec: PathBuf,
}

impl Tools {
    fn find() -> Result<Self> {
        let tool = |name: &str| match super::packaged_root() {
            Some(root) => Ok(root.join("bin").join(name)),
            None => super::find_executable(name)
                .with_context(|| format!("Browser sessions need {name} on this runtime.")),
        };
        Ok(Self {
            recorder: tool("wf-recorder")?,
            randr: tool("wlr-randr")?,
            parec: tool("parec")?,
        })
    }
}

/// One session's display, recorder and speaker. Recording runs only while someone
/// watches live; pictures stay hidden until the page is ready to be seen.
pub(crate) struct Screen {
    tools: Tools,
    display_dir: PathBuf,
    picture: Option<Recording>,
    sound: Option<Recording>,
    shown: Arc<AtomicBool>,
    /// The GPU encoder failed on this display, so software encodes the rest of the session.
    software: bool,
    gpu: Option<PathBuf>,
    size: Option<(u32, u32, u32)>,
}

impl Screen {
    /// `shown` is shared with the session, which hides pictures as soon as it learns the
    /// page is about to change.
    pub(crate) fn new(display_dir: &Path, shown: Arc<AtomicBool>) -> Result<Self> {
        Ok(Self {
            tools: Tools::find()?,
            display_dir: display_dir.to_owned(),
            picture: None,
            sound: None,
            shown,
            software: false,
            gpu: render_node(),
            size: None,
        })
    }

    /// cage's Wayland socket, which it creates once it has started.
    fn environment(&self) -> Result<Vec<(&'static str, String)>> {
        let socket = std::fs::read_dir(&self.display_dir)?
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .find(|name| {
                name.strip_prefix("wayland-")
                    .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
            })
            .context("The hidden browser display has no Wayland socket.")?;
        Ok(vec![
            (
                "XDG_RUNTIME_DIR",
                self.display_dir.to_string_lossy().into_owned(),
            ),
            ("WAYLAND_DISPLAY", socket),
        ])
    }

    /// Sets the display to `width` x `height` device pixels at a whole-number `scale`, so
    /// pages lay out in whole CSS pixels. The picture stops until the next `record`.
    pub(crate) async fn set_size(&mut self, width: u32, height: u32, scale: u32) -> Result<()> {
        if self.size == Some((width, height, scale)) {
            return Ok(());
        }
        self.picture = None;
        let status = Command::new(&self.tools.randr)
            .args([
                "--output",
                OUTPUT,
                "--custom-mode",
                &format!("{width}x{height}@60Hz"),
                "--scale",
                &scale.to_string(),
            ])
            .env_clear()
            .envs(self.environment()?)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status()
            .await
            .context("The browser display could not be resized.")?;
        ensure!(
            status.success(),
            "The browser display could not be resized."
        );
        self.size = Some((width, height, scale));
        Ok(())
    }

    pub(crate) fn size(&self) -> Option<(u32, u32, u32)> {
        self.size
    }

    pub(crate) fn active(&self) -> bool {
        self.picture.is_some() || self.sound.is_some()
    }

    pub(crate) fn recording(&self) -> bool {
        self.picture.as_ref().is_some_and(Recording::running)
    }

    /// Starts sound and a new picture recording, which begins with a key picture. Pictures
    /// stay hidden until `show`.
    pub(crate) async fn record(&mut self, sink: Sink) -> Result<()> {
        self.hide();
        if !self.sound.as_ref().is_some_and(Recording::running) {
            self.sound = Some(self.start_sound(sink.clone())?);
        }
        self.picture = None;
        if !self.software {
            if let Some(node) = self.gpu.clone() {
                let picture = self.start_picture(Some(&node), sink.clone())?;
                if picture.first(FIRST_PICTURE).await {
                    self.picture = Some(picture);
                    return Ok(());
                }
                tracing::warn!("the GPU browser encoder sent no picture; using software");
            }
            self.software = true;
        }
        self.picture = Some(self.start_picture(None, sink)?);
        Ok(())
    }

    pub(crate) fn hide(&self) {
        self.shown.store(false, Ordering::SeqCst);
    }

    pub(crate) fn show(&self) {
        self.shown.store(true, Ordering::SeqCst);
    }

    pub(crate) fn stop(&mut self) {
        self.hide();
        self.picture = None;
        self.sound = None;
    }

    fn start_picture(&self, gpu: Option<&Path>, sink: Sink) -> Result<Recording> {
        let mut arguments: Vec<String> =
            ["-o", OUTPUT, "-D", "-b", "0", "-m", "flv", "-f", "pipe:1"]
                .map(str::to_owned)
                .to_vec();
        // Constant quality keeps text sharp; a bitrate target smears it and never
        // sharpens a still page. One key picture every 4 s at 60 fps.
        // wf-recorder converts to full-range colour without marking the stream, so
        // decoders read it as TV range and wash out light greys and borders. The GPU
        // path converts to TV range instead; the CPU path marks its full range.
        match gpu {
            Some(node) => arguments.extend(
                [
                    "-c",
                    "h264_vaapi",
                    "-d",
                    &node.to_string_lossy(),
                    "-F",
                    "scale_vaapi=format=nv12:out_range=limited",
                    "-p",
                    "rc_mode=CQP",
                    "-p",
                    "qp=12",
                    "-p",
                    "g=240",
                    "-p",
                    "async_depth=1",
                ]
                .map(str::to_owned),
            ),
            None => arguments.extend(
                [
                    "-c",
                    "libx264",
                    "-x",
                    "yuv420p",
                    "-p",
                    "preset=ultrafast",
                    "-p",
                    "tune=zerolatency",
                    "-p",
                    "crf=16",
                    "-p",
                    "color_range=pc",
                    "-p",
                    "g=240",
                ]
                .map(str::to_owned),
            ),
        }
        let mut child = Command::new(&self.tools.recorder)
            .args(&arguments)
            .env_clear()
            .envs(self.environment()?)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("The browser recorder could not start.")?;
        let mut output = child.stdout.take().context("The recorder has no output.")?;
        let first = Arc::new(Notify::new());
        let (shown, started) = (self.shown.clone(), first.clone());
        let reader = tokio::spawn(async move {
            if let Err(error) = read_flv(&mut output, &shown, &started, &sink).await {
                tracing::debug!("browser recorder ended: {error:#}");
            }
        });
        Ok(Recording {
            child,
            reader,
            first,
        })
    }

    fn start_sound(&self, sink: Sink) -> Result<Recording> {
        let socket = self.display_dir.join("native");
        let mut child = Command::new(&self.tools.parec)
            .args([
                &format!("--server=unix:{}", socket.display()),
                "--device=browser.monitor",
                "--raw",
                "--format=s16le",
                "--rate=48000",
                "--channels=2",
                "--latency-msec=20",
            ])
            .env_clear()
            .env("HOME", &self.display_dir)
            .env("PULSE_CLIENTCONFIG", self.display_dir.join("client.conf"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("The browser sound recorder could not start.")?;
        let mut output = child.stdout.take().context("The recorder has no output.")?;
        let reader = tokio::spawn(async move {
            let mut chunk = vec![0; SOUND_CHUNK];
            while output.read_exact(&mut chunk).await.is_ok() {
                sink(Packet::Sound(chunk.clone()));
            }
        });
        Ok(Recording {
            child,
            reader,
            first: Arc::new(Notify::new()),
        })
    }
}

struct Recording {
    child: Child,
    reader: JoinHandle<()>,
    first: Arc<Notify>,
}

impl Recording {
    fn running(&self) -> bool {
        !self.reader.is_finished()
    }

    /// Whether the first picture arrives in time.
    async fn first(&self, wait: Duration) -> bool {
        tokio::time::timeout(wait, self.first.notified())
            .await
            .is_ok()
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        self.reader.abort();
    }
}

fn render_node() -> Option<PathBuf> {
    let mut nodes: Vec<PathBuf> = std::fs::read_dir("/dev/dri")
        .ok()?
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
        .map(|entry| entry.path())
        .collect();
    nodes.sort();
    nodes.into_iter().next()
}

/// FLV hands over whole pictures with their lengths, so nothing guesses where one ends.
async fn read_flv(
    output: &mut (impl AsyncReadExt + Unpin),
    shown: &AtomicBool,
    first: &Notify,
    sink: &Sink,
) -> Result<()> {
    let mut header = [0u8; 13];
    output.read_exact(&mut header).await?;
    ensure!(&header[..3] == b"FLV", "The recorder did not send FLV.");
    let mut started = false;
    loop {
        let mut tag = [0u8; 11];
        output.read_exact(&mut tag).await?;
        let size = usize::from(tag[1]) << 16 | usize::from(tag[2]) << 8 | usize::from(tag[3]);
        if size > MAX_TAG {
            bail!("The recorder sent an oversized picture.");
        }
        // The tag body and the previous-tag-size trailer.
        let mut body = vec![0u8; size + 4];
        output.read_exact(&mut body).await?;
        body.truncate(size);
        if let Some(packet) = video_packet(tag[0], &body, shown.load(Ordering::SeqCst)) {
            if !started && matches!(packet, Packet::Picture { .. }) {
                started = true;
                first.notify_one();
            }
            sink(packet);
        }
    }
}

/// An FLV video tag holds a frame-type nibble, an AVC packet type and a 3-byte time
/// offset before its H.264 data.
fn video_packet(kind: u8, body: &[u8], shown: bool) -> Option<Packet> {
    if kind != 9 || body.len() < 5 {
        return None;
    }
    let data = body[5..].to_vec();
    Some(match body[1] {
        0 => Packet::Config(data),
        1 => Packet::Picture {
            key: body[0] >> 4 == 1,
            hidden: !shown,
            data,
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn flv_tags_become_config_and_pictures_hidden_until_shown() {
        let tag = |kind: u8, body: &[u8]| {
            let mut tag = vec![kind, 0, 0, body.len() as u8, 0, 0, 0, 0, 0, 0, 0];
            tag.extend_from_slice(body);
            tag.extend_from_slice(&[0, 0, 0, 0]);
            tag
        };
        let mut stream = b"FLV\x01\x01\x00\x00\x00\x09\x00\x00\x00\x00".to_vec();
        stream.extend(tag(18, b"metadata"));
        stream.extend(tag(9, &[0x17, 0, 0, 0, 0, 1, 2]));
        stream.extend(tag(9, &[0x17, 1, 0, 0, 0, 3]));
        stream.extend(tag(9, &[0x27, 1, 0, 0, 0, 4]));
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let record = seen.clone();
        let sink: Sink = Arc::new(move |packet| {
            record.lock().unwrap().push(match packet {
                Packet::Config(data) => format!("config {data:?}"),
                Packet::Picture { key, hidden, data } => format!("{key} {hidden} {data:?}"),
                Packet::Sound(_) => "sound".into(),
            })
        });
        let shown = AtomicBool::new(false);
        let first = Notify::new();
        let _ = read_flv(&mut stream.as_slice(), &shown, &first, &sink).await;
        assert_eq!(
            *seen.lock().unwrap(),
            ["config [1, 2]", "true true [3]", "false true [4]"]
        );
    }
}
