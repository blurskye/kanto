//! The native picture stream on Windows and macOS. The private daemon admits
//! the viewer first. D3D11 handles and Mach rights transport the pixels; the
//! framed stream transports only metadata and slot releases.

use super::local_frame_wire::{parse_nonce, scroll, u16_at, u32_at, u64_at};
use kanto_contracts::browser::{BrowserVideoScroll, BrowserVideoTiming};
use std::{
    io,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    runtime::Handle,
    sync::{mpsc, Notify},
    task::JoinHandle,
};

#[cfg(target_os = "macos")]
#[path = "local_frames_mach.rs"]
mod platform;
#[cfg(windows)]
#[path = "local_frames_dxgi.rs"]
mod platform;

pub(super) use platform::LocalTarget;

const STARTUP: Duration = Duration::from_secs(4);

pub(super) struct LocalPicture {
    buffer: Arc<platform::Buffer>,
    lease: Arc<Release>,
    pub(super) timing: BrowserVideoTiming,
    pub(super) scroll: Option<BrowserVideoScroll>,
    pub(super) received: u64,
}

impl LocalPicture {
    pub(super) fn size(&self) -> (u32, u32) {
        self.buffer.size
    }

    pub(super) fn into_surface(self) -> Option<gpui::SurfaceSource> {
        let state = self.lease.state.clone();
        let draw_state = state.clone();
        match self.buffer.surface(
            self.lease,
            Arc::new(move |ok| {
                if !ok {
                    draw_state.fail();
                } else if !draw_state.drawing.swap(true, Ordering::SeqCst) {
                    draw_state.send(Control::Drawn);
                }
            }),
        ) {
            Ok(surface) => Some(surface),
            Err(error) => {
                eprintln!("browser: could not prepare a native picture: {error}");
                state.fail();
                None
            }
        }
    }
}

struct State {
    newest: Mutex<Option<LocalPicture>>,
    controls: mpsc::Sender<Control>,
    drawing: AtomicBool,
    failed: AtomicBool,
    failure: Notify,
}

impl State {
    fn fail(&self) {
        self.failed.store(true, Ordering::SeqCst);
        self.failure.notify_one();
    }

    fn send(&self, command: Control) {
        if self.controls.try_send(command).is_err() {
            self.fail();
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<LocalPicture>> {
        self.newest.lock().unwrap_or_else(|err| err.into_inner())
    }
}

enum Control {
    Drawn,
    Release(u32, u8),
}

struct Release {
    state: Arc<State>,
    generation: u32,
    slot: u8,
    _buffer: Arc<platform::Buffer>,
}

impl Drop for Release {
    fn drop(&mut self) {
        self.state
            .send(Control::Release(self.generation, self.slot));
    }
}

pub(super) struct LocalFrames {
    state: Arc<State>,
    work: JoinHandle<()>,
}

impl LocalFrames {
    pub(super) fn start(
        runtime: &Handle,
        socket: PathBuf,
        nonce: &str,
        viewer: u64,
        target: LocalTarget,
        clock: fn() -> u64,
        ready: impl Fn() + Send + 'static,
        ended: impl FnOnce(String) + Send + 'static,
    ) -> io::Result<Self> {
        let nonce = parse_nonce(nonce).ok_or(io::ErrorKind::InvalidInput)?;
        let (controls, outgoing) = mpsc::channel(32);
        let state = Arc::new(State {
            newest: Mutex::new(None),
            controls,
            drawing: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            failure: Notify::new(),
        });
        let reader = state.clone();
        let work = runtime.spawn(async move {
            let result = run(
                socket, nonce, viewer, target, &reader, outgoing, clock, ready,
            )
            .await;
            reader.failed.store(true, Ordering::SeqCst);
            let dropped = reader.lock().take();
            drop(dropped);
            ended(result.err().map_or_else(
                || "the engine closed its local stream".into(),
                |err| err.to_string(),
            ));
        });
        Ok(Self { state, work })
    }

    pub(super) fn take(&self) -> Option<LocalPicture> {
        self.state.lock().take()
    }

    pub(super) fn drawing(&self) -> bool {
        self.state.drawing.load(Ordering::SeqCst) && !self.state.failed.load(Ordering::SeqCst)
    }
}

impl Drop for LocalFrames {
    fn drop(&mut self) {
        self.work.abort();
        let dropped = self.state.lock().take();
        drop(dropped);
    }
}

async fn run(
    socket: PathBuf,
    nonce: [u8; 16],
    viewer: u64,
    target: LocalTarget,
    state: &Arc<State>,
    outgoing: mpsc::Receiver<Control>,
    clock: fn() -> u64,
    ready: impl Fn() + Send,
) -> io::Result<()> {
    let (mut socket, platform) = tokio::time::timeout(STARTUP, async {
        let mut socket = platform::connect(&socket).await?;
        let mut greeting = vec![b'V'];
        greeting.extend(nonce);
        greeting.extend(viewer.to_le_bytes());
        socket.write_all(&greeting).await?;
        let mut hello = target.hello();
        // Only a benchmark build can exercise refusal with a real admitted viewer.
        if option_env!("KANTO_BUILD_NATIVE_FRAME_BENCHMARK").is_some()
            && std::env::var_os("KANTO_BENCH_REFUSE_NATIVE_FRAMES").is_some()
        {
            hello[0] = b'!';
        }
        send(&mut socket, &hello).await?;
        let platform = platform::Shares::negotiate(message(&mut socket).await?, target).await?;
        Ok::<_, io::Error>((socket, platform))
    })
    .await??;
    let (reader, writer) = tokio::io::split(&mut socket);
    tokio::select! {
        result = receive(reader, platform, state, clock, ready) => result,
        result = control(writer, outgoing) => result,
        _ = state.failure.notified() => Err(io::Error::other("the renderer could not draw a local picture")),
        result = benchmark_disconnect() => result,
    }
}

async fn benchmark_disconnect() -> io::Result<()> {
    // Keep the ordinary viewer subscribed while the test closes its native stream.
    let path = if cfg!(target_os = "macos")
        && option_env!("KANTO_BUILD_NATIVE_FRAME_BENCHMARK").is_some()
    {
        std::env::var_os("KANTO_BENCH_DISCONNECT_NATIVE_FRAMES")
    } else {
        None
    };
    let Some(path) = path.map(PathBuf::from) else {
        return std::future::pending().await;
    };
    loop {
        if tokio::fs::try_exists(&path).await? {
            return Err(io::Error::other("benchmark native viewer disconnected"));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn message(from: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let length = from.read_u32_le().await? as usize;
    if !(1..=4096).contains(&length) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; length];
    from.read_exact(&mut body).await?;
    if body[0] == b'N' {
        return Err(io::Error::other(
            String::from_utf8_lossy(&body[1..]).into_owned(),
        ));
    }
    Ok(body)
}

async fn send(to: &mut (impl AsyncWrite + Unpin), body: &[u8]) -> io::Result<()> {
    let mut message = Vec::with_capacity(4 + body.len());
    message.extend((body.len() as u32).to_le_bytes());
    message.extend(body);
    to.write_all(&message).await
}

async fn control(
    mut writer: impl AsyncWrite + Unpin,
    mut commands: mpsc::Receiver<Control>,
) -> io::Result<()> {
    while let Some(command) = commands.recv().await {
        let mut bytes = [0; 6];
        let body = match command {
            Control::Drawn => b"D".as_slice(),
            Control::Release(generation, slot) => {
                bytes[0] = b'R';
                bytes[1..5].copy_from_slice(&generation.to_le_bytes());
                bytes[5] = slot;
                &bytes
            }
        };
        tokio::time::timeout(STARTUP, send(&mut writer, body)).await??;
    }
    Ok(())
}

async fn receive(
    mut reader: impl AsyncRead + Unpin,
    mut platform: platform::Shares,
    state: &Arc<State>,
    clock: fn() -> u64,
    ready: impl Fn() + Send,
) -> io::Result<()> {
    static KEYS: AtomicU64 = AtomicU64::new(1 << 48);
    let mut buffers: [Option<(u32, Arc<platform::Buffer>)>; 8] = Default::default();
    let first = tokio::time::Instant::now() + STARTUP;
    let mut waiting_for_frame = true;
    loop {
        let body = if waiting_for_frame {
            tokio::time::timeout_at(first, message(&mut reader)).await??
        } else {
            message(&mut reader).await?
        };
        if body.len() < 6 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let generation = u32_at(&body, 1);
        let slot = body[5] as usize;
        let buffer = buffers.get_mut(slot).ok_or(io::ErrorKind::InvalidData)?;
        match body[0] {
            b'B' if body.len() >= 10 => {
                let size = (u16_at(&body, 6), u16_at(&body, 8));
                if size.0 == 0 || size.1 == 0 || size.0 > 8192 || size.1 > 8192 {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let key = KEYS.fetch_add(1, Ordering::Relaxed);
                let imported = platform
                    .import(generation, slot as u8, size, key, &body[10..])
                    .await?;
                *buffer = Some((generation, Arc::new(imported)));
            }
            b'F' if body.len() >= 22 => {
                let (_, buffer) = buffer
                    .as_ref()
                    .filter(|(saved, _)| *saved == generation)
                    .ok_or(io::ErrorKind::InvalidData)?;
                let picture = LocalPicture {
                    buffer: buffer.clone(),
                    lease: Arc::new(Release {
                        state: state.clone(),
                        generation,
                        slot: slot as u8,
                        _buffer: buffer.clone(),
                    }),
                    timing: BrowserVideoTiming {
                        captured: u64_at(&body, 6),
                        encoded: u64_at(&body, 14),
                        relayed: 0,
                    },
                    scroll: scroll(&body[22..], buffer.size),
                    received: clock(),
                };
                waiting_for_frame = false;
                let replaced = state.lock().replace(picture);
                if replaced.is_none() {
                    ready();
                }
            }
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
    }
}
