//! Viz shares IOSurface rights on a private Mach port. The media thread owns
//! the port, the daemon stream and VideoToolbox; CDP stays on the async runtime.
use crate::cdp::Cdp;
use anyhow::{bail, ensure, Context, Result};
use serde_json::json;
use std::{
    ffi::OsString,
    os::{
        fd::AsRawFd,
        unix::{
            fs::{MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::watch,
    time::timeout,
};

extern "C" {
    fn kanto_mac_channel(video: i32, control: i32, listener: i32, pid: u32);
}

pub struct Endpoint {
    video: PathBuf,
    path: PathBuf,
    listener: UnixListener,
    audio: Option<crate::audio::Listener>,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[derive(Clone, PartialEq, Eq)]
struct View {
    session: String,
    width: u32,
    height: u32,
}

pub struct Native {
    selected: watch::Sender<View>,
}

impl Endpoint {
    pub fn prepare(video: &str, args: &mut Vec<OsString>) -> Result<Self> {
        let video = Path::new(video);
        let dir = video.parent().context("Missing display directory")?;
        let meta = dir.symlink_metadata()?;
        // SAFETY: geteuid takes no arguments.
        ensure!(
            video.is_absolute()
                && meta.is_dir()
                && meta.mode() & 0o077 == 0
                && meta.uid() == unsafe { libc::geteuid() },
            "Chromium needs a private display directory"
        );
        let path = dir.join("v.sock");
        let listener = UnixListener::bind(&path)?;
        let endpoint = Self {
            video: video.into(),
            path,
            listener,
            audio: Some(crate::audio::Listener::bind(video, args)?),
        };
        std::fs::set_permissions(&endpoint.path, std::fs::Permissions::from_mode(0o600))?;
        let mut flag = OsString::from("--kanto-frame-socket=");
        flag.push(&endpoint.path);
        args.push(flag);
        Ok(endpoint)
    }

    pub async fn start(
        mut self,
        cdp: Cdp,
        pid: u32,
        session: &str,
        size: (u32, u32, u32),
    ) -> Result<Native> {
        let video = tokio::net::UnixStream::connect(&self.video).await?;
        // SAFETY: geteuid takes no arguments.
        ensure!(
            video.peer_cred()?.uid() == unsafe { libc::geteuid() },
            "Invalid display owner"
        );
        let video = video.into_std()?;
        video.set_nonblocking(false)?;
        let (worker, controller) = UnixStream::pair()?;
        controller.set_nonblocking(true)?;
        let controller = tokio::net::UnixStream::from_std(controller)?;
        let (selected, view) = watch::channel(View {
            session: session.into(),
            width: size.0 * size.2,
            height: size.1 * size.2,
        });
        let audio = self
            .audio
            .take()
            .context("Missing audio listener")?
            .start(pid);
        std::thread::Builder::new()
            .name("Chromium media".into())
            .spawn(move || {
                // SAFETY: all descriptors are owned by this thread through return.
                unsafe {
                    kanto_mac_channel(
                        video.as_raw_fd(),
                        worker.as_raw_fd(),
                        self.listener.as_raw_fd(),
                        pid,
                    )
                };
            })?;
        tokio::spawn(async move {
            if let Err(error) = control(controller, cdp, view, audio).await {
                eprintln!("Chromium native display stopped: {error:#}");
            }
        });
        Ok(Native { selected })
    }
}

impl Native {
    pub fn select(&self, session: &str, width: u32, height: u32) {
        self.selected.send_if_modified(|view| {
            if view.session == session && (view.width, view.height) == (width, height) {
                return false;
            }
            *view = View {
                session: session.to_owned(),
                width,
                height,
            };
            true
        });
    }
}

async fn set_stream(cdp: &Cdp, view: &View, generation: u32, enabled: bool) -> Result<()> {
    let request = cdp.call(
        Some(&view.session),
        "Page.setFrameStream",
        json!({
            "enabled":enabled,"width":view.width,"height":view.height,"generation":generation
        }),
    );
    timeout(Duration::from_secs(3), request)
        .await
        .context("Viz capture request timed out")??;
    Ok(())
}

async fn control(
    mut worker: tokio::net::UnixStream,
    cdp: Cdp,
    mut selected: watch::Receiver<View>,
    mut audio: tokio::sync::mpsc::Receiver<(u32, Vec<u8>)>,
) -> Result<()> {
    let mut current: Option<View> = None;
    let mut generation = 0u32;
    let mut enabled = false;
    let result: Result<()> = async {
        loop {
            tokio::select! {
                changed=selected.changed()=>changed?,
                Some((id,pcm))=audio.recv()=>{
                    if current.is_some() && id==generation {
                        // Non-negative words select a generation; bit 31 frames PCM.
                        worker.write_u32_le(0x8000_0000 | pcm.len() as u32).await?;
                        worker.write_all(&pcm).await?;
                    }
                    continue;
                },
                command=worker.read_u8()=>match command? {
                    b'S'=>enabled=true,
                    b'P'=>{
                        // An empty PCM record fences all previous generations.
                        // Acknowledge even if no stream was active: the media
                        // thread counts every stop, including back-to-back P/S.
                        worker.write_u32_le(0x8000_0000).await?;
                        enabled=false;
                    },
                    _=>bail!("Invalid native display command"),
                }
            }
            let mut next = selected.borrow_and_update().clone();
            if current.as_ref().is_some_and(|old| !enabled || *old != next) {
                if enabled {
                    // Selection changed, without a stop from the daemon.
                    worker.write_u32_le(0).await?;
                }
                if let Some(old) = current.take() {
                    let _ = set_stream(&cdp, &old, generation, false).await;
                    next = selected.borrow_and_update().clone();
                }
            }
            if enabled && current.is_none() {
                generation = generation
                    .checked_add(1)
                    .filter(|n| *n <= i32::MAX as u32)
                    .context("Display generation exhausted")?;
                worker.write_u32_le(generation).await?;
                let view = current.insert(next);
                let result = set_stream(&cdp, view, generation, true).await;
                // A replaced target may disappear during startup. Leave
                // the changed view pending so it retires this generation.
                if *selected.borrow() == *view {
                    result?;
                }
            }
        }
    }
    .await;
    drop(worker);
    if let Some(old) = current {
        let _ = set_stream(&cdp, &old, generation, false).await;
    }
    result
}

#[cfg(test)]
#[tokio::test]
async fn superseded_start_and_stop_select_only_the_latest_view() -> Result<()> {
    use crate::cdp::tests::{pipes, request, send};
    let (cdp, mut calls, mut replies) = pipes();
    let (worker, mut media) = tokio::net::UnixStream::pair()?;
    let (pcm, audio) = tokio::sync::mpsc::channel(4);
    let view = |name: &str| View {
        session: name.into(),
        width: 1280,
        height: 800,
    };
    let (select, selected) = watch::channel(view("first"));
    let task = tokio::spawn(control(worker, cdp, selected, audio));
    let peer = tokio::task::spawn_blocking(move || {
        let start = request(&mut calls);
        assert_eq!(start["sessionId"], "first");
        assert_eq!(start["params"]["enabled"], true);
        select.send_replace(view("intermediate"));
        send(
            &mut replies,
            json!({"id":start["id"],"error":{"code":-32000,"message":"Target closed"}}),
        );
        let stop = request(&mut calls);
        assert_eq!(stop["sessionId"], "first");
        assert_eq!(stop["params"]["enabled"], false);
        select.send_replace(view("latest"));
        send(&mut replies, json!({"id":stop["id"],"result":{}}));
        let next = request(&mut calls);
        assert_eq!(next["sessionId"], "latest");
        assert_eq!(next["params"]["enabled"], true);
        send(&mut replies, json!({"id":next["id"],"result":{}}));
        (select, replies)
    });
    media.write_u8(b'S').await?;
    timeout(Duration::from_secs(5), async {
        assert_eq!(media.read_u32_le().await?, 1);
        assert_eq!(media.read_u32_le().await?, 0);
        assert_eq!(media.read_u32_le().await?, 2);
        let _live = peer.await?;
        pcm.send((1, vec![1])).await?;
        pcm.send((2, vec![2])).await?;
        assert_eq!(media.read_u32_le().await?, 0x8000_0001);
        assert_eq!(media.read_u8().await?, 2);
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    task.abort();
    Ok(())
}
