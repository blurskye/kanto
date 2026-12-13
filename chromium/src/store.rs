//! One browser, one authenticated native lease, one Store intent. The runtime
//! authenticates and drains input before arm; only its private pipe carries the
//! lease tag. Never include a command or identity in diagnostics or CDP calls.
mod wire;

use crate::cdp::Browser;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    ffi::OsString,
    io::Read,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::sync::broadcast::{self, error::TryRecvError};
use wire::Channel;

const ARM: Duration = Duration::from_secs(5);
const LEASE: Duration = Duration::from_secs(3);
const LIMIT: Duration = Duration::from_secs(120);

pub struct Broker {
    name: Option<String>,
    // Never evict and allow replay during this browser's lifetime.
    used: HashSet<String>,
    current: Arc<Mutex<Option<Intent>>>,
    blurred: bool,
}

#[derive(PartialEq)]
struct Identity {
    tab: u32,
    owner: String,
    request: String,
    extension: String,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Page<'a> {
    pub tab: u32,
    pub target: &'a str,
    pub session: &'a str,
    pub url: &'a str,
}

struct Intent {
    identity: Identity,
    pid: u32,
    target: String,
    session: String,
    url: String,
    events: broadcast::Receiver<Value>,
    clock: Clock,
    last_poll: Duration,
    channel: Channel,
}

// serde_json's Value silently merges duplicate object keys. In already parsed
// JSON every colon outside strings must correspond to one surviving field.
pub fn unique_fields(bytes: &[u8], value: &Value) -> bool {
    fn fields(v: &Value) -> usize {
        match v {
            Value::Object(o) => o.len() + o.values().map(fields).sum::<usize>(),
            Value::Array(a) => a.iter().map(fields).sum(),
            _ => 0,
        }
    }
    let mut count = 0;
    let mut quoted = false;
    let mut bytes = bytes.iter();
    while let Some(byte) = bytes.next() {
        match byte {
            b'\\' if quoted => {
                bytes.next();
            }
            b'"' => quoted = !quoted,
            b':' if !quoted => count += 1,
            _ => {}
        }
    }
    count == fields(value)
}

fn hex_token(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn parse(value: &Value) -> Result<(Identity, &str)> {
    let invalid = "Invalid Store command";
    let owner = value["owner"].as_str().context(invalid)?;
    let request = value["request"].as_str().context(invalid)?;
    let extension = value["extension"].as_str().context(invalid)?;
    let action = value["action"].as_str().context(invalid)?;
    let tab = value["tab"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .context(invalid)?;
    ensure!(
        value.as_object().is_some_and(|o| o.len() == 7)
            && value["op"] == "store"
            && value["id"].is_u64()
            && tab != 0
            && hex_token(owner)
            && hex_token(request)
            && owner != request
            && extension.len() == 32
            && extension.bytes().all(|b| matches!(b, b'a'..=b'p'))
            && matches!(
                action,
                "arm"
                    | "poll"
                    | "shown"
                    | "cancel"
                    | "accept_on_click"
                    | "accept_all_sites"
                    | "accept_no_choice"
            ),
        "Invalid Store command"
    );
    Ok((
        Identity {
            tab,
            owner: owner.into(),
            request: request.into(),
            extension: extension.into(),
        },
        action,
    ))
}

fn listing(url: &str, extension: &str) -> bool {
    url.starts_with("https://chromewebstore.google.com/detail/")
        && url::Url::parse(url).is_ok_and(|url| {
            url.path()
                .rsplit_once('/')
                .is_some_and(|(_, id)| id == extension)
        })
}

impl Broker {
    pub fn launch(enabled: bool, args: &mut Vec<OsString>) -> Result<Self> {
        let name = if enabled {
            let mut bytes = [0u8; 16];
            std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
            let name = format!("{:032x}", u128::from_be_bytes(bytes));
            args.push(format!("--kanto-store-approval={name}").into());
            Some(name)
        } else {
            None
        };
        Ok(Self {
            name,
            used: HashSet::new(),
            current: Arc::default(),
            blurred: false,
        })
    }

    pub fn revoke(&self) {
        *self.current.lock().unwrap() = None;
    }

    // Also covers wait_for, which bypasses the ordinary Tabs dispatcher.
    pub fn guard(&mut self, value: &Value, drained: bool) -> Result<()> {
        let op = value["op"].as_str().unwrap_or_default();
        if op == "store" {
            ensure!(
                value["action"] != "arm" || drained,
                "Browser operations pending"
            );
            return Ok(());
        }
        ensure!(value.get("owner").is_none(), "Unexpected private field");
        if self.name.is_none() {
            return Ok(());
        }
        if op == "focus" {
            self.blurred = value["focused"] != true;
        }
        if self.blurred || op == "close" || (op == "live" && value["active"] != true) {
            self.revoke();
            return Ok(());
        }
        let mut current = refresh(&self.current);
        let Some(intent) = current.as_ref() else {
            return Ok(());
        };
        let modal = intent.channel.modal();
        match op {
            "tabs" | "live" => return Ok(()),
            "focus" | "input" if !modal => return Ok(()),
            "navigate" | "traverse_history" | "new_tab" | "select_tab" | "close_tab" => {
                *current = None;
                ensure!(!modal, "Store confirmation was open");
                return Ok(());
            }
            _ => {}
        }
        bail!("Store confirmation in progress")
    }

    fn reserve(&mut self, identity: &Identity) -> Result<()> {
        let fresh = self.used.len() < 65536 && self.used.insert(identity.request.clone());
        let mut slot = refresh(&self.current);
        if let Some(previous) = slot.as_ref() {
            if previous.identity.owner != identity.owner {
                *slot = None;
            }
            bail!("Store approval unavailable");
        }
        ensure!(fresh && !self.blurred, "Store approval unavailable");
        Ok(())
    }

    pub async fn command(
        &mut self,
        value: &Value,
        active: Option<Page<'_>>,
        browser: &Browser,
    ) -> Result<Value> {
        ensure!(self.name.is_some(), "Store approval unavailable");
        let (identity, action) = match parse(value) {
            Ok(parsed) => parsed,
            Err(error) => {
                self.revoke();
                return Err(error);
            }
        };
        let mut reply = json!({"request":identity.request, "state":"closed"});
        if action == "arm" {
            self.reserve(&identity)?;
            let Page {
                tab,
                target,
                session,
                url,
            } = active.context("No selected tab")?;
            ensure!(
                identity.tab == tab && listing(url, &identity.extension),
                "Select the Store listing"
            );
            let clock = Clock::start()?;
            // Subscribe before the snapshot. Never infer document continuity
            // from an unchanged URL (reload, fragment and history changes).
            let events = browser.cdp.events();
            tokio::time::timeout(
                Duration::from_secs(2),
                verify_page(browser, target, session, url),
            )
            .await
            .context("Store page unavailable")??;
            let mut intent = Intent {
                pid: browser.pid().context("Browser closed")?,
                identity,
                target: target.into(),
                session: session.into(),
                url: url.into(),
                events,
                clock,
                last_poll: Duration::ZERO,
                channel: Channel::listen(
                    self.name.as_deref().context("Store approval unavailable")?,
                )?,
            };
            intent.check()?;
            let request = intent.identity.request.clone();
            *self.current.lock().unwrap() = Some(intent);
            self.watch(request);
            reply["state"] = json!("armed");
        } else {
            self.respond(&identity, action, active, browser.pid(), &mut reply);
        }
        Ok(json!({"store":reply}))
    }

    fn respond(
        &self,
        identity: &Identity,
        action: &str,
        active: Option<Page<'_>>,
        pid: Option<u32>,
        reply: &mut Value,
    ) {
        let mut slot = refresh(&self.current);
        let Some(mut intent) = slot.take() else {
            return;
        };
        let page = Page {
            tab: intent.identity.tab,
            target: &intent.target,
            session: &intent.session,
            url: &intent.url,
        };
        if intent.identity == *identity
            && active == Some(page)
            && pid == Some(intent.pid)
            && intent.act(action, reply).is_ok()
        {
            *slot = Some(intent);
        }
    }

    // This task never waits on the controller, stdout, a renderer or a client.
    // Only the current intent can keep a descriptor alive between commands.
    fn watch(&self, request: String) {
        let current = Arc::downgrade(&self.current);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(20)).await;
                let Some(current) = current.upgrade() else {
                    break;
                };
                if !refresh(&current)
                    .as_ref()
                    .is_some_and(|i| i.identity.request == request)
                {
                    break;
                }
            }
        });
    }
}

async fn verify_page(browser: &Browser, target: &str, session: &str, url: &str) -> Result<()> {
    let cdp = &browser.cdp;
    let info = cdp
        .call(None, "Target.getTargetInfo", json!({"targetId":target}))
        .await?;
    let page = &info["targetInfo"];
    ensure!(
        page["type"] == "page"
            && page["attached"] == true
            && page["targetId"] == target
            && page["url"] == url
            && !target.is_empty()
            && target.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid Store target"
    );
    let tree = cdp
        .call(Some(session), "Page.getFrameTree", json!({}))
        .await?;
    let frame = &tree["frameTree"]["frame"];
    let document = frame["url"].as_str().context("Missing Store URL")?;
    let fragment = frame["urlFragment"].as_str().unwrap_or_default();
    ensure!(
        frame["id"] == target
            && frame["loaderId"].as_str().is_some_and(|id| !id.is_empty())
            && frame["securityOrigin"] == "https://chromewebstore.google.com"
            && url.strip_prefix(document) == Some(fragment)
            && frame["unreachableUrl"].is_null(),
        "Invalid Store document"
    );
    let world = cdp
        .call(
            Some(session),
            "Page.createIsolatedWorld",
            json!({"frameId":target, "worldName":"kanto.store"}),
        )
        .await?;
    let context = world["executionContextId"]
        .as_i64()
        .context("Invalid Store context")?;
    let visible = cdp.call(Some(session), "Runtime.callFunctionOn", json!({
        "executionContextId":context, "returnByValue":true, "silent":true,
        "functionDeclaration":"function(){return document.visibilityState === 'visible' && document.hasFocus()}"
    })).await?;
    ensure!(visible["result"]["value"] == true, "Store page not focused");
    Ok(())
}

fn refresh(current: &Mutex<Option<Intent>>) -> MutexGuard<'_, Option<Intent>> {
    let mut slot = current.lock().unwrap();
    if let Some(mut intent) = slot.take() {
        if intent.advance().is_ok() {
            *slot = Some(intent);
        }
    }
    slot
}

impl Intent {
    fn check(&mut self) -> Result<Duration> {
        // Use a private cursor so a queued controller event cannot be overtaken
        // by a decision. A lag, closed pipe, or sustained flood revokes the arm.
        for _ in 0..=256 {
            match self.events.try_recv() {
                Ok(event) if !invalidates(&event, &self.session, &self.target, &self.url) => {}
                Err(TryRecvError::Empty) => {
                    let now = self.clock.elapsed()?;
                    ensure!(
                        valid_time(now, self.last_poll, self.channel.listening()),
                        "Store expired"
                    );
                    return Ok(now);
                }
                _ => break,
            }
        }
        bail!("Store page changed")
    }

    fn advance(&mut self) -> Result<()> {
        let now = self.check()?;
        self.channel
            .advance(self.pid, &self.target, &self.identity.extension, now)
    }

    fn act(&mut self, action: &str, reply: &mut Value) -> Result<()> {
        let now = self.check()?;
        self.channel
            .act(action, &self.target, &self.identity.extension, now)?;
        self.channel.report(reply);
        if action == "poll" && reply["state"] != "closed" {
            self.last_poll = now;
        }
        Ok(())
    }
}

fn invalidates(event: &Value, session: &str, target: &str, url: &str) -> bool {
    let params = &event["params"];
    let method = event["method"].as_str().unwrap_or_default();
    match method {
        "Target.targetDestroyed" | "Target.targetCrashed" => params["targetId"] == target,
        "Target.detachedFromTarget" => {
            params["sessionId"] == session || params["targetId"] == target
        }
        "Target.attachedToTarget" => params["targetInfo"]["targetId"] == target,
        "Target.targetCreated" => params["targetInfo"]["type"] == "page",
        "Target.targetInfoChanged" => {
            let info = &params["targetInfo"];
            info["targetId"] == target
                && (info["type"] != "page" || info["url"] != url || info["attached"] != true)
        }
        _ if event["sessionId"] != session => false,
        "Page.frameStartedNavigating"
        | "Page.frameRequestedNavigation"
        | "Page.frameStartedLoading"
        | "Page.navigatedWithinDocument"
        | "Page.frameDetached" => params["frameId"] == target,
        "Page.frameNavigated" => params["frame"]["parentId"].is_null(),
        "Page.screencastVisibilityChanged" => params["visible"] != true,
        "Inspector.detached"
        | "Inspector.targetCrashed"
        | "Page.javascriptDialogOpening"
        | "Page.fileChooserOpened"
        | "Page.windowOpen" => true,
        _ => false,
    }
}

fn valid_time(now: Duration, last_poll: Duration, listening: bool) -> bool {
    now < LIMIT && now < last_poll + LEASE && (!listening || now < ARM)
}

// CLOCK_BOOTTIME counts suspended time. A gap relative to MONOTONIC also
// revokes short sleeps which would otherwise leave a lease alive on resume.
struct Clock {
    boot: Duration,
    awake: Instant,
}

impl Clock {
    fn boot() -> Result<Duration> {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: t is writable for the duration of the call.
        ensure!(
            unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) } == 0,
            "Clock unavailable"
        );
        Ok(Duration::new(t.tv_sec as u64, t.tv_nsec as u32))
    }

    fn start() -> Result<Self> {
        Ok(Self {
            boot: Self::boot()?,
            awake: Instant::now(),
        })
    }

    fn elapsed(&self) -> Result<Duration> {
        let elapsed = Self::boot()?
            .checked_sub(self.boot)
            .context("Clock changed")?;
        ensure!(
            elapsed.abs_diff(self.awake.elapsed()) < Duration::from_millis(5),
            "Store interrupted"
        );
        Ok(elapsed)
    }
}

#[cfg(test)]
mod tests;
