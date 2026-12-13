//! Demand-driven JPEG pictures for viewers without a native frame stream.

use std::future::Future;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::cdp::Cdp;

// Kanto's frame limit applies to the base64 text, before JSON framing.
const MAX_FRAME_DATA: usize = 2 * 1024 * 1024;
const MAX_VIEWPORT: (u32, u32) = (2560, 1600);
const FIRST_RETRY: Duration = Duration::from_millis(100);
const MAX_RETRY: Duration = Duration::from_secs(5);

pub struct Frames {
    cdp: Cdp,
    output: mpsc::Sender<Value>,
    active: Option<Active>,
}

#[derive(Clone, PartialEq, Eq)]
struct View {
    session: String,
    tab: u32,
    width: u32,
    height: u32,
}

struct Active {
    view: View,
    // Closing this sender (including on Drop) wakes the worker even on a
    // static page. The worker owns Page.stopScreencast through shutdown.
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<Result<()>>,
}

impl Frames {
    pub fn new(cdp: Cdp, output: mpsc::Sender<Value>) -> Self {
        Self {
            cdp,
            output,
            active: None,
        }
    }

    pub async fn update(
        &mut self,
        session: &str,
        tab: u32,
        enabled: bool,
        width: u32,
        height: u32,
    ) -> Result<()> {
        let view = View {
            session: session.to_owned(),
            tab,
            width,
            height,
        };
        // The daemon retries a refused initial live request, but caches JPEG
        // mode after that. Replacement casts must recover in the worker too.
        let continuing = self
            .active
            .as_ref()
            .is_some_and(|active| active.stop.is_some());
        if let Some(active) = &mut self.active {
            if enabled && active.view == view && continuing && !active.task.is_finished() {
                return Ok(());
            }
            // Join before starting the next cast: a late stop on resize
            // would otherwise kill the new stream on the same CDP session.
            active.stop.take();
            let stopped = (&mut active.task).await;
            self.active = None;
            // The old cast's failure says nothing about the new viewport.
            match stopped {
                Ok(Ok(())) => {}
                Ok(Err(error)) => eprintln!("Chromium pictures stopped: {error:#}"),
                Err(error) => eprintln!("Chromium picture task failed: {error}"),
            }
        }
        if !enabled || self.output.is_closed() {
            return Ok(());
        }
        ensure!(
            (1..=MAX_VIEWPORT.0).contains(&width) && (1..=MAX_VIEWPORT.1).contains(&height),
            "Invalid Chromium picture size"
        );

        let cdp = self.cdp.clone();
        let output = self.output.clone();
        let target = view.clone();
        let (stop, shutdown) = oneshot::channel();
        let (ready, started) = oneshot::channel();
        let ready = (!continuing).then_some(ready);
        let task = tokio::spawn(async move {
            // Subscribe before start: a static page may send just one frame,
            // even before Chromium replies to the start command.
            let events = cdp.pictures();
            let call = |method: &'static str, params| {
                let request = cdp.call(Some(target.session.as_str()), method, params);
                async move {
                    tokio::time::timeout(Duration::from_secs(3), request)
                        .await
                        .with_context(|| format!("Chromium {method} timed out"))?
                }
            };
            screencast(&target, &output, events, call, ready, shutdown).await
        });
        // Retain the task even if the caller cancels startup. Dropping the
        // local stop sender then requests shutdown, and the next update joins it.
        let active = self.active.insert(Active {
            view,
            stop: None,
            task,
        });
        if !continuing && started.await.is_err() {
            let result = (&mut active.task).await;
            self.active = None;
            result??;
            bail!("Chromium picture stream closed during startup");
        }
        active.stop = Some(stop);
        Ok(())
    }
}

async fn screencast<F>(
    view: &View,
    output: &mpsc::Sender<Value>,
    mut events: broadcast::Receiver<Value>,
    call: impl Fn(&'static str, Value) -> F,
    mut ready: Option<oneshot::Sender<()>>,
    mut shutdown: oneshot::Receiver<()>,
) -> Result<()>
where
    F: Future<Output = Result<Value>>,
{
    let mut pictures = Pictures::default();
    let mut retry = FIRST_RETRY;
    loop {
        let capture = async {
            call(
                "Page.startScreencast",
                json!({
                    "format": "jpeg", "quality": 60,
                    "maxWidth": view.width, "maxHeight": view.height,
                    "everyNthFrame": 1, "maxFramesInFlight": 1, "sendLastFrame": true,
                }),
            )
            .await
            .context("Starting Chromium pictures")?;
            if let Some(ready) = ready.take() {
                let _ = ready.send(());
            }

            loop {
                pictures.flush(output);
                let event = tokio::select! {
                    event = events.recv() => event,
                    // A static page need not paint again after the pipe drains.
                    () = tokio::time::sleep(Duration::from_millis(16)),
                        if pictures.pending.is_some() => continue,
                };
                let mut event = match event {
                    Ok(event) => event,
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                    // A missing packet may have consumed Chromium's last
                    // credit. Only a fresh cast can recover the lost token.
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        bail!("Lost Chromium picture credit")
                    }
                };
                if event["method"] != "Page.screencastFrame"
                    || event["sessionId"] != view.session.as_str()
                {
                    continue;
                }
                let params = &mut event["params"];
                let Some(id) = params["sessionId"].as_i64() else {
                    continue;
                };
                // The inner integer is Chromium's ACK token, not the outer
                // target session. Discarded pictures return their credit too.
                call("Page.screencastFrameAck", json!({"sessionId": id}))
                    .await
                    .context("Acknowledging a Chromium picture")?;
                // A successful start alone doesn't prove ACKs work.
                retry = FIRST_RETRY;
                pictures.offer(picture(view, params["data"].take()));
            }
        };

        let result: Result<()> = tokio::select! {
            biased;
            _ = &mut shutdown => Ok(()),
            () = output.closed() => Ok(()),
            result = capture => result,
        };
        let stopped = call("Page.stopScreencast", json!({})).await;
        match result {
            Ok(()) => return stopped.context("Stopping Chromium pictures").map(|_| ()),
            Err(error) if ready.is_some() || events.is_closed() => return Err(error),
            Err(error) => eprintln!("Retrying Chromium pictures in {retry:?}: {error:#}"),
        }
        if let Err(error) = stopped {
            eprintln!("Stopping failed Chromium cast: {error:#}");
        }

        // Bound the retry rate while demand lasts. A quiet page can
        // legitimately send a single frame, so never time out a paint.
        tokio::select! {
            biased;
            _ = &mut shutdown => return Ok(()),
            () = output.closed() => return Ok(()),
            () = tokio::time::sleep(retry) => {}
        }
        retry = (retry * 2).min(MAX_RETRY);
        // Drop stale credits, but subscribe before the next start reply.
        events = events.resubscribe();
    }
}

// At most one frame queued among replies plus the latest pending picture.
// Never wait for stdout to return an ACK.
#[derive(Default)]
struct Pictures {
    pending: Option<Value>,
    dropped: u64,
}

impl Pictures {
    fn offer(&mut self, frame: Option<Value>) {
        if frame.is_none() || self.pending.is_some() {
            self.dropped += 1;
        }
        if frame.is_some() {
            self.pending = frame;
        }
    }

    fn flush(&mut self, output: &mpsc::Sender<Value>) {
        if self.pending.is_none() || output.capacity() != output.max_capacity() {
            return;
        }
        let Ok(slot) = output.try_reserve() else {
            return;
        };
        let mut frame = self.pending.take().unwrap();
        if self.dropped > 0 {
            frame["dropped"] = json!(std::mem::take(&mut self.dropped));
        }
        slot.send(frame);
    }
}

fn picture(view: &View, data: Value) -> Option<Value> {
    let text = data.as_str()?;
    if text.len() > MAX_FRAME_DATA {
        return None;
    }
    let jpeg = STANDARD.decode(text).ok()?;
    let (width, height) = jpeg_size(&jpeg)?;
    // Capture is capped to the CSS viewport. Reject late pre-resize pixels;
    // the compositor may round odd dimensions to an even video surface.
    if width.abs_diff(view.width) > 1 || height.abs_diff(view.height) > 1 {
        return None;
    }
    let mut frame = json!({
        "event": "frame", "tab": view.tab, "fallback": true,
        "width": view.width, "height": view.height,
    });
    frame["data"] = data;
    Some(frame)
}

fn jpeg_size(jpeg: &[u8]) -> Option<(u32, u32)> {
    let mut rest = jpeg
        .strip_prefix(&[0xff, 0xd8])?
        .strip_suffix(&[0xff, 0xd9])?;
    while let [0xff, marker, hi, lo, ..] = rest {
        let size = usize::from(u16::from_be_bytes([*hi, *lo]));
        let segment = rest.get(4..2 + size)?;
        match *marker {
            0xc0..=0xc2 => {
                let [_, h1, h2, w1, w2, ..] = *segment else {
                    return None;
                };
                let width = u32::from(u16::from_be_bytes([w1, w2]));
                let height = u32::from(u16::from_be_bytes([h1, h2]));
                return (width > 0 && height > 0).then_some((width, height));
            }
            0xda => return None,
            _ => rest = &rest[2 + size..],
        }
    }
    None
}

#[cfg(test)]
mod tests;
