//! A turn's thinking and tools, independent of the transcript renderer.

use super::run_projection::ToolCall;
use crate::presentation::{tool_summary::tool_summary, tool_views};
use kanto_contracts::tools::ToolPresentationKind;
use std::{collections::HashSet, ops::Range};

#[derive(Clone, Copy)]
pub enum Row<'a> {
    User,
    Notice,
    Answer,
    Thinking {
        has_text: bool,
    },
    Tool {
        call: &'a ToolCall,
        children: &'a [ToolCall],
    },
}

impl<'a> Row<'a> {
    fn calls(self) -> &'a [ToolCall] {
        match self {
            Self::Tool { call, children: [] } => std::slice::from_ref(call),
            Self::Tool { children, .. } => children,
            _ => &[],
        }
    }

    fn is_step(self) -> bool {
        matches!(self, Self::Thinking { .. } | Self::Tool { .. })
    }

    /// Keep active work, evidence of a problem and cards with their own actions.
    pub fn pinned(self) -> bool {
        match self {
            Self::Tool { call, children } => std::iter::once(call).chain(children).any(|tool| {
                tool.status.is_running()
                    || tool_views::failed(tool.status)
                    || matches!(
                        tool.name.as_str(),
                        "subagent_start" | "ask_user" | "show" | "propose_plan"
                    )
                    || tool_views::presentation(tool)
                        .as_ref()
                        .is_some_and(crate::tool_fold::visible)
            }),
            Self::Thinking { .. } => false,
            _ => true,
        }
    }
}

pub struct Fold {
    /// Everything from the first step to the last, in order.
    pub members: Range<usize>,
    pub steps: usize,
    pub live: bool,
    pub worked_ms: Option<u64>,
}

/// A user message or a stopped-run notice starts a new stretch of work.
pub fn activity_folds(rows: &[Row<'_>], running: bool) -> Vec<Fold> {
    let mut folds = Vec::new();
    let mut start = 0;
    for end in 0..=rows.len() {
        let next = match rows.get(end) {
            Some(Row::User | Row::Notice) => end + 1,
            Some(_) => continue,
            None => end,
        };
        let live = running && end == rows.len();
        let turn = &rows[start..end];
        if let Some(first) = turn.iter().position(|row| row.is_step()) {
            let last = turn.iter().rposition(|row| row.is_step()).unwrap();
            let members = start + first..start + last + 1;
            // Some layouts keep the script and its calls as separate rows.
            let parents: HashSet<_> = turn
                .iter()
                .flat_map(|row| row.calls())
                .filter_map(|tool| tool.id.rsplit_once(":js:").map(|(parent, _)| parent))
                .collect();
            let counted = turn.iter().copied().filter(|row| !matches!(
                row, Row::Tool { call, children: [] } if tool_views::is_exec(call) && parents.contains(call.id.as_str())
            ));
            let tools = counted.clone().map(|row| row.calls().len()).sum::<usize>();
            if live || tools > 0 {
                let thoughts = turn
                    .iter()
                    .filter(|row| matches!(row, Row::Thinking { has_text: true }))
                    .count();
                folds.push(Fold {
                    members,
                    steps: tools + thoughts,
                    live,
                    worked_ms: worked_milliseconds(counted),
                });
            }
        } else if live {
            folds.push(Fold {
                members: end..end,
                steps: 0,
                live,
                worked_ms: None,
            });
        }
        start = next;
    }
    folds
}

/// Stored transcripts record tool durations, but not the turn's start and end.
fn worked_milliseconds<'a>(turn: impl Iterator<Item = Row<'a>>) -> Option<u64> {
    fn recorded(tool: &ToolCall) -> Option<u64> {
        tool_views::duration_ms(tool, tool_views::presentation(tool).as_ref())
    }
    let total = turn
        .filter_map(|row| match row {
            Row::Tool { call, children } => recorded(call).or_else(|| {
                children
                    .iter()
                    .filter_map(recorded)
                    .reduce(u64::saturating_add)
            }),
            _ => None,
        })
        .reduce(u64::saturating_add);
    total.filter(|ms| *ms > 0)
}

pub fn duration(milliseconds: u64) -> String {
    let whole = (milliseconds.saturating_add(500) / 1000).max(1);
    let (minutes, seconds) = (whole / 60, whole % 60);
    match (minutes, seconds) {
        (0, _) => format!("{seconds}s"),
        (1..=59, 0) => format!("{minutes}m"),
        (1..=59, _) => format!("{minutes}m {seconds}s"),
        _ => format!("{}h {}m", minutes / 60, minutes % 60),
    }
}

pub fn fold_summary(fold: &Fold) -> String {
    let word = if fold.steps == 1 { "step" } else { "steps" };
    match fold.worked_ms {
        Some(ms) => format!("Worked for {} · {} {word}", duration(ms), fold.steps),
        None => format!("Worked · {} {word}", fold.steps),
    }
}

pub fn current_step(rows: &[Row<'_>], thinking: bool) -> String {
    if thinking {
        return "Thinking".into();
    }
    let Some(tool) = rows
        .iter()
        .rev()
        .flat_map(|row| row.calls().iter().rev())
        .find(|tool| tool.status.is_running())
    else {
        return "Working".into();
    };
    let shown = tool_views::presentation(tool);
    let target = shown
        .as_ref()
        .and_then(|p| p.target.as_deref())
        .or(tool.target.as_deref())
        .filter(|target| !target.trim().is_empty());
    if tool.name == "subagent_start" {
        let agent = tool_views::spawned_agent(tool).agent;
        let name = agent
            .split(" — ")
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or("agent");
        return format!("Waiting for {name}");
    }
    let kind = shown
        .as_ref()
        .map_or(ToolPresentationKind::Other, |p| p.kind);
    if kind == ToolPresentationKind::Search && target.is_none() {
        return "Search".into();
    }
    let heading = tool_summary(tool, shown.as_ref(), kind);
    if kind == ToolPresentationKind::Other {
        if let Some(target) = target.filter(|target| !heading.ends_with(target)) {
            return format!("{heading} {target}");
        }
    }
    heading
}

#[cfg(test)]
mod tests {
    use super::super::run_projection::ToolStatus;
    use super::*;

    #[test]
    fn completed_turns_count_steps_and_use_recorded_time() {
        assert_eq!(
            [42_000, 120_000, 130_000, 3_900_000].map(duration),
            ["42s", "2m", "2m 10s", "1h 5m"]
        );
        let read = tool("file_read", ToolStatus::Succeeded, Some(130_000));
        let rows = [
            Row::User,
            Row::Thinking { has_text: true },
            Row::Answer,
            Row::Tool {
                call: &read,
                children: &[],
            },
            Row::Notice,
            Row::User,
        ];
        let folds = activity_folds(&rows, true);
        assert_eq!(folds[0].members, 1..4);
        assert_eq!(fold_summary(&folds[0]), "Worked for 2m 10s · 2 steps");
        assert_eq!(
            fold_summary(&Fold {
                steps: 1,
                worked_ms: None,
                members: 0..1,
                live: false
            }),
            "Worked · 1 step"
        );
        assert!(folds[1].live && folds[1].members.is_empty());
    }

    #[test]
    fn current_step_and_pins_follow_the_calls() {
        let spawn = tool("subagent_start", ToolStatus::Running, None);
        let writing = ToolCall {
            target: Some("notes.txt".into()),
            presentation_json: Some(
                serde_json::to_string(&kanto_contracts::tools::ToolPresentation {
                    kind: ToolPresentationKind::Write,
                    ..Default::default()
                })
                .unwrap(),
            ),
            ..tool("file_write", ToolStatus::Running, None)
        };
        let writing_row = Row::Tool {
            call: &writing,
            children: &[],
        };
        let read = tool("file_read", ToolStatus::Succeeded, None);
        let failed = tool("file_read", ToolStatus::Failed, None);
        let spawn_row = Row::Tool {
            call: &spawn,
            children: &[],
        };
        let read_row = Row::Tool {
            call: &read,
            children: &[],
        };
        let failed_row = Row::Tool {
            call: &failed,
            children: &[],
        };
        assert_eq!(
            current_step(&[spawn_row, read_row], false),
            "Waiting for Reviewer"
        );
        assert_eq!(current_step(&[read_row], false), "Working");
        assert_eq!(current_step(&[], true), "Thinking");
        assert_eq!(
            current_step(&[spawn_row, writing_row], false),
            "Writing notes.txt"
        );
        assert!(
            spawn_row.pinned() && writing_row.pinned() && failed_row.pinned() && !read_row.pinned()
        );
    }

    fn tool(name: &str, status: ToolStatus, duration_ms: Option<u64>) -> ToolCall {
        ToolCall {
            name: name.into(),
            status,
            duration_ms,
            target: Some("Reviewer — Read the notes".into()),
            id: String::new(),
            title: name.into(),
            presentation_json: None,
            arguments_json: String::new(),
            details: String::new(),
            success: status == ToolStatus::Succeeded,
        }
    }
}
