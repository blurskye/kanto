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

async fn acquire(client: Client, path: Option<PathBuf>, url: Url) -> Option<String> {
    let old = if let Some(file) = path.clone() {
        spawn_blocking(move || cached(&file)).await.ok().flatten()
    } else {
        None
    };
    if let Some((text, true)) = old {
        return Some(text);
    }
    let Some(text) = download(&client, url).await else {
        return old.map(|(text, _)| text);
    };
    if let Some(file) = path {
        return spawn_blocking(move || {
            save(&file, &text);
            text
        })
        .await
        .ok();
    }
    Some(text)
}

// A slow optional subscription mustn't hold up EasyList. Publish one early
// snapshot after the first burst, then the full selection. While compiling,
// the bounded download jobs can finish; no other compile can start.
async fn publish(
    state: &Shared,
    wanted: &watch::Receiver<Arc<Vec<Source>>>,
    lists: Vec<(Source, Arc<String>)>,
    status: &'static str,
) {
    let result = spawn_blocking(move || {
        let cosmetic = super::cosmetic::subscriptions(&lists);
        filters::compile(lists).map(|groups| (groups, cosmetic))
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
    let Ok(client) = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .user_agent("Kanto/filter-lists")
        .build()
    else {
        let mut state = state.lock();
        if !wanted.has_changed().unwrap_or(true) {
            state.list_status = "unavailable";
        }
        return;
    };
    let mut jobs = JoinSet::new();
    let mut next = sources.iter();
    let mut available = Vec::new();
    let mut bytes = 0;
    let mut lines = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    let mut first = deadline;
    let mut published = 0;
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
                let text = acquire(client, path, source.url.clone()).await?;
                Some((source, text))
            });
        }
        if jobs.is_empty() {
            break;
        }
        let result = tokio::select! {
            _ = wanted.changed() => return,
            _ = tokio::time::sleep_until(deadline) => break,
            _ = tokio::time::sleep_until(first), if first < deadline => {
                published = available.len();
                publish(state, &wanted, available.clone(), "loading").await;
                first = deadline;
                continue;
            }
            result = jobs.join_next() => result,
        };
        if let Some(Ok(Some((source, text)))) = result {
            let count = text.lines().count();
            if bytes + text.len() <= MAX_TOTAL && lines + count <= MAX_LINES {
                if available.is_empty() {
                    first = tokio::time::Instant::now() + Duration::from_millis(250);
                }
                bytes += text.len();
                lines += count;
                available.push((source, Arc::new(text)));
            }
        }
    }
    let status = if available.len() == sources.len() {
        "ready"
    } else {
        "partial"
    };
    if published != 0 && published == available.len() {
        let mut state = state.lock();
        if !wanted.has_changed().unwrap_or(true) && state.list_status == "loading" {
            state.list_status = status;
        }
    } else {
        publish(state, &wanted, available, status).await;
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
