//! The attention list turned into rows a person reads: which band a row sits in,
//! who it is about, a headline, the thing itself and the one action that settles
//! it. Shared by the wide dashboard and the phone; the words follow the mock.
use kanto_contracts::{
    attention::{AttentionFeed, AttentionKind, AttentionRow},
    bots::{BotChange, BotChangeTarget, CopyMethod},
    runs::questions::{PendingQuestion, QuestionKind},
    secrets::SecretState,
};
use std::collections::BTreeMap;

/// Bands in list order. Inside a band the row that has waited longest is on top.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Band {
    Waiting,
    Broken,
    Results,
    Changes,
    Upkeep,
}

impl Band {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting",
            Self::Broken => "Broken",
            Self::Results => "Results",
            Self::Changes => "Changes",
            Self::Upkeep => "Upkeep",
        }
    }
}

/// Who a row is about: a bot, an agent, or a thing with an icon.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Actor {
    Bot(String),
    /// A group chat: its bots' faces together.
    Group(Vec<String>),
    Agent(Option<(String, String)>),
    Error,
    Key,
    /// A provider's mark, as the adapter ships it.
    Provider(&'static str),
}

/// What settles the row, with what the call needs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Act {
    /// Allow or Deny one tool call.
    BotAsk {
        ask_id: String,
    },
    /// A question with one pick: a chip per option, and Other… when typing is allowed.
    Choice {
        question_id: String,
        options: Vec<String>,
        other: bool,
    },
    /// Any other question is answered in its chat.
    Answer,
    Failed {
        event_id: String,
    },
    Connector {
        connection_id: String,
    },
    Blocked {
        schedule_id: String,
    },
    Result {
        event_id: String,
    },
    Changes {
        target: BotChangeTarget,
        /// Only a worktree copy merges; a plain copy is reviewed or discarded.
        merge: bool,
    },
    Secret,
    SignIn,
    Quota,
    Reset {
        event_id: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Need {
    pub id: String,
    pub band: Band,
    pub actor: Actor,
    pub bot_id: Option<String>,
    pub headline: String,
    /// Where: the project, after the headline.
    pub meta: String,
    /// The thing itself, one line.
    pub detail: String,
    /// Lines added and removed in a bot copy.
    pub diff: Option<(u32, u32)>,
    pub since: i64,
    pub chat_id: Option<i64>,
    pub act: Act,
}

impl Need {
    /// Upkeep rows state a fact rather than a wait, so they carry no age.
    pub(crate) fn shows_age(&self) -> bool {
        self.band != Band::Upkeep
    }
    /// The face looks up at you, except on upkeep rows.
    pub(crate) fn attention(&self) -> bool {
        self.band != Band::Upkeep
    }
    /// Broken rows carry the error glyph before their reason, except a failed run.
    pub(crate) fn error_glyph(&self) -> bool {
        self.band == Band::Broken && !matches!(self.act, Act::Failed { .. })
    }
}

/// Names the rows refer to by id, gathered by the caller from what it has loaded.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Names {
    pub bots: BTreeMap<String, String>,
    /// Project names by directory id and by saved project id.
    pub projects: BTreeMap<String, String>,
    /// Agent ID and display name by run ID.
    pub agents: BTreeMap<String, (String, String)>,
    pub chats: BTreeMap<i64, String>,
    /// Provider id and account label, by account id.
    pub accounts: BTreeMap<String, (String, String)>,
    /// A connection's service name ("Telegram"), by connection id.
    pub services: BTreeMap<String, String>,
    /// The bots in each group chat (more than one bot), by chat id.
    pub groups: BTreeMap<i64, Vec<String>>,
    pub now: i64,
    pub offset_minutes: i32,
}

impl Names {
    fn project(&self, id: Option<&str>) -> String {
        id.and_then(|id| self.projects.get(id))
            .cloned()
            .unwrap_or_default()
    }
    fn bot(&self, id: Option<&str>) -> Option<String> {
        id.map(|id| self.bots.get(id).cloned().unwrap_or_else(|| id.to_owned()))
    }
    fn account(&self, id: &str) -> (String, String, Option<&'static str>) {
        match self.accounts.get(id) {
            Some((provider, label)) => {
                let found = kanto_contracts::providers::inventory::find_provider(provider);
                (
                    found.map_or_else(|| provider.clone(), |p| p.label.to_owned()),
                    label.clone(),
                    found.map(|p| p.logo_svg),
                )
            }
            None => ("Account".into(), String::new(), None),
        }
    }
}

/// Every row in list order: bands first, then the longest wait.
pub(crate) fn needs(feed: &AttentionFeed, changes: &[BotChange], names: &Names) -> Vec<Need> {
    let mut rows: Vec<Need> = feed
        .rows
        .iter()
        .filter(|row| {
            !matches!(row.kind, AttentionKind::Changes { .. })
                && !(row.seen && row.kind.informational())
        })
        .map(|row| need(row, names))
        .chain(changes.iter().map(|change| copy(change, names)))
        .collect();
    rows.sort_by(|a, b| (a.band, a.since, &a.id).cmp(&(b.band, b.since, &b.id)));
    rows
}

/// The list cut into bands; a header shows only when there are two or more.
pub(crate) fn bands(rows: &[Need]) -> Vec<(Band, Vec<Need>)> {
    let mut groups: Vec<(Band, Vec<Need>)> = Vec::new();
    for row in rows {
        match groups.last_mut() {
            Some((band, rows)) if *band == row.band => rows.push(row.clone()),
            _ => groups.push((row.band, vec![row.clone()])),
        }
    }
    groups
}

/// Rows shown before the rest fold behind "n more"; nothing urgent is folded
/// because bands sort first.
pub(crate) const FOLD: usize = 8;
/// The list folds only when that hides more than two rows.
pub(crate) fn folds(len: usize) -> bool {
    len > FOLD + 2
}

fn need(row: &AttentionRow, names: &Names) -> Need {
    let bot = names.bot(row.bot_id.as_deref());
    let meta = names.project(row.project_id.as_deref());
    let group = row
        .chat_id
        .and_then(|chat| names.groups.get(&chat))
        .cloned();
    let face = |fallback: Actor| match (&group, &row.bot_id) {
        (Some(ids), _) => Actor::Group(ids.clone()),
        (None, Some(id)) => Actor::Bot(id.clone()),
        (None, None) => fallback,
    };
    let (band, actor, headline, detail, act) = match &row.kind {
        AttentionKind::Changes { .. } => unreachable!("copy actions use the detailed change list"),
        AttentionKind::BotAsk {
            ask_id,
            bot_name,
            action,
            command,
            ..
        } => (
            Band::Waiting,
            face(Actor::Agent(None)),
            format!("{bot_name} wants to {}", action.to_lowercase()),
            command.clone().unwrap_or_default(),
            Act::BotAsk {
                ask_id: ask_id.clone(),
            },
        ),
        AttentionKind::Question { question } => (
            Band::Waiting,
            face(Actor::Agent(names.agents.get(&question.run_id).cloned())),
            who(bot, question, names),
            question
                .questions
                .iter()
                .map(|q| q.question.as_str())
                .collect::<Vec<_>>()
                .join(" · "),
            choice(question).unwrap_or(Act::Answer),
        ),
        AttentionKind::FailedRun { title, message, .. } => (
            Band::Broken,
            face(Actor::Error),
            title.clone(),
            first_line(message),
            Act::Failed {
                event_id: row.event_id.clone(),
            },
        ),
        AttentionKind::ConnectorDown {
            connection_id,
            explanation,
            ..
        } => (
            Band::Broken,
            face(Actor::Error),
            [bot, names.services.get(connection_id).cloned()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
            first_line(explanation),
            Act::Connector {
                connection_id: connection_id.clone(),
            },
        ),
        AttentionKind::ScheduleBlocked {
            schedule_id,
            title,
            reason,
        } => (
            Band::Broken,
            face(Actor::Error),
            title.clone(),
            first_line(reason),
            Act::Blocked {
                schedule_id: schedule_id.clone(),
            },
        ),
        AttentionKind::ScheduleResult { title, .. } => (
            Band::Results,
            face(Actor::Agent(None)),
            title.clone(),
            "Finished and left a report.".into(),
            Act::Result {
                event_id: row.event_id.clone(),
            },
        ),
        AttentionKind::SecretExpiring {
            name,
            expires_at,
            state,
        } => (
            Band::Upkeep,
            Actor::Key,
            name.clone(),
            secret_state(*expires_at, *state, names.now),
            Act::Secret,
        ),
        AttentionKind::AccountSignIn { account_id, label } => {
            let (provider, account, logo) = names.account(account_id);
            let account = if account.is_empty() {
                label.clone()
            } else {
                account
            };
            (
                Band::Upkeep,
                logo.map_or(Actor::Key, Actor::Provider),
                join(&provider, &account),
                "Needs sign-in. Runs on it fail.".into(),
                Act::SignIn,
            )
        }
        AttentionKind::QuotaLow {
            account_id,
            window,
            used_percent,
            resets_at,
        } => {
            let (provider, account, logo) = names.account(account_id);
            let resets = resets_at
                .map(|at| {
                    format!(
                        " Resets {} {}.",
                        weekday(at, names.offset_minutes),
                        clock(at, names.offset_minutes)
                    )
                })
                .unwrap_or_default();
            (
                Band::Upkeep,
                logo.map_or(Actor::Key, Actor::Provider),
                format!("Usage · {}", join(&provider, &account)),
                format!("{window} {used_percent:.0}% used.{resets}"),
                Act::Quota,
            )
        }
        AttentionKind::ResetExpiring {
            account_id,
            expires_at,
            ..
        } => {
            let (provider, account, logo) = names.account(account_id);
            (
                Band::Upkeep,
                logo.map_or(Actor::Key, Actor::Provider),
                format!("Reset · {}", join(&provider, &account)),
                format!(
                    "A reset expires {}, unused.",
                    when_day(*expires_at, names.now, names.offset_minutes)
                ),
                Act::Reset {
                    event_id: row.event_id.clone(),
                },
            )
        }
    };
    Need {
        id: row.event_id.clone(),
        band,
        actor,
        bot_id: row.bot_id.clone(),
        headline,
        meta,
        detail,
        diff: None,
        since: row.since,
        chat_id: row.chat_id,
        act,
    }
}

/// A bot set to copy that finished in its own copy, not merged yet.
fn copy(change: &BotChange, names: &Names) -> Need {
    let files = format!(
        "{} file{}",
        change.files,
        if change.files == 1 { "" } else { "s" }
    );
    Need {
        id: format!("changes:{}:{}", change.bot_id, change.project_id),
        band: Band::Changes,
        actor: change
            .chat_id
            .and_then(|chat| names.groups.get(&chat))
            .map_or_else(
                || Actor::Bot(change.bot_id.clone()),
                |ids| Actor::Group(ids.clone()),
            ),
        bot_id: Some(change.bot_id.clone()),
        headline: names
            .bot(Some(&change.bot_id))
            .unwrap_or_else(|| change.bot_id.clone()),
        meta: names.project(Some(&change.project_id)),
        detail: match &change.branch {
            Some(branch) => format!("{files} on {branch}"),
            None => format!("{files} in its copy"),
        },
        diff: Some((change.added, change.removed)),
        since: change.updated_at,
        chat_id: change.chat_id,
        act: Act::Changes {
            target: BotChangeTarget {
                bot_id: change.bot_id.clone(),
                project_id: change.project_id.clone(),
            },
            merge: change.method == CopyMethod::Worktree && change.branch.is_some(),
        },
    }
}

/// The bot's name, else the agent that ran the run, else the chat.
fn who(bot: Option<String>, question: &PendingQuestion, names: &Names) -> String {
    bot.or_else(|| {
        names
            .agents
            .get(&question.run_id)
            .map(|(_, name)| name.clone())
    })
    .or_else(|| names.chats.get(&question.chat_id).cloned())
    .unwrap_or_else(|| "Agent".into())
}

/// An approval asks "Allow <tool>: <target>?"; the row shows the target, which
/// for a command is the command itself.

fn choice(question: &PendingQuestion) -> Option<Act> {
    let [only] = question.questions.as_slice() else {
        return None;
    };
    (only.kind == QuestionKind::Choice && !only.multi_select && !only.options.is_empty()).then(
        || Act::Choice {
            question_id: question.id.clone(),
            options: only.options.iter().map(|o| o.label.clone()).collect(),
            other: only.allow_other,
        },
    )
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_owned()
}

fn join(provider: &str, account: &str) -> String {
    [provider, account]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn secret_state(expires_at: Option<i64>, state: SecretState, now: i64) -> String {
    match (state, expires_at) {
        (SecretState::Revoked, _) => "Revoked".into(),
        (SecretState::Unavailable, _) => "Unavailable".into(),
        (_, Some(at)) if at <= now => "Expired".into(),
        (_, Some(at)) => match (at - now) / DAY {
            0 => "Expires today".into(),
            1 => "Expires tomorrow".into(),
            days => format!("Expires in {days} days"),
        },
        (SecretState::Expired, None) => "Expired".into(),
        (SecretState::Configured, None) => "Expires soon".into(),
    }
}

const DAY: i64 = 86_400;

/// How long something has waited, plain: "now", "4 min", "2 h", "3 d".
pub(crate) fn age(at: i64, now: i64) -> String {
    let minutes = (now - at + 30).div_euclid(60);
    if minutes < 1 {
        "now".into()
    } else if minutes < 60 {
        format!("{minutes} min")
    } else if minutes < 48 * 60 {
        format!("{} h", minutes / 60)
    } else {
        format!("{} d", minutes / 1440)
    }
}

/// Elapsed time: "38m 05s", "1h 02m", "4s".
pub(crate) fn duration(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

/// Local wall-clock time, 24-hour: "14:30".
pub(crate) fn clock(at: i64, offset_minutes: i32) -> String {
    let local = (at + i64::from(offset_minutes) * 60).rem_euclid(DAY);
    format!("{:02}:{:02}", local / 3600, local % 3600 / 60)
}

/// Unix seconds of the local midnight before `at`.
pub(crate) fn day_start(at: i64, offset_minutes: i32) -> i64 {
    let shift = i64::from(offset_minutes) * 60;
    (at + shift).div_euclid(DAY) * DAY - shift
}

fn weekday(at: i64, offset_minutes: i32) -> &'static str {
    const NAMES: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    NAMES[(at + i64::from(offset_minutes) * 60)
        .div_euclid(DAY)
        .rem_euclid(7) as usize]
}

/// "today", "tomorrow", or the weekday.
fn when_day(at: i64, now: i64, offset_minutes: i32) -> &'static str {
    match (day_start(at, offset_minutes) - day_start(now, offset_minutes)) / DAY {
        i64::MIN..=0 => "today",
        1 => "tomorrow",
        _ => weekday(at, offset_minutes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::runs::questions::{Question, QuestionOption, QuestionStatus};

    fn question(id: &str, text: &str, options: &[&str], header: Option<&str>) -> PendingQuestion {
        PendingQuestion {
            id: id.into(),
            chat_id: 4,
            run_id: format!("run-{id}"),
            tool_call_id: "call".into(),
            questions: vec![Question {
                question: text.into(),
                header: header.map(Into::into),
                options: options
                    .iter()
                    .map(|label| QuestionOption {
                        label: (*label).into(),
                        description: None,
                    })
                    .collect(),
                multi_select: false,
                kind: if options.is_empty() {
                    QuestionKind::Text
                } else {
                    QuestionKind::Choice
                },
                allow_other: true,
            }],
            created_at: 100,
            answers: None,
            answered_at: None,
            status: QuestionStatus::Pending,
        }
    }
    fn row(event_id: &str, kind: AttentionKind, since: i64) -> AttentionRow {
        AttentionRow {
            event_id: event_id.into(),
            kind,
            bot_id: None,
            project_id: Some("dir-1".into()),
            chat_id: Some(4),
            since,
            seen: false,
        }
    }
    fn names() -> Names {
        Names {
            projects: [("dir-1".to_owned(), "Kanto".to_owned())].into(),
            agents: [("run-q1".into(), ("agent-1".into(), "Sisyphus".into()))].into(),
            bots: [("kanto".to_owned(), "Kanto".to_owned())].into(),
            now: 10_000,
            ..Names::default()
        }
    }
    fn failed() -> AttentionKind {
        AttentionKind::FailedRun {
            run_id: "r".into(),
            title: "Docs link check".into(),
            message: "Three links return 404.\nmore".into(),
            settled_at: 50,
        }
    }

    #[test]
    fn dashboard_rows_sort_by_band_then_the_longest_wait() {
        let feed = AttentionFeed {
            rows: vec![
                row("run-failed:r", failed(), 50),
                row(
                    "question:q2",
                    AttentionKind::Question {
                        question: question("q2", "Which repos?", &[], None),
                    },
                    90,
                ),
                row(
                    "bot-ask:q1",
                    AttentionKind::BotAsk {
                        ask_id: "q1".into(),
                        run_id: "run-q1".into(),
                        bot_name: "Sisyphus".into(),
                        action: "run a command".into(),
                        command: Some("git push origin harness/compaction".into()),
                        scope: kanto_contracts::bots::BotScope::Commands,
                    },
                    80,
                ),
            ],
            count: 3,
        };
        let change = BotChange {
            bot_id: "kanto".into(),
            project_id: "dir-1".into(),
            path: "/copy".into(),
            method: CopyMethod::Worktree,
            branch: Some("bot/kanto/fix".into()),
            files: 1,
            added: 18,
            removed: 7,
            paths: vec!["a.rs".into()],
            chat_id: Some(9),
            updated_at: 10,
        };
        let rows = needs(&feed, std::slice::from_ref(&change), &names());
        let order: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(
            order,
            [
                "bot-ask:q1",
                "question:q2",
                "run-failed:r",
                "changes:kanto:dir-1"
            ]
        );
        assert_eq!(rows[0].headline, "Sisyphus wants to run a command");
        assert_eq!(rows[0].detail, "git push origin harness/compaction");
        assert_eq!(rows[0].meta, "Kanto");
        assert_eq!(rows[1].act, Act::Answer);
        assert_eq!(rows[2].detail, "Three links return 404.");
        assert!(!rows[2].error_glyph(), "a failed run shows its own icon");
        assert_eq!(rows[3].headline, "Kanto");
        assert_eq!(rows[3].detail, "1 file on bot/kanto/fix");
        assert_eq!(rows[3].diff, Some((18, 7)));
        assert!(matches!(rows[3].act, Act::Changes { merge: true, .. }));
        let groups = bands(&rows);
        assert_eq!(
            groups
                .iter()
                .map(|(band, _)| band.label())
                .collect::<Vec<_>>(),
            ["Waiting", "Broken", "Changes"]
        );
    }

    #[test]
    fn dashboard_plain_copies_never_merge_and_seen_results_leave() {
        let change = BotChange {
            bot_id: "b".into(),
            project_id: "p".into(),
            path: "/copy".into(),
            method: CopyMethod::PlainCopy,
            branch: None,
            files: 6,
            added: 1,
            removed: 0,
            paths: vec![],
            chat_id: None,
            updated_at: 0,
        };
        let mut seen = row("run-failed:r", failed(), 1);
        seen.seen = true;
        let rows = needs(
            &AttentionFeed {
                rows: vec![seen],
                count: 1,
            },
            &[change],
            &Names::default(),
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].detail, "6 files in its copy");
        assert!(matches!(rows[0].act, Act::Changes { merge: false, .. }));
    }

    #[test]
    fn dashboard_one_choice_questions_get_chips() {
        let feed = AttentionFeed {
            rows: vec![row(
                "question:q3",
                AttentionKind::Question {
                    question: question("q3", "2025 or 2026 split?", &["2025", "2026"], None),
                },
                5,
            )],
            count: 1,
        };
        let rows = needs(&feed, &[], &names());
        assert_eq!(
            rows[0].act,
            Act::Choice {
                question_id: "q3".into(),
                options: vec!["2025".into(), "2026".into()],
                other: true,
            }
        );
        assert_eq!(rows[0].headline, "Agent", "no bot, agent or chat known");
        let group = Names {
            groups: [(4, vec!["a".to_owned(), "b".to_owned()])].into(),
            ..names()
        };
        assert_eq!(
            needs(&feed, &[], &group)[0].actor,
            Actor::Group(vec!["a".into(), "b".into()]),
            "a group chat shows its bots together"
        );
    }

    #[test]
    fn dashboard_fold_hides_only_more_than_two() {
        assert!(!folds(10));
        assert!(folds(11));
    }

    #[test]
    fn dashboard_times_read_plainly() {
        assert_eq!(age(100, 100), "now");
        assert_eq!(age(100, 340), "4 min");
        assert_eq!(age(0, 3 * 3600), "3 h");
        assert_eq!(age(0, 3 * DAY), "3 d");
        assert_eq!(duration(4), "4s");
        assert_eq!(duration(38 * 60 + 5), "38m 05s");
        assert_eq!(duration(54 * 60), "54m 00s");
        assert_eq!(duration(3720), "1h 02m");
        assert_eq!(clock(14 * 3600 + 30 * 60, 0), "14:30");
        assert_eq!(clock(0, 330), "05:30");
        assert_eq!(day_start(DAY + 5, 0), DAY);
        assert_eq!(day_start(DAY + 5, 120), DAY - 7200);
        assert_eq!(weekday(0, 0), "Thu");
        assert_eq!(when_day(DAY + 10, 10, 0), "tomorrow");
        assert_eq!(
            secret_state(Some(3 * DAY + 5), SecretState::Configured, 0),
            "Expires in 3 days"
        );
        assert_eq!(
            secret_state(Some(5), SecretState::Configured, 10),
            "Expired"
        );
    }
}
