//! Only serialized engines cross threads: adblock's default Engine is !Send.
use super::{lists::Source, Level};
use adblock::lists::{FilterSet, ParseOptions, RuleTypes};
use adblock::{request::Request, Engine};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::sync::Arc;

const MAX_COMPILED: usize = 64 * 1024 * 1024;

fn network() -> ParseOptions {
    ParseOptions {
        rule_types: RuleTypes::NetworkOnly,
        ..ParseOptions::default()
    }
}

#[derive(Default)]
pub(super) struct Custom {
    pub network: Vec<u8>,
    pub cosmetic: String,
}

pub(super) fn custom(value: &Value) -> Result<Custom> {
    let mut rules = Custom::default();
    if value.is_null() {
        return Ok(rules);
    }
    let lines = value.as_array().context("Invalid custom rules.")?;
    ensure!(lines.len() <= 512, "Too many custom rules.");
    let mut bytes = lines.len().saturating_sub(1);
    let mut set = FilterSet::new(false);
    let mut empty = true;
    for line in lines {
        let line = line.as_str().context("Invalid custom rule.")?;
        bytes += line.len();
        ensure!(
            bytes <= 64 * 1024 && line.len() <= 2048 && !line.contains(['\0', '\n', '\r']),
            "Invalid custom rule."
        );
        let line = line.trim();
        if line.is_empty() || line.starts_with(['!', '[']) {
            continue;
        }
        if set.add_filter(line, network()).is_ok() {
            empty = false;
            if !super::cosmetic::generic_exception(line) {
                continue;
            }
        } else {
            let options = ParseOptions {
                rule_types: RuleTypes::CosmeticOnly,
                ..Default::default()
            };
            ensure!(
                adblock::lists::parse_filter(line, false, options).is_ok(),
                "Unsupported filter rule."
            );
        }
        rules.cosmetic.push_str(line);
        rules.cosmetic.push('\n');
    }
    if empty {
        return Ok(rules);
    }
    rules.network = Engine::from_filter_set(set, true).serialize();
    Ok(rules)
}

// Group by independent toggles and attribution, not by subscription. This
// bounds a request to four subscription lookups plus the owner's rules.
pub(super) struct Group<T> {
    tracker: bool,
    optional: bool,
    engine: T,
}

pub(super) fn compile(lists: Vec<(Source, Arc<String>)>) -> Result<Vec<Group<Vec<u8>>>> {
    let mut groups = Vec::new();
    let mut bytes = 0;
    for optional in [false, true] {
        for tracker in [false, true] {
            let mut set = FilterSet::new(false);
            let mut empty = true;
            for (source, text) in &lists {
                if source.tracker == tracker && source.optional == optional {
                    set.add_filters(text.lines().filter(|line| line.len() <= 4096), network());
                    empty = false;
                }
            }
            if !empty {
                let engine = Engine::from_filter_set(set, true).serialize();
                bytes += engine.len();
                ensure!(bytes <= MAX_COMPILED, "Filter engines too large.");
                groups.push(Group {
                    engine,
                    tracker,
                    optional,
                });
            }
        }
    }
    Ok(groups)
}

#[derive(Default)]
pub(super) struct Updates {
    pub custom: Option<Vec<u8>>,
    pub lists: Option<Vec<Group<Vec<u8>>>>,
}

#[derive(Default)]
pub(super) struct Matcher {
    custom: Option<Engine>,
    lists: Vec<Group<Engine>>,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Block {
    Ad,
    Tracker,
}

fn decode(bytes: Vec<u8>) -> Option<Engine> {
    let mut engine = Engine::default();
    engine.deserialize(&bytes).ok()?;
    Some(engine)
}

impl Matcher {
    pub fn apply(&mut self, updates: Updates) {
        if let Some(bytes) = updates.custom {
            self.custom = if bytes.is_empty() {
                None
            } else {
                decode(bytes)
            };
        }
        if let Some(groups) = updates.lists {
            self.lists = groups
                .into_iter()
                .filter_map(|group| {
                    Some(Group {
                        tracker: group.tracker,
                        optional: group.optional,
                        engine: decode(group.engine)?,
                    })
                })
                .collect();
        }
    }

    pub fn check(
        &self,
        level: Level,
        annoyances: bool,
        url: &str,
        source: &str,
        kind: &str,
    ) -> Option<Block> {
        if level == Level::Off || (self.custom.is_none() && self.lists.is_empty()) {
            return None;
        }
        let request = Request::new(url, source, kind).ok()?;
        // Explicit rules apply even to first-party requests in Standard.
        let subscriptions = level == Level::Aggressive || request.is_third_party;
        let engines = self
            .lists
            .iter()
            .filter(|g| subscriptions && (!g.optional || annoyances))
            .map(|g| (&g.engine, g.tracker))
            .chain(self.custom.iter().map(|e| (e, false)));
        let mut matched = false;
        let mut tracker = false;
        let mut important = false;
        let mut exception = false;
        for (engine, is_tracker) in engines {
            // An exception can live in a different group from the blocking rule.
            let hit = engine.check_network_request_subset(&request, false, true);
            important |= hit.important;
            exception |= hit.exception.is_some();
            matched |= hit.matched;
            tracker |= hit.matched && is_tracker;
        }
        if !matched || (exception && !important) {
            None
        } else if tracker {
            Some(Block::Tracker)
        } else {
            Some(Block::Ad)
        }
    }
}
