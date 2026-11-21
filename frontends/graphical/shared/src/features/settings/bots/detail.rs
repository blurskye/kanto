//! One bot's page, in the order a bot is set up: identity, model, where it
//! runs, projects, secrets, approvals, then its chat connections and links to
//! what else belongs to it.
use super::engine::RunsOn;
use crate::components::shared::avatar::{AvatarHost, BotAvatar};
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::bots::{
    self,
    setup::{self, ModelStatus},
    state::BotDraft,
};
use crate::features::connectors::desktop::{BotConnections, Connections};
use crate::features::settings::kit::{
    DetailPage, MenuButton, MenuItem, SkCard, SkIcon, SkRow, SkSection, SkSeg, SkSwitch,
};
use crate::features::settings_controls::parse_settings_model_value;
use crate::models::AppState;
use crate::primitives::controls::{Button, Input, Textarea};
use dioxus::prelude::*;
use kanto_contracts::bots::{BotProjects, BotScope, GrantMode, ProjectGrant};

/// Pages a bot's page links to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Link {
    Hooks,
    Schedules,
    Memory,
    Browser,
    Export,
    Secrets,
}

impl Link {
    pub(crate) fn open(self, mut app: Signal<AppState>, navigator: dioxus::router::Navigator) {
        use crate::routes::AppRoute;
        let section = match self {
            Self::Schedules => {
                app.write().ui.desktop_scheduled = true;
                navigator.push(AppRoute::Chat {});
                return;
            }
            Self::Hooks => "hooks",
            Self::Memory => "memory",
            Self::Browser => "browser",
            Self::Export => "data",
            Self::Secrets => "secrets",
        };
        navigator.push(AppRoute::SettingsSection {
            section: section.into(),
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Discard,
    Remove,
}

fn edit(mut app: Signal<AppState>, change: impl FnOnce(&mut BotDraft)) {
    if app.peek().bots.saving || app.peek().bots.reloading {
        return;
    }
    app.with_mut(|state| change(&mut state.bots.draft));
}

/// Only what stops this bot from running; it can be saved first and connected later.
pub(super) fn problem(state: &AppState, draft: &BotDraft) -> Option<&'static str> {
    let has_agents = state
        .configuration
        .as_ref()
        .is_some_and(|configuration| configuration.agents.iter().any(|agent| agent.is_main_agent));
    if !has_agents {
        return Some("Turn on a main agent under Agents first.");
    }
    Some(match setup::model_status(state, draft) {
        ModelStatus::MissingAgent => "This agent is off. Choose another.",
        ModelStatus::MissingModel => "Choose a model.",
        ModelStatus::MissingConnection | ModelStatus::AmbiguousAccount => {
            "Connect this model's provider under Providers."
        }
        ModelStatus::UnavailableModel => "This model is no longer available. Choose another.",
        ModelStatus::UnavailableReasoning => "This model doesn't support that reasoning level.",
        ModelStatus::Configured => return None,
    })
}

/// Saved secret names on this machine, never values. `None` until they load.
fn use_secret_names(app: Signal<AppState>) -> Signal<Option<Vec<String>>> {
    let mut names = use_signal(|| None::<Vec<String>>);
    use_hook(move || {
        let source = crate::features::run_view::capture(app);
        let Ok(endpoint) = source.connection.endpoint.clone() else {
            return;
        };
        source.clone().spawn(async move {
            use kanto_client::secrets::SecretsConnection;
            let mut found = Vec::new();
            let mut after = None::<String>;
            loop {
                let Ok(page) = endpoint.list_secrets(None, after.clone()).await else {
                    return;
                };
                found.extend(
                    page.items
                        .into_iter()
                        .filter(|secret| {
                            secret.state != kanto_contracts::secrets::SecretState::Revoked
                        })
                        .map(|secret| secret.definition.name),
                );
                match page.next_after {
                    Some(next) if after.as_ref() != Some(&next) => after = Some(next),
                    _ => break,
                }
            }
            if !source.runtime_current() {
                return;
            }
            found.sort();
            found.dedup();
            names.set(Some(found));
        });
    });
    names
}

/// The bot page. The caller has handed it the draft (`bots::open_page`) and
/// remounts it when the draft is replaced, so its baseline is the draft it
/// opened with.
#[component]
pub(crate) fn BotDetail(
    app: Signal<AppState>,
    connections: Connections,
    on_close: EventHandler<()>,
    on_link: EventHandler<Link>,
) -> Element {
    let connection = try_consume_context::<crate::features::session::Connection>();
    let baseline = use_hook(|| app.peek().bots.draft.clone());
    let mut avatar_busy = use_signal(|| false);
    let mut ask = use_signal(|| None::<Ask>);
    let secret_names = use_secret_names(app);
    let state = app.read();
    let draft = state.bots.draft.clone();
    let saved = state
        .bots
        .editing
        .as_deref()
        .and_then(|id| state.bots.by_id(id))
        .cloned();
    let editing = state.bots.editing.is_some();
    let saving = state.bots.saving;
    let busy = saving || state.bots.reloading;
    let conflict = state.bots.save_conflict;
    let error = state.bots.save_error.clone();
    let validation = setup::validation(&state);
    let problem = problem(&state, &draft);
    let look = bots::draft_look(&state);
    let epoch = state.bots.draft_epoch;
    let dirty = draft != baseline;
    let agents = state
        .configuration
        .as_ref()
        .map(|configuration| {
            configuration
                .agents
                .iter()
                .filter(|agent| agent.is_main_agent)
                .map(|agent| DropdownOption {
                    value: agent.id.clone(),
                    label: agent.name.clone(),
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let (model, models) = setup::model_choices(&state, &draft);
    let (thinking, variants) = setup::thinking_choices(&state, &draft);
    let mut levels = vec![DropdownOption {
        value: String::new(),
        label: "Model default".into(),
    }];
    levels.extend(variants.iter().map(|variant| DropdownOption {
        value: variant.label().to_owned(),
        label: variant.label().to_owned(),
    }));
    if !thinking.is_empty() && !levels.iter().any(|level| level.value == thinking) {
        levels.push(DropdownOption {
            value: thinking.clone(),
            label: format!("{thinking} · Unavailable"),
        });
    }
    let projects = state.projects.registered.clone();
    drop(state);
    let project_name = |id: &str| {
        projects
            .iter()
            .find(|project| project.id == id)
            .map_or_else(|| id.to_owned(), |project| project.label.clone())
    };
    let chosen = match &draft.projects {
        BotProjects::Some(grants) => Some(grants.clone()),
        BotProjects::All { .. } => None,
    };
    let addable_projects = projects
        .iter()
        .filter(|project| {
            chosen
                .as_ref()
                .is_some_and(|grants| !grants.iter().any(|grant| grant.project_id == project.id))
        })
        .map(|project| MenuItem {
            value: project.id.clone(),
            label: project.label.clone(),
            icon: None,
        })
        .collect::<Vec<_>>();
    let saved_secrets = secret_names();
    let addable_secrets = saved_secrets
        .iter()
        .flatten()
        .filter(|name| !draft.secrets.contains(name))
        .map(|name| MenuItem {
            value: name.clone(),
            label: name.clone(),
            icon: None,
        })
        .collect::<Vec<_>>();
    let title = saved
        .as_ref()
        .map_or_else(|| "New bot".to_owned(), |bot| bot.name.clone());
    let save = {
        let connection = connection.clone();
        move |_: MouseEvent| bots::save(app, connection.as_ref())
    };
    let cancel = move |_: MouseEvent| {
        if dirty {
            ask.set(Some(Ask::Discard));
        } else {
            on_close.call(());
        }
    };
    let footer = rsx! {
        if editing { Button { r#type: "button", class: "sk-btn danger", disabled: busy, onclick: move |_| ask.set(Some(Ask::Remove)), "Remove bot" } }
        span { class: "grow" }
        Button { r#type: "button", class: "sk-btn", disabled: busy, onclick: cancel, "Cancel" }
        Button { r#type: "button", class: "sk-btn primary",
            disabled: busy || validation.is_some() || avatar_busy() || conflict || (editing && !dirty),
            onclick: save,
            if saving { "Saving…" } else if editing { "Save" } else { "Add" }
        }
    };
    rsx! {
        div { class: "bot-detail-keys",
            onkeydown: move |event: KeyboardEvent| {
                if dirty && event.key() == Key::Escape && !event.is_composing() && event.default_action_enabled() {
                    event.prevent_default();
                    event.stop_propagation();
                    ask.set(Some(Ask::Discard));
                }
            },
        style { dangerous_inner_html: crate::components::shared::avatar::STYLE }
        DetailPage { title, footer,
            SkSection { title: "Identity",
                AvatarHost { class: "sk-card bot-identity",
                    crate::features::avatars::AvatarEditor { key: "{epoch}", app, value: draft.icon.clone(), disabled: busy, square: true,
                        placeholder: rsx! { BotAvatar { seed: look.clone(), name: draft.name.clone(), size: 64 } },
                        on_shuffle: move |_| bots::new_look(app),
                        on_busy: move |value: bool| avatar_busy.set(value),
                        on_change: move |value: String| edit(app, |draft| draft.icon = value) }
                    div { class: "sk-form",
                        label { class: "sk-field", span { "Name" }
                            Input { class: "sk-input", placeholder: "Researcher", disabled: busy, value: draft.name.clone(),
                                oninput: move |event: FormEvent| edit(app, |draft| draft.name = event.value()) }
                        }
                        label { class: "sk-field", span { "Instructions" }
                            Textarea { class: "sk-input", rows: "5", placeholder: "What this bot does and how it works.", disabled: busy, value: draft.instructions.clone(),
                                oninput: move |event: FormEvent| edit(app, |draft| draft.instructions = event.value()) }
                        }
                    }
                }
            }
            SkSection { title: "Model",
                SkCard {
                    SkRow { title: "Agent",
                        end: rsx! { div { class: "sk-control",
                            Dropdown { aria_label: "Bot agent", value: draft.agent_id.clone(), options: agents,
                                on_change: move |id: String| app.with_mut(|state| setup::select_agent(state, &id)) }
                        } }
                    }
                    SkRow { title: "Model",
                        end: rsx! { div { class: "sk-control",
                            Dropdown { aria_label: "Bot model", searchable: true, value: model, options: models,
                                on_change: move |value: String| if let Some((provider, model)) = parse_settings_model_value(&value) {
                                    app.with_mut(|state| setup::select_model(state, &provider, &model));
                                } }
                        } }
                    }
                    SkRow { title: "Thinking",
                        end: rsx! { div { class: "sk-control",
                            Dropdown { aria_label: "Bot thinking", value: thinking, options: levels,
                                on_change: move |value: String| app.with_mut(|state| setup::select_thinking(state, value)) }
                        } }
                    }
                }
                if let Some(problem) = problem { p { class: "sk-note bot-problem", role: "status", "{problem}" } }
            }
            RunsOn { app, keys: saved_secrets.clone().unwrap_or_default() }
            SkSection { title: "Projects",
                actions: rsx! { SkSeg { label: "Projects", labels: vec!["Chosen projects", "All projects"], selected: Some(if chosen.is_some() { 0 } else { 1 }),
                    on_change: move |index: usize| edit(app, |draft| draft.projects = if index == 1 { BotProjects::All { copy: false } } else { BotProjects::Some(Vec::new()) }) } },
                SkCard {
                    if let BotProjects::All { copy } = draft.projects {
                        SkRow { title: "Use copies", meta: if copy { "Works in its own copy of each project" } else { "Works in the real folders" },
                            end: rsx! { SkSwitch { label: "Use copies", value: copy, on_change: move |copy: bool| edit(app, |draft| draft.projects = BotProjects::All { copy }) } } }
                    }
                    for grant in chosen.clone().unwrap_or_default() {
                        GrantRow { key: "{grant.project_id}", app, name: project_name(&grant.project_id), grant: grant.clone() }
                    }
                    if chosen.as_ref().is_some_and(Vec::is_empty) { div { class: "sk-empty", "No projects" } }
                }
                if chosen.is_some() {
                    div { class: "sk-toolbar bot-add",
                        MenuButton { label: "Add project", items: addable_projects.clone(), disabled: addable_projects.is_empty(),
                            on_pick: move |id: String| edit(app, |draft| if let BotProjects::Some(grants) = &mut draft.projects {
                                if !grants.iter().any(|grant| grant.project_id == id) { grants.push(ProjectGrant { project_id: id, mode: GrantMode::Copy }); }
                            }) }
                    }
                }
            }
            SkSection { title: "Secrets",
                actions: rsx! { MenuButton { label: "Add", items: addable_secrets.clone(), disabled: addable_secrets.is_empty(),
                    on_pick: move |name: String| edit(app, |draft| if !draft.secrets.contains(&name) { draft.secrets.push(name); }) } },
                SkCard {
                    for name in draft.secrets.clone() {
                        SkRow { key: "{name}", title: name.clone(), icon: "key",
                            end: rsx! { Button { r#type: "button", class: "sk-modal-close", aria_label: "Remove {name}",
                                onclick: { let name = name.clone(); move |_| edit(app, |draft| draft.secrets.retain(|entry| entry != &name)) },
                                SkIcon { name: "x" } } } }
                    }
                    if draft.secrets.is_empty() {
                        if saved_secrets.as_ref().is_some_and(Vec::is_empty) {
                            SkRow { title: "No saved secrets yet", onclick: move |_| on_link.call(Link::Secrets) }
                        } else {
                            SkRow { title: "No secrets" }
                        }
                    }
                }
            }
            SkSection { title: "Run commands",
                div { class: "sk-card", role: "radiogroup", aria_label: "Run commands",
                    for (ask, label) in [(false, "Allowed"), (true, "Ask first")] {
                        SkRow { key: "{label}", title: label,
                            onclick: move |_| edit(app, |draft| draft.set_command_ask(ask)),
                            end: rsx! { span { class: if draft.ask_first.contains(&BotScope::Commands) == ask { "bot-radio on" } else { "bot-radio" }, role: "radio",
                                aria_checked: (draft.ask_first.contains(&BotScope::Commands) == ask).to_string(), aria_label: label,
                                if draft.ask_first.contains(&BotScope::Commands) == ask { SkIcon { name: "check" } } } } }
                    }
                }
            }
            if let Some(bot) = saved.clone() {
                BotConnections { app, connections, bot_id: bot.id.clone(), bot_name: bot.name.clone() }
                SkSection { title: "Also for this bot",
                    SkCard {
                        SkRow { title: "Hooks", icon: "bolt", onclick: move |_| on_link.call(Link::Hooks) }
                        SkRow { title: "Schedules", icon: "calendar", onclick: move |_| on_link.call(Link::Schedules) }
                        SkRow { title: "Memory", icon: "brain", onclick: move |_| on_link.call(Link::Memory) }
                        SkRow { title: "Browser profile", icon: "window", onclick: move |_| on_link.call(Link::Browser) }
                        SkRow { title: "Export transcripts", icon: "download", onclick: move |_| on_link.call(Link::Export) }
                    }
                }
            }
            if let Some(error) = error {
                p { class: "sk-alert", role: "alert", "{error}" }
                if conflict {
                    div { class: "sk-toolbar",
                        Button { r#type: "button", class: "sk-btn", disabled: busy,
                            onclick: move |_| bots::reload(app, connection.as_ref()),
                            if app.read().bots.reloading { "Reloading…" } else { "Reload saved bot" } }
                    }
                }
            } else if let Some(message) = validation.filter(|_| editing || !draft.name.trim().is_empty()) {
                p { class: "sk-alert", role: "status", "{message}" }
            }
        }
        }
        if let Some(kind) = ask() {
            crate::features::dialogs::ConfirmSettingsActionDialog {
                title: match kind { Ask::Discard => "Discard changes?".to_owned(), Ask::Remove => format!("Remove {}?", saved.as_ref().map_or("this bot", |bot| bot.name.as_str())) },
                description: match kind { Ask::Discard => "Your edits to this bot will be lost.", Ask::Remove => "Its chats stay. It stops answering." }.to_owned(),
                action: match kind { Ask::Discard => "Discard", Ask::Remove => "Remove" }.to_owned(),
                on_cancel: move |_| ask.set(None),
                on_confirm: {
                    let id = saved.as_ref().map(|bot| bot.id.clone());
                    let connection = try_consume_context::<crate::features::session::Connection>();
                    move |_| {
                        ask.set(None);
                        if kind == Ask::Remove {
                            if let Some(id) = id.clone() { bots::remove(app, connection.as_ref(), id); }
                        }
                        on_close.call(());
                    }
                },
            }
        }
    }
}

/// A chosen project: live or a copy, and remove.
#[component]
fn GrantRow(app: Signal<AppState>, name: String, grant: ProjectGrant) -> Element {
    let id = grant.project_id.clone();
    let remove = id.clone();
    rsx! {
        SkRow { title: name.clone(), icon: "folder",
            meta: if grant.mode == GrantMode::Live { "Works in the real folder" } else { "Works in its own copy" },
            end: rsx! {
                SkSeg { label: "Access to {name}", labels: vec!["Live", "Copy"], selected: Some(if grant.mode == GrantMode::Live { 0 } else { 1 }),
                    on_change: move |index: usize| edit(app, |draft| if let BotProjects::Some(grants) = &mut draft.projects {
                        if let Some(grant) = grants.iter_mut().find(|grant| grant.project_id == id) {
                            grant.mode = if index == 0 { GrantMode::Live } else { GrantMode::Copy };
                        }
                    }) }
                Button { r#type: "button", class: "sk-modal-close", aria_label: "Remove {name}",
                    onclick: move |_| edit(app, |draft| if let BotProjects::Some(grants) = &mut draft.projects {
                        grants.retain(|grant| grant.project_id != remove);
                    }),
                    SkIcon { name: "x" } }
            }
        }
    }
}
