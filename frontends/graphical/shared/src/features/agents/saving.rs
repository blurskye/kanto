//! Agents publish only their slice of the existing revisioned configuration.
use super::state::{agent_from_store, AgentConfig};
use crate::{
    features::{draft::Activity, run_view},
    models::AppState,
};
use dioxus::prelude::*;
use kanto_client::{configuration::ConfigurationConnection, connection::ClientError};
use kanto_contracts::configuration::{Configuration, StoredAgent};

pub(super) fn projection(agents: &[AgentConfig], saved: &[StoredAgent]) -> Vec<StoredAgent> {
    agents
        .iter()
        .map(|a| {
            let effort = a.default_thinking_variant.label();
            // Preserve future/unsupported spelling on unrelated edits.
            let effort = saved
                .iter()
                .find(|s| s.id == a.id)
                .filter(|s| {
                    kanto_contracts::providers::ThinkingVariant::from_label(
                        &s.default_thinking_variant,
                    )
                    .label()
                        == effort
                })
                .map(|s| s.default_thinking_variant.clone())
                .unwrap_or_else(|| effort.into());
            StoredAgent {
                id: a.id.clone(),
                name: a.name.clone(),
                is_main_agent: a.is_main_agent,
                is_subagent: a.is_subagent,
                description: a.description.clone(),
                icon: a.icon.clone(),
                provider: a.provider.clone(),
                model: a.model.clone(),
                model_selection: a.model_selection.clone(),
                default_thinking_variant: effort,
                prompt: a.prompt.clone(),
                tail: a.tail.clone(),
                tools: a.tools.clone(),
            }
        })
        .collect()
}
pub(super) fn dirty(state: &AppState) -> bool {
    state
        .configuration
        .as_ref()
        .is_some_and(|saved| projection(&state.agents.items, &saved.agents) != saved.agents)
}

/// Three-way per-profile merge; overlapping changes require explicit review,
/// not whole-text last-writer-wins. Deletion/addition are subject to the same rule.
pub(super) fn merge(
    base: &[StoredAgent],
    draft: &[StoredAgent],
    latest: &[StoredAgent],
) -> Result<Vec<StoredAgent>, Vec<String>> {
    let mut merged = latest.to_vec();
    let mut conflicts = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    ids.extend(base.iter().map(|a| a.id.clone()));
    ids.extend(draft.iter().map(|a| a.id.clone()));
    for id in ids {
        let old = base.iter().find(|a| a.id == id);
        let edited = draft.iter().find(|a| a.id == id);
        let current = latest.iter().find(|a| a.id == id);
        if edited == old {
            continue;
        }
        if current != old && current != edited {
            conflicts.push(id);
            continue;
        }
        match (merged.iter().position(|a| a.id == id), edited) {
            (Some(index), Some(agent)) => merged[index] = agent.clone(),
            (Some(index), None) => {
                merged.remove(index);
            }
            (None, Some(agent)) => merged.push(agent.clone()),
            (None, None) => {}
        }
    }
    if conflicts.is_empty() {
        Ok(merged)
    } else {
        Err(conflicts)
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Conflict {
    pub base: Vec<StoredAgent>,
    pub latest: Configuration,
}
fn save_failure(error: &ClientError) -> Option<&'static str> {
    matches!(
        error,
        ClientError::Refused { .. }
            | ClientError::InvalidRequest
            | ClientError::Unauthorized
            | ClientError::Forbidden
    )
    .then_some("Couldn't save the agent. Try again.")
}

pub(super) type SaveFeedback = Signal<Option<&'static str>>;

pub(super) fn save(
    mut app: Signal<AppState>,
    mut conflict: Signal<Option<Conflict>>,
    mut uncertain: Signal<bool>,
    mut feedback: SaveFeedback,
) {
    if app.peek().configuration_pending
        || app.peek().configuration_edit.composing
        || uncertain()
        || !dirty(&app.peek())
    {
        return;
    }
    let Some(mut value) = app.peek().configuration.clone() else {
        return;
    };
    let base = value.agents.clone();
    value.agents = projection(&app.peek().agents.items, &base);
    let submitted = app.peek().configuration_edit.edit.clone();
    let source = run_view::capture(app);
    feedback.set(None);
    app.write().configuration_pending = true;
    app.write().configuration_status = "Saving agent profiles…".into();
    source.clone().spawn(async move {
        let result = match source.endpoint() { Ok(endpoint) => endpoint.save_configuration(value).await, Err(e) => Err(e) };
        if !source.authority_current() { return; }
        match result {
            Ok(saved) => {
                let untouched = app.peek().configuration_edit.accepts(&submitted);
                app.with_mut(|s| {
                    s.configuration = Some(saved);
                    s.configuration_status = if untouched { "Agent profiles saved" } else { "Earlier edits saved; newer edits remain" }.into();
                });
                if let Ok(mut slot) = conflict.try_write() { *slot = None; }
            },
            Err(ClientError::Conflict) => {
                app.write().configuration_status = "Agent profiles changed elsewhere. Compare the saved profiles; your edits were kept.".into();
                if let Ok(endpoint) = source.endpoint() {
                    if let Ok(latest) = endpoint.load_configuration().await {
                        if source.authority_current() { if let Ok(mut slot) = conflict.try_write() { *slot = Some(Conflict { base, latest }); } }
                    }
                }
            },
            Err(ClientError::StaleContext) => {},
            Err(error) => {
                if let Some(message) = save_failure(&error) {
                    app.write().configuration_status.clear();
                    if let Ok(mut slot) = feedback.try_write() { *slot = Some(message); }
                } else {
                    if let Ok(mut slot) = uncertain.try_write() { *slot = true; }
                    app.write().configuration_status = "Couldn't confirm the save.".into();
                }
            },
        }
        if source.authority_current() { app.write().configuration_pending = false; }
    });
}
pub(super) fn reconcile(
    mut app: Signal<AppState>,
    mut conflict: Signal<Option<Conflict>>,
    mut uncertain: Signal<bool>,
) {
    if app.peek().configuration_pending || app.peek().configuration_edit.composing {
        return;
    }
    let source = run_view::capture(app);
    let submitted = app.peek().configuration_edit.edit.clone();
    let base = app
        .peek()
        .configuration
        .as_ref()
        .map(|c| c.agents.clone())
        .unwrap_or_default();
    app.write().configuration_pending = true;
    source.clone().spawn(async move {
        let result = match source.endpoint() {
            Ok(endpoint) => endpoint.load_configuration().await,
            Err(e) => Err(e),
        };
        if !source.authority_current() {
            return;
        }
        app.write().configuration_pending = false;
        match result {
            Ok(latest) if app.peek().configuration_edit.accepts(&submitted) => {
                let draft = projection(&app.peek().agents.items, &base);
                if latest.agents == draft {
                    app.write().configuration = Some(latest);
                    app.write().configuration_status = "Saved profiles confirmed".into();
                    if let Ok(mut slot) = conflict.try_write() {
                        *slot = None;
                    }
                } else {
                    if let Ok(mut slot) = conflict.try_write() {
                        *slot = Some(Conflict { base, latest });
                    }
                }
                if let Ok(mut slot) = uncertain.try_write() {
                    *slot = false;
                }
            }
            Ok(_) => app.write().configuration_status = "Your newer edits were kept.".into(),
            Err(_) => {
                app.write().configuration_status =
                    "Saved profiles could not be read; your drafts were kept.".into()
            }
        }
    });
}
pub(super) fn discard(mut app: Signal<AppState>) {
    if app.peek().configuration_pending || app.peek().configuration_edit.composing {
        return;
    }
    let saved = app.peek().configuration.clone();
    if let Some(saved) = saved {
        app.with_mut(|s| {
            s.agents.items = saved.agents.into_iter().map(agent_from_store).collect();
            s.configuration_edit = Activity::default();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_save_has_one_safe_message_and_an_unknown_save_still_needs_review() {
        assert_eq!(
            save_failure(&ClientError::Refused {
                status: 422,
                message: "raw sentinel".into()
            }),
            Some("Couldn't save the agent. Try again.")
        );
        assert_eq!(save_failure(&ClientError::Offline), None);
    }

    fn profile(id: &str) -> StoredAgent {
        StoredAgent {
            tools: None,
            id: id.into(),
            name: id.into(),
            is_main_agent: false,
            is_subagent: false,
            description: String::new(),
            icon: "agent".into(),
            provider: "unavailable".into(),
            model: "exact/pin".into(),
            model_selection: None,
            default_thinking_variant: "future-effort".into(),
            prompt: "原\r\n\n👩‍💻".into(),
            tail: None,
        }
    }
    #[test]
    fn projection_preserves_unknown_effort_disabled_roles_and_exact_prompt() {
        let old = profile("a");
        let mut draft = agent_from_store(old.clone());
        draft.name = "New".into();
        let projected = projection(&[draft], &[old.clone()]);
        assert_eq!(projected[0].prompt, old.prompt);
        assert_eq!(projected[0].default_thinking_variant, "future-effort");
        assert_eq!(projected[0].model, "exact/pin");
        assert!(!projected[0].is_main_agent && !projected[0].is_subagent);
    }
    #[test]
    fn merge_combines_independent_profiles_and_rejects_overlapping_edits_and_deletion() {
        let base = vec![profile("a"), profile("b")];
        let mut draft = base.clone();
        draft[0].name = "Local".into();
        let mut latest = base.clone();
        latest[1].prompt = "Remote\r\n".into();
        let merged = merge(&base, &draft, &latest).unwrap();
        assert_eq!(
            merged.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "b"]
        );
        assert_eq!(merged.iter().find(|a| a.id == "a").unwrap().name, "Local");
        assert_eq!(
            merged.iter().find(|a| a.id == "b").unwrap().prompt,
            "Remote\r\n"
        );
        latest[0].prompt = "Changed elsewhere".into();
        assert_eq!(merge(&base, &draft, &latest).unwrap_err(), vec!["a"]);
        assert_eq!(merge(&base, &draft[1..], &latest).unwrap_err(), vec!["a"]);
    }
    #[test]
    fn stored_profile_keeps_its_model() {
        let mut stored = profile("claude");
        stored.model = "claude-sonnet-4-5".into();
        let agent = agent_from_store(stored.clone());
        let projected = projection(&[agent], &[stored]);
        assert_eq!(projected[0].model, "claude-sonnet-4-5");
    }
}
