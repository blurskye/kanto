//! Chromium Viz and Kanto have separate control planes. Only the selected
//! target is captured, on demand; local and encoded readers share its leases.
mod encoder;
mod frame;
mod local;
mod socket;
#[cfg(test)]
mod tests;

use crate::cdp::Cdp;
use anyhow::{bail, ensure, Context, Result};
#[cfg(test)]
use frame::Plane;
use frame::{Feedback, Frame};
use serde_json::json;
use socket::Listener;
use std::{
    collections::HashSet,
    ffi::OsString,
    os::fd::OwnedFd,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{unix::AsyncFd, AsyncWriteExt},
    net::UnixStream,
    sync::{mpsc, watch},
    task::JoinSet,
    time::timeout,
};

type Pictures = Option<Arc<Frame>>;
type Messages = mpsc::Sender<Vec<u8>>;
// A picture can wait behind a blocked socket across a tab switch or a
// local-only interval. Keep both identities until the final write.
type Encoded = (u32, u64, Vec<u8>);
const MAX_LEASES: usize = 16;
const START_LIMIT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Encoding {
    enabled: bool,
    epoch: u64,
    key: u64,
    fps: u16,
    bitrate: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Demand {
    capture: bool,
    // A watch receiver can miss P entirely if S follows in the same read.
    // Only restarting capture changes this, not an O toggle or bitrate change.
    capture_epoch: u64,
    video: Encoding,
}

#[derive(Clone, Copy, Default)]
struct Active {
    generation: u32,
    capture_epoch: u64,
}

impl Active {
    fn accepts(self, generation: u32, demand: Demand) -> bool {
        demand.capture
            && self.generation == generation
            && self.capture_epoch == demand.capture_epoch
    }
}

#[derive(Clone, PartialEq, Eq)]
struct View {
    session: String,
    width: u32,
    height: u32,
}

pub struct Endpoint {
    video: PathBuf,
    listener: Listener,
    audio: crate::audio::Listener,
}

impl Endpoint {
    pub fn prepare(path: &str, args: &mut Vec<OsString>) -> Result<Self> {
        let video = Path::new(path).to_owned();
        let listener = Listener::bind(&video, args)?;
        let audio = crate::audio::Listener::bind(&video, args)?;
        Ok(Self {
            video,
            listener,
            audio,
        })
    }

    pub async fn start(
        self,
        cdp: Cdp,
        pid: u32,
        session: &str,
        size: (u32, u32, u32),
    ) -> Result<Native> {
        let stream = UnixStream::connect(&self.video).await?;
        ensure!(
            stream.peer_cred()?.uid() == rustix::process::geteuid().as_raw(),
            "Invalid display owner"
        );
        let (selected, view) = watch::channel(View {
            session: session.into(),
            width: size.0 * size.2,
            height: size.1 * size.2,
        });
        tokio::spawn(async move {
            if let Err(error) = run(stream, self, pid, cdp, view).await {
                eprintln!("Chromium native display stopped: {error:#}");
            }
        });
        Ok(Native { selected })
    }
}

pub struct Native {
    selected: watch::Sender<View>,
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

async fn run(
    stream: UnixStream,
    endpoint: Endpoint,
    pid: u32,
    cdp: Cdp,
    view: watch::Receiver<View>,
) -> Result<()> {
    let (reader, writer) = socket::reader(stream)?;
    let (pictures, frames) = watch::channel(None);
    let (output, messages) = mpsc::channel(8);
    // Backpressure the encoder after one packet, independently of local
    // viewer feedback. The watch channel coalesces intervening Viz frames.
    let (video, packets) = mpsc::channel(1);
    let (demand, requests) = watch::channel(Demand::default());
    let (encoding, control) = watch::channel(Encoding::default());
    let audio = endpoint.audio.start(pid);
    let (active, gate) = watch::channel(Active::default());
    let mut current = None;
    let result = tokio::select! {
        result=commands(reader,demand,frames.clone(),output)=>result,
        result=write(writer,messages,packets,audio,gate,requests.clone())=>result,
        result=encoder::serve(frames,control,video)=>result,
        result=capture(&endpoint.listener,pid,&cdp,view,requests,pictures,encoding,active,&mut current)=>result,
    };
    // Dropping the daemon connection signals fallback even if CDP is stalled.
    if let Some((view, generation)) = current {
        let _ = set_stream(&cdp, &view, generation, false).await;
    }
    result
}

async fn write(
    mut stream: UnixStream,
    mut messages: mpsc::Receiver<Vec<u8>>,
    mut video: mpsc::Receiver<Encoded>,
    mut audio: mpsc::Receiver<(u32, Vec<u8>)>,
    active: watch::Receiver<Active>,
    demand: watch::Receiver<Demand>,
) -> Result<()> {
    loop {
        let body = tokio::select! {
            message=messages.recv()=>match message {Some(body)=>body,None=>return Ok(())},
            Some((generation,epoch,body))=video.recv()=>{
                let current = *demand.borrow();
                if !active.borrow().accepts(generation, current)
                    || !current.video.enabled || epoch != current.video.epoch {
                    continue;
                }
                body
            }
            Some((generation,body))=audio.recv()=>{
                if !active.borrow().accepts(generation, *demand.borrow()) {continue;}
                body
            }
        };
        ensure!(
            (1..=16 * 1024 * 1024).contains(&body.len()),
            "Invalid display message size"
        );
        timeout(START_LIMIT, async {
            stream.write_u32_le(body.len() as u32).await?;
            stream.write_all(&body).await
        })
        .await??;
    }
}

async fn commands(
    reader: AsyncFd<OwnedFd>,
    updates: watch::Sender<Demand>,
    frames: watch::Receiver<Pictures>,
    output: Messages,
) -> Result<()> {
    let mut demand = Demand::default();
    let mut viewers = JoinSet::new();
    let budget = Arc::new(local::Budget::default());
    loop {
        let read = socket::command(&reader);
        tokio::pin!(read);
        // Joining a viewer must not discard a partially received command.
        let (packet, fd) = loop {
            tokio::select! {
                cmd=&mut read=>break cmd?,
                _=viewers.join_next(),if !viewers.is_empty()=>{},
            }
        };
        match packet[0] {
            b'S' => {
                if !demand.capture {
                    demand.capture_epoch = demand.capture_epoch.wrapping_add(1);
                }
                demand.capture = true;
                let fps = u16::from_le_bytes(packet[1..3].try_into()?);
                let bitrate = u32::from_le_bytes(packet[3..7].try_into()?);
                ensure!(
                    (1..=120).contains(&fps) && (1..=100_000_000).contains(&bitrate),
                    "Invalid stream settings"
                );
                demand.video = Encoding {
                    enabled: true,
                    epoch: demand.video.epoch.wrapping_add(1),
                    key: demand.video.key.wrapping_add(1),
                    fps,
                    bitrate,
                };
            }
            b'P' => {
                demand.capture = false;
                demand.video.enabled = false;
            }
            b'O' => {
                let enabled = demand.capture && packet[1] != 0;
                if enabled && !demand.video.enabled {
                    demand.video.epoch = demand.video.epoch.wrapping_add(1);
                }
                demand.video.enabled = enabled;
                if demand.video.enabled {
                    demand.video.key = demand.video.key.wrapping_add(1);
                }
            }
            b'K' if demand.video.enabled => demand.video.key = demand.video.key.wrapping_add(1),
            b'Q' if viewers.len() < 32 => {
                let viewer = u64::from_le_bytes(packet[1..9].try_into()?);
                let fd = fd.context("Missing viewer socket")?;
                let output = output.clone();
                let frames = frames.clone();
                let budget = budget.clone();
                viewers.spawn(async move {
                    if let Err(error) =
                        local::serve(viewer, fd, frames, output.clone(), budget).await
                    {
                        eprintln!("Chromium local display ended: {error:#}");
                    }
                    let mut gone = vec![b'Q'];
                    gone.extend(viewer.to_le_bytes());
                    gone.push(0);
                    let _ = output.send(gone).await;
                });
            }
            // Viz delivers the page itself, never any surrounding window chrome.
            b'C' | b'Q' | b'K' => continue,
            _ => bail!("Unsupported display command"),
        }
        updates.send_if_modified(|old| {
            let changed = *old != demand;
            *old = demand;
            changed
        });
    }
}

async fn set_stream(cdp: &Cdp, view: &View, generation: u32, enabled: bool) -> Result<()> {
    let request = cdp.call(
        Some(&view.session),
        "Page.setFrameStream",
        json!({
            "enabled": enabled, "width": view.width, "height": view.height,
            "generation": generation
        }),
    );
    timeout(START_LIMIT, request)
        .await
        .context("Viz capture request timed out")??;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn capture(
    listener: &Listener,
    pid: u32,
    cdp: &Cdp,
    mut selected: watch::Receiver<View>,
    mut requests: watch::Receiver<Demand>,
    pictures: watch::Sender<Pictures>,
    encoding: watch::Sender<Encoding>,
    active: watch::Sender<Active>,
    current: &mut Option<(View, u32)>,
) -> Result<()> {
    let mut generation = 0u32;
    let mut readers = JoinSet::new();
    let (seen, mut arrived) = watch::channel(0);
    let gate = active.subscribe();
    let mut started = tokio::time::Instant::now();
    let mut lost = None;
    loop {
        let demand = *requests.borrow_and_update();
        let view = selected.borrow_and_update().clone();
        if current
            .as_ref()
            .is_some_and(|(old, gen)| *old != view || !active.borrow().accepts(*gen, demand))
        {
            // Synchronize with publication before retiring the old tab.
            // Readers may still hold leases from that generation.
            lost = None;
            active.send_replace(Active::default());
            pictures.send_replace(None);
            if let Some((old, gen)) = current.take() {
                // A closed tab may have detached its CDP session already.
                let _ = set_stream(cdp, &old, gen, false).await;
                // A slow stop can span more selections, resizes or a pause.
                // Re-read both watches before starting the replacement.
                continue;
            }
        }
        if current.is_none() && demand.capture {
            generation = generation
                .checked_add(1)
                .filter(|g| *g <= i32::MAX as u32)
                .context("Display generation exhausted")?;
            active.send_replace(Active {
                generation,
                capture_epoch: demand.capture_epoch,
            });
            started = tokio::time::Instant::now();
            *current = Some((view.clone(), generation));
            let result = set_stream(cdp, &view, generation, true).await;
            // An obsolete renderer may reject its in-flight start. Retire
            // that request before accepting peers; only a failure for the
            // still requested capture should take down native presentation.
            if *selected.borrow() != view
                || !active.borrow().accepts(generation, *requests.borrow())
            {
                continue;
            }
            result?;
        }
        encoding.send_if_modified(|old| {
            let changed = *old != demand.video;
            *old = demand.video;
            changed
        });
        let pending = current.is_some() && *arrived.borrow_and_update() != generation;
        tokio::select! {
            result=selected.changed()=>result?,
            // Chromium can deliver WebContentsDestroyed on the socket before
            // Target.targetDestroyed on CDP. Give selection a chance to move.
            _=tokio::time::sleep_until(started+Duration::from_millis(500)), if lost.is_some()=>{
                if selected.has_changed()? || requests.has_changed()? { continue; }
                return Err(lost.take().unwrap());
            },
            result=requests.changed()=>result?,
            result=arrived.changed(), if pending=>result?,
            _=tokio::time::sleep_until(started+START_LIMIT), if pending=>bail!("No Viz surface arrived"),
            peer=listener.accept(pid),if readers.len()<8=>{
                let peer=peer?;
                let Some((_,id))=current.as_ref() else {continue};
                readers.spawn(surfaces(peer,*id,view.clone(),pictures.clone(),seen.clone(),gate.clone()));
            }
            Some(done)=readers.join_next(),if !readers.is_empty()=>{
                let (id,result)=done?;
                if current.as_ref().is_some_and(|(_,gen)| *gen==id){
                    lost = Some(result.err().unwrap_or_else(||anyhow::anyhow!("Chromium closed the active surface stream")));
                    started = tokio::time::Instant::now();
                }
            }
        }
    }
}

async fn surfaces(
    peer: AsyncFd<OwnedFd>,
    generation: u32,
    view: View,
    pictures: watch::Sender<Pictures>,
    seen: watch::Sender<u32>,
    gate: watch::Receiver<Active>,
) -> (u32, Result<()>) {
    // accept() can pick up the previous generation's queued connection.
    // Until a packet identifies the peer, EOF cannot retire the new view.
    // A real producer that never delivers is covered by START_LIMIT.
    let mut stream_id = 0;
    let result=async {
        // Reserve a separate entry for the single layout change request.
        let (queue,mut feedback)=mpsc::channel(MAX_LEASES+1);
        let mut outstanding=HashSet::new();
        let mut bytes=[0;128];
        let mut first=true;
        loop {
            tokio::select! {
                biased;
                Some(message)=feedback.recv()=>match message {
                    Feedback::Release(id) => {
                        socket::feedback(&peer,b'D',id).await?;
                        outstanding.remove(&id);
                    }
                    Feedback::SharedMemory(id) => {
                        if gate.borrow().generation == generation && outstanding.contains(&id) {
                            socket::feedback(&peer,b'I',id).await?;
                        }
                    }
                },
                packet=socket::packet(&peer,&mut bytes)=>{
                    let (n,files)=packet?;
                    let mut frame=Frame::parse(&bytes[..n],files)?;
                    stream_id=frame.generation;
                    ensure!(outstanding.len()<MAX_LEASES && outstanding.insert(frame.lease), "Invalid Viz lease");
                    frame.release=Some(queue.clone());
                    let active=gate.borrow();
                    if active.generation!=generation || stream_id!=generation || frame.width.abs_diff(view.width)>1 || frame.height.abs_diff(view.height)>1 {
                        continue;
                    }
                    pictures.send_replace(Some(Arc::new(frame)));
                    if first {
                        first=false;
                        seen.send_replace(generation);
                    }
                }
            }
        }
    }.await;
    (stream_id, result)
}
