//! Wide Tools page: the agent's own tools with the provider tools in one card,
//! then rules for the other tools. Each change saves on its own.
use super::*;
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::exported_tools::{
    is_search_tool, DesktopProviderRow, DesktopSearchChoice, ExportedTools,
};
use crate::features::settings::kit::{SkCard, SkIcon, SkPage, SkRow, SkSection, SkSwitch};
use crate::features::settings_controls::SettingsModal;
use kanto_frontend_shared::presentation::tool_policy::rule_label;

/// Styles for the wide Tools, Extensions & MCP, Skills, Hooks, Editor and Browser pages.
pub(crate) const CSS: &str = include_str!("../../../assets/settings-tools.css");

pub(super) struct Page {
    pub app: Signal<AppState>,
    pub store: Store,
    pub refresh: Signal<u64>,
    pub current: Option<Draft>,
    pub agent_tools: Vec<(String, String)>,
    pub tools: Vec<(String, String)>,
    pub stale: bool,
    pub blocked: bool,
    pub editing: Signal<Option<String>>,
    pub selected: Signal<String>,
    pub on_connect: Option<EventHandler<String>>,
}

/// The mock's icon for each of the agent's own tools, by `tool_order`.
fn builtin_icon(order: u8) -> &'static str {
    match order {
        0 => "terminal",
        1 => "edit",
        2 => "globe",
        3 => "globe",
        4 => "users",
        _ => "checks",
    }
}

/// The limits a tool's rule offers, as the mock lists them.
fn limits(tool: &str) -> &'static [(Restriction, &'static str)] {
    match tool_order(tool) {
        0 => &[
            (Restriction::Programs, "Programs"),
            (Restriction::Paths, "Folders"),
        ],
        1 => &[(Restriction::Paths, "Folders")],
        2 | 3 => &[(Restriction::Hosts, "Websites")],
        _ => &[],
    }
}

pub(super) fn builtin(tool: &str) -> bool {
    tool_order(tool) < 6 && !external_tool(tool)
}

/// What a row says under its title: off, or how approval works.
pub(super) fn rule_meta(rule: Option<&ToolRule>) -> &'static str {
    match rule {
        Some(rule) if !rule.enabled => "Off",
        Some(rule) => rule_label(rule.rule),
        None => rule_label(RuleChoice::Allow),
    }
}

/// Applies one change and saves it.
fn change(store: Store, f: impl FnOnce(&mut Draft)) {
    mutate(store.draft, f);
    let next = store.draft.peek().clone();
    if let Some(next) = next {
        save(store, next);
    }
}

pub(super) fn page(page: Page) -> Element {
    let Page {
        app,
        store,
        mut refresh,
        current,
        agent_tools,
        tools,
        stale,
        blocked,
        mut editing,
        mut selected,
        on_connect,
    } = page;
    let mut error = store.error;
    let style = rsx! { style { dangerous_inner_html: CSS } };
    let Some(d) = current else {
        return rsx! {
            {style}
            SkPage { label: "Tools and permissions",
                if let Some(message) = error() {
                    div { class: "sk-toolbar",
                        p { role: "alert", class: "sk-alert", "{message}" }
                        Button { r#type: "button", class: "sk-btn", onclick: move |_| refresh += 1, "Retry" }
                    }
                } else { crate::features::settings::kit::SettingsSkeleton {} }
            }
        };
    };
    let label_for = |id: &str| -> String {
        if builtin(id) || id == "file_write" {
            return tool_presentation(id).0.to_owned();
        }
        tools
            .iter()
            .find(|(tool, _)| tool == id)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| id.to_owned())
    };
    let rows = agent_tools
        .iter()
        .filter(|(id, _)| builtin(id) && !id.contains("workflow"))
        .map(|(id, _)| {
            let rule = d.policy.rules.iter().find(|r| &r.tool == id);
            BuiltinRow {
                id: id.clone(),
                label: tool_presentation(id).0.to_owned(),
                icon: if id == "web_search" {
                    "search"
                } else {
                    builtin_icon(tool_order(id))
                },
                meta: rule_meta(rule),
                enabled: rule.is_none_or(|r| r.enabled),
                openable: tool_order(id) < 5,
            }
        })
        .collect::<Vec<_>>();
    let rules = d
        .policy
        .rules
        .iter()
        .filter(|r| !builtin(&r.tool))
        .map(|r| (r.clone(), label_for(&r.tool)))
        .collect::<Vec<_>>();
    let addable = tools
        .iter()
        .filter(|(id, _)| !builtin(id) && !id.contains("workflow"))
        .filter(|(id, _)| !d.policy.rules.iter().any(|r| &r.tool == id))
        .map(|(id, _)| DropdownOption {
            value: id.clone(),
            label: label_for(id),
        })
        .collect::<Vec<_>>();
    let changed = store
        .saved
        .read()
        .as_ref()
        .is_some_and(|v| v.revision != d.view.revision);
    let open_rule = editing().map(|id| {
        let existing = d.policy.rules.iter().find(|r| r.tool == id).cloned();
        (
            existing.is_some(),
            existing.unwrap_or_else(|| default_rule(id.clone())),
        )
    });
    let (mut draft, mut saved) = (store.draft, store.saved);
    let reload = move |_| {
        error.set(None);
        draft.set(None);
        saved.set(None);
        refresh += 1;
    };
    let has_rules = !rules.is_empty();
    let can_add = !addable.is_empty();
    rsx! {
        {style}
        SkPage { label: "Tools and permissions",
            if stale || changed {
                div { class: "sk-toolbar",
                    p { role: "alert", class: "sk-alert", "The saved policy changed. Reload to continue." }
                    Button { r#type: "button", class: "sk-btn", disabled: (store.pending)(), onclick: reload, "Reload" }
                }
            } else if let Some(message) = error() {
                p { role: "alert", class: "sk-alert", "{message}" }
            }
            SkSection { title: "Built-in",
                BuiltinCard { app, rows, disabled: blocked, on_connect,
                    on_open: move |id: String| editing.set(Some(id)),
                    on_toggle: move |(id, enabled): (String, bool)| change(store, |d| toggle_rule(&mut d.policy, id, enabled)),
                }
            }
            if can_add || has_rules {
                SkSection { title: "Tool rules",
                    actions: can_add.then(|| rsx! {
                        div { class: "sk-toolbar",
                            div { class: "tl-pick", inert: blocked.then_some(""),
                                Dropdown { value: selected(), options: addable.clone(), aria_label: "Tool", searchable: true, placeholder: "Choose a tool",
                                    on_change: move |value: String| selected.set(value) }
                            }
                            Button { r#type: "button", class: "sk-btn", disabled: blocked || selected().is_empty(),
                                onclick: move |_| {
                                    let id = selected();
                                    if !id.is_empty() { editing.set(Some(id)); selected.set(String::new()); }
                                },
                                SkIcon { name: "plus", size: 14 }
                                "Add rule"
                            }
                        }
                    }),
                    SkCard {
                        for (rule, label) in rules {
                            SkRow { key: "{rule.tool}", title: label.clone(), icon: if rule.tool == "file_write" { "edit" } else { "plug" }, meta: rule_meta(Some(&rule)).to_owned(),
                                onclick: { let id = rule.tool.clone(); move |_| editing.set(Some(id.clone())) },
                                end: rsx! {
                                    SkSwitch { label: format!("Turn {label} on or off"), value: rule.enabled, disabled: blocked,
                                        on_change: { let id = rule.tool.clone(); move |on: bool| change(store, |d| toggle_rule(&mut d.policy, id.clone(), on)) } }
                                },
                            }
                        }
                        if !has_rules { div { class: "sk-empty", "No rules" } }
                    }
                }
            }
        }
        if let Some((existed, rule)) = open_rule {
            RuleModal { key: "{rule.tool}", app, title: label_for(&rule.tool), rule, existed, disabled: blocked,
                on_close: move |_| editing.set(None),
                on_save: move |next: ToolRule| {
                    editing.set(None);
                    change(store, |d| {
                        let plain = builtin(&next.tool) && next == default_rule(next.tool.clone());
                        if plain {
                            d.policy.rules.retain(|r| r.tool != next.tool);
                        } else if let Some(r) = d.policy.rules.iter_mut().find(|r| r.tool == next.tool) {
                            *r = next;
                        } else {
                            d.policy.rules.push(next);
                        }
                    });
                },
                on_remove: move |id: String| {
                    editing.set(None);
                    change(store, |d| d.policy.rules.retain(|r| r.tool != id));
                },
            }
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct BuiltinRow {
    id: String,
    label: String,
    icon: &'static str,
    meta: &'static str,
    enabled: bool,
    openable: bool,
}

/// The agent's own tools, with the provider tools folded in: the search choice
/// on the Web search row and the other provider tools as rows of their own.
#[component]
fn BuiltinCard(
    app: Signal<AppState>,
    rows: Vec<BuiltinRow>,
    disabled: bool,
    on_open: EventHandler<String>,
    on_toggle: EventHandler<(String, bool)>,
    on_connect: Option<EventHandler<String>>,
) -> Element {
    let tools: ExportedTools =
        use_resource(move || crate::features::connections::capture(app).exported_tools());
    let busy = use_signal(|| false);
    let error = use_signal(|| None::<String>);
    let items = tools().and_then(Result::ok).unwrap_or_default();
    let has_search = items.iter().any(is_search_tool);
    // The search choice sits on the row the agent searches with.
    let search_row = rows
        .iter()
        .find(|row| row.id == "web_search")
        .or_else(|| rows.iter().find(|row| tool_order(&row.id) == 2))
        .map(|row| row.id.clone());
    let rest = items
        .iter()
        .filter(|tool| !is_search_tool(tool) && (!tool.accounts.is_empty() || tool.enabled))
        .cloned()
        .collect::<Vec<_>>();
    rsx! {
        SkCard {
            for row in rows {
                SkRow { key: "{row.id}", title: row.label.clone(), icon: row.icon.to_owned(), meta: row.meta.to_owned(),
                    onclick: row.openable.then(|| { let id = row.id.clone(); EventHandler::new(move |()| on_open.call(id.clone())) }),
                    end: rsx! {
                        if has_search && search_row.as_ref() == Some(&row.id) {
                            DesktopSearchChoice { app, tools, busy, error, disabled, on_connect }
                        }
                        SkSwitch { label: format!("Turn {} on or off", row.label), value: row.enabled, disabled,
                            on_change: { let id = row.id.clone(); move |on: bool| on_toggle.call((id.clone(), on)) } }
                    },
                }
            }
            if has_search && search_row.is_none() {
                SkRow { title: "Web search", icon: "search",
                    end: rsx! { DesktopSearchChoice { app, tools, busy, error, disabled, on_connect } },
                }
            }
            for tool in rest {
                DesktopProviderRow { key: "{tool.provider_id}/{tool.name}", app, tool, tools, busy, error, disabled, on_connect }
            }
        }
        if let Some(message) = error() { p { role: "alert", class: "sk-alert", "{message}" } }
    }
}

/// One tool's rule: approval, the projects it applies to, and its limits.
/// Edits stay in the form until Save.
#[component]
fn RuleModal(
    app: Signal<AppState>,
    title: String,
    rule: ToolRule,
    existed: bool,
    disabled: bool,
    on_close: EventHandler<()>,
    on_save: EventHandler<ToolRule>,
    on_remove: EventHandler<String>,
) -> Element {
    let initial = rule.clone();
    let mut form = use_signal(move || initial);
    let value = form();
    let choice = match value.rule {
        RuleChoice::Block => "block",
        _ => "allow",
    };
    let choices = [RuleChoice::Allow, RuleChoice::Block]
        .into_iter()
        .map(|a| DropdownOption {
            value: if a == RuleChoice::Block {
                "block"
            } else {
                "allow"
            }
            .into(),
            label: rule_label(a).into(),
        })
        .collect::<Vec<_>>();
    let mut projects = vec![DropdownOption {
        value: String::new(),
        label: "All projects".into(),
    }];
    projects.extend(
        app.read()
            .projects
            .registered
            .iter()
            .map(|p| DropdownOption {
                value: p.id.clone(),
                label: p.label.clone(),
            }),
    );
    let applies = value
        .projects
        .as_ref()
        .and_then(|list| list.first().cloned())
        .unwrap_or_default();
    let is_builtin = builtin(&rule.tool);
    let removable = existed && (!is_builtin || rule != default_rule(rule.tool.clone()));
    let removal = rule.tool.clone();
    rsx! {
        SettingsModal { title, open: true, on_close,
            footer: rsx! {
                if removable {
                    Button { r#type: "button", class: "sk-btn danger", disabled, onclick: move |_| on_remove.call(removal.clone()),
                        if is_builtin { "Reset" } else { "Remove" } }
                }
                span { class: "settings-modal-grow" }
                Button { r#type: "button", class: "sk-btn", onclick: move |_| on_close.call(()), "Cancel" }
                Button { r#type: "button", class: "sk-btn primary", disabled, onclick: move |_| on_save.call(form()), "Save" }
            },
            div { class: "sk-form",
                div { class: "sk-field", span { "Rule" }
                    Dropdown { value: choice.to_owned(), options: choices, aria_label: "Rule",
                        on_change: move |next: String| form.with_mut(|r| r.rule = if next == "block" { RuleChoice::Block } else { RuleChoice::Allow }) }
                }
                div { class: "sk-field", span { "Applies to" }
                    Dropdown { value: applies, options: projects, aria_label: "Applies to",
                        on_change: move |next: String| form.with_mut(|r| r.projects = (!next.is_empty()).then(|| vec![next.clone()])) }
                }
                for (restriction, name) in limits(&rule.tool).iter().copied() {
                    label { key: "{name}", class: "sk-field", span { "{name}" }
                        Textarea { class: "sk-input mono", rows: "3", placeholder: "Any",
                            value: restriction_text(&value, restriction),
                            oninput: move |event: FormEvent| form.with_mut(|r| set_restriction(r, restriction, restriction_lines(&event.value()))) }
                    }
                }
            }
        }
    }
}

fn restriction_text(rule: &ToolRule, restriction: Restriction) -> String {
    kanto_frontend_shared::presentation::tool_policy::restriction_list(rule, restriction)
        .map(|list| list.join("\n"))
        .unwrap_or_default()
}

/// Empty means any; otherwise one entry per line.
pub(super) fn restriction_lines(text: &str) -> Option<Vec<String>> {
    let lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    (!lines.is_empty()).then_some(lines)
}
