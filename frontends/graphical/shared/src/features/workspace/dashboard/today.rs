//! Today on this machine: what runs now and what settled, from the run history.
//! Workers fold under the run that started them, so only root runs show.
use kanto_contracts::runs::{
    history::{RunKind, RunRecord},
    RunLifecycleState,
};

/// Translate internal step names that would otherwise read as implementation details.
pub(crate) fn run_step(run: &RunRecord) -> Option<&str> {
    match run.step.as_deref() {
        Some("ask_user") => Some("Waiting for an answer"),
        Some("") | None => None,
        step => step,
    }
}

/// A run that ended because someone stopped it or the machine went away.
pub(crate) fn stopped(run: &RunRecord) -> bool {
    matches!(
        run.status,
        RunLifecycleState::Cancelled | RunLifecycleState::Interrupted
    )
}

fn root(run: &RunRecord) -> bool {
    run.parent_run_id.is_none()
}

/// Root runs still going, the longest-running first.
pub(crate) fn running(runs: &[RunRecord]) -> Vec<RunRecord> {
    let mut rows: Vec<_> = runs
        .iter()
        .filter(|run| root(run) && run.status.is_active())
        .cloned()
        .collect();
    rows.sort_by_key(|run| run.created_at);
    rows
}

/// Root runs that settled in `[from, from + day)`, latest first.
fn settled(runs: &[RunRecord], from: i64) -> impl Iterator<Item = &RunRecord> {
    runs.iter().filter(move |run| {
        root(run)
            && !run.status.is_active()
            && run
                .settled_at
                .is_some_and(|at| at >= from && at < from + 86_400)
    })
}

/// The Done feed's runs: settled today, failures left to Needs you.
pub(crate) fn finished(runs: &[RunRecord], from: i64) -> Vec<RunRecord> {
    let mut rows: Vec<_> = settled(runs, from)
        .filter(|run| run.status != RunLifecycleState::Failed)
        .cloned()
        .collect();
    rows.sort_by(|a, b| b.settled_at.cmp(&a.settled_at));
    rows
}

pub(crate) fn failed(runs: &[RunRecord], from: i64) -> usize {
    settled(runs, from)
        .filter(|run| run.status == RunLifecycleState::Failed)
        .count()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Group {
    pub name: String,
    pub rows: Vec<RunRecord>,
    pub done: usize,
    pub stopped: usize,
}

/// Finished runs by project; a bot's runs without one sit under the bot's name.
/// Biggest group first.
pub(crate) fn groups(
    runs: &[RunRecord],
    project: impl Fn(&str) -> Option<String>,
    bot: impl Fn(&str) -> String,
) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for run in runs {
        let name = run
            .project_id
            .as_deref()
            .and_then(&project)
            .or_else(|| run.bot_id.as_deref().map(&bot))
            .unwrap_or_else(|| "Other".into());
        let index = match groups.iter().position(|group| group.name == name) {
            Some(index) => index,
            None => {
                groups.push(Group {
                    name,
                    rows: Vec::new(),
                    done: 0,
                    stopped: 0,
                });
                groups.len() - 1
            }
        };
        let group = &mut groups[index];
        if stopped(run) {
            group.stopped += 1;
        } else {
            group.done += 1;
        }
        group.rows.push(run.clone());
    }
    groups.sort_by(|a, b| b.rows.len().cmp(&a.rows.len()));
    groups
}

/// "2 done · 1 stopped", only the counts that exist.
pub(crate) fn group_counts(group: &Group) -> String {
    counts(&[(group.done, "done"), (group.stopped, "stopped")])
}

/// One line for the day so far; only counts that exist.
pub(crate) fn summary(running: usize, done: usize, stopped: usize, failed: usize) -> String {
    counts(&[
        (running, "running"),
        (done, "done"),
        (stopped, "stopped"),
        (failed, "failed"),
    ])
}

fn counts(parts: &[(usize, &str)]) -> String {
    parts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, label)| format!("{count} {label}"))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// A running run's meta line: who runs it, for how long, and its workers.
pub(crate) fn run_meta(run: &RunRecord, agent: &str, now: i64) -> String {
    let who = if run.kind == RunKind::Workflow {
        "Workflow"
    } else {
        agent
    };
    let workers = match run.worker_count {
        0 => String::new(),
        1 => "+1 worker".into(),
        count => format!("+{count} workers"),
    };
    [
        who.to_owned(),
        crate::features::attention::needs::duration(now - run.created_at),
        workers,
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

/// The Done row's second line.
pub(crate) fn report(run: &RunRecord) -> String {
    if stopped(run) {
        let ran = run.settled_at.unwrap_or(run.created_at) - run.created_at;
        format!(
            "Stopped after {}",
            crate::features::attention::needs::duration(ran)
        )
    } else {
        run.report.clone().unwrap_or_default()
    }
}

/// The kind's colour name, as dashboard.css reads it.
pub(crate) const fn kind(kind: RunKind) -> &'static str {
    match kind {
        RunKind::Chat => "chat",
        RunKind::Subagent => "subagent",
        RunKind::Bot => "bot",
        RunKind::Workflow => "workflow",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::runs::history::RunOrigin;

    fn run(id: &str, status: RunLifecycleState, start: i64, end: Option<i64>) -> RunRecord {
        RunRecord {
            run_id: id.into(),
            chat_id: 1,
            parent_run_id: None,
            kind: RunKind::Chat,
            title: id.into(),
            agent_id: None,
            model: None,
            project_id: Some("7".into()),
            bot_id: None,
            origin: RunOrigin::Session,
            created_at: start,
            settled_at: end,
            status,
            worker_count: 0,
            step: None,
            report: Some("Lint is clean.".into()),
        }
    }

    #[test]
    fn dashboard_today_splits_running_done_stopped_and_failed() {
        use RunLifecycleState::*;
        let day = 86_400;
        let mut worker = run("worker", Running, day + 5, None);
        worker.parent_run_id = Some("a".into());
        let mut bot = run("bot", Completed, day + 10, Some(day + 20));
        bot.project_id = None;
        bot.bot_id = Some("kanto".into());
        let runs = vec![
            run("a", Running, day + 100, None),
            run("b", Queued, day - 50, None),
            worker,
            run("done", Completed, day + 1, Some(day + 300)),
            run("stop", Cancelled, day, Some(day + 54 * 60)),
            run("fail", Failed, day, Some(day + 60)),
            run("yesterday", Completed, 0, Some(day - 1)),
            bot,
        ];
        let live: Vec<_> = running(&runs).into_iter().map(|run| run.run_id).collect();
        assert_eq!(live, ["b", "a"], "workers fold under their run");
        let done = finished(&runs, day);
        assert_eq!(
            done.iter()
                .map(|run| run.run_id.as_str())
                .collect::<Vec<_>>(),
            ["stop", "done", "bot"]
        );
        assert_eq!(failed(&runs, day), 1);
        assert_eq!(report(&done[0]), "Stopped after 54m 00s");
        assert_eq!(report(&done[1]), "Lint is clean.");
        let grouped = groups(
            &done,
            |id| (id == "7").then(|| "Kanto".to_owned()),
            |id| format!("bot {id}"),
        );
        assert_eq!(grouped[0].name, "Kanto");
        assert_eq!(group_counts(&grouped[0]), "1 done · 1 stopped");
        assert_eq!(grouped[1].name, "bot kanto");
        assert_eq!(
            summary(2, 2, 1, 1),
            "2 running · 2 done · 1 stopped · 1 failed"
        );
        assert_eq!(summary(0, 3, 0, 0), "3 done");
    }

    #[test]
    fn dashboard_running_meta_names_agent_time_and_workers() {
        let mut live = run("a", RunLifecycleState::Running, 0, None);
        live.worker_count = 2;
        assert_eq!(
            run_meta(&live, "Sisyphus", 38 * 60 + 5),
            "Sisyphus · 38m 05s · +2 workers"
        );
        live.kind = RunKind::Workflow;
        live.worker_count = 1;
        assert_eq!(run_meta(&live, "", 4), "Workflow · 4s · +1 worker");
    }
}
