//! Subscription I/O and compilation never run in the Fetch pump.
use super::{filters, Shared};
use anyhow::{ensure, Context, Result};
use reqwest::Client;
use serde_json::Value;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::{spawn_blocking, JoinSet};
use url::Url;

const MAX_LIST: usize = 8 * 1024 * 1024;
const MAX_TOTAL: usize = 24 * 1024 * 1024;
const MAX_LINES: usize = 600_000;
const FRESH: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Source {
    pub url: Url,
    pub tracker: bool,
    pub optional: bool,
}

pub(super) fn sources(value: &Value) -> Result<Vec<Source>> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    let lists = value.as_array().context("Invalid filter lists.")?;
    ensure!(lists.len() <= 32, "Too many filter lists.");
    lists
        .iter()
        .map(|list| {
            let address = list["url"].as_str().context("Missing filter list URL.")?;
            ensure!(address.len() <= 2048, "Filter list address too long.");
            let url = Url::parse(address)?;
            ensure!(
                matches!(url.scheme(), "http" | "https")
                    && url.has_host()
                    && url.username().is_empty()
                    && url.password().is_none(),
                "Invalid filter list URL."
            );
            Ok(Source {
                url,
                tracker: list["tracker"].as_bool().unwrap_or(false),
                optional: list["annoyance_only"].as_bool().unwrap_or(false),
            })
        })
        .collect()
}

pub(super) fn validated(bytes: Vec<u8>) -> Option<String> {
    if bytes.len() > MAX_LIST {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    text.lines()
        .take(16)
        .any(|line| line.starts_with('!') || line.starts_with("[Adblock"))
        .then_some(text)
}

// The backend shares this directory across owners. Only cache these public
// subscriptions, never owner-provided addresses, rules or compiled engines.
fn cache_path(dir: &Path, url: &Url) -> Option<PathBuf> {
    let name = match url.as_str() {
        "https://easylist.to/easylist/easylist.txt" => "easylist",
        "https://easylist.to/easylist/easyprivacy.txt" => "easyprivacy",
        "https://ublockorigin.github.io/uAssets/filters/filters.txt" => "ubo",
        "https://secure.fanboy.co.nz/fanboy-cookiemonster.txt" => "cookies",
        "https://secure.fanboy.co.nz/fanboy-annoyance.txt" => "annoyances",
        "https://easylist.to/easylist/fanboy-social.txt" => "social",
        _ => return None,
    };
    Some(dir.join(format!("chromium-{name}.txt")))
}

fn cached(path: &Path) -> Option<(String, bool)> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_LIST as u64 {
        return None;
    }
    let fresh = meta.modified().ok()?.elapsed().ok()? < FRESH;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_LIST as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    Some((validated(bytes)?, fresh))
}

fn save(path: &Path, text: &str) {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let Ok(mut file) = std::fs::File::create_new(&tmp) else {
        return;
    };
    let written = file.write_all(text.as_bytes());
    drop(file);
    if written.is_err() || std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(tmp);
    }
}

async fn download(client: &Client, url: Url) -> Option<String> {
    let mut response = client.get(url).send().await.ok()?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|n| n > MAX_LIST as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > MAX_LIST - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    validated(bytes)
}

// Keep a last-known-good copy active while refreshing. In particular a
// 12-second network timeout must not disable yesterday's filters at startup.
#[derive(Default)]
struct Snapshot {
    entries: Vec<(Source, Arc<String>, usize)>,
    bytes: usize,
    lines: usize,
    // Never overwrite a usable cache entry until its replacement compiles.
    writes: Vec<(PathBuf, Arc<String>)>,
}

impl Snapshot {
    // Only replace an old list after validating the whole new selection.
    fn insert(&mut self, source: Source, text: String, path: Option<PathBuf>) -> bool {
        let old = self.entries.iter().position(|(s, _, _)| s == &source);
        let (bytes, lines) = old.map_or((0, 0), |i| {
            let (_, text, lines) = &self.entries[i];
            (text.len(), *lines)
        });
        let count = text.lines().count();
        let next_bytes = self.bytes - bytes + text.len();
        let next_lines = self.lines - lines + count;
        if next_bytes > MAX_TOTAL || next_lines > MAX_LINES {
            return false;
        }
        let text = Arc::new(text);
        if let Some(path) = path {
            self.writes.push((path, text.clone()));
        }
        let entry = (source, text, count);
        match old {
            Some(i) => self.entries[i] = entry,
            None => self.entries.push(entry),
        }
        self.bytes = next_bytes;
        self.lines = next_lines;
        true
    }

    fn lists(&self) -> Vec<(Source, Arc<String>)> {
        self.entries
            .iter()
            .map(|(s, text, _)| (s.clone(), text.clone()))
            .collect()
    }
}

fn restore(dir: Option<&Path>, sources: Vec<Source>) -> (Snapshot, Vec<Source>) {
    let mut snapshot = Snapshot::default();
    let mut pending = Vec::new();
    for source in sources {
        let path = dir.and_then(|dir| cache_path(dir, &source.url));
        if let Some((text, fresh)) = path.as_deref().and_then(cached) {
            if snapshot.insert(source.clone(), text, None) && fresh {
                continue;
            }
        }
        pending.push(source);
    }
    (snapshot, pending)
}

// A slow optional subscription mustn't hold up EasyList. Publish one early
// snapshot after the first burst, then the full selection. While compiling,
// the bounded download jobs can finish; no other compile can start.
async fn publish(
    state: &Shared,
    wanted: &watch::Receiver<Arc<Vec<Source>>>,
    available: &mut Snapshot,
    status: &'static str,
) {
    let lists = available.lists();
    let writes = std::mem::take(&mut available.writes);
    let result = spawn_blocking(move || {
        let cosmetic = super::cosmetic::subscriptions(&lists);
        filters::compile(lists).map(|groups| {
            for (path, text) in writes {
                save(&path, &text);
            }
            (groups, cosmetic)
        })
    })
    .await;
    let mut state = state.lock();
    if wanted.has_changed().unwrap_or(true) {
        return;
    }
    match result {
        Ok(Ok((groups, cosmetic))) if !groups.is_empty() => {
            state.cosmetic.lists(cosmetic);
            state.refresh_cosmetics();
            state.pending.lists = Some(groups);
            state.list_status = status;
        }
        _ => state.list_status = "unavailable",
    }
}

async fn collect(
    dir: Option<&Path>,
    sources: &[Source],
    state: &Shared,
    mut wanted: watch::Receiver<Arc<Vec<Source>>>,
) {
    let folder = dir.map(Path::to_path_buf);
    let selected = sources.to_vec();
    let (mut available, pending) = spawn_blocking(move || restore(folder.as_deref(), selected))
        .await
        .unwrap_or_else(|_| (Snapshot::default(), sources.to_vec()));
    if wanted.has_changed().unwrap_or(true) {
        return;
    }
    if pending.is_empty() {
        publish(state, &wanted, &mut available, "ready").await;
        return;
    }
    let Ok(client) = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .user_agent("Kanto/filter-lists")
        .build()
    else {
        publish(state, &wanted, &mut available, "partial").await;
        return;
    };
    let mut jobs = JoinSet::new();
    let mut next = pending.iter();
    let mut remaining = pending.len();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    let warm = !available.entries.is_empty();
    let mut first = if warm {
        tokio::time::Instant::now()
    } else {
        deadline
    };
    let mut published = None;
    loop {
        if wanted.has_changed().unwrap_or(true) {
            return;
        }
        while jobs.len() < 4 {
            let Some(source) = next.next().cloned() else {
                break;
            };
            let client = client.clone();
            let path = dir.and_then(|dir| cache_path(dir, &source.url));
            jobs.spawn(async move {
                let text = download(&client, source.url.clone()).await?;
                Some((source, text, path))
            });
        }
        if jobs.is_empty() {
            break;
        }
        let result = tokio::select! {
            _ = wanted.changed() => return,
            _ = tokio::time::sleep_until(deadline) => break,
            _ = tokio::time::sleep_until(first), if first < deadline => {
                published = Some(remaining);
                publish(state, &wanted, &mut available, "loading").await;
                first = deadline;
                continue;
            }
            result = jobs.join_next() => result,
        };
        if let Some(Ok(Some((source, text, path)))) = result {
            let empty = available.entries.is_empty();
            if available.insert(source, text, path) {
                remaining -= 1;
                if empty {
                    first = tokio::time::Instant::now() + Duration::from_millis(250);
                }
            }
        }
    }
    let status = if remaining == 0 { "ready" } else { "partial" };
    if published == Some(remaining) {
        let mut state = state.lock();
        if !wanted.has_changed().unwrap_or(true) && state.list_status == "loading" {
            state.list_status = status;
        }
    } else {
        publish(state, &wanted, &mut available, status).await;
    }
}

pub(super) async fn load(
    dir: Option<PathBuf>,
    state: Shared,
    mut wanted: watch::Receiver<Arc<Vec<Source>>>,
) {
    loop {
        let sources = wanted.borrow_and_update().clone();
        if !sources.is_empty() {
            // Cancellation inside collect must not mark a change seen here.
            collect(dir.as_deref(), &sources, &state, wanted.clone()).await;
        }
        if wanted.changed().await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
#[test]
fn expired_filters_still_block_before_refresh_and_are_replaced_atomically() {
    use super::filters::{Block, Matcher, Updates};
    use super::Level;
    use std::{fs, time::SystemTime};

    let source = Source {
        url: Url::parse("https://easylist.to/easylist/easylist.txt").unwrap(),
        tracker: false,
        optional: false,
    };
    let dir = std::env::temp_dir().join(format!("kanto-restore-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = cache_path(&dir, &source.url).unwrap();
    fs::write(&path, "! old\n||old.example^").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(SystemTime::now() - FRESH - Duration::from_secs(60))
        .unwrap();
    let (mut snapshot, pending) = restore(Some(&dir), vec![source.clone()]);
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
    assert!(pending.as_slice() == std::slice::from_ref(&source));
    let blocked = |snapshot: &Snapshot, url: &str| {
        let mut matcher = Matcher::default();
        matcher.apply(Updates {
            lists: Some(filters::compile(snapshot.lists()).unwrap()),
            ..Default::default()
        });
        matcher.check(Level::Standard, true, url, "https://site.org", "script")
    };
    let old = "https://old.example/ad.js";
    assert_eq!(blocked(&snapshot, old), Some(Block::Ad));
    assert!(!snapshot.insert(source.clone(), "!\n".repeat(MAX_LINES + 1), None));
    assert_eq!(blocked(&snapshot, old), Some(Block::Ad));
    assert!(snapshot.insert(source, "! new\n||new.example^".into(), None));
    assert_eq!(blocked(&snapshot, old), None);
    assert_eq!(
        blocked(&snapshot, "https://new.example/ad.js"),
        Some(Block::Ad)
    );
}
