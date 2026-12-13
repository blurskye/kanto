//! One gate per tab serializes policy changes with lag recovery and teardown.
//! The Fetch event consumer stays independent while configuration is pending.
use super::{disable, enable, targets, Cdp, Level, Page, Shared, DEADLINE};
use anyhow::Result;
use serde_json::json;
use std::sync::Arc;
use tokio::{sync::Mutex, task::JoinSet, time::timeout};

#[derive(Default, PartialEq)]
pub(super) enum Mode {
    #[default]
    Idle,
    Active,
    // CDP may already have applied a command when its reply times out.
    Uncertain,
}

pub(super) type Gate = Arc<Mutex<Mode>>;

impl Page {
    pub(in crate::shields) async fn retire(self, cdp: &Cdp, session: &str) {
        let active = self.gate.lock().await;
        if *active != Mode::Idle {
            let _ = disable(cdp, session).await;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Configure,
    Recover,
    Stop,
}

pub(in crate::shields) async fn configure(cdp: &Cdp, state: &Shared, session: &str) -> Result<()> {
    transition(cdp, state, session, Action::Configure).await
}

pub(in crate::shields) async fn configure_all(cdp: &Cdp, state: &Shared) -> Result<()> {
    all(cdp, state, Action::Configure).await
}

pub(super) async fn recover(cdp: &Cdp, state: &Shared, restart: bool) {
    let action = if restart {
        Action::Recover
    } else {
        Action::Stop
    };
    let _ = all(cdp, state, action).await;
}

async fn all(cdp: &Cdp, state: &Shared, action: Action) -> Result<()> {
    let mut jobs = JoinSet::new();
    for session in state.lock().pages.keys().cloned() {
        let cdp = cdp.clone();
        let state = state.clone();
        jobs.spawn(async move { transition(&cdp, &state, &session, action).await });
    }
    // A closing tab must not cancel configuration of the other live tabs.
    let mut result = Ok(());
    while let Some(reply) = jobs.join_next().await {
        match reply {
            Ok(Ok(())) => {}
            Ok(Err(error)) if targets::gone(&error) => {}
            Ok(Err(error)) => result = Err(error),
            Err(error) => result = Err(error.into()),
        }
    }
    result
}

async fn transition(cdp: &Cdp, state: &Shared, session: &str, action: Action) -> Result<()> {
    let Some(gate) = state
        .lock()
        .pages
        .get(session)
        .map(|page| page.gate.clone())
    else {
        return Ok(());
    };
    let mut active = gate.lock().await;
    if *active == Mode::Uncertain || (action != Action::Configure && *active == Mode::Active) {
        *active = Mode::Uncertain;
        disable(cdp, session).await?;
        *active = Mode::Idle;
        if let Some(page) = state.lock().pages.get_mut(session) {
            page.targets.clear();
        }
    }
    if action == Action::Stop {
        return Ok(());
    }
    if action == Action::Recover {
        let tree = cdp.call(Some(session), "Page.getFrameTree", json!({}));
        if let Ok(Ok(tree)) = timeout(DEADLINE, tree).await {
            if let Ok(mut fresh) = Page::new(&tree["frameTree"], "") {
                let mut state = state.lock();
                let Some(page) = state.pages.get_mut(session) else {
                    return Ok(());
                };
                fresh.gate = gate.clone();
                fresh.level = page.level;
                if fresh.loader == page.loader {
                    fresh.counts = page.counts.clone();
                }
                *page = fresh;
                state.cosmetic.refresh(session);
            }
        }
    }
    let wanted = {
        let state = state.lock();
        let Some(page) = state.pages.get(session) else {
            return Ok(());
        };
        page.level
            .map_or_else(|| state.policy.any_site(), |level| level != Level::Off)
    };
    if (*active == Mode::Active) != wanted {
        *active = Mode::Uncertain;
        if wanted {
            if let Err(error) = enable(cdp, session).await {
                if disable(cdp, session).await.is_ok() {
                    *active = Mode::Idle;
                }
                return Err(error);
            }
            *active = Mode::Active;
        } else {
            disable(cdp, session).await?;
            if let Some(page) = state.lock().pages.get_mut(session) {
                page.targets.clear();
            }
            *active = Mode::Idle;
        }
    }
    Ok(())
}
