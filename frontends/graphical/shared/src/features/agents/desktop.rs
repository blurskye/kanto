//! Wide Agents page: the roster as rows, each agent opened as its own page
//! (`settings/agents/<id>`) with General, Model, Instructions and Tools tabs.
//! Edits go into the roster draft and publish through the same save as the
//! phone editor.
use super::{
    saving,
    state::{is_last_subagent, AgentsPage},
    *,
};
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::provider_catalog::state::thinking_options_for_model;
use crate::features::settings::kit::{
    use_detail, DetailPage, SkCard, SkIcon, SkPage, SkRow, SkSection, SkSeg, SkSwitch,
};
use crate::features::settings_controls::{
    catalog_model_options, parse_settings_model_value, settings_model_value,
};
use crate::primitives::controls::{Input, Textarea};
use kanto_contracts::configuration::TailFile;

const TABS: [&str; 4] = ["General", "Model", "Instructions", "Tools"];
const TOOL_MODES: [&str; 3] = ["All tools", "Read only", "Custom"];
/// The mock's tool switches, each standing for the built-in tools it covers.
/// Tools outside these groups keep whatever the profile already has.
pub(super) const TOOL_GROUPS: &[(&str, &[&str])] = &[
    (
        "Read files",
        &["glob", "grep", "file_read", "read_attachment"],
    ),
    ("Edit files", &["file_patch"]),
    (
        "Run commands",
        &["command_run", "command_output", "command_stop"],
    ),
    ("Search the web", &["web_fetch"]),
    (
        "Start subagents",
        &[
            "subagent_start",
            "subagent_list",
            "subagent_stop",
            "subagent_message",
        ],
    ),
];

/// The settings page wrapper: reads the open agent from the route.
#[component]
pub(crate) fn DesktopAgentsPage(
    app: Signal<AppState>,
    mut page: Signal<AgentsPage>,
    #[props(default = true)] active: bool,
) -> Element {
    let detail = use_detail();
    // Add and Duplicate allocate an id first, then open the new profile.
    use_effect(move || {
        let opened = {
            let p = page.read();
            p.detail_open.then(|| p.selected_id.clone()).flatten()
        };
        if let Some(id) = opened {
            page.write().detail_open = false;
            detail.open(id);
        }
    });
    rsx! {
        style { dangerous_inner_html: include_str!("../../../assets/settings-ai-agents.css") }
        AgentsView { app, page, active, item: detail.item(),
            on_open: move |id: String| detail.open(id),
            on_close: move |_| detail.close(),
        }
    }
}

/// The list, or one agent's page when `item` names it.
#[component]
pub(super) fn AgentsView(
    mut app: Signal<AppState>,
    page: Signal<AgentsPage>,
    active: bool,
    item: Option<String>,
    on_open: EventHandler<String>,
    on_close: EventHandler<()>,
) -> Element {
    let mut deleting = use_signal(|| Option::<String>::None);
    let mut disable_subagent = use_signal(|| Option::<String>::None);
    let mut discard = use_signal(|| false);
    let mut conflict = use_signal(|| Option::<saving::Conflict>::None);
    let mut comparing = use_signal(|| false);
    let uncertain = use_signal(|| false);
    let mut feedback: saving::SaveFeedback = use_signal(|| None);
    let dirty = saving::dirty(&app.read());
    let pending = app.read().configuration_pending;
    let loaded = app.read().configuration.is_some();
    let ready = active && !pending && loaded;
    let composing = app.read().configuration_edit.composing;
    let open = item.as_ref().and_then(|id| {
        app.read()
            .agents
            .items
            .iter()
            .find(|a| &a.id == id)
            .cloned()
    });
    rsx! {
        div { class: "sk-agents",
            oncompositionstart: move |_| crate::features::configuration::composition(app, true),
            oncompositionend: move |_| crate::features::configuration::composition(app, false),
            if let Some(id) = item.clone() {
                if let Some(agent) = open {
                    AgentDetail { key: "{agent.id}", app, agent, ready, dirty, pending, composing, conflict, uncertain, feedback,
                        on_close,
                        on_delete: move |id| deleting.set(Some(id)),
                        on_discard: move |_| discard.set(true),
                        on_compare: move |_| comparing.set(true),
                        on_duplicate: move |agent: AgentConfig| settings::add(app, page, Some(agent)),
                        on_disable_last: move |id| disable_subagent.set(Some(id)),
                    }
                } else {
                    DetailPage { title: id,
                        if loaded { p { class: "sk-note", role: "status", "This agent no longer exists." } }
                    }
                }
            } else {
                AgentList { app, ready, loaded, on_open, on_add: move |_| settings::add(app, page, None) }
                if dirty || conflict().is_some() || uncertain() {
                    SkCard {
                        SkRow { title: "Unsaved agent changes", meta: app.read().configuration_status.clone(),
                            end: rsx! {
                                if let Some(message) = feedback() { span { class: "sk-alert", role: "alert", "{message}" } }
                                if conflict().is_some() { Button { r#type: "button", class: "sk-btn", disabled: !active, onclick: move |_| comparing.set(true), "Compare saved profiles" } }
                                if uncertain() { Button { r#type: "button", class: "sk-btn", disabled: !active || pending, onclick: move |_| saving::reconcile(app, conflict, uncertain), "Read saved profiles" } }
                                Button { r#type: "button", class: "sk-btn", disabled: !ready || !dirty || composing || uncertain(), onclick: move |_| discard.set(true), "Discard" }
                                Button { r#type: "button", class: "sk-btn", disabled: !ready || !dirty || composing || uncertain() || conflict().is_some(), onclick: move |_| saving::save(app, conflict, uncertain, feedback), if pending { "Saving…" } else { "Save" } }
                            }
                        }
                    }
                }
            }
            if active {
                crate::primitives::motion::Presented { open: disable_subagent().is_some(),
                    if let Some(id) = disable_subagent() {
                        crate::features::dialogs::ConfirmSettingsActionDialog {
                            title: "Turn off the last subagent?".to_owned(),
                            description: "Agents won't be able to delegate work.".to_owned(),
                            action: "Turn off".to_owned(),
                            on_cancel: move |_| disable_subagent.set(None),
                            on_confirm: move |_| { update_agent_subagent_role(&mut app, &id, false); disable_subagent.set(None); },
                        }
                    }
                }
                crate::primitives::motion::Presented { open: discard(),
                    if discard() {
                        crate::features::dialogs::ConfirmSettingsActionDialog {
                            title: "Discard your changes?".to_owned(), description: String::new(), action: "Discard".to_owned(),
                            on_cancel: move |_| discard.set(false),
                            on_confirm: move |_| { feedback.set(None); saving::discard(app); discard.set(false); on_close.call(()); },
                        }
                    }
                }
                crate::primitives::motion::Presented { open: deleting().is_some(),
                    if let Some(id) = deleting() {
                        crate::features::dialogs::ConfirmSettingsActionDialog {
                            title: format!("Delete {}?", app.read().agent_name(&id)), description: String::new(), action: "Delete".to_owned(),
                            on_cancel: move |_| deleting.set(None),
                            on_confirm: move |_| {
                                if app.peek().configuration_pending { return; }
                                app.write().agents.items.retain(|a| a.id != id);
                                crate::features::configuration::edited(app);
                                saving::save(app, conflict, uncertain, feedback);
                                deleting.set(None);
                                on_close.call(());
                            },
                        }
                    }
                }
                if comparing() {
                    crate::primitives::motion::Presented { open: conflict().is_some(),
                        if let Some(value) = conflict() {
                            settings::AgentConflictDialog { app, value, on_close: move |_| comparing.set(false), on_merged: move |_| { conflict.set(None); comparing.set(false); } }
                        }
                    }
                }
            }
        }
    }
}

/// "Default" for the roster's default chat agent, else its roles and model.
pub(super) fn row_meta(state: &AppState, agent: &AgentConfig, default_id: &str) -> String {
    let model = || {
        if agent.model_selection.is_some() {
            return "Pool".to_owned();
        }
        state
            .model_catalogs()
            .get(&agent.provider)
            .and_then(|models| models.iter().find(|m| m.id == agent.model))
            .map_or_else(|| agent.model.clone(), |m| m.label.clone())
    };
    if agent.id == default_id {
        return if agent.is_subagent {
            "Default · Subagent".into()
        } else {
            "Default".into()
        };
    }
    let mut parts = Vec::new();
    if agent.is_main_agent {
        parts.push("Chats".to_owned());
    }
    if agent.is_subagent {
        parts.push("Subagent".to_owned());
        let model = model();
        if !model.is_empty() {
            parts.push(model);
        }
    }
    if parts.is_empty() {
        "Not in use".into()
    } else {
        parts.join(" · ")
    }
}

/// A chip only when an enabled subagent lacks a usable model.
pub(super) fn row_problem(
    state: &AppState,
    agent: &AgentConfig,
) -> Option<(&'static str, &'static str)> {
    if !agent.is_main_agent && !agent.is_subagent {
        return None;
    }
    if !agent.is_subagent || agent.model_selection.is_some() {
        return None;
    }
    if agent.model.is_empty() {
        return Some(("sk-chip warn", "Needs a model"));
    }
    let known = state
        .model_catalogs()
        .get(&agent.provider)
        .is_some_and(|models| models.iter().any(|m| m.id == agent.model));
    (!known).then_some(("sk-chip warn", "Model unavailable"))
}

fn initial(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".into())
}

#[component]
fn AgentList(
    app: Signal<AppState>,
    ready: bool,
    loaded: bool,
    on_open: EventHandler<String>,
    on_add: EventHandler<()>,
) -> Element {
    let state = app.read();
    let default_id = kanto_contracts::configuration::default_main_agent_id(
        state
            .agents
            .items
            .iter()
            .map(|agent| (agent.id.as_str(), agent.is_main_agent)),
    )
    .unwrap_or_default()
    .to_owned();
    let rows = state
        .agents
        .items
        .iter()
        .map(|agent| {
            (
                agent.clone(),
                row_meta(&state, agent, &default_id),
                row_problem(&state, agent),
            )
        })
        .collect::<Vec<_>>();
    let project = state.projects.selected_id.is_some();
    drop(state);
    rsx! {
        SkPage { label: "Agents",
            if !loaded { p { class: "sk-note", role: "status", "Loading…" } }
            SkSection { title: "Agents",
                actions: rsx! { Button { r#type: "button", class: "sk-btn", disabled: !ready, onclick: move |_| on_add.call(()), SkIcon { name: "plus" } "Add agent" } },
                SkCard {
                    for (agent, meta, problem) in rows {
                        SkRow { key: "{agent.id}", title: agent.name.clone(), meta,
                            leading: rsx! {
                                span { class: "sk-avatar",
                                    if kanto_contracts::avatars::raster(&agent.icon) { img { src: agent.icon.clone(), alt: "", draggable: "false" } }
                                    else { "{initial(&agent.name)}" }
                                }
                            },
                            onclick: { let id = agent.id.clone(); move |_| on_open.call(id.clone()) },
                            end: problem.map(|(class, label)| rsx! {
                                span { class, "{label}" }
                                span { class: "sk-chevron", SkIcon { name: "right", size: 15 } }
                            }),
                        }
                    }
                    if loaded && app.read().agents.items.is_empty() { div { class: "sk-empty", "No agents" } }
                }
            }
            if project {
                crate::features::skills::FileAgentsSection { app, active: ready }
            }
        }
    }
}

const READ_ONLY_TOOLS: &[&str] = &["glob", "grep", "file_read", "read_attachment", "web_fetch"];

#[component]
fn AgentDetail(
    mut app: Signal<AppState>,
    agent: AgentConfig,
    ready: bool,
    dirty: bool,
    pending: bool,
    composing: bool,
    conflict: Signal<Option<saving::Conflict>>,
    uncertain: Signal<bool>,
    feedback: saving::SaveFeedback,
    on_close: EventHandler<()>,
    on_delete: EventHandler<String>,
    on_discard: EventHandler<()>,
    on_compare: EventHandler<()>,
    on_duplicate: EventHandler<AgentConfig>,
    on_disable_last: EventHandler<String>,
) -> Element {
    let mut tab = use_signal(|| 0usize);
    let mut custom_tools = use_signal(|| false);
    let mut avatar_busy = use_signal(|| false);
    // Save closes the page once the roster is saved with nothing left over.
    let mut closing = use_signal(|| false);
    use_effect(move || {
        if !closing() {
            return;
        }
        let (busy, left) = {
            let s = app.read();
            (s.configuration_pending, saving::dirty(&s))
        };
        if busy {
            return;
        }
        closing.set(false);
        if !left && conflict.read().is_none() && !uncertain() {
            on_close.call(());
        }
    });
    let id = agent.id.clone();
    let tools_mode = if agent.tools.is_none() {
        0
    } else if !custom_tools()
        && agent.tools.as_ref().is_some_and(|tools| {
            tools.len() == READ_ONLY_TOOLS.len()
                && READ_ONLY_TOOLS
                    .iter()
                    .all(|name| tools.iter().any(|tool| tool == name))
        })
    {
        1
    } else {
        2
    };
    let last = is_last_subagent(&app.read().agents.items, &id);
    let selected_model = settings_model_value(&agent.provider, &agent.model);
    let mut models = catalog_model_options(&app.read());
    let available = models.iter().any(|m| m.value == selected_model);
    if !available {
        models.push(DropdownOption {
            value: selected_model.clone(),
            label: if agent.model.is_empty() {
                "Choose a model".into()
            } else {
                format!("{} · Unavailable", agent.model)
            },
        });
    }
    let (effort_provider, effort_model) = if agent.is_subagent {
        (agent.provider.clone(), agent.model.clone())
    } else {
        (
            app.read().effective_provider(),
            app.read().effective_model(),
        )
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
    let effort_label = agent.default_thinking_variant.label();
    let subagents_off = !app.read().preferences.subagents_enabled;
    let tail = agent.tail.clone();
    let title = agent.name.clone();
    let can_save =
        ready && dirty && !composing && !avatar_busy() && !uncertain() && conflict().is_none();
    let footer = {
        let delete_id = id.clone();
        let copy = agent.clone();
        rsx! {
            Button { r#type: "button", class: "sk-btn danger", disabled: !ready, onclick: move |_| on_delete.call(delete_id.clone()), "Delete" }
            span { class: "grow" }
            if let Some(message) = feedback() { span { class: "sk-alert", role: "alert", "{message}" } }
            if conflict().is_some() { Button { r#type: "button", class: "sk-btn", onclick: move |_| on_compare.call(()), "Compare saved profiles" } }
            if uncertain() { Button { r#type: "button", class: "sk-btn", disabled: pending, onclick: move |_| saving::reconcile(app, conflict, uncertain), "Read saved profiles" } }
            Button { r#type: "button", class: "sk-btn", disabled: !ready, onclick: move |_| on_duplicate.call(copy.clone()), "Duplicate" }
            Button { r#type: "button", class: "sk-btn", disabled: pending || composing, onclick: move |_| if dirty { on_discard.call(()) } else { on_close.call(()) }, "Cancel" }
            Button { r#type: "button", class: "sk-btn primary", disabled: !can_save,
                onclick: move |_| { closing.set(true); saving::save(app, conflict, uncertain, feedback); },
                if pending { "Saving…" } else { "Save" }
            }
        }
    };
    rsx! {
        DetailPage { title, footer,
            div { class: "sk-tabs", role: "tablist", aria_label: "Agent sections",
                for (index, name) in TABS.into_iter().enumerate() {
                    Button { key: "{name}", r#type: "button", role: "tab", class: if tab() == index { "on" } else { "" },
                        aria_selected: (tab() == index).to_string(), onclick: move |_| tab.set(index), "{name}" }
                }
            }
            fieldset { class: "sk-form sk-fieldset", disabled: !ready,
                if tab() == 0 {
                    crate::features::avatars::AvatarEditor { app, value: agent.icon.clone(), fallback: initial(&agent.name), disabled: !ready,
                        on_busy: move |busy| avatar_busy.set(busy),
                        on_change: { let id = id.clone(); move |v| edit_agent(&mut app, &id, |a| a.icon = v) } }
                    label { class: "sk-field", span { "Name" }
                        Input { class: "sk-input", value: agent.name.clone(), oninput: { let id = id.clone(); move |e: FormEvent| update_agent_name(&mut app, &id, e.value()) } }
                    }
                    div { class: "sk-inline", span { "Use in chats" }
                        SkSwitch { label: "Use in chats", value: agent.is_main_agent, on_change: { let id = id.clone(); move |on| update_agent_main_role(&mut app, &id, on) } }
                    }
                    div { class: "sk-inline", span { "Use as a subagent" }
                        SkSwitch { label: "Use as a subagent", value: agent.is_subagent, on_change: { let id = id.clone(); move |on: bool| if last && !on { on_disable_last.call(id.clone()) } else { update_agent_subagent_role(&mut app, &id, on) } } }
                    }
                    if agent.is_subagent {
                        label { class: "sk-field", span { "When to use it" }
                            Textarea { class: "sk-input", rows: "3", value: agent.description.clone(), oninput: { let id = id.clone(); move |e: FormEvent| update_agent_description(&mut app, &id, e.value()) } }
                        }
                    }
                } else if tab() == 1 {
                    if agent.is_subagent {
                        div { class: "sk-field", span { "Model" }
                            Dropdown { value: selected_model, options: models, aria_label: "Model".to_owned(), searchable: true,
                                on_change: { let id = id.clone(); move |v: String| if let Some((provider, model)) = parse_settings_model_value(&v) { edit_agent(&mut app, &id, |a| { a.provider = provider; a.model = model; a.model_selection = None; }); } } }
                            if !available && !agent.model.is_empty() && agent.model_selection.is_none() { small { "This model isn't available. Choose another." } }
                        }
                        details { class: "sk-agent-pool",
                            summary { if agent.model_selection.is_some() { "Uses a pool" } else { "Use a pool" } }
                            crate::features::provider_catalog::pool_picker::PoolAliasPicker { app, active: ready,
                                selected: agent.model_selection.clone(),
                                requirements: kanto_contracts::providers::pools::CapabilityRequirements { reasoning: Some(agent.default_thinking_variant), ..Default::default() },
                                on_select: { let id = id.clone(); move |(selection, _label): (kanto_contracts::providers::pools::ModelSelection, String)| edit_agent(&mut app, &id, |a| a.model_selection = Some(selection)) }
                            }
                        }
                        if subagents_off { p { class: "sk-note", "Subagents are turned off on this machine." } }
                    }
                    if !effort_options.is_empty() {
                        div { class: "sk-field", span { "Reasoning" }
                            Dropdown { value: agent.default_thinking_variant.label().to_owned(), options: effort_options, aria_label: "Reasoning".to_owned(),
                                on_change: { let id = id.clone(); move |v: String| if let Some(effort) = state::thinking_variant_from_store_strict(&v) { edit_agent(&mut app, &id, |a| a.default_thinking_variant = effort); } } }
                            if !effort_known && !effort_model.is_empty() { small { "This model doesn't list {effort_label}" } }
                        }
                    }
                } else if tab() == 2 {
                    label { class: "sk-field", span { "Instructions" }
                        Textarea { class: "sk-input", rows: "10", value: agent.prompt.clone(), oninput: { let id = id.clone(); move |e: FormEvent| update_agent_prompt(&mut app, &id, e.value()) } }
                    }
                    hr { class: "sk-divider" }
                    div { class: "sk-inline", span { "Reminder file" }
                        SkSwitch { label: "Reminder file", value: tail.is_some(),
                            on_change: { let id = id.clone(); move |on: bool| edit_agent(&mut app, &id, |a| a.tail = on.then(TailFile::default)) } }
                    }
                    if let Some(tail) = tail {
                        label { class: "sk-field", span { "Path" }
                            Input { class: "sk-input mono", aria_label: "Reminder file path", value: tail.path,
                                oninput: { let id = id.clone(); move |e: FormEvent| edit_agent(&mut app, &id, |a| if let Some(tail) = &mut a.tail { tail.path = e.value(); }) } }
                        }
                        label { class: "sk-field", span { "Re-read every" }
                            span { class: "sk-suffix",
                                Input { class: "sk-input", r#type: "number", min: "1", max: "1000", aria_label: "Turns between reads", value: tail.every_turns.to_string(),
                                    oninput: { let id = id.clone(); move |e: FormEvent| if let Ok(turns) = e.value().parse::<u16>() { edit_agent(&mut app, &id, |a| if let Some(tail) = &mut a.tail { tail.every_turns = turns; }) } } }
                                small { "turns" }
                            }
                        }
                    }
                } else {
                    SkSeg { label: "Tools", labels: TOOL_MODES.to_vec(), selected: Some(tools_mode),
                        on_change: { let id = id.clone(); move |mode: usize| {
                            custom_tools.set(mode == 2);
                            edit_agent(&mut app, &id, |a| a.tools = match mode {
                                0 => None,
                                1 => Some(READ_ONLY_TOOLS.iter().map(|name| (*name).to_owned()).collect()),
                                _ => Some(a.tools.clone().unwrap_or_else(|| kanto_frontend_shared::presentation::tool_policy::BUILTIN_TOOLS.iter().map(|name| (*name).to_owned()).collect())),
                            });
                        } } }
                    for (label, names) in TOOL_GROUPS.iter().copied() {
                        div { key: "{label}", class: "sk-inline", span { "{label}" }
                            SkSwitch { label, disabled: tools_mode != 2, value: group_on(agent.tools.as_deref(), names),
                                on_change: { let id = id.clone(); move |on: bool| edit_agent(&mut app, &id, |a| if let Some(tools) = &mut a.tools { set_group(tools, names, on); }) } }
                        }
                    }
                }
            }
        }
    }
}

/// A group is on when the profile has every tool in it; no list means all tools.
pub(super) fn group_on(tools: Option<&[String]>, names: &[&str]) -> bool {
    tools.is_none_or(|tools| {
        names
            .iter()
            .all(|name| tools.iter().any(|tool| tool == name))
    })
}

pub(super) fn set_group(tools: &mut Vec<String>, names: &[&str], on: bool) {
    tools.retain(|tool| !names.contains(&tool.as_str()));
    if on {
        tools.extend(names.iter().map(|name| (*name).to_owned()));
    }
}
