//! The panel's rows: the Subagents tree from the main chat, the Shells and the Scripts, each with
//! its state ("Running 42s", "Stopped") as the mock's `backend/background.ts` reads them.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum JobState {
    Running,
    Done,
    Failed,
    Stopped,
}

impl JobState {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Stopped => "Stopped",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RowKind {
    Main,
    /// A subagent's chat; `run_id` is its live attempt, the one Stop stops.
    Agent {
        chat_id: i64,
        run_id: Option<String>,
    },
    More {
        parent: i64,
        count: usize,
    },
    Shell {
        chat_id: i64,
        id: String,
    },
    Script(StopScriptRequest),
}

/// One line of the panel's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) kind: RowKind,
    pub(super) depth: usize,
    pub(super) title: String,
    pub(super) detail: String,
    pub(super) state: Option<JobState>,
    /// How long a running row has run, in seconds.
    pub(super) seconds: Option<i64>,
    /// The chat on screen.
    pub(super) current: bool,
}

impl Row {
    pub(super) fn running(&self) -> bool {
        self.state == Some(JobState::Running)
    }

    /// "Running 42s", "Viewing · Done".
    pub(super) fn state_label(&self) -> String {
        let state = self.state.map(|state| {
            let mut label = state.label().to_owned();
            if let Some(seconds) = self.seconds.filter(|_| self.running()) {
                label.push(' ');
                label.push_str(&elapsed(seconds));
            }
            label
        });
        match (self.current, state) {
            (true, Some(state)) => format!("Viewing · {state}"),
            (true, None) => "Viewing".to_owned(),
            (false, state) => state.unwrap_or_default(),
        }
    }
}

pub(super) fn elapsed(seconds: i64) -> String {
    duration(u64::try_from(seconds.max(0)).unwrap_or(0) * 1000)
}

fn matches(query: &str, text: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(query)
}

fn agent_state(status: RunLifecycleState) -> JobState {
    match status {
        RunLifecycleState::Queued | RunLifecycleState::Running | RunLifecycleState::Cancelling => {
            JobState::Running
        }
        RunLifecycleState::Completed => JobState::Done,
        RunLifecycleState::Cancelled => JobState::Stopped,
        RunLifecycleState::Failed | RunLifecycleState::Interrupted => JobState::Failed,
    }
}

/// A stopped command reads "Stopped" (SIGTERM ends it with 143), a clean exit "Done".
pub(super) fn shell_state(job: &BackgroundJob) -> JobState {
    match (job.status.as_str(), job.exit_code) {
        ("running", _) => JobState::Running,
        ("stopped", _) | (_, Some(143)) => JobState::Stopped,
        ("exited", Some(0)) => JobState::Done,
        _ => JobState::Failed,
    }
}

fn script_state(state: ScriptState) -> JobState {
    match state {
        ScriptState::Running => JobState::Running,
        ScriptState::Done => JobState::Done,
        ScriptState::Failed => JobState::Failed,
        ScriptState::Stopped => JobState::Stopped,
    }
}

/// One subagent's chat in the tree: its attempts collapse into one row.
struct AgentChat<'a> {
    chat_id: i64,
    parent: i64,
    newest: &'a Worker,
    live: Option<&'a Worker>,
    order: usize,
}

impl AgentChat<'_> {
    fn started(&self) -> i64 {
        let worker = self.live.unwrap_or(self.newest);
        worker.started_at.or(worker.created_at).unwrap_or(0)
    }
}

/// The Subagents tab: "Main chat" first, then each level's subagents indented under the chat
/// that spawned them, live ones first and then the newest; past four at a level "+N more" (until
/// it is opened). Retired ones show with Show retired; one on the way to the chat on screen always
/// shows. The search keeps that way too.
#[allow(clippy::too_many_arguments)]
pub(super) fn agent_rows(
    workers: &[Worker],
    main: i64,
    shown: i64,
    retired: bool,
    query: &str,
    expanded: &HashSet<i64>,
    now: i64,
    main_title: &str,
) -> Vec<Row> {
    let mut chats: Vec<AgentChat<'_>> = Vec::new();
    for (order, worker) in workers.iter().enumerate() {
        if worker.parent_run_id.is_none() || worker.chat_id == main {
            continue;
        }
        let parent = worker
            .parent_run_id
            .as_deref()
            .and_then(|parent| workers.iter().find(|row| row.run_id == parent))
            .map_or(main, |row| row.chat_id);
        let live = worker.status.is_active().then_some(worker);
        match chats.iter_mut().find(|chat| chat.chat_id == worker.chat_id) {
            Some(chat) => {
                // The tree lists live attempts first and the rest oldest first.
                chat.newest = worker;
                chat.live = chat.live.or(live);
                chat.order = order;
            }
            None => chats.push(AgentChat {
                chat_id: worker.chat_id,
                parent,
                newest: worker,
                live,
                order,
            }),
        }
    }
    let mut path = HashSet::new();
    let mut at = shown;
    while at != main && path.len() < 32 && path.insert(at) {
        match chats.iter().find(|chat| chat.chat_id == at) {
            Some(chat) => at = chat.parent,
            None => break,
        }
    }
    let mut rows = vec![Row {
        kind: RowKind::Main,
        depth: 0,
        title: "Main chat".to_owned(),
        detail: main_title.to_owned(),
        state: None,
        seconds: None,
        current: shown == main,
    }];
    let query = query.trim().to_lowercase();
    level(
        &chats, main, 1, retired, &query, expanded, &path, shown, now, &mut rows,
    );
    rows
}

#[allow(clippy::too_many_arguments)]
fn level(
    chats: &[AgentChat<'_>],
    parent: i64,
    depth: usize,
    retired: bool,
    query: &str,
    expanded: &HashSet<i64>,
    path: &HashSet<i64>,
    shown: i64,
    now: i64,
    rows: &mut Vec<Row>,
) {
    if depth > 32 {
        return;
    }
    let mut kids: Vec<&AgentChat<'_>> = chats
        .iter()
        .filter(|chat| chat.parent == parent && chat.chat_id != parent)
        .filter(|chat| {
            let on_path = path.contains(&chat.chat_id);
            let task = chat
                .newest
                .assignment
                .split_whitespace()
                .collect::<Vec<_>>();
            (retired || chat.live.is_some() || on_path)
                && (on_path || matches(query, &format!("{} {}", chat.newest.name, task.join(" "))))
        })
        .collect();
    kids.sort_by_key(|chat| {
        (
            chat.live.is_none(),
            std::cmp::Reverse(chat.started()),
            std::cmp::Reverse(chat.order),
        )
    });
    let limit = if expanded.contains(&parent) {
        kids.len()
    } else {
        LEVEL_ROWS
    };
    for chat in kids.iter().take(limit) {
        let worker = chat.live.unwrap_or(chat.newest);
        let state = match chat.live {
            Some(_) => JobState::Running,
            None => agent_state(chat.newest.status),
        };
        rows.push(Row {
            kind: RowKind::Agent {
                chat_id: chat.chat_id,
                run_id: chat.live.map(|live| live.run_id.clone()),
            },
            depth,
            title: worker.name.clone(),
            detail: worker
                .assignment
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            state: Some(state),
            seconds: (state == JobState::Running).then(|| now - chat.started()),
            current: chat.chat_id == shown,
        });
        level(
            chats,
            chat.chat_id,
            depth + 1,
            retired,
            query,
            expanded,
            path,
            shown,
            now,
            rows,
        );
    }
    if kids.len() > limit {
        rows.push(Row {
            kind: RowKind::More {
                parent,
                count: kids.len() - limit,
            },
            depth,
            title: format!("+{} more", kids.len() - limit),
            detail: String::new(),
            state: None,
            seconds: None,
            current: false,
        });
    }
}

/// The Shells tab: running commands, newest first; with Show retired the ended ones after them.
pub(super) fn shell_rows(jobs: &[BackgroundJob], retired: bool, query: &str, now: i64) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    let mut rows: Vec<(&BackgroundJob, JobState)> = jobs
        .iter()
        .map(|job| (job, shell_state(job)))
        .filter(|(_, state)| retired || *state == JobState::Running)
        .filter(|(job, _)| matches(&query, &format!("{} {}", job.command, job.cwd)))
        .collect();
    rows.sort_by_key(|(job, state)| {
        (
            *state != JobState::Running,
            std::cmp::Reverse(job.started_at),
        )
    });
    rows.into_iter()
        .map(|(job, state)| Row {
            kind: RowKind::Shell {
                chat_id: job.chat_id,
                id: job.id.clone(),
            },
            depth: 0,
            title: job.command.clone(),
            detail: job.cwd.clone(),
            state: Some(state),
            seconds: Some(job.ended_at.unwrap_or(now) - job.started_at),
            current: false,
        })
        .collect()
}

/// The Scripts tab, titled by each script's first comment line; the search reads the source too.
pub(super) fn script_rows(
    scripts: &[BackgroundScript],
    retired: bool,
    query: &str,
    now: i64,
) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    let mut rows: Vec<(&BackgroundScript, JobState)> = scripts
        .iter()
        .map(|script| (script, script_state(script.state)))
        .filter(|(_, state)| retired || *state == JobState::Running)
        .filter(|(script, _)| {
            matches(
                &query,
                &format!(
                    "{} {RUNTIME} {}",
                    script.title,
                    script.source.as_deref().unwrap_or_default()
                ),
            )
        })
        .collect();
    rows.sort_by_key(|(script, state)| {
        (
            *state != JobState::Running,
            std::cmp::Reverse(script.started_at),
        )
    });
    rows.into_iter()
        .map(|(script, state)| Row {
            kind: RowKind::Script(StopScriptRequest {
                chat_id: script.chat_id,
                run_id: script.run_id.clone(),
                call_id: script.call_id.clone(),
            }),
            depth: 0,
            title: script.title.clone(),
            detail: RUNTIME.to_owned(),
            state: Some(state),
            seconds: Some(script.ended_at.unwrap_or(now) - script.started_at),
            current: false,
        })
        .collect()
}

pub(super) fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64)
}
