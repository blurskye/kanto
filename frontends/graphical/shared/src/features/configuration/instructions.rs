//! Explicit relocation of the old machine-wide prompt into one agent profile.
//! The preview and source removal travel in the same revisioned configuration save.
use crate::models::AppState;
use crate::primitives::controls::{Button, Div, Section, Textarea};
use dioxus::prelude::*;
use kanto_contracts::configuration::Configuration;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct InstructionMove {
    revision: i64,
    pub(super) agent_id: String,
    source: String,
    previous_prompt: String,
    pub(super) prompt: String,
}

impl InstructionMove {
    pub(super) fn prepare(configuration: &Configuration, agent_id: &str) -> Option<Self> {
        let source = configuration.preferences.custom_instructions.clone();
        if configuration.revision <= 0 || source.trim().is_empty() {
            return None;
        }
        let agent = configuration
            .agents
            .iter()
            .find(|agent| agent.id == agent_id)?;
        let prompt = match (source.trim(), agent.prompt.trim()) {
            (source, "") => source.to_owned(),
            (source, target) if source == target => agent.prompt.clone(),
            (source, target) => format!("{source}\n\n{target}"),
        };
        Some(Self {
            revision: configuration.revision,
            agent_id: agent.id.clone(),
            source,
            previous_prompt: agent.prompt.clone(),
            prompt,
        })
    }

    pub(super) fn apply(&self, configuration: &mut Configuration) -> bool {
        if configuration.revision != self.revision
            || configuration.preferences.custom_instructions != self.source
        {
            return false;
        }
        let Some(agent) = configuration
            .agents
            .iter_mut()
            .find(|agent| agent.id == self.agent_id)
        else {
            return false;
        };
        if agent.prompt != self.previous_prompt {
            return false;
        }
        agent.prompt = self.prompt.clone();
        configuration.preferences.custom_instructions.clear();
        true
    }

    pub(super) fn matches_draft(&self, app: &AppState) -> bool {
        app.preferences.custom_instructions == self.source
            && app
                .agents
                .items
                .iter()
                .any(|agent| agent.id == self.agent_id && agent.prompt == self.previous_prompt)
    }

    pub(super) fn accept(&self, app: &mut AppState) {
        app.preferences.custom_instructions.clear();
        if let Some(agent) = app
            .agents
            .items
            .iter_mut()
            .find(|agent| agent.id == self.agent_id)
        {
            agent.prompt = self.prompt.clone();
        }
    }
}

/// A saved prompt stays active until the owner reviews and confirms its new scope.
#[component]
pub(crate) fn InstructionMigration(app: Signal<AppState>) -> Element {
    let mut target = use_signal(String::new);
    let mut preview = use_signal(|| Option::<(InstructionMove, super::super::draft::Edit)>::None);
    let snapshot = app.read();
    let Some(configuration) = snapshot.configuration.as_ref() else {
        return rsx! {};
    };
    if configuration
        .preferences
        .custom_instructions
        .trim()
        .is_empty()
    {
        return rsx! {};
    }
    let pending = snapshot.configuration_pending || snapshot.configuration_edit.composing;
    let candidate = InstructionMove::prepare(configuration, &target());
    let candidate = candidate.filter(|candidate| candidate.matches_draft(&snapshot));
    let reviewed = preview();
    let current = reviewed.as_ref().is_some_and(|(reviewed, edit)| {
        candidate.as_ref() == Some(reviewed) && snapshot.configuration_edit.accepts(edit)
    });
    rsx! {
        Section { class: "mt-5 grid gap-3 border-t border-kanto-border pt-4", aria_label: "Move shared instructions",
            h2 { class: "m-0 text-sm font-medium", "Review existing shared instructions" }
            p { class: "m-0 text-xs text-kanto-muted", "These instructions apply to every agent on this machine. Move them to one agent to limit them." }
            label { class: "grid gap-2 text-xs", "Existing shared instructions",
                Textarea { class: "kanto-field", readonly: true, value: configuration.preferences.custom_instructions.clone() }
            }
            label { class: "grid gap-2 text-xs", "Move to agent",
                select { class: "kanto-field", value: target(), disabled: pending,
                    onchange: move |event: FormEvent| { target.set(event.value()); preview.set(None); },
                    option { value: "", "Choose an agent" }
                    for agent in configuration.agents.iter() {
                        option { key: "{agent.id}", value: "{agent.id}", "{agent.name}" }
                    }
                }
            }
            if !target().is_empty() && candidate.is_none() {
                p { class: "text-xs text-kanto-muted", role: "status", "Save or reload this agent's instruction edits before preparing a move." }
            }
            Button { r#type: "button", class: "min-h-11 rounded-md border border-kanto-border px-3 text-xs", disabled: pending || candidate.is_none(),
                onclick: move |_| {
                    let state = app.peek();
                    preview.set(state.configuration.as_ref()
                        .and_then(|configuration| InstructionMove::prepare(configuration, &target()))
                        .filter(|proposal| proposal.matches_draft(&state))
                        .map(|proposal| (proposal, state.configuration_edit.edit.clone())));
                },
                "Preview move"
            }
            if let Some((proposal, edit)) = reviewed {
                Div { class: "grid gap-3",
                    label { class: "grid gap-2 text-xs", "Agent instructions after move",
                        Textarea { class: "kanto-field", readonly: true, value: proposal.prompt.clone() }
                    }
                    p { class: "m-0 text-xs text-kanto-muted", "Saves this preview and removes the shared copy." }
                    if !current { p { role: "status", class: "text-xs text-kanto-muted", "Settings changed. Preview the move again before confirming." } }
                    Button { r#type: "button", class: "min-h-11 rounded-md border border-kanto-border px-3 text-xs", disabled: pending || !current,
                        onclick: move |_| {
                            let receipt = super::submit(app, super::Change::MoveInstructions(proposal.clone(), edit.clone()));
                            spawn(async move { let _ = receipt.await; });
                        },
                        if pending { "Saving…" } else { "Confirm move to agent" }
                    }
                }
            }
            span { role: "status", class: "text-xs text-kanto-secondary", "{snapshot.configuration_status}" }
        }
    }
}

#[cfg(test)]
mod tests;
