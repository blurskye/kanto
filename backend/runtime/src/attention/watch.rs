//! Turns "something that may need you changed" into what devices and hooks act on.
//! Writers touch a person when a question, run, connector, schedule, secret or quota
//! changes. The watcher reads that person's feed once per burst, tells their devices if
//! the list or its count changed, and runs the person's Needs you hooks once for each
//! row that is new. It waits for touches; it never polls.
//!
//! Rows already there when the machine starts are the baseline, not news.
use super::{feed, Outside};
use crate::{
    hooks,
    identity::Principal,
    resources::{OwnedWork, RuntimeResources},
    storage::db::{queries::attention as queries, Database},
};
use kanto_contracts::{
    attention::{AttentionKind, AttentionRow},
    events::AppEvent,
    hooks::NeedsYouPayload,
};
use std::{
    collections::{BTreeMap, HashMap},
    future::Future,
    pin::Pin,
    sync::Arc,
    time::Duration,
};

/// A burst of changes is read once, after it settles.
const BURST: Duration = Duration::from_millis(200);
const TITLE_CHARS: usize = 120;

/// Reads the facts only the API layer can reach: the live connectors and secret custody.
pub type OutsideSource =
    Arc<dyn Fn(Principal) -> Pin<Box<dyn Future<Output = Outside> + Send>> + Send + Sync>;

pub struct Watcher {
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Watcher {
    pub fn start(resources: &RuntimeResources, outside: OutsideSource) -> Self {
        let resources = resources.clone();
        let lifecycle = resources.handles.lifecycle.clone();
        let task = lifecycle.spawn(OwnedWork::Effect, None, async move {
            let mut watch = Watch {
                resources,
                outside,
                machine: machine_name(),
                known: HashMap::new(),
            };
            watch.run().await;
        });
        Self { task }
    }

    pub async fn stop(mut self, bound: Duration) -> bool {
        let Some(mut task) = self.task.take() else {
            return true;
        };
        match tokio::time::timeout(bound, &mut task).await {
            Ok(result) => result.is_ok(),
            Err(_) => {
                task.abort();
                let _ = task.await;
                false
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// What a person's feed looked like when last read: each row and whether it is seen.
type Seen = BTreeMap<String, bool>;

struct Watch {
    resources: RuntimeResources,
    outside: OutsideSource,
    machine: String,
    known: HashMap<String, Seen>,
}

impl Watch {
    async fn run(&mut self) {
        let database = self.resources.store.database.clone();
        let lifecycle = self.resources.handles.lifecycle.clone();
        // Take the baseline first: a row that exists now is not new later.
        match queries::administrators(&database).await {
            Ok(admins) => {
                for admin in admins {
                    self.observe(&database, &admin).await;
                }
            }
            Err(error) => tracing::warn!(%error, "The attention baseline could not be read"),
        }
        loop {
            let mut touched = tokio::select! {
                touched = database.signals().touched() => touched,
                () = lifecycle.wait_for_stop() => return,
            };
            tokio::select! {
                () = tokio::time::sleep(BURST) => {},
                () = lifecycle.wait_for_stop() => return,
            }
            touched.extend(database.signals().take_touched());
            for person in touched {
                if lifecycle.is_stopping() {
                    return;
                }
                self.observe(&database, &person).await;
            }
        }
    }

    async fn observe(&mut self, database: &Database, person: &str) {
        let Ok(Some(role)) = crate::storage::db::queries::identity::role(database, person).await
        else {
            self.known.remove(person);
            return;
        };
        let principal = Principal::verified(person.to_owned(), role);
        let Ok(now) = crate::storage::unix_timestamp().map(|n| n as i64) else {
            return;
        };
        let outside = (self.outside)(principal.clone()).await;
        let current = match feed(database, &principal, outside, now).await {
            Ok(current) => current,
            Err(error) => {
                tracing::warn!(%error, "The attention list could not be read");
                return;
            }
        };
        let now_seen: Seen = current
            .rows
            .iter()
            .map(|row| (row.event_id.clone(), row.seen))
            .collect();
        let before = self.known.insert(person.to_owned(), now_seen.clone());
        // A person met for the first time is a baseline too.
        let Some(before) = before else { return };
        if before == now_seen {
            return;
        }
        database.signals().publish(
            person,
            AppEvent::AttentionChanged {
                count: current.count,
            },
        );
        for row in current
            .rows
            .iter()
            .filter(|row| !row.seen && !before.contains_key(&row.event_id))
        {
            let payload = payload(row, &self.machine);
            if let Err(error) = hooks::needs_you(&self.resources, &principal, payload).await {
                tracing::warn!(%error, "A Needs you hook did not run");
            }
        }
    }
}

/// What a Needs you hook is told. It names the thing; it never carries a
/// credential value, an answer or a message.
fn payload(row: &AttentionRow, machine: &str) -> NeedsYouPayload {
    NeedsYouPayload {
        kind: row.kind.name().to_owned(),
        title: title(&row.kind),
        bot: row.bot_id.clone(),
        project: row.project_id.clone(),
        machine: machine.to_owned(),
        chat_id: row.chat_id,
        event_id: row.event_id.clone(),
    }
}

fn title(kind: &AttentionKind) -> String {
    let text = match kind {
        AttentionKind::BotAsk {
            bot_name, action, ..
        } => format!("{bot_name} wants to {action}"),
        AttentionKind::Question { .. } => "Asks for your answer".to_owned(),
        AttentionKind::FailedRun { title, .. } => format!("Run failed: {title}"),
        AttentionKind::Changes { .. } => "Changes".to_owned(),
        AttentionKind::ConnectorDown { .. } => "A connector is down".to_owned(),
        AttentionKind::ScheduleBlocked { title, .. } => format!("Schedule can't run: {title}"),
        AttentionKind::ScheduleResult { title, .. } => format!("Schedule finished: {title}"),
        AttentionKind::SecretExpiring { name, .. } => format!("Secret needs attention: {name}"),
        AttentionKind::AccountSignIn { label, .. } => format!("Sign in to {label}"),
        AttentionKind::QuotaLow { window, .. } => format!("Quota nearly used: {window}"),
        AttentionKind::ResetExpiring { .. } => "A reset is about to expire".to_owned(),
    };
    text.chars().take(TITLE_CHARS).collect()
}

fn machine_name() -> String {
    let named = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(|| std::env::var("HOSTNAME").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty());
    named.unwrap_or_else(|| "this machine".to_owned())
}

#[cfg(test)]
mod tests;
