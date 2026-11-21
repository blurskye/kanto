//! What needs the owner right now, across runs, bots, schedules, secrets and
//! accounts. Every row is derived from facts other domains already keep; the only
//! state owned here is which events a person has seen. A client reads the feed when
//! the machine pushes `AttentionChanged`, and `watch` is what pushes it.
//!
//! Connector status and secret custody sit behind objects only the API layer holds,
//! so it passes those views in. Nothing here reads or returns a credential value.
use crate::{
    identity::Principal,
    providers::usage_reporting::UsageReporting,
    schedules,
    storage::db::{
        queries::{
            attention as queries,
            runs::{bot_asks, questions as question_queries},
        },
        Database,
    },
};
use kanto_contracts::{
    attention::*,
    connectors::{ConnectorStatus, ConnectorView},
    providers::{
        quota::{SubjectSnapshot, Window},
        usage::reporting::AccountUsage,
    },
    schedules::{OccurrenceState, ScheduleView},
    secrets::{SecretState, SecretView},
};
use std::collections::BTreeSet;

const DAY: i64 = 86_400;
/// How long a failed run, a blocked occurrence or a scheduled result stays news.
const RECENT: i64 = 7 * DAY;
/// A credential this close to its end is worth a row.
const SECRET_WARNING: i64 = 7 * DAY;
/// A reset benefit this close to its end is worth a row.
const RESET_WARNING: i64 = 2 * DAY;
/// A quota window at or above this share used is nearly gone.
const QUOTA_LOW_PERCENT: f64 = 90.0;
const QUESTION_LIMIT: i64 = 100;
const FAILED_LIMIT: i64 = 50;
const ACCOUNT_LIMIT: i64 = 100;
const SCHEDULE_PAGES: usize = 8;
const MESSAGE_CHARS: usize = 300;

/// Facts only the API layer can reach: the live connector daemon and secret custody.
#[derive(Default)]
pub struct Outside {
    pub connectors: Vec<ConnectorView>,
    pub secrets: Vec<SecretView>,
}

/// The event id is not one that an attention row can carry.
#[derive(Debug)]
pub struct NotAnEvent;
impl std::fmt::Display for NotAnEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("That is not something that needs you.")
    }
}
impl std::error::Error for NotAnEvent {}

pub async fn feed(
    database: &Database,
    principal: &Principal,
    outside: Outside,
    now: i64,
) -> anyhow::Result<AttentionFeed> {
    let user = principal.user_id();
    let mut rows = Vec::new();
    for waiting in question_queries::pending_for_principal(database, user, QUESTION_LIMIT).await? {
        rows.push(question_row(waiting));
    }
    for waiting in bot_asks::pending_for_principal(database, user, QUESTION_LIMIT).await? {
        let ask = waiting.ask;
        rows.push(AttentionRow {
            bot_id: Some(ask.bot_id),
            project_id: waiting.project_id,
            chat_id: Some(ask.chat_id),
            ..row(
                format!("bot-ask:{}", ask.id),
                AttentionKind::BotAsk {
                    ask_id: ask.id,
                    run_id: ask.run_id,
                    bot_name: waiting.bot_name,
                    action: ask.action,
                    command: ask.command,
                    scope: ask.scope,
                },
                ask.created_at,
            )
        });
    }
    for run in queries::failed_roots(database, user, now - RECENT, FAILED_LIMIT).await? {
        rows.push(failed_row(run));
    }
    for (change, revision) in crate::bots::changes::list_with_revision(database, principal).await? {
        let target = kanto_contracts::bots::BotChangeTarget {
            bot_id: change.bot_id.clone(),
            project_id: change.project_id.clone(),
        };
        rows.push(AttentionRow {
            bot_id: Some(change.bot_id),
            project_id: Some(change.project_id),
            chat_id: change.chat_id,
            ..row(
                format!("changes:{revision}"),
                AttentionKind::Changes {
                    target,
                    revision,
                    files: change.files,
                    added: change.added,
                    removed: change.removed,
                },
                change.updated_at,
            )
        });
    }
    rows.extend(outside.connectors.iter().filter_map(connector_row));
    rows.extend(
        outside
            .secrets
            .iter()
            .filter_map(|secret| secret_row(secret, now)),
    );
    if principal.is_admin() {
        rows.extend(schedule_rows(database, principal, now).await?);
        for (id, label) in queries::unclaimed_accounts(database, ACCOUNT_LIMIT).await? {
            rows.push(account_row(id, label));
        }
        match UsageReporting::new(database.clone()).accounts(user).await {
            Ok(accounts) => rows.extend(accounts.iter().flat_map(|a| quota_rows(a, now))),
            // A broken quota record must not hide an approval that waits.
            Err(error) => tracing::warn!(%error, "Quota rows were left out of the attention feed"),
        }
    }
    finish(database, user, rows).await
}

/// Marks an event seen for every device of this principal.
pub async fn dismiss(
    database: &Database,
    principal: &Principal,
    event_id: &str,
    now: i64,
) -> anyhow::Result<()> {
    anyhow::ensure!(valid_event_id(event_id), NotAnEvent);
    queries::mark_seen(database, principal.user_id(), event_id, now).await?;
    // Every other device of this person drops the row too.
    database.signals().touch(principal.user_id());
    Ok(())
}

async fn finish(
    database: &Database,
    user: &str,
    mut rows: Vec<AttentionRow>,
) -> anyhow::Result<AttentionFeed> {
    let mut known = BTreeSet::new();
    rows.retain(|row| known.insert(row.event_id.clone()));
    let events: Vec<String> = known.into_iter().collect();
    let seen = queries::seen_among(database, user, &events).await?;
    for row in &mut rows {
        row.seen = seen.contains(&row.event_id);
    }
    rows.retain(|row| !(row.seen && row.kind.informational()));
    rows.sort_by(|a, b| {
        (a.kind.band(), a.since, &a.event_id).cmp(&(b.kind.band(), b.since, &b.event_id))
    });
    Ok(AttentionFeed {
        count: u32::try_from(rows.len())?,
        rows,
    })
}

fn row(event_id: String, kind: AttentionKind, since: i64) -> AttentionRow {
    AttentionRow {
        event_id,
        kind,
        bot_id: None,
        project_id: None,
        chat_id: None,
        since,
        seen: false,
    }
}

fn question_row(waiting: question_queries::Waiting) -> AttentionRow {
    let question = waiting.question;
    let kind = AttentionKind::Question {
        question: question.clone(),
    };
    AttentionRow {
        bot_id: waiting.bot_id,
        project_id: waiting.project_id,
        chat_id: Some(question.chat_id),
        ..row(
            format!("question:{}", question.id),
            kind,
            question.created_at,
        )
    }
}

fn failed_row(run: queries::FailedRun) -> AttentionRow {
    let message = run
        .message
        .filter(|m| !m.trim().is_empty())
        .map(|m| m.chars().take(MESSAGE_CHARS).collect())
        .unwrap_or_else(|| "The run failed.".into());
    AttentionRow {
        bot_id: run.bot_id,
        project_id: run.project_id,
        chat_id: Some(run.chat_id),
        ..row(
            format!("run-failed:{}", run.run_id),
            AttentionKind::FailedRun {
                run_id: run.run_id,
                title: run.title,
                message,
                settled_at: run.settled_at,
            },
            run.settled_at,
        )
    }
}

fn connector_row(view: &ConnectorView) -> Option<AttentionRow> {
    if !matches!(
        view.status,
        ConnectorStatus::ReconnectRequired | ConnectorStatus::Disconnected
    ) {
        return None;
    }
    let id = &view.definition.id;
    Some(AttentionRow {
        bot_id: Some(view.definition.draft.bot_id.clone()),
        ..row(
            format!("connector:{id}"),
            AttentionKind::ConnectorDown {
                connection_id: id.clone(),
                status: view.status,
                explanation: view.explanation.clone(),
            },
            view.last_activity_at.unwrap_or(0),
        )
    })
}

async fn schedule_rows(
    database: &Database,
    principal: &Principal,
    now: i64,
) -> anyhow::Result<Vec<AttentionRow>> {
    let mut rows = Vec::new();
    let mut after = None;
    for _ in 0..SCHEDULE_PAGES {
        let page = schedules::list(database, principal, after).await?;
        for view in page.schedules.iter().filter(|view| !view.retired) {
            rows.extend(schedule_row(view, now));
        }
        after = page.next_after;
        if after.is_none() {
            break;
        }
    }
    Ok(rows)
}

fn schedule_row(view: &ScheduleView, now: i64) -> Option<AttentionRow> {
    let definition = &view.definition;
    let title = definition.name.clone();
    let last = view.last.as_ref();
    let (event_id, kind, since) = match last {
        // A paused schedule is the owner's choice; its saved problems wait for resume.
        _ if !definition.paused
            && (view.support_reason.is_some()
                || last.is_some_and(|l| {
                    l.state == OccurrenceState::Blocked && l.observed_at >= now - RECENT
                })) =>
        {
            let blocked = last.filter(|l| l.state == OccurrenceState::Blocked);
            let reason = view
                .support_reason
                .clone()
                .or_else(|| blocked.and_then(|l| l.reason.clone()))
                .unwrap_or_else(|| "This schedule can't run.".into());
            (
                format!("schedule-blocked:{}", view.id),
                AttentionKind::ScheduleBlocked {
                    schedule_id: view.id.clone(),
                    title,
                    reason,
                },
                blocked.map_or(0, |l| l.observed_at),
            )
        }
        Some(last) if last.observed_at >= now - RECENT => {
            let message_id = last.result_through_message_id?;
            (
                format!("schedule-result:{}", last.id),
                AttentionKind::ScheduleResult {
                    occurrence_id: last.id.clone(),
                    title,
                    message_id,
                },
                last.observed_at,
            )
        }
        _ => return None,
    };
    let chat_id = last.and_then(|l| l.work.as_ref()).map(|work| work.chat_id);
    Some(AttentionRow {
        bot_id: definition.bot_id.clone(),
        project_id: definition.project_directory_id.clone(),
        chat_id,
        ..row(event_id, kind, since)
    })
}

fn secret_row(secret: &SecretView, now: i64) -> Option<AttentionRow> {
    let definition = &secret.definition;
    let expires_at = definition.expires_at;
    let since = match secret.state {
        SecretState::Expired => expires_at.unwrap_or(secret.updated_at),
        SecretState::Revoked | SecretState::Unavailable => secret.updated_at,
        SecretState::Configured => {
            expires_at.filter(|at| (now..=now + SECRET_WARNING).contains(at))?;
            secret.updated_at
        }
    };
    Some(AttentionRow {
        project_id: definition.project_id.clone(),
        ..row(
            format!("secret:{}", definition.name),
            AttentionKind::SecretExpiring {
                name: definition.name.clone(),
                expires_at,
                state: secret.state,
            },
            since,
        )
    })
}

fn account_row(id: String, label: String) -> AttentionRow {
    row(
        format!("account:{id}"),
        AttentionKind::AccountSignIn {
            account_id: id,
            label,
        },
        0,
    )
}

fn quota_rows(usage: &AccountUsage, now: i64) -> Vec<AttentionRow> {
    let Some(snapshot) = usage.quota.as_ref().filter(|_| usage.enabled) else {
        return Vec::new();
    };
    let mut rows = low_windows(&usage.account_id, snapshot, now);
    rows.extend(expiring_resets(&usage.account_id, snapshot, now));
    rows
}

fn low_windows(account: &str, snapshot: &SubjectSnapshot, now: i64) -> Vec<AttentionRow> {
    // A window that already reset says nothing about what is left.
    let open: Vec<(&Window, Option<f64>, Option<i64>)> = snapshot
        .windows
        .iter()
        .map(|measured| {
            let window = &measured.window;
            let reset = window
                .reset_at
                .as_deref()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .map(|at| at.timestamp());
            (window, used_percent(window), reset)
        })
        .filter(|(_, _, reset)| reset.is_none_or(|at| at > now))
        .collect();
    let mut shown: Vec<(&Window, f64, Option<i64>)> = open
        .iter()
        .filter_map(|(window, percent, reset)| {
            let percent = (*percent)?;
            (percent >= QUOTA_LOW_PERCENT).then_some((*window, percent, *reset))
        })
        .collect();
    // The provider itself says ordinary use is off: show the fullest window it
    // reported at 100, or a plain "Usage" row when it reported none.
    if shown.is_empty() && snapshot.ordinary_usage_allowed == Some(false) {
        let fullest = open.iter().max_by(|a, b| {
            a.1.unwrap_or(0.0)
                .partial_cmp(&b.1.unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        match fullest {
            Some((window, _, reset)) => shown.push((*window, 100.0, *reset)),
            None => {
                return vec![row(
                    format!("quota:{account}:usage"),
                    AttentionKind::QuotaLow {
                        account_id: account.to_owned(),
                        window: "Usage".into(),
                        used_percent: 100.0,
                        resets_at: None,
                    },
                    snapshot.observed_at,
                )]
            }
        }
    }
    shown
        .into_iter()
        .map(|(window, percent, resets_at)| {
            row(
                format!("quota:{account}:{}", window.id),
                AttentionKind::QuotaLow {
                    account_id: account.to_owned(),
                    window: window.label.clone(),
                    used_percent: percent,
                    resets_at,
                },
                snapshot.observed_at,
            )
        })
        .collect()
}

fn used_percent(window: &Window) -> Option<f64> {
    window.used_percent.or_else(|| {
        let (used, limit) = (window.used?, window.limit?);
        (limit > 0.0).then(|| used / limit * 100.0)
    })
}

fn expiring_resets(account: &str, snapshot: &SubjectSnapshot, now: i64) -> Vec<AttentionRow> {
    snapshot
        .benefits
        .iter()
        .flatten()
        .filter_map(|benefit| {
            let expires_at = benefit
                .expires_at
                .filter(|at| benefit.available && (now..=now + RESET_WARNING).contains(at))?;
            Some(row(
                format!("reset:{}", benefit.id),
                AttentionKind::ResetExpiring {
                    account_id: account.to_owned(),
                    benefit_id: benefit.id.clone(),
                    expires_at,
                },
                snapshot.observed_at,
            ))
        })
        .collect()
}

mod watch;
pub use watch::{OutsideSource, Watcher};

#[cfg(test)]
mod tests;
