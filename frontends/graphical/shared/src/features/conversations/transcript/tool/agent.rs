//! Wide row for a `subagent_start` call, opening
//! the agent in the Subagents panel.
use crate::components::shared::avatar::AgentFace;
use crate::features::conversations::state::{ToolCallDisplay, ToolStatus};
use crate::features::tool_message::{parse_tool_presentation, tool_status_label};
use crate::models::AppState;
use crate::primitives::controls::{Button, Div};
use dioxus::prelude::*;

use kanto_client::connection::{ClientError, RuntimeConnection};
use kanto_contracts::runs::workers::Worker;
use kanto_frontend_shared::{
    conversations::run_projection::{child_run_label, UNKNOWN_CHILD_NAME},
    presentation::tool_views::{self, agent_matches, SpawnedAgent as Spawn},
};

#[derive(Clone, Copy)]
struct Workers(Signal<Option<(crate::features::run_view::Source, Vec<Worker>)>>);

/// One worker-tree read for the transcript, refreshed by the existing run events.
pub(in super::super) fn provide_workers(app: Signal<AppState>, has_calls: bool) {
    let enabled = use_memo(use_reactive!(|has_calls| has_calls));
    let live = try_consume_context::<crate::features::attention::Live>();
    let mut workers = use_signal(|| None);
    use_context_provider(|| Workers(workers));
    use_resource(move || {
        let enabled = enabled();
        if let Some(live) = live {
            let _ = (live.runs)();
        }
        let _ = app.read().chat.attachment_epoch;
        let source = crate::features::run_view::capture(app);
        async move {
            if !enabled || source.chat_id <= 0 {
                return;
            }
            let result = async {
                source.revalidate().await?;
                let tree = source.endpoint()?.workers(source.chat_id).await?;
                source.revalidate().await?;
                Ok::<_, ClientError>(tree.workers)
            }
            .await;
            if source.current() {
                match result {
                    Ok(tree) => workers.set(Some((source, tree))),
                    Err(ClientError::Unauthorized | ClientError::Forbidden) => workers.set(None),
                    Err(_) => {}
                }
            }
        }
    });
}

pub(super) fn worker_face(app: Signal<AppState>, spawn: &Spawn) -> (String, String) {
    let workers = try_consume_context::<Workers>();
    let workers = workers.as_ref().map(|Workers(workers)| workers.read());
    let worker = workers
        .as_deref()
        .and_then(Option::as_ref)
        .filter(|(source, _)| source.current())
        .and_then(|(_, workers)| {
            let mut matches = workers.iter().filter(|worker| {
                worker.parent_run_id.is_some()
                    && agent_matches(
                        spawn,
                        &tool_views::Worker {
                            run_id: &worker.run_id,
                            agent_id: worker.agent_id.as_deref(),
                            assignment: &worker.assignment,
                            assignment_truncated: worker.assignment_truncated,
                        },
                    )
            });
            let first = matches.next()?;
            matches.next().is_none().then_some(first)
        });
    let state = app.read();
    let name = worker
        .map(|worker| worker.name.as_str())
        .filter(|name| !name.trim().is_empty())
        .or_else(|| {
            state
                .agents
                .items
                .iter()
                .find(|agent| agent.id == spawn.agent)
                .map(|agent| agent.name.as_str())
        })
        .unwrap_or(UNKNOWN_CHILD_NAME);
    let task = worker.map_or(spawn.task.as_str(), |worker| worker.assignment.as_str());
    let first = task
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let purpose = first
        .split_once(". ")
        .map_or(first, |(sentence, _)| sentence);
    let mut short: String = purpose.chars().take(90).collect();
    if purpose.chars().count() > 90 {
        short.push('…');
    }
    let label = child_run_label(Some(name), Some(&short));
    (name.to_owned(), label)
}

/// Seconds as the mock's clock: "0:22", "1:05:09".
fn clock(milliseconds: u64) -> String {
    let total = milliseconds / 1000;
    let (hours, minutes, seconds) = (total / 3600, total % 3600 / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[component]
pub(super) fn SpawnedAgent(tool: ToolCallDisplay, minimal: bool) -> Element {
    let app = use_context::<Signal<AppState>>();
    let spawn = tool_views::spawned_agent(&tool);
    let (name, label) = worker_face(app, &spawn);
    let Spawn {
        agent,
        task,
        background,
        run_id: run,
        ..
    } = spawn;
    let presentation = parse_tool_presentation(&tool);
    let running = matches!(tool.status, ToolStatus::Pending | ToolStatus::Running);
    let failed = matches!(
        tool.status,
        ToolStatus::Failed | ToolStatus::Interrupted | ToolStatus::Cancelled | ToolStatus::Unknown
    );
    let status = tool_status_label(tool.status);
    let elapsed = tool
        .duration_ms
        .or_else(|| presentation.as_ref().and_then(|p| p.duration_ms))
        .map(clock);
    let tag = if background { "background" } else { "waits" };
    // An agent that never started has nothing to open; the row says why instead.
    let openable = !failed && !agent.is_empty();
    let note = (failed && !tool.details.trim().is_empty()).then(|| {
        tool.details
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default()
            .to_owned()
    });
    let summary = format!(
        "Spawned agent {label}, {status}{}",
        if minimal {
            String::new()
        } else {
            format!(", {tag}")
        }
    );
    rsx! {
        article { class: if minimal { "tool transcript-tool work-card minimal" } else { "tool transcript-tool work-card" }, aria_label: "{summary}",
            if openable {
                Button { class: "tool-head spawned-agent-open", title: "Open this agent’s conversation in the workspace",
                    onclick: { let agent = agent.clone(); move |_| crate::features::workspace::open_subagent(app, run.clone(), agent.clone(), task.clone()) },
                    Face { name, agent, label, tag, minimal, running, failed, status, elapsed, openable }
                }
            } else {
                Div { class: "tool-head", Face { name, agent, label, tag, minimal, running, failed, status, elapsed, openable } }
            }
            if let Some(note) = note { p { class: "work-note", "{note}" } }
        }
    }
}

#[component]
fn Face(
    name: String,
    agent: String,
    label: String,
    tag: &'static str,
    minimal: bool,
    running: bool,
    failed: bool,
    status: &'static str,
    elapsed: Option<String>,
    openable: bool,
) -> Element {
    rsx! {
        if !agent.is_empty() {
            AgentFace { name, agent_id: Some(agent), size: 16 }
        } else {
            span { class: if running { "tool-icon tool-spinner" } else if failed { "tool-icon tool-failed" } else { "tool-icon" },
                if running { super::super::codemode::LoaderIcon {} } else if failed { super::super::codemode::ErrorIcon {} } else { BotIcon {} }
            }
        }
        span { class: "tool-summary", title: "{label}", "Spawned agent "
            span { class: "tool-dim", "·" }
            " "
            span { class: "tool-target", "{label}" }
            if !minimal { " " span { class: "tool-tag", "{tag}" } }
        }
        if !minimal || failed { span { class: if failed { "tool-status tool-failed" } else { "tool-status" }, "{status}" } }
        if !minimal { if let Some(elapsed) = elapsed { span { class: "tool-duration", "{elapsed}" } } }
        if openable { span { class: "tool-open", PanelRightIcon {} } }
    }
}

#[component]
fn BotIcon() -> Element {
    rsx! { svg { width: "15", height: "15", view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
        path { d: "M12 8V4H8" } rect { x: "4", y: "8", width: "16", height: "12", rx: "2" } path { d: "M2 14h2M20 14h2M15 13v2M9 13v2" }
    } }
}

#[component]
fn PanelRightIcon() -> Element {
    rsx! { svg { width: "13", height: "13", view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
        rect { x: "3", y: "3", width: "18", height: "18", rx: "2" } path { d: "M15 3v18" }
    } }
}
