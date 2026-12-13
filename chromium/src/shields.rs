//! One profile's policy and page counters. The Fetch pump must run even while
//! the command loop is waiting for Page.navigate or a renderer evaluation.
mod cosmetic;
mod fetch;
mod filters;
mod lists;
#[cfg(test)]
mod tests;

use crate::cdp::Cdp;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use url::Url;

pub struct Shields {
    cdp: Cdp,
    state: Shared,
    sources: watch::Sender<Arc<Vec<lists::Source>>>,
    loader: JoinHandle<()>,
    stop: Option<oneshot::Sender<()>>,
}

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<State>>);

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Default)]
struct State {
    policy: Policy,
    cosmetic: cosmetic::Queue,
    pages: HashMap<String, fetch::Page>,
    // At most one unpublished replacement of each kind, never a queue of engines.
    pending: filters::Updates,
    list_status: &'static str,
    rules_rejected: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Level {
    #[default]
    Off,
    Standard,
    Aggressive,
}

impl Level {
    fn parse(value: &Value) -> Result<Self> {
        match value.as_str() {
            Some("off") => Ok(Self::Off),
            Some("standard") => Ok(Self::Standard),
            Some("aggressive") => Ok(Self::Aggressive),
            _ => bail!("Unknown ad blocking level."),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Standard => "standard",
            Self::Aggressive => "aggressive",
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Site {
    level: Option<Level>,
    annoyances: Option<bool>,
}

#[derive(Default)]
struct Policy {
    level: Level,
    annoyances: bool,
    sites: HashMap<String, Site>,
    overrides: HashMap<String, Level>,
    sources: Arc<Vec<lists::Source>>,
}

fn site(url: &Url) -> Option<String> {
    let host = url.host_str()?.trim_end_matches('.');
    if !matches!(url.scheme(), "http" | "https") || host.len() > 253 {
        return None;
    }
    Some(host.strip_prefix("www.").unwrap_or(host).to_owned())
}

impl Policy {
    fn parse(request: &Value) -> Result<Self> {
        let mut policy = Self {
            level: if request["adblock"].is_null() {
                Level::Off
            } else {
                Level::parse(&request["adblock"])?
            },
            annoyances: request["adblock_annoyances"].as_bool().unwrap_or(true),
            sources: Arc::new(lists::sources(&request["adblock_lists"])?),
            ..Self::default()
        };
        if !request["adblock_sites"].is_null() {
            let sites = request["adblock_sites"]
                .as_object()
                .context("Invalid site settings.")?;
            ensure!(sites.len() <= 200, "Too many ad blocking sites.");
            for (host, value) in sites {
                ensure!(
                    host.len() <= 253 && value.is_object(),
                    "Invalid site settings."
                );
                let level = &value["level"];
                policy.sites.insert(
                    host.clone(),
                    Site {
                        level: (!level.is_null())
                            .then(|| Level::parse(level))
                            .transpose()?,
                        annoyances: value["annoyances"].as_bool(),
                    },
                );
            }
        }
        Ok(policy)
    }

    // The next navigation can reach an enabled site before its first
    // frameNavigated event. Only bypass Fetch if every destination is off.
    fn any_site(&self) -> bool {
        self.level != Level::Off
            || self
                .sites
                .values()
                .any(|s| s.level.is_some_and(|l| l != Level::Off))
            || self.overrides.values().any(|l| *l != Level::Off)
    }

    fn effective(&self, page: &fetch::Page) -> (Level, bool, &'static str) {
        let key = page.site.as_deref().unwrap_or_default();
        let site = self.sites.get(key).copied().unwrap_or_default();
        let annoyances = site.annoyances.unwrap_or(self.annoyances);
        if let Some(level) = page.level {
            (level, annoyances, "set for this tab")
        } else if let Some(level) = self.overrides.get(key).copied().or(site.level) {
            (level, annoyances, "set for this site")
        } else {
            (self.level, annoyances, "the default")
        }
    }
}

impl State {
    fn settings(&mut self, policy: Policy, custom: Result<filters::Custom>) {
        self.policy = policy;
        self.rules_rejected = custom.is_err();
        // A rejected edit leaves the last accepted rules in force. An empty
        // replacement explicitly clears them, even while lists are loading.
        if let Ok(rules) = custom {
            self.pending.custom = Some(rules.network);
            self.cosmetic.custom(rules.cosmetic);
        }
        self.refresh_cosmetics();
    }

    fn refresh_cosmetics(&mut self) {
        for session in self.pages.keys() {
            self.cosmetic.refresh(session);
        }
    }

    fn command(&mut self, session: &str, request: &Value) -> Result<Value> {
        let page = self
            .pages
            .get_mut(session)
            .context("Unknown Shields tab.")?;
        if !request["level"].is_null() {
            let level = if request["level"] == "inherit" {
                None
            } else {
                Some(Level::parse(&request["level"])?)
            };
            match request["scope"].as_str().unwrap_or("tab") {
                "tab" => page.level = level,
                "site" => {
                    let key = page.site.as_ref().context("This page has no web site.")?;
                    let overrides = &mut self.policy.overrides;
                    if let Some(level) = level {
                        ensure!(
                            overrides.len() < 200 || overrides.contains_key(key),
                            "Too many site overrides."
                        );
                        overrides.insert(key.clone(), level);
                    } else {
                        overrides.remove(key);
                    }
                }
                _ => bail!("Ad blocking is set for a tab or a site."),
            }
        }
        let (level, _, from) = self.policy.effective(page);
        let (ads, trackers) = page.counts.read();
        let site = page
            .site
            .as_ref()
            .map(|s| format!(" ({s})"))
            .unwrap_or_default();
        let mut text = format!(
            "Ad blocking on this tab{site}: {}, {from}. Blocked here: {ads} ads, {trackers} trackers.",
            level.name()
        );
        if level != Level::Off && self.list_status != "ready" {
            text.push_str(&format!(" Filter lists: {}.", self.list_status));
        }
        if self.rules_rejected {
            text.push_str(" The last custom rule change was rejected.");
        }
        Ok(json!({"text":text, "shields":{
            "site":page.site, "level":level.name(), "blocked":ads.saturating_add(trackers),
            "ads":ads, "trackers":trackers, "lists":self.list_status
        }}))
    }
}

impl Shields {
    pub fn new(cdp: Cdp, request: &Value) -> Result<Self> {
        let state = Shared::default();
        let (sources, rx) = watch::channel(Arc::new(Vec::new()));
        let (stop, stopped) = oneshot::channel();
        let dir = request["adblock_dir"]
            .as_str()
            .map(std::path::PathBuf::from);
        let policy = Policy::parse(request)?;
        let custom = filters::custom(&request["adblock_rules"]);
        state.lock().settings(policy, custom);
        fetch::start(cdp.clone(), state.clone(), stopped)?;
        cosmetic::start(cdp.clone(), state.clone())?;
        let loader = tokio::spawn(lists::load(dir, state.clone(), rx));
        let shields = Self {
            cdp,
            state,
            sources,
            loader,
            stop: Some(stop),
        };
        shields.update_lists(&mut shields.state.lock());
        Ok(shields)
    }

    // Replacing site preferences shouldn't restart a download or compilation.
    fn update_lists(&self, state: &mut State) {
        let policy = &state.policy;
        let enabled = policy.any_site()
            || state
                .pages
                .values()
                .any(|p| p.level.is_some_and(|l| l != Level::Off));
        let wanted = if enabled {
            policy.sources.clone()
        } else {
            Arc::default()
        };
        if wanted.is_empty() {
            state.list_status = "ready";
        }
        if *self.sources.borrow() != wanted {
            state.pending.lists = Some(Vec::new());
            state.cosmetic.lists(Vec::new());
            state.refresh_cosmetics();
            if !wanted.is_empty() {
                state.list_status = "loading";
            }
            self.sources.send_replace(wanted);
        }
    }

    pub async fn attach(&mut self, session: &str, url: &str) -> Result<()> {
        // Tabs enables Page before attaching. Seed already-open documents too.
        let tree = self
            .cdp
            .call(Some(session), "Page.getFrameTree", json!({}))
            .await?;
        let page = fetch::Page::new(&tree["frameTree"], url)?;
        {
            let mut state = self.state.lock();
            state.pages.insert(session.to_owned(), page);
            state.cosmetic.refresh(session);
        }
        if let Err(error) = fetch::configure(&self.cdp, &self.state, session).await {
            self.detach(session);
            return Err(error);
        }
        Ok(())
    }

    pub fn detach(&mut self, session: &str) {
        let mut state = self.state.lock();
        if let Some(page) = state.pages.remove(session) {
            state.cosmetic.refresh(session);
            self.update_lists(&mut state);
            let cdp = self.cdp.clone();
            let session = session.to_owned();
            tokio::spawn(async move { page.retire(&cdp, &session).await });
        }
    }

    pub async fn command(&mut self, session: &str, request: &Value) -> Result<Value> {
        let reply = self.apply(session, request)?;
        if request["op"] == "adblock_settings" || !request["level"].is_null() {
            // Finish transitions before acknowledging settings. A caller
            // can navigate or start a worker immediately after the reply.
            fetch::configure_all(&self.cdp, &self.state).await?;
        }
        Ok(reply)
    }

    fn apply(&mut self, session: &str, request: &Value) -> Result<Value> {
        match request["op"].as_str() {
            Some("adblock_settings") => {
                let policy = Policy::parse(request)?;
                let custom = filters::custom(&request["adblock_rules"]);
                let mut state = self.state.lock();
                state.settings(policy, custom);
                self.update_lists(&mut state);
                Ok(json!({"rules_rejected":state.rules_rejected}))
            }
            Some("adblock") => {
                let mut state = self.state.lock();
                let reply = state.command(session, request)?;
                if !request["level"].is_null() {
                    if request["scope"] == "site" {
                        state.refresh_cosmetics();
                    } else {
                        state.cosmetic.refresh(session);
                    }
                }
                self.update_lists(&mut state);
                Ok(reply)
            }
            _ => bail!("Unknown Shields command."),
        }
    }
}

impl Drop for Shields {
    fn drop(&mut self) {
        self.loader.abort();
        self.state.lock().cosmetic.stop();
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}
