//! Saved agent profiles; routed editor and legitimate composer dialog share one owner.
mod desktop;
#[cfg(test)]
mod desktop_tests;
#[cfg(test)]
mod preservation_tests;
mod saving;
mod settings;
pub(crate) mod state;
use crate::features::agents::state::AgentConfig;
use crate::features::provider_catalog::state::ProviderAccountStatus;
use crate::models::AppState;
use crate::primitives::controls::{Button, Div};
pub(crate) use desktop::DesktopAgentsPage;
use dioxus::prelude::*;
pub(crate) use settings::AgentsSettingsPanel;

impl AppState {
    pub(crate) fn active_agent(&self) -> Option<&AgentConfig> {
        let id = self.effective_agent_id();
        self.agents.items.iter().find(|agent| agent.id == id)
    }
    /// The agent a send uses now. A blank choice means no pick, so it follows the
    /// current roster's default main agent, the same rule the backend applies.
    pub(crate) fn effective_agent_id(&self) -> String {
        if !self.runtime.selected_agent_id.is_empty() {
            return self.runtime.selected_agent_id.clone();
        }
        kanto_contracts::configuration::default_main_agent_id(
            self.agents
                .items
                .iter()
                .map(|agent| (agent.id.as_str(), agent.is_main_agent)),
        )
        .unwrap_or_default()
        .to_owned()
    }
    /// The agent's display name, or the id itself when no agent has that id.
    pub(crate) fn agent_name(&self, id: &str) -> String {
        self.agents
            .items
            .iter()
            .find(|agent| agent.id == id)
            .map_or_else(|| id.to_owned(), |agent| agent.name.clone())
    }
    pub(crate) fn select_agent_runtime(&mut self, agent: AgentConfig) {
        let ready = self.auth.accounts.iter().any(|account| {
            account.provider_id == agent.provider && account.status == ProviderAccountStatus::Ready
        });
        self.runtime.selection_epoch = Default::default();
        self.runtime.selected_agent_id = agent.id;
        if !agent.is_main_agent && agent.is_subagent {
            self.runtime.model_selection = agent.model_selection.clone();
            self.runtime.pool_label = agent
                .model_selection
                .as_ref()
                .map(|_| "Saved delegated pool alias".into());
        }
        if !agent.is_main_agent && agent.is_subagent && ready && !agent.model.trim().is_empty() {
            self.runtime.provider = agent.provider;
            self.runtime.selected_model = agent.model;
            self.runtime.model_override = None;
        }
        self.runtime.selected_thinking_variant = agent.default_thinking_variant;
        self.runtime.thinking_override = None;
    }
    pub(crate) fn sync_runtime_from_updated_agent(&mut self, agent: &AgentConfig) {
        if self.effective_agent_id() != agent.id {
            return;
        }
        self.runtime.selection_epoch = Default::default();
        if !agent.is_main_agent && agent.is_subagent {
            self.runtime.model_selection = agent.model_selection.clone();
            self.runtime.pool_label = agent
                .model_selection
                .as_ref()
                .map(|_| "Saved delegated pool alias".into());
            self.runtime.provider = agent.provider.clone();
            self.runtime.selected_model = agent.model.clone();
            self.runtime.model_override = None;
        }
        self.runtime.selected_thinking_variant = agent.default_thinking_variant;
        self.runtime.thinking_override = None;
    }
}
#[component]
pub(crate) fn AgentRoleLabel(main: bool, enabled: bool) -> Element {
    rsx! {
        span { aria_hidden: "true", if enabled { "✓" } else { "−" } }
        span { class: "grid min-w-0 flex-1 gap-1", strong { class: "text-sm font-medium", "{kanto_frontend_shared::presentation::agents::agent_role_label(main)}" } }
    }
}
#[component]
pub(crate) fn AgentsModal(app: Signal<AppState>, on_close: EventHandler<()>) -> Element {
    let page = use_signal(state::AgentsPage::default);
    rsx! {
        Div { class: "agents-modal kanto-dialog flex h-[min(680px,calc(var(--kanto-viewport-height,_100dvh)-24px))] flex-col", role: "dialog", aria_modal: "true", aria_label: "Agent profiles", onclick: move |e: MouseEvent| e.stop_propagation(),
            crate::features::settings_controls::SettingsBackButton { label: "Close agent profiles", title: Some("Agents"), on_back: on_close }
            Div { class: "min-h-0 flex-1 overflow-auto", AgentsSettingsPanel { app, page, compact: false } }
        }
    }
}
#[component]
pub(crate) fn AgentListButton(
    id: String,
    title: String,
    #[props(default = "agent".into())] icon: String,
    is_main_agent: bool,
    is_subagent: bool,
    active: bool,
    onclick: EventHandler<String>,
) -> Element {
    rsx! { Button { class: if active { "flex min-h-11 w-full items-center gap-3 rounded-lg border-0 bg-kanto-selected px-3 text-left text-kanto-primary" } else { "flex min-h-11 w-full items-center gap-3 rounded-lg border-0 bg-transparent px-3 text-left text-kanto-secondary hover:bg-kanto-hover" }, aria_pressed: active, onclick: move |_| onclick.call(id.clone()),
        span { class: "grid size-7 shrink-0 place-items-center", super::avatars::Avatar { value: icon } }
        span { class: "min-w-0 flex-1 break-words text-xs font-medium", "{title}" }
        if !is_main_agent && !is_subagent { span { class: "text-xs text-kanto-muted", "Disabled" } }
    } }
}
fn edit_agent(app: &mut Signal<AppState>, id: &str, update: impl FnOnce(&mut AgentConfig)) {
    if app.peek().configuration_pending {
        return;
    }
    app.with_mut(|state| {
        if let Some(agent) = state.agents.items.iter_mut().find(|agent| agent.id == id) {
            let previous = agent.clone();
            update(agent);
            if *agent != previous {
                state.configuration_edit.edited();
                state.configuration_status = "Unsaved agent changes".into();
            }
        }
    });
}
pub(crate) fn update_agent_name(app: &mut Signal<AppState>, id: &str, value: String) {
    edit_agent(app, id, |a| a.name = value);
}
pub(crate) fn update_agent_main_role(app: &mut Signal<AppState>, id: &str, value: bool) {
    edit_agent(app, id, |a| a.is_main_agent = value);
}
pub(crate) fn update_agent_subagent_role(app: &mut Signal<AppState>, id: &str, value: bool) {
    edit_agent(app, id, |a| a.is_subagent = value);
}
pub(crate) fn update_agent_description(app: &mut Signal<AppState>, id: &str, value: String) {
    edit_agent(app, id, |a| a.description = value);
}
pub(crate) fn update_agent_provider(app: &mut Signal<AppState>, id: &str, value: String) {
    edit_agent(app, id, |a| {
        a.provider = value;
        a.model_selection = None;
    });
}
pub(crate) fn update_agent_model(app: &mut Signal<AppState>, id: &str, value: String) {
    edit_agent(app, id, |a| {
        a.model = value;
        a.model_selection = None;
    });
}
pub(crate) fn update_agent_prompt(app: &mut Signal<AppState>, id: &str, value: String) {
    edit_agent(app, id, |a| a.prompt = value);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn main_agent_keeps_exact_chat_pin_and_disabled_profiles_are_not_enabled() {
        let mut state = AppState::default();
        state.runtime.provider = "chat-provider".into();
        state.runtime.selected_model = "chat-model".into();
        let agent = AgentConfig {
            tools: None,
            id: "main".into(),
            name: "Main".into(),
            is_main_agent: true,
            is_subagent: false,
            description: String::new(),
            icon: "agent".into(),
            provider: "agent-provider".into(),
            model: "agent-model".into(),
            model_selection: None,
            default_thinking_variant: Default::default(),
            prompt: String::new(),
            tail: None,
        };
        state.agents.items.push(agent.clone());
        state.select_agent_runtime(agent);
        assert_eq!(state.effective_provider(), "chat-provider");
        assert_eq!(state.effective_model(), "chat-model");
        assert_eq!(state.active_agent().unwrap().id, "main");
    }

    fn stored_main_agent(id: &str, name: &str) -> kanto_contracts::configuration::StoredAgent {
        kanto_contracts::configuration::StoredAgent {
            tools: None,
            id: id.into(),
            name: name.into(),
            is_main_agent: true,
            is_subagent: false,
            description: String::new(),
            icon: "agent".into(),
            provider: String::new(),
            model: String::new(),
            default_thinking_variant: "Default".into(),
            prompt: String::new(),
            tail: None,
            model_selection: None,
        }
    }

    #[test]
    fn a_machine_without_a_saved_runtime_starts_on_the_default_main_agent() {
        let bootstrap = crate::features::bootstrap::AppBootstrap {
            configuration: Some(kanto_contracts::configuration::Configuration {
                agents: vec![
                    stored_main_agent("writer", "Writer"),
                    stored_main_agent("coding", "Sisyphus"),
                ],
                ..Default::default()
            }),
            ..Default::default()
        };
        let state = bootstrap.into_app_state();
        assert_eq!(state.effective_agent_id(), "coding");
        assert_eq!(
            state.active_agent().map(|agent| agent.name.as_str()),
            Some("Sisyphus")
        );
    }

    #[test]
    fn a_chat_saved_without_an_agent_shows_the_default_main_agent() {
        let mut state = AppState::default();
        state.agents.items = vec![
            state::agent_from_store(stored_main_agent("writer", "Writer")),
            state::agent_from_store(stored_main_agent("coding", "Sisyphus")),
        ];
        // A chat whose first run named no agent stores a blank agent id.
        state.apply_runtime_selection(
            &kanto_contracts::conversations::sessions::DefaultRuntimeSelection {
                model_selection: None,
                agent_id: String::new(),
                provider_id: "provider".into(),
                model_id: "model".into(),
                thinking_variant: kanto_contracts::providers::ThinkingVariant::Default,
            },
        );
        assert_eq!(
            state.active_agent().map(|agent| agent.name.as_str()),
            Some("Sisyphus")
        );
    }

    #[test]
    fn a_blank_choice_follows_a_main_agent_added_after_startup() {
        let mut state = AppState::default();
        assert!(state.active_agent().is_none(), "no roster, no agent");
        let writer = state::agent_from_store(stored_main_agent("writer", "Writer"));
        state.agents.items.push(writer);
        assert_eq!(
            state.active_agent().map(|agent| agent.name.as_str()),
            Some("Writer")
        );
    }

    #[test]
    fn a_blank_choice_follows_the_roster_after_the_default_is_removed() {
        let mut state = AppState::default();
        state.agents.items = vec![
            state::agent_from_store(stored_main_agent("coding", "Sisyphus")),
            state::agent_from_store(stored_main_agent("writer", "Writer")),
        ];
        // A chat saved without an agent stores nothing: the roster decides at send time.
        state.apply_runtime_selection(
            &kanto_contracts::conversations::sessions::DefaultRuntimeSelection {
                model_selection: None,
                agent_id: String::new(),
                provider_id: "provider".into(),
                model_id: "model".into(),
                thinking_variant: kanto_contracts::providers::ThinkingVariant::Default,
            },
        );
        assert_eq!(state.runtime.selected_agent_id, "");
        state.agents.items.retain(|agent| agent.id != "coding");
        assert_eq!(state.effective_agent_id(), "writer");
        assert_eq!(
            state.active_agent().map(|agent| agent.name.as_str()),
            Some("Writer")
        );
    }
}
