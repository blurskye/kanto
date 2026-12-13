//! The CDP reader and command loop are independent of this event consumer.
//! No lock is held during network matching, CDP calls or list compilation.
mod targets;

use super::filters::{Block, Matcher};
use super::{site, Cdp, Level, Shared, State};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, oneshot};
use tokio::task::JoinSet;
use tokio::time::timeout;
use url::Url;

const MAX_FRAMES: usize = 256;
const MAX_URL: usize = 32 * 1024;
const MAX_IN_FLIGHT: usize = 32;
const DEADLINE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Counts {
    ads: AtomicU64,
    trackers: AtomicU64,
}

impl Counts {
    pub fn read(&self) -> (u64, u64) {
        (
            self.ads.load(Ordering::Relaxed),
            self.trackers.load(Ordering::Relaxed),
        )
    }

    pub fn record(&self, block: Block) {
        let total = match block {
            Block::Ad => &self.ads,
            Block::Tracker => &self.trackers,
        };
        total.fetch_add(1, Ordering::Relaxed);
    }
}

struct Frame {
    parent: String,
    origin: Option<String>,
    // The last paused document request, including redirects. Only a new
    // remote session may consume it; the old document keeps its origin.
    navigating_to: Option<String>,
}

pub(super) struct Page {
    pub site: Option<String>,
    pub level: Option<Level>,
    pub counts: Arc<Counts>,
    pub root: String,
    pub url: Option<Url>,
    loader: String,
    origin: Option<String>,
    children: HashMap<String, Frame>,
    targets: HashMap<String, targets::Child>,
}

fn web(url: &str) -> Option<Url> {
    if url.len() > MAX_URL {
        return None;
    }
    let url = Url::parse(url).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

impl Page {
    pub fn new(tree: &Value, fallback: &str) -> Result<Self> {
        let frame = &tree["frame"];
        let url = web(frame["url"].as_str().unwrap_or(fallback));
        let mut page = Self {
            root: frame["id"]
                .as_str()
                .context("Missing Chromium frame ID.")?
                .to_owned(),
            loader: frame["loaderId"].as_str().unwrap_or_default().to_owned(),
            site: url.as_ref().and_then(site),
            url: url.clone(),
            origin: url.map(|url| url.origin().ascii_serialization()),
            level: None,
            counts: Arc::default(),
            children: HashMap::new(),
            targets: HashMap::new(),
        };
        let mut trees = vec![tree];
        while let Some(tree) = trees.pop() {
            for child in tree["childFrames"].as_array().into_iter().flatten() {
                if page.children.len() == MAX_FRAMES {
                    return Ok(page);
                }
                page.frame("Page.frameNavigated", child);
                trees.push(child);
            }
        }
        Ok(page)
    }

    pub fn frame(&mut self, method: &str, params: &Value) {
        match method {
            "Page.frameNavigated" => {
                let f = &params["frame"];
                let Some(id) = f["id"].as_str() else { return };
                if let Some(parent) = f["parentId"].as_str() {
                    if self.children.len() < MAX_FRAMES || self.children.contains_key(id) {
                        let origin = f["url"]
                            .as_str()
                            .and_then(web)
                            .map(|u| u.origin().ascii_serialization());
                        self.children.insert(
                            id.into(),
                            Frame {
                                parent: parent.into(),
                                origin,
                                navigating_to: None,
                            },
                        );
                    }
                } else {
                    // Same-document navigation fires navigatedWithinDocument,
                    // not frameNavigated. Never reset on a provisional request.
                    let loader = f["loaderId"].as_str().unwrap_or_default();
                    if loader.is_empty() || loader != self.loader || self.root != id {
                        self.counts = Arc::default();
                        self.children.clear();
                        self.targets.clear();
                    }
                    self.root = id.into();
                    self.loader = loader.into();
                    let url = f["url"].as_str().and_then(web);
                    self.site = url.as_ref().and_then(site);
                    self.url = url.clone();
                    self.origin = url.map(|u| u.origin().ascii_serialization());
                }
            }
            "Page.frameAttached" if self.children.len() < MAX_FRAMES => {
                if let (Some(id), Some(parent)) =
                    (params["frameId"].as_str(), params["parentFrameId"].as_str())
                {
                    self.children.insert(
                        id.into(),
                        Frame {
                            parent: parent.into(),
                            origin: None,
                            navigating_to: None,
                        },
                    );
                }
            }
            "Page.frameDetached" => {
                if let Some(id) = params["frameId"].as_str() {
                    self.children.remove(id);
                }
            }
            _ => {}
        }
    }

    // The top page selects policy. ABP domain= and third-party tests use the
    // initiating frame, or the parent for a subdocument navigation.
    fn source(&self, session: &str, params: &Value) -> Option<(&str, &'static str)> {
        let root = self.origin.as_deref()?;
        let target = self.targets.get(session);
        let mut frame = params["frameId"].as_str().unwrap_or_default();
        let kind = match params["resourceType"].as_str()? {
            "Document" => {
                if frame == self.root {
                    return None;
                }
                frame = &self.children.get(frame)?.parent;
                "subdocument"
            }
            "Script" => "script",
            "Image" => "image",
            "Font" => "font",
            "Stylesheet" => "stylesheet",
            "Media" => "media",
            "XHR" | "Fetch" | "EventSource" => "xmlhttprequest",
            "Ping" => "ping",
            "CSPViolationReport" => "csp_report",
            "WebSocket" | "Preflight" => return None,
            _ => "other",
        };
        // After a process swap the parent can drop its local frame entry.
        // A nested document's parent can itself be that remote root.
        let initiator = target.and_then(|t| t.origin.as_deref());
        let origin = if target.is_some_and(|t| t.target == frame) {
            initiator
        } else {
            self.children.get(frame).and_then(|f| f.origin.as_deref())
        }
        .or(initiator.filter(|_| kind != "subdocument"))
        .unwrap_or(root);
        Some((origin, kind))
    }
}

pub(super) async fn enable(cdp: &Cdp, session: &str) -> Result<()> {
    intercept(cdp, session).await?;
    if let Err(error) = targets::watch(cdp, session, true).await {
        disable(cdp, session).await;
        return Err(error);
    }
    Ok(())
}

async fn intercept(cdp: &Cdp, session: &str) -> Result<()> {
    let patterns = json!({"patterns":[{"urlPattern":"http://*"},{"urlPattern":"https://*"}]});
    timeout(DEADLINE, cdp.call(Some(session), "Fetch.enable", patterns)).await??;
    Ok(())
}

pub(super) async fn disable(cdp: &Cdp, session: &str) {
    let _ = targets::watch(cdp, session, false).await;
    let _ = timeout(
        DEADLINE,
        cdp.call(Some(session), "Fetch.disable", json!({})),
    )
    .await;
}

pub(super) fn start(cdp: Cdp, state: Shared, stop: oneshot::Receiver<()>) -> Result<()> {
    // Subscribe before the first Fetch.enable. The default adblock engine is
    // single-threaded, so drive the future on a dedicated OS thread.
    let events = cdp.interception();
    let runtime = tokio::runtime::Handle::try_current()?;
    std::thread::Builder::new()
        .name("shields-fetch".into())
        .spawn(move || {
            runtime.block_on(run(cdp, state, events, stop));
        })?;
    Ok(())
}

pub(super) fn decide(
    state: &Shared,
    matcher: &mut Matcher,
    session: &str,
    params: &Value,
) -> Option<(Arc<Counts>, Block)> {
    let url = params["request"]["url"].as_str()?;
    if url.len() > MAX_URL || !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    let (level, annoyances, source, kind, counts, pending) = {
        let mut state = state.lock();
        let State { pages, policy, .. } = &mut *state;
        let page = if pages.contains_key(session) {
            pages.get_mut(session)?
        } else {
            pages.values_mut().find(|page| page.owns(session))?
        };
        if params["resourceType"] == "Document" {
            if let Some(frame) = params["frameId"]
                .as_str()
                .and_then(|id| page.children.get_mut(id))
            {
                frame.navigating_to = web(url).map(|u| u.origin().ascii_serialization());
            }
        }
        let (level, annoyances, _) = policy.effective(page);
        if level == Level::Off {
            return None;
        }
        let (source, kind) = page.source(session, params)?;
        (
            level,
            annoyances,
            source.to_owned(),
            kind,
            page.counts.clone(),
            std::mem::take(&mut state.pending),
        )
    };
    matcher.apply(pending);
    let block = matcher.check(level, annoyances, url, &source, kind)?;
    Some((counts, block))
}

// Record only an acknowledged failRequest. The captured counters belong to
// that document, even if the tab has already navigated when the reply arrives.
async fn finish(
    cdp: Cdp,
    session: String,
    id: String,
    block: Option<(Arc<Counts>, Block)>,
) -> bool {
    if let Some((counts, hit)) = block {
        let params = json!({"requestId":id,"errorReason":"BlockedByClient"});
        if matches!(
            timeout(
                DEADLINE,
                cdp.call(Some(&session), "Fetch.failRequest", params)
            )
            .await,
            Ok(Ok(_))
        ) {
            counts.record(hit);
            return true;
        }
    }
    let result = timeout(
        DEADLINE,
        cdp.call(
            Some(&session),
            "Fetch.continueRequest",
            json!({"requestId":id}),
        ),
    )
    .await;
    match result {
        Ok(Ok(_)) => true,
        // Chromium can cancel a request before we resume it. A transport
        // failure, by contrast, can leave a live interception stranded.
        Ok(Err(error)) => {
            error.to_string().contains("Invalid InterceptionId") || targets::gone(&error)
        }
        Err(_) => false,
    }
}

async fn run(
    cdp: Cdp,
    state: Shared,
    mut events: broadcast::Receiver<Value>,
    mut stop: oneshot::Receiver<()>,
) {
    let mut matcher = Matcher::default();
    let mut calls = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = &mut stop => break,
            reply = calls.join_next(), if !calls.is_empty() => {
                if matches!(reply, Some(Ok(true))) { continue; }
            }
            event = events.recv(), if calls.len() < MAX_IN_FLIGHT => match event {
                Err(broadcast::error::RecvError::Closed) => return,
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Ok(event) => {
                    let Some(session) = event["sessionId"].as_str() else { continue };
                    let params = &event["params"];
                    match event["method"].as_str().unwrap_or_default() {
                        "Target.attachedToTarget" => {
                            let Some(id) = params["sessionId"].as_str() else { continue };
                            let info = &params["targetInfo"];
                            let accepted = info["type"] == "iframe"
                                && targets::attach(&state, session, id, info);
                            calls.spawn(targets::start(cdp.clone(), session.into(), id.into(),
                                accepted, params["waitingForDebugger"] == true));
                        }
                        "Target.detachedFromTarget" => {
                            if let Some(id) = params["sessionId"].as_str() {
                                targets::detach(&state, id);
                            }
                        }
                        "Target.targetInfoChanged" => {
                            targets::changed(&state, session, &params["targetInfo"]);
                        }
                        "Fetch.requestPaused" => {
                            let Some(id) = params["requestId"].as_str() else { continue };
                            // A panic inside a third-party rule matcher must
                            // never abandon this or future intercepted loads.
                            let block = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                decide(&state, &mut matcher, session, params)
                            })).unwrap_or_else(|_| {
                                matcher = Matcher::default();
                                state.lock().list_status = "unavailable";
                                None
                            });
                            calls.spawn(finish(cdp.clone(), session.into(), id.into(), block));
                        }
                        method @ ("Page.frameAttached" | "Page.frameDetached" | "Page.frameNavigated") => {
                            let mut state = state.lock();
                            if let Some(page) = state.pages.get_mut(session) {
                                page.frame(method, params);
                                if method == "Page.frameNavigated" && params["frame"]["parentId"].is_null() {
                                    state.cosmetic.refresh(session);
                                }
                            } else if let Some(page) = state.pages.values_mut().find(|page| page.owns(session)) {
                                page.child_frame(session, method, params);
                            }
                        }
                        "Page.navigatedWithinDocument" => {
                            let mut state = state.lock();
                            if let Some(page) = state.pages.get_mut(session) {
                                if params["frameId"].as_str() == Some(page.root.as_str()) {
                                    page.url = params["url"].as_str().and_then(web);
                                    state.cosmetic.refresh(session);
                                }
                            }
                        }
                        "Runtime.bindingCalled" if params["name"] == super::cosmetic::BINDING => {
                            state.lock().cosmetic.tokens(session, params);
                        }
                        _ => {}
                    }
                    continue;
                }
            }
        }
        // A lost requestPaused cannot be reconstructed. Disable interception
        // to release outstanding loads, then resync the frames and re-arm.
        events = cdp.interception();
        calls = JoinSet::new();
        reset(&cdp, &state, true).await;
    }
    reset(&cdp, &state, false).await;
}

async fn reset(cdp: &Cdp, state: &Shared, restart: bool) {
    let sessions: Vec<_> = state.lock().pages.keys().cloned().collect();
    let mut jobs = JoinSet::new();
    for session in sessions {
        let cdp = cdp.clone();
        let state = state.clone();
        jobs.spawn(async move {
            disable(&cdp, &session).await;
            if !restart || !state.lock().pages.contains_key(&session) {
                return;
            }
            if let Some(page) = state.lock().pages.get_mut(&session) {
                page.targets.clear();
            }
            let tree = cdp.call(Some(&session), "Page.getFrameTree", json!({}));
            if let Ok(Ok(tree)) = timeout(DEADLINE, tree).await {
                if let Ok(mut fresh) = Page::new(&tree["frameTree"], "") {
                    let mut state = state.lock();
                    let Some(page) = state.pages.get_mut(&session) else {
                        return;
                    };
                    fresh.level = page.level;
                    if fresh.loader == page.loader {
                        fresh.counts = page.counts.clone();
                    }
                    *page = fresh;
                    state.cosmetic.refresh(&session);
                }
            }
            let _ = enable(&cdp, &session).await;
        });
    }
    while jobs.join_next().await.is_some() {}
}
