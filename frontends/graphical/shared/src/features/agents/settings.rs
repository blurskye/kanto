//! Agent roster and retained profile editor; no Bot identity store.
use super::{
    saving,
    state::{is_last_subagent, AgentsPage},
    *,
};
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::provider_catalog::state::thinking_options_for_model;
use crate::features::settings_controls::{
    catalog_model_options, parse_settings_model_value, settings_model_value,
};
use crate::primitives::controls::{Aside, Input, Section, Textarea};
use kanto_client::tasks::TaskControlConnection;
use kanto_contracts::providers::ThinkingVariant;

fn new_profile(id: String, source: Option<AgentConfig>) -> AgentConfig {
    if let Some(mut source) = source {
        source.id = id;
        source.name = format!("{} copy", source.name);
        return source;
    }
    AgentConfig {
        tools: None,
        id,
        name: "New agent".into(),
        is_main_agent: true,
        is_subagent: false,
        description: String::new(),
        icon: "agent".into(),
        provider: String::new(),
        model: String::new(),
        model_selection: None,
        default_thinking_variant: ThinkingVariant::Default,
        prompt: String::new(),
        tail: None,
    }
}
pub(super) fn add(
    mut app: Signal<AppState>,
    mut page: Signal<AgentsPage>,
    source_agent: Option<AgentConfig>,
) {
    if app.peek().configuration_pending || app.peek().configuration_edit.composing {
        return;
    }
    let source = crate::features::run_view::capture(app);
    let edit = app.peek().configuration_edit.edit.clone();
    app.write().configuration_pending = true;
    // Existing authority-owned opaque ID allocation; no client count collision.
    source.clone().spawn(async move {
        let result = match source.endpoint() {
            Ok(endpoint) => endpoint.task_operation_id().await,
            Err(e) => Err(e),
        };
        if !source.authority_current() {
            return;
        }
        app.write().configuration_pending = false;
        if !app.peek().configuration_edit.accepts(&edit) {
            return;
        }
        match result {
            Ok(id) => {
                let id = kanto_frontend_shared::presentation::agents::new_agent_id(&id);
                if app.peek().agents.items.iter().any(|a| a.id == id) {
                    return;
                }
                app.write()
                    .agents
                    .items
                    .push(new_profile(id.clone(), source_agent));
                crate::features::configuration::edited(app);
                page.with_mut(|p| {
                    p.selected_id = Some(id);
                    p.detail_open = true;
                });
            }
            Err(_) => app.write().configuration_status = "Couldn't create the agent.".into(),
        }
    });
}
#[component]
pub(crate) fn AgentsSettingsPanel(
    mut app: Signal<AppState>,
    mut page: Signal<AgentsPage>,
    #[props(default)] compact: bool,
    #[props(default = true)] active: bool,
) -> Element {
    let mut deleting = use_signal(|| Option::<String>::None);
    let mut disable_subagent = use_signal(|| Option::<String>::None);
    let mut discard = use_signal(|| false);
    let mut conflict = use_signal(|| Option::<saving::Conflict>::None);
    let mut comparing = use_signal(|| false);
    let uncertain = use_signal(|| false);
    let mut feedback: saving::SaveFeedback = use_signal(|| None);
    crate::features::back::use_back_handler(move || {
        if !active {
            return false;
        }
        if comparing() {
            comparing.set(false);
            return true;
        }
        if deleting().is_some() {
            deleting.set(None);
            return true;
        }
        if discard() {
            discard.set(false);
            return true;
        }
        page.write().back()
    });
    let selected = page
        .read()
        .selected_id
        .clone()
        .and_then(|id| app.read().agents.items.iter().find(|a| a.id == id).cloned())
        .or_else(|| app.read().agents.items.first().cloned());
    let selected_id = selected.as_ref().map(|a| a.id.clone()).unwrap_or_default();
    let show_detail = page.read().detail_open;
    let dirty = saving::dirty(&app.read());
    let pending = app.read().configuration_pending;
    let ready = active && !pending && app.read().configuration.is_some();
    let mut close = move || {
        if pending || app.read().configuration_edit.composing {
            return;
        }
        if dirty {
            discard.set(true);
        } else {
            page.write().back();
        }
    };
    rsx! {
        style { {".settings-modal-foot:has(> .agent-save-feedback) { flex-wrap: wrap; } .agent-save-feedback { flex-basis: 100%; order: -1; text-align: right; }"} }
        Div { class: "grid min-h-0 gap-4", oncompositionstart: move |_| crate::features::configuration::composition(app, true), oncompositionend: move |_| crate::features::configuration::composition(app, false),
            Div { class: "grid min-h-0",
                Div {
                    Aside { class: "min-h-0", aria_label: "Saved agent profiles",
                        Div { class: "settings-section-head",
                            h2 { "Agents" }
                            Button { class: "settings-release-action settings-primary", disabled: !ready, onclick: move |_| add(app, page, None),
                                if compact { "+ New agent" } else { crate::features::settings_controls::SettingsMenuIcon { name: "add" } "New agent" }
                            }
                        }
                        Div { class: "settings-card",
                        for agent in app.read().agents.items.iter().cloned() {
                            Button { key: "{agent.id}", class: "settings-row-button", disabled: !active,
                                onclick: { let id = agent.id.clone(); move |_| page.with_mut(|p| { p.selected_id = Some(id.clone()); p.detail_open = true; }) },
                                span { class: "settings-row-icon settings-row-avatar", if agent.icon.starts_with("data:") { crate::features::avatars::Avatar { value: agent.icon } } else { "{agent.name.chars().next().unwrap_or('?').to_uppercase()}" } }
                                span { class: "settings-row-copy", strong { "{agent.name}" }
                                    small { if agent.is_main_agent { "Chats" } if agent.is_subagent { if agent.is_main_agent { " · " } "Subagent" if !agent.model.is_empty() { " · {agent.model}" } } if !agent.is_main_agent && !agent.is_subagent { "Not in use" } }
                                }
                                span { class: "settings-row-chevron", "›" }
                            }
                        }
                        }
                        if app.read().projects.selected_id.is_some() {
                            crate::features::skills::FileAgentsSection { app, active }
                        }
                    }
                }
                crate::features::settings_controls::SettingsModal {
                    open: active && show_detail, compact, large: true,
                    title: selected.as_ref().map(|a| a.name.clone()).unwrap_or_else(|| "New agent".into()),
                    on_close: move |_| close(),
                    footer: rsx! {
                        if let Some(agent) = selected.clone() {
                            Button { class: "settings-release-action settings-danger", disabled: !ready, onclick: { let id = agent.id.clone(); move |_| deleting.set(Some(id.clone())) }, "Delete" }
                            Button { class: "settings-release-action", disabled: !ready, onclick: move |_| add(app, page, Some(agent.clone())), "Duplicate" }
                            span { class: "settings-modal-grow" }
                        }
                        if let Some(message) = feedback() { span { class: "agent-save-feedback text-xs text-kanto-danger", role: "alert", "{message}" } }
                        if dirty || pending || conflict().is_some() || uncertain() {
                            if conflict().is_some() { Button { class: "kanto-button", disabled: !active, onclick: move |_| comparing.set(true), "Compare saved profiles" } }
                            if uncertain() { Button { class: "kanto-button", disabled: !active || pending, onclick: move |_| saving::reconcile(app, conflict, uncertain), "Read saved profiles" } }
                        }
                        Button { class: "kanto-button", disabled: pending, onclick: move |_| close(), "Cancel" }
                        Button { class: "kanto-button settings-primary", disabled: !ready || !dirty || app.read().configuration_edit.composing || uncertain() || conflict().is_some(), onclick: move |_| saving::save(app, conflict, uncertain, feedback), if pending { "Saving…" } else { "Save" } }
                    },
                    // Profile inputs remain mounted across selection/compact Back
                    // so the native input and Undo owner is not reconstructed.
                    for agent in app.read().agents.items.iter().cloned() {
                        Div { key: "{agent.id}", class: if agent.id == selected_id { "grid min-h-0" } else { "hidden" }, inert: if agent.id == selected_id && active { None } else { Some("") },
                            AgentEditor { app, active: ready && agent.id == selected_id, agent, on_disable_last: move |id| disable_subagent.set(Some(id)) }
                        }
                    }
                }
            }
            if !show_detail && (dirty || pending || conflict().is_some() || uncertain()) {
            Div { class: "settings-savebar",
                if let Some(message) = feedback() { span { class: "text-xs text-kanto-danger", role: "alert", "{message}" } }
                if conflict().is_some() { Button { class: "kanto-button", disabled: !active, onclick: move |_| comparing.set(true), "Compare saved profiles" } }
                if uncertain() { Button { class: "kanto-button", disabled: !active || pending, onclick: move |_| saving::reconcile(app, conflict, uncertain), "Read saved profiles" } }
                Button { class: "kanto-button", disabled: !ready || !dirty || app.read().configuration_edit.composing || uncertain(), onclick: move |_| discard.set(true), "Discard changes" }
                Button { class: "kanto-button", disabled: !ready || !dirty || app.read().configuration_edit.composing || uncertain() || conflict().is_some(), onclick: move |_| saving::save(app, conflict, uncertain, feedback), if pending { "Saving…" } else { "Save agents" } }
            }
            }
            if feedback().is_none() && !app.read().configuration_status.is_empty() && (pending || dirty || conflict().is_some() || uncertain()) { p { class: "text-xs text-kanto-secondary", role: "status", "{app.read().configuration_status}" } }
            if active {
                crate::primitives::motion::Presented { open: disable_subagent().is_some(),
                if let Some(id) = disable_subagent() { crate::features::dialogs::NoSubagentsDialog { on_cancel: move |_| disable_subagent.set(None), on_confirm: move |_| { update_agent_subagent_role(&mut app, &id, false); disable_subagent.set(None); } } }
                }
                crate::primitives::motion::Presented { open: discard(),
                if discard() { crate::features::dialogs::ConfirmSettingsActionDialog { title: "Discard agent edits?".to_owned(), description: "Discard your agent changes?".to_owned(), action: "Discard changes".to_owned(), on_cancel: move |_| discard.set(false), on_confirm: move |_| { feedback.set(None); saving::discard(app); discard.set(false); page.write().back(); } } }
                }
                crate::primitives::motion::Presented { open: deleting().is_some(),
                if let Some(id) = deleting() { crate::features::dialogs::ConfirmSettingsActionDialog { title: "Delete agent profile?".to_owned(), description: "Removed when you save agents. Bots using it stop working until you pick another agent.".to_owned(), action: "Delete profile".to_owned(), on_cancel: move |_| deleting.set(None), on_confirm: move |_| {
                    if !app.peek().configuration_pending { app.write().agents.items.retain(|a| a.id != id); crate::features::configuration::edited(app); page.write().selected_id = None; deleting.set(None); }
                } } }
                }
                if comparing() {
                    crate::primitives::motion::Presented { open: conflict().is_some(),
                    if let Some(value) = conflict() { AgentConflictDialog { app, value, on_close: move |_| comparing.set(false), on_merged: move |_| { conflict.set(None); comparing.set(false); } } }
                    }
                }
            }
        }
    }
}
const READ_ONLY_TOOLS: &[&str] = &["glob", "grep", "file_read", "read_attachment", "web_fetch"];

#[component]
fn AgentEditor(
    mut app: Signal<AppState>,
    agent: AgentConfig,
    active: bool,
    on_disable_last: EventHandler<String>,
) -> Element {
    let mut tab = use_signal(|| "General");
    let id = agent.id.clone();
    let icon_id = id.clone();
    let name_id = id.clone();
    let main_id = id.clone();
    let sub_id = id.clone();
    let description_id = id.clone();
    let prompt_id = id.clone();
    let model_id = id.clone();
    let effort_id = id.clone();
    let tools_id = id.clone();
    let mut custom_tools = use_signal(|| false);
    let tools_mode = if agent.tools.is_none() {
        "all"
    } else if !custom_tools()
        && agent.tools.as_ref().is_some_and(|tools| {
            tools.len() == READ_ONLY_TOOLS.len()
                && READ_ONLY_TOOLS
                    .iter()
                    .all(|name| tools.iter().any(|tool| tool == name))
        })
    {
        "read"
    } else {
        "custom"
    };
    let last = is_last_subagent(&app.read().agents.items, &id);
    let selected_model = settings_model_value(&agent.provider, &agent.model);
    let mut models = catalog_model_options(&app.read());
    let available = models.iter().any(|m| m.value == selected_model);
    if !available {
        models.push(DropdownOption {
            value: selected_model.clone(),
            label: if agent.model.is_empty() {
                "No delegated model selected".into()
            } else {
                format!("{} · Unavailable (kept)", agent.model)
            },
        });
    }
    let effort_provider = if agent.is_subagent {
        agent.provider.clone()
    } else {
        app.read().effective_provider()
    };
    let effort_model = if agent.is_subagent {
        agent.model.clone()
    } else {
        app.read().effective_model()
    };
    let efforts = thinking_options_for_model(&app.read(), &effort_provider, &effort_model);
    let effort_known = efforts
        .iter()
        .any(|e| e.variant == agent.default_thinking_variant);
    let effort_options = efforts
        .iter()
        .map(|e| DropdownOption {
            value: e.variant.label().into(),
            label: e.label.into(),
        })
        .collect::<Vec<_>>();
    rsx! {
        Section { class: "min-h-0", aria_label: "Agent profile editor",
            Div { class: "settings-editor-tabs", role: "tablist", aria_label: "Agent sections",
                for name in ["General", "Model", "Instructions", "Tools"] {
                    Button { role: "tab", aria_selected: tab() == name, onclick: move |_| tab.set(name), "{name}" }
                }
            }
            fieldset { class: "grid min-w-0 gap-5 border-0 p-0", disabled: !active,
                Div { class: "grid gap-4", hidden: tab() != "General", inert: (tab() != "General").then_some(""),
                crate::features::avatars::AvatarEditor { app, value: agent.icon.clone(), disabled: !active, on_change: move |v| edit_agent(&mut app, &icon_id, |a| a.icon = v) }
                label { class: "grid gap-2 text-xs font-medium", "Name", Input { class: "kanto-field", value: agent.name.clone(), oninput: move |e: FormEvent| update_agent_name(&mut app, &name_id, e.value()) } }
                Div { class: "settings-card",
                    label { class: "settings-release-switch-row",
                        span { "Use in chats" small { "Pick it in the composer" } }
                        Input { r#type: "checkbox", role: "switch", aria_label: "Use in chats", checked: agent.is_main_agent,
                            onchange: move |e: FormEvent| update_agent_main_role(&mut app, &main_id, e.checked()) }
                    }
                    label { class: "settings-release-switch-row",
                        span { "Use as a subagent" small { "Other agents can hand it work" } }
                        Input { r#type: "checkbox", role: "switch", aria_label: "Use as a subagent", checked: agent.is_subagent,
                            onchange: move |e: FormEvent| { if last && !e.checked() { on_disable_last.call(sub_id.clone()); } else { update_agent_subagent_role(&mut app, &sub_id, e.checked()); } } }
                    }
                }
                if !agent.is_main_agent && !agent.is_subagent { p { class: "text-xs text-kanto-muted", "This agent is turned off." } }
                if agent.is_subagent {
                    label { class: "grid gap-2 text-xs font-medium", "When to use it", Textarea { class: "kanto-field", value: agent.description.clone(), oninput: move |e: FormEvent| update_agent_description(&mut app, &description_id, e.value()) } }
                }
                }
                Div { class: "grid gap-4", hidden: tab() != "Model", inert: (tab() != "Model").then_some(""),
                if agent.is_subagent {
                    label { class: "grid gap-2 text-xs font-medium", "Model", Dropdown { value: selected_model, options: models, aria_label: "Model".to_owned(), searchable: true, on_change: move |v: String| { if let Some((provider, model)) = parse_settings_model_value(&v) { edit_agent(&mut app, &model_id, |a| { a.provider = provider; a.model = model; a.model_selection = None; }); } } } }
                    details { summary { "Choose a saved pool alias" }
                        crate::features::provider_catalog::pool_picker::PoolAliasPicker { app, active,
                            selected: agent.model_selection.clone(),
                            requirements: kanto_contracts::providers::pools::CapabilityRequirements { reasoning: Some(agent.default_thinking_variant), ..Default::default() },
                            on_select: { let id = id.clone(); move |(selection, _label): (kanto_contracts::providers::pools::ModelSelection, String)| edit_agent(&mut app, &id, |a| a.model_selection = Some(selection)) }
                        }
                    }
                    if let Some(kanto_contracts::providers::pools::ModelSelection::PoolAlias { pool_id, alias_id, revision }) = &agent.model_selection {
                        p { class: "text-xs text-kanto-secondary", "Pool alias (version {revision})" }
                        small { "Pool {pool_id} / alias {alias_id}" }
                    }
                    if !available && !agent.model.is_empty() && agent.model_selection.is_none() { p { class: "text-xs text-kanto-warning", "The saved model isn't available. Choose another." } }
                    if !app.read().preferences.subagents_enabled { p { class: "text-xs text-kanto-muted", "Subagents are turned off on this machine." } }
                }
                if agent.is_main_agent { p { class: "text-xs text-kanto-muted", "Chats use the model picked in the composer." } }
                if !effort_options.is_empty() { label { class: "grid gap-2 text-xs font-medium", "Reasoning", Dropdown { value: agent.default_thinking_variant.label().to_owned(), options: effort_options, aria_label: "Reasoning".to_owned(), on_change: move |v: String| { if let Some(effort) = state::thinking_variant_from_store_strict(&v) { edit_agent(&mut app, &effort_id, |a| a.default_thinking_variant = effort); } } } } }
                if !effort_known && !effort_model.is_empty() { p { class: "text-xs text-kanto-muted", "This model doesn't support the saved reasoning level." } }
                }
                Div { class: "grid gap-4", hidden: tab() != "Instructions", inert: (tab() != "Instructions").then_some(""),
                    label { class: "grid gap-2 text-xs font-medium", "Instructions", Textarea { class: "kanto-field agent-prompt", value: agent.prompt.clone(), oninput: move |e: FormEvent| update_agent_prompt(&mut app, &prompt_id, e.value()) } }
                    crate::features::agent_context::AgentTailSettings { app, agent_id: id.clone() }
                }
                Div { hidden: tab() != "Tools", inert: (tab() != "Tools").then_some(""),
                Section { aria_label: "Tools", class: "grid gap-2",
                    Div { class: "settings-release-choice-group", role: "group", aria_label: "Tools",
                        for (mode, label) in [("all", "All tools"), ("read", "Read only"), ("custom", "Custom")] {
                            Button { aria_pressed: tools_mode == mode, class: "settings-release-action", onclick: {
                                let id = tools_id.clone();
                                move |_| {
                                    custom_tools.set(mode == "custom");
                                    edit_agent(&mut app, &id, |a| a.tools = match mode {
                                        "all" => None,
                                        "read" => Some(READ_ONLY_TOOLS.iter().map(|name| (*name).to_owned()).collect()),
                                        _ => Some(a.tools.clone().unwrap_or_else(|| kanto_frontend_shared::presentation::tool_policy::BUILTIN_TOOLS.iter().map(|name| (*name).to_owned()).collect())),
                                    });
                                }
                            }, "{label}" }
                        }
                    }
                    Div { class: "settings-card",
                        for name in kanto_frontend_shared::presentation::tool_policy::BUILTIN_TOOLS {
                            label { class: "settings-release-switch-row",
                                span { "{name}" }
                                Input { r#type: "checkbox", role: "switch", aria_label: *name, disabled: tools_mode != "custom", checked: agent.tools.as_ref().is_none_or(|tools| tools.iter().any(|tool| tool == name)), onchange: {
                                    let id = id.clone(); let name = (*name).to_owned();
                                    move |e: FormEvent| edit_agent(&mut app, &id, |agent| {
                                        if let Some(tools) = &mut agent.tools {
                                            tools.retain(|tool| tool != &name);
                                            if e.checked() { tools.push(name.clone()); }
                                        }
                                    })
                                } }
                            }
                        }
                    }
                    p { class: "text-xs text-kanto-muted", "Workers can only use tools their parent also has." }
                }
                }
            }
        }
    }
}

#[component]
pub(super) fn AgentConflictDialog(
    mut app: Signal<AppState>,
    value: saving::Conflict,
    on_close: EventHandler<()>,
    on_merged: EventHandler<()>,
) -> Element {
    let draft = saving::projection(&app.read().agents.items, &value.base);
    let merged = saving::merge(&value.base, &draft, &value.latest.agents);
    let conflict_ids = merged.as_ref().err().cloned().unwrap_or_default();
    rsx! {
        Div { class: "fixed inset-0 z-[5000] grid place-items-center bg-[var(--kanto-scrim)] p-4", onclick: move |_| on_close.call(()),
            Section { class: "kanto-dialog max-h-[85dvh] overflow-auto", role: "dialog", aria_modal: "true", aria_label: "Compare agent profiles", onclick: move |e: MouseEvent| e.stop_propagation(),
                h2 { "Compare saved profiles" }
                p { class: "text-xs text-kanto-muted", "Changes that don't overlap can be merged." }
                for id in conflict_ids.clone() {
                    h3 { class: "text-sm", "Conflicting profile: {id}" }
                    if let Some(local) = draft.iter().find(|a| a.id == id) { p { class: "text-xs", "Your name: {local.name}" } pre { class: "whitespace-pre-wrap break-words text-xs", "{local.prompt}" } }
                    if let Some(remote) = value.latest.agents.iter().find(|a| a.id == id) { p { class: "text-xs", "Saved name: {remote.name}" } pre { class: "whitespace-pre-wrap break-words text-xs", "{remote.prompt}" } }
                }
                if !conflict_ids.is_empty() { p { class: "text-xs text-kanto-warning", "Some changes overlap. Keep editing, or use the saved agents." } }
                Div { class: "mt-4 flex flex-wrap justify-end gap-2",
                    Button { class: "kanto-button", autofocus: true, onclick: move |_| on_close.call(()), "Keep editing" }
                    Button { class: "kanto-button", disabled: app.read().configuration_pending || app.read().configuration_edit.composing, onclick: {
                        let latest = value.latest.clone(); move |_| { app.with_mut(|s| { s.agents.items = latest.agents.clone().into_iter().map(state::agent_from_store).collect(); s.configuration = Some(latest.clone()); s.configuration_edit.edited(); }); on_merged.call(()); }
                    }, "Use saved agents" }
                    Button { class: "kanto-button", disabled: merged.is_err() || app.read().configuration_edit.composing, onclick: move |_| {
                        if let Ok(agents) = &merged { app.with_mut(|s| { s.configuration = Some(value.latest.clone()); s.agents.items = agents.clone().into_iter().map(state::agent_from_store).collect(); s.configuration_edit.edited(); s.configuration_status = "Changes merged. Save agents to apply.".into(); }); on_merged.call(()); }
                    }, "Merge non-overlapping changes" }
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_keeps_disabled_roles_tail_exact_pin_and_bytes_but_changes_identity() {
        let mut agent = new_profile("old".into(), None);
        agent.is_main_agent = false;
        agent.model = "unavailable/exact".into();
        agent.prompt = "日本語\r\n👩‍💻\n\n".into();
        let copy = new_profile("new".into(), Some(agent.clone()));
        assert_eq!(copy.id, "new");
        assert_eq!(copy.prompt, agent.prompt);
        assert_eq!(copy.model, agent.model);
        assert!(!copy.is_main_agent && !copy.is_subagent);
    }
    #[test]
    fn model_warnings_only_show_for_a_saved_model() {
        fn scene(model: String) -> Element {
            let app = use_signal(AppState::default);
            let mut agent = new_profile("worker".into(), None);
            agent.is_subagent = true;
            agent.provider = if model.is_empty() {
                String::new()
            } else {
                "gone".into()
            };
            agent.model = model;
            agent.default_thinking_variant = ThinkingVariant::High;
            rsx! { AgentEditor { app, agent, active: true, on_disable_last: move |_| {} } }
        }
        let render = |model: &str| {
            let mut dom = VirtualDom::new_with_props(scene, model.to_owned());
            dom.rebuild_in_place();
            dioxus::ssr::render(&dom)
        };
        let unset = render("");
        assert!(unset.contains("No delegated model selected"), "{unset}");
        assert!(!unset.contains("The saved model isn"), "{unset}");
        assert!(!unset.contains("saved reasoning level"), "{unset}");
        let missing = render("retired-model");
        assert!(missing.contains("The saved model isn"), "{missing}");
        assert!(missing.contains("saved reasoning level"), "{missing}");
    }
    #[test]
    fn compact_back_preserves_selection_and_only_closes_detail() {
        let mut page = AgentsPage {
            selected_id: Some("stable".into()),
            detail_open: true,
        };
        assert!(page.back());
        assert_eq!(page.selected_id.as_deref(), Some("stable"));
        assert!(!page.back());
    }
}
