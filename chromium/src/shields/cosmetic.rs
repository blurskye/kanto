//! Cosmetics have their own single-threaded Brave engines. Fetch only signals
//! document changes and forwards bounded token batches from the isolated world.
use super::{lists::Source, Cdp, Level, Shared};
use adblock::{
    lists::{FilterSet, ParseOptions},
    Engine,
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
    time::Duration,
};
use tokio::{sync::Notify, time::timeout};

pub(super) const BINDING: &str = "kantoShieldsTokens";
const DEADLINE: Duration = Duration::from_secs(2);

pub(super) fn generic_exception(line: &str) -> bool {
    line.starts_with("@@")
        && line.rsplit_once('$').is_some_and(|(_, options)| {
            options
                .split(',')
                .any(|o| o.eq_ignore_ascii_case("generichide") || o.eq_ignore_ascii_case("ghide"))
        })
}

pub(super) fn subscriptions(lists: &[(Source, Arc<String>)]) -> Vec<(bool, String)> {
    lists
        .iter()
        .filter_map(|(source, text)| {
            let mut rules = String::new();
            for line in text.lines().map(str::trim) {
                if line.len() <= 4096
                    && (line.contains("##") || line.contains("#@#") || generic_exception(line))
                {
                    rules.push_str(line);
                    rules.push('\n');
                }
            }
            (!rules.is_empty()).then_some((source.optional, rules))
        })
        .collect()
}

// Combine before matching: exceptions and generichide span subscriptions and
// owner rules. Build at most two variants, lazily, for the annoyance toggle.
#[derive(Clone, Default)]
struct Rules {
    lists: Arc<Vec<(bool, String)>>,
    custom: String,
}

struct Cosmetics {
    engine: Engine,
    scan: bool,
}

impl Rules {
    fn engine(&self, annoyances: bool) -> Option<Cosmetics> {
        let mut set = FilterSet::new(false);
        let mut empty = true;
        let mut scan = false;
        for rules in self
            .lists
            .iter()
            .filter(|(optional, _)| !optional || annoyances)
            .map(|(_, rules)| rules)
            .chain([&self.custom])
        {
            if !rules.is_empty() {
                // Only generic class/id selectors need DOM tokens. Rules with
                // negated hosts can also contribute generic selectors.
                scan |= rules.lines().any(|line| {
                    line.split_once("##").is_some_and(|(hosts, selector)| {
                        (hosts.is_empty() || hosts.contains('~'))
                            && selector.trim_start().starts_with(['.', '#'])
                    })
                });
                set.add_filters(rules.lines(), ParseOptions::default());
                empty = false;
            }
        }
        (!empty).then(|| Cosmetics {
            engine: Engine::from_filter_set(set, true),
            scan,
        })
    }
}

#[derive(Default)]
pub(super) struct Queue {
    rules: Arc<Rules>,
    dirty: HashSet<String>,
    batches: VecDeque<(String, i64, String)>,
    wake: Arc<Notify>,
    stopped: bool,
}

impl Queue {
    pub fn lists(&mut self, lists: Vec<(bool, String)>) {
        Arc::make_mut(&mut self.rules).lists = Arc::new(lists);
    }

    pub fn custom(&mut self, rules: String) {
        if rules != self.rules.custom {
            Arc::make_mut(&mut self.rules).custom = rules;
        }
    }

    pub fn refresh(&mut self, session: &str) {
        self.dirty.insert(session.to_owned());
        self.wake.notify_one();
    }

    pub fn tokens(&mut self, session: &str, params: &Value) {
        let (Some(id), Some(data)) = (
            params["executionContextId"].as_i64(),
            params["payload"].as_str(),
        ) else {
            return;
        };
        if data.len() <= 65536 && self.batches.len() < 64 {
            self.batches
                .push_back((session.to_owned(), id, data.to_owned()));
            self.wake.notify_one();
        }
    }

    pub fn stop(&mut self) {
        self.stopped = true;
        self.wake.notify_one();
    }
}

struct Document {
    context: i64,
    revision: u64,
    annoyances: bool,
    exceptions: HashSet<String>,
}

async fn apply(cdp: &Cdp, session: &str, context: i64, data: Value) -> Result<()> {
    let reply = cdp
        .call(
            Some(session),
            "Runtime.callFunctionOn",
            json!({
                "executionContextId":context, "functionDeclaration":include_str!("cosmetic.js"),
                "arguments":[{"value":data}], "silent":true, "returnByValue":true
            }),
        )
        .await?;
    anyhow::ensure!(
        reply["exceptionDetails"].is_null(),
        "Shields world evaluation failed"
    );
    Ok(())
}

async fn install(
    cdp: &Cdp,
    session: &str,
    frame: &str,
    url: &str,
    engine: Option<&Cosmetics>,
    revision: u64,
    annoyances: bool,
) -> Result<Option<Document>> {
    let world = cdp
        .call(
            Some(session),
            "Page.createIsolatedWorld",
            json!({
                "frameId":frame, "worldName":"kanto.shields"
            }),
        )
        .await?;
    let context = world["executionContextId"]
        .as_i64()
        .context("Missing Shields world")?;
    let Some(filters) = engine else {
        apply(cdp, session, context, json!({"reset":true})).await?;
        return Ok(None);
    };
    let resources = filters.engine.url_cosmetic_resources(url);
    let generic = filters.scan && !resources.generichide;
    if generic {
        cdp.call(
            Some(session),
            "Runtime.addBinding",
            json!({
                "executionContextId":context,"name":BINDING
            }),
        )
        .await?;
    }
    let selectors = bounded(resources.hide_selectors);
    apply(
        cdp,
        session,
        context,
        json!({
            "reset":true,"url":url,"revision":revision,"selectors":selectors,"generic":generic
        }),
    )
    .await?;
    Ok(Some(Document {
        context,
        revision,
        annoyances,
        exceptions: resources.exceptions,
    }))
}

fn bounded(selectors: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut bytes = 0;
    selectors
        .into_iter()
        .filter(|s| s.len() <= 4096)
        .take(4096)
        .take_while(|s| {
            bytes += s.len();
            bytes <= 512 * 1024
        })
        .collect()
}

pub(super) fn start(cdp: Cdp, state: Shared) -> Result<()> {
    let runtime = tokio::runtime::Handle::try_current()?;
    std::thread::Builder::new()
        .name("shields-cosmetic".into())
        .spawn(move || {
            runtime.block_on(run(cdp, state));
        })?;
    Ok(())
}

async fn run(cdp: Cdp, state: Shared) {
    let wake = state.lock().cosmetic.wake.clone();
    let mut docs = HashMap::<String, Document>::new();
    let mut current = Arc::<Rules>::default();
    let mut engines = HashMap::new();
    let mut revision = 0;
    loop {
        let (rules, dirty, batch) = {
            let mut state = state.lock();
            let queue = &mut state.cosmetic;
            if queue.stopped {
                return;
            }
            let dirty = queue.dirty.iter().next().cloned();
            let batch = if let Some(session) = &dirty {
                queue.dirty.remove(session);
                None
            } else {
                queue.batches.pop_front()
            };
            (queue.rules.clone(), dirty, batch)
        };
        if !Arc::ptr_eq(&rules, &current) {
            current = rules;
            engines.clear();
        }
        if let Some(session) = dirty {
            let installed = docs.contains_key(&session);
            let target = {
                let state = state.lock();
                state.pages.get(&session).and_then(|page| {
                    let (level, annoyances, _) = state.policy.effective(page);
                    Some((
                        page.root.clone(),
                        page.url.as_ref()?.to_string(),
                        level,
                        annoyances,
                    ))
                })
            };
            let Some((frame, url, level, annoyances)) = target else {
                docs.remove(&session);
                continue;
            };
            let engine = if level == Level::Off {
                None
            } else {
                engines
                    .entry(annoyances)
                    .or_insert_with(|| current.engine(annoyances))
                    .as_ref()
            };
            if engine.is_none() && !installed {
                continue;
            }
            // Building a new variant can span a navigation or a settings change.
            if state.lock().cosmetic.dirty.contains(&session) {
                continue;
            }
            revision += 1;
            let job = install(&cdp, &session, &frame, &url, engine, revision, annoyances);
            match timeout(DEADLINE, job).await {
                Ok(Ok(Some(doc))) => {
                    docs.insert(session, doc);
                }
                Ok(Ok(None)) => {
                    docs.remove(&session);
                }
                _ => {}
            }
        } else if let Some((session, context, payload)) = batch {
            let Some(doc) = docs.get(&session) else {
                continue;
            };
            let Some(Some(filters)) = engines.get(&doc.annoyances) else {
                continue;
            };
            let Ok((id, classes, ids)) =
                serde_json::from_str::<(u64, Vec<String>, Vec<String>)>(&payload)
            else {
                continue;
            };
            if id != doc.revision || context != doc.context || classes.len() + ids.len() > 512 {
                continue;
            }
            let selectors = bounded(filters.engine.hidden_class_id_selectors(
                classes,
                ids,
                &doc.exceptions,
            ));
            if !selectors.is_empty() {
                let job = apply(
                    &cdp,
                    &session,
                    context,
                    json!({"revision":id, "selectors":selectors}),
                );
                let _ = timeout(DEADLINE, job).await;
            }
        } else {
            wake.notified().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shields::{filters, lists};

    #[test]
    fn owner_exceptions_span_subscriptions_and_optional_rules() {
        let sources = lists::sources(&json!([
            {"url":"https://lists.example/base"},
            {"url":"https://lists.example/extra", "annoyance_only":true}
        ]))
        .unwrap();
        let text = [
            "example.com##.sponsor\n##.generic\n##.keep\nexample.com##+js(noop)",
            "example.com##.notice\nexample.com##.allowed",
        ];
        let inputs: Vec<_> = sources
            .into_iter()
            .zip(text.map(|s| Arc::new(s.to_owned())))
            .collect();
        let owner = filters::custom(&json!([
            "example.com#@#.keep",
            "example.com#@#.allowed",
            "example.com##.manual",
            "@@||other.org^$generichide",
            "other.org##.specific"
        ]))
        .unwrap();
        let rules = Rules {
            lists: Arc::new(subscriptions(&inputs)),
            custom: owner.cosmetic,
        };
        for optional in [false, true] {
            let cosmetics = rules.engine(optional).unwrap();
            assert!(cosmetics.scan);
            let engine = cosmetics.engine;
            let page = engine.url_cosmetic_resources("https://example.com/");
            assert!(page.hide_selectors.contains(".sponsor"));
            assert!(page.hide_selectors.contains(".manual"));
            assert!(!page.hide_selectors.contains(".allowed"));
            assert_eq!(page.hide_selectors.contains(".notice"), optional);
            let generic =
                engine.hidden_class_id_selectors(["generic", "keep"], ["unused"], &page.exceptions);
            assert_eq!(generic, vec![".generic"]);
            let other = engine.url_cosmetic_resources("https://other.org/");
            assert!(other.generichide);
            assert_eq!(
                other.hide_selectors,
                HashSet::from([".specific".to_owned()])
            );
        }
    }
}
