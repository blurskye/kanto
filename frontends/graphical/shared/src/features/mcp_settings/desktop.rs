//! Wide MCP servers section under Extensions: rows open the server, its tools
//! and grants; adding happens from the Extensions "Add" menu.
use super::*;
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::hooks::{join_command, split_command};
use crate::features::settings::kit::{SkCard, SkRow, SkSection, SkSeg, SkSwitch};
use crate::features::settings_controls::SettingsModal;

pub(super) struct Page {
    pub app: Signal<AppState>,
    pub active: bool,
    pub page: Signal<Option<McpPage>>,
    pub refs: Signal<Vec<SecretView>>,
    pub partial: Signal<bool>,
    pub draft: Signal<Option<Draft>>,
    pub editor_open: Signal<bool>,
    pub grants: Signal<Option<Grants>>,
    pub search: Signal<String>,
    pub error: Signal<Option<String>>,
    pub pending: Signal<bool>,
    pub refresh: Signal<u64>,
    pub loads: Signal<Edit>,
    pub flight: Signal<Edit>,
    pub action: Signal<Option<(run_view::Source, Action)>>,
    pub last_discovery: Signal<Option<(run_view::Source, String)>>,
    pub discovery_receipt: Signal<Option<McpDiscoveryView>>,
    pub blocked: bool,
    pub retained: bool,
    pub stale: bool,
    pub save: EventHandler<()>,
    pub save_grants: EventHandler<()>,
    pub operations: Element,
}

/// A tool's id as words: `mcp:notes:search_notes` → "Search notes".
pub(crate) fn tool_label(id: &str) -> String {
    let last = id.rsplit(':').next().unwrap_or(id);
    let mut words = String::new();
    let mut previous_lower = false;
    for c in last.chars() {
        if c == '_' || c == '-' {
            words.push(' ');
            previous_lower = false;
            continue;
        }
        if c.is_uppercase() && previous_lower {
            words.push(' ');
        }
        previous_lower = c.is_lowercase();
        words.push(c);
    }
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Tool".into(),
    }
}

/// Where a server runs, as its row shows it; empty when it has neither.
pub(super) fn location(definition: &McpDefinition) -> String {
    match &definition.transport {
        McpTransport::StreamableHttp { endpoint, .. } => endpoint.trim().to_owned(),
        McpTransport::Stdio {
            executable,
            arguments,
            ..
        } if !executable.trim().is_empty() => join_command(executable, arguments),
        McpTransport::Stdio { .. } => String::new(),
    }
}

pub(super) fn row_meta(view: &McpServerView) -> String {
    if view.discovery == DiscoveryState::Confirmed {
        return format!(
            "{} of {} tools allowed",
            view.granted_tools.len(),
            view.tools.len()
        );
    }
    let at = location(&view.definition);
    if at.is_empty() {
        "Needs a command".into()
    } else {
        at
    }
}

pub(super) fn page(page: Page) -> Element {
    let Page {
        app,
        active,
        page,
        refs,
        partial,
        mut draft,
        mut editor_open,
        mut grants,
        mut search,
        mut error,
        mut pending,
        mut refresh,
        loads,
        mut flight,
        action,
        last_discovery,
        discovery_receipt,
        blocked,
        retained,
        stale,
        save,
        save_grants,
        operations,
    } = page;
    let busy = pending();
    let query = search().to_lowercase();
    let listed = page();
    let unconfirmed = last_discovery().is_some()
        && discovery_receipt().is_none()
        && listed.as_ref().is_some_and(|p| {
            p.items.iter().any(|v| {
                v.discovery == DiscoveryState::Pending || v.discovery == DiscoveryState::Unknown
            })
        });
    let open_definition = editor_open().then(|| draft()).flatten();
    let open_grants = (editor_open() && open_definition.is_none())
        .then(|| grants())
        .flatten();
    let close_definition = move |_| {
        flight.set(Default::default());
        pending.set(false);
        draft.set(None);
        editor_open.set(false);
        refresh += 1;
    };
    let close_grants = move |_| {
        flight.set(Default::default());
        pending.set(false);
        grants.set(None);
        editor_open.set(false);
        refresh += 1;
    };
    rsx! {
        section { class: "sk-page mcp-page", inert: (!active).then_some(""),
            SkSection { title: "MCP servers",
                if listed.as_ref().is_some_and(|p| p.items.len() > 4) || !query.is_empty() {
                    Input { class: "sk-input sk-list-search", r#type: "search", aria_label: "Search configured MCP servers", placeholder: "Search servers",
                        value: search(), oninput: move |e: FormEvent| search.set(e.value()) }
                }
                if let Some(listed) = listed.clone() {
                    SkCard {
                        if listed.items.is_empty() { div { class: "sk-empty", "No servers" } }
                        for v in listed.items.into_iter().filter(|v| format!("{} {}", v.definition.label, v.reference.id).to_lowercase().contains(&query)) {
                            SkRow { key: "{v.reference.id}", title: v.definition.label.clone(), icon: "plug", meta: row_meta(&v),
                                onclick: (!blocked && !retained).then(|| { let v = v.clone(); EventHandler::new(move |()| {
                                    editor_open.set(true);
                                    grants.set(Some(Grants { source: run_view::capture(app), activity: Default::default(), enabled: v.enabled, tools: v.granted_tools.clone(), view: v.clone() }));
                                }) }),
                                end: rsx! {
                                    if location(&v.definition).is_empty() { span { class: "sk-chip warn", "Needs a command" } }
                                    else if !v.enabled { span { class: "sk-chip", "Off" } }
                                },
                            }
                        }
                    }
                    if let Some(after) = listed.next_after {
                        Button { r#type: "button", class: "sk-btn ghost sk-more", disabled: busy,
                            onclick: move |_| {
                                let source = run_view::capture(app);
                                let after = after.clone();
                                let generation = loads.peek().clone();
                                let mut page = page;
                                spawn(async move {
                                    let r = match source.endpoint() { Ok(e) => e.list_mcp_settings(Some(after)).await, Err(e) => Err(e) };
                                    if !source.current() || *loads.peek() != generation { return; }
                                    match r {
                                        Ok(next) => page.with_mut(|p| if let Some(p) = p {
                                            for row in next.items { if !p.items.iter().any(|v| v.reference.id == row.reference.id) { p.items.push(row) } }
                                            p.next_after = next.next_after
                                        }),
                                        Err(e) => error.set(Some(e.to_string())),
                                    }
                                });
                            },
                            "Show more"
                        }
                    }
                } else if error().is_none() {
                    p { role: "status", class: "sk-note", "Loading…" }
                }
                if unconfirmed {
                    div { class: "sk-card sk-more",
                        SkRow { title: "Finding tools wasn't confirmed", icon: "info",
                            end: rsx! { {check_status(last_discovery, discovery_receipt, error, pending, flight, busy)} } }
                    }
                }
                if stale {
                    div { class: "sk-toolbar sk-more",
                        p { role: "alert", class: "sk-alert", "The machine changed. Discard your edits to continue." }
                        Button { r#type: "button", class: "sk-btn", onclick: move |_| { draft.set(None); grants.set(None); editor_open.set(false); refresh += 1; }, "Reload" }
                    }
                } else if let Some(message) = error().filter(|_| open_definition.is_none() && open_grants.is_none()) {
                    div { class: "sk-toolbar sk-more",
                        p { role: "alert", class: "sk-alert", "{message}" }
                        Button { r#type: "button", class: "sk-btn", disabled: busy, onclick: move |_| refresh += 1, "Retry" }
                    }
                }
            }
        }
        if let Some(d) = open_definition {
            DefinitionModal { key: "{d.definition.id}", app, draft, refs, partial, error, blocked, busy, stale,
                on_cancel: close_definition, on_save: move |_| save.call(()) }
        }
        if let Some(g) = open_grants {
            {grants_modal(app, g, draft, grants, action, error, blocked, busy && !stale, close_grants, save_grants)}
        }
        {operations}
    }
}

fn check_status(
    last_discovery: Signal<Option<(run_view::Source, String)>>,
    mut discovery_receipt: Signal<Option<McpDiscoveryView>>,
    mut error: Signal<Option<String>>,
    mut pending: Signal<bool>,
    mut flight: Signal<Edit>,
    busy: bool,
) -> Element {
    let Some((source, id)) = last_discovery() else {
        return rsx! {};
    };
    let current = source.current();
    rsx! {
        Button { r#type: "button", class: "sk-btn", disabled: busy || !current,
            onclick: move |_| {
                let source = source.clone();
                let id = id.clone();
                if !source.current() || pending() { return; }
                let operation = Edit::default();
                flight.set(operation.clone());
                pending.set(true);
                spawn(async move {
                    let result = match source.endpoint() { Ok(e) => e.inspect_mcp_discovery(id).await, Err(e) => Err(e) };
                    if !source.current() || *flight.peek() != operation { return; }
                    pending.set(false);
                    match result {
                        Ok(view) => discovery_receipt.set(Some(view)),
                        Err(e) => error.set(Some(format!("Couldn't confirm discovery: {e}"))),
                    }
                });
            },
            "Check status"
        }
    }
}

/// Add, edit or import a server. Starts off; nothing is allowed until its tools are.
#[component]
fn DefinitionModal(
    app: Signal<AppState>,
    draft: Signal<Option<Draft>>,
    refs: Signal<Vec<SecretView>>,
    partial: Signal<bool>,
    error: Signal<Option<String>>,
    blocked: bool,
    busy: bool,
    stale: bool,
    on_cancel: EventHandler<()>,
    on_save: EventHandler<()>,
) -> Element {
    // The command as one line; it saves as a program and its arguments.
    let mut command = use_signal(move || {
        match draft
            .peek()
            .as_ref()
            .map(|d| (&d.definition.transport, &d.arguments))
        {
            Some((McpTransport::Stdio { executable, .. }, arguments)) if !executable.is_empty() => {
                let arguments = arguments.lines().map(str::to_owned).collect::<Vec<_>>();
                join_command(executable, &arguments)
            }
            _ => String::new(),
        }
    });
    let Some(d) = draft() else {
        return rsx! {};
    };
    let command_error = split_command(&command()).err();
    let title = if d.expected.is_some() {
        "Edit definition"
    } else if d.json.is_some() {
        "Import JSON"
    } else {
        "Add server"
    };
    let local = matches!(d.definition.transport, McpTransport::Stdio { .. });
    let mut projects = vec![DropdownOption {
        value: String::new(),
        label: "No project".into(),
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
    rsx! {
        SettingsModal { title, open: true, large: d.json.is_some(), on_close: move |_| on_cancel.call(()),
            footer: rsx! {
                span { class: "settings-modal-grow" }
                Button { r#type: "button", class: "sk-btn", disabled: busy && !stale, onclick: move |_| on_cancel.call(()), "Cancel" }
                Button { r#type: "button", class: "sk-btn primary", disabled: blocked || d.activity.composing || command_error.is_some(), onclick: move |_| on_save.call(()),
                    if d.expected.is_some() { "Save" } else { "Add" } }
            },
            div { class: "sk-form",
                if let Some(json) = d.json.clone() {
                    label { class: "sk-field", span { "JSON" }
                        Textarea { class: "sk-input mono", rows: "10", value: json, disabled: blocked,
                            oninput: move |e: FormEvent| edit(draft, |d| d.json = Some(e.value())) }
                    }
                } else {
                    label { class: "sk-field", span { "Name" }
                        Input { class: "sk-input", value: d.definition.label.clone(), disabled: blocked,
                            oninput: move |e: FormEvent| edit(draft, |d| d.definition.label = e.value()) }
                    }
                    div { class: "sk-field", span { "Runs" }
                        SkSeg { label: "Where it runs", labels: vec!["Remote", "Local command"], selected: Some(usize::from(local)), disabled: blocked,
                            on_change: move |index: usize| edit(draft, |d| {
                                d.definition.transport = if index == 1 {
                                    McpTransport::Stdio { executable: String::new(), arguments: vec![], project_id: String::new(), environment: vec![] }
                                } else {
                                    McpTransport::StreamableHttp { endpoint: String::new(), bearer: None }
                                };
                                d.arguments.clear();
                            }) }
                    }
                    if let McpTransport::Stdio { project_id, .. } = d.definition.transport.clone() {
                        label { class: "sk-field", span { "Command" }
                            Input { class: "sk-input mono", placeholder: "npx -y @modelcontextprotocol/server-filesystem ~/docs", value: command(), disabled: blocked,
                                oninput: move |e: FormEvent| {
                                    let text = e.value();
                                    command.set(text.clone());
                                    if let Ok(words) = split_command(&text) {
                                        edit(draft, |d| {
                                            let mut words = words.into_iter();
                                            if let McpTransport::Stdio { executable, .. } = &mut d.definition.transport {
                                                *executable = words.next().unwrap_or_default();
                                            }
                                            d.arguments = words.collect::<Vec<_>>().join("\n");
                                        });
                                    }
                                } }
                        }
                        if let Some(message) = command_error.clone() { p { role: "alert", class: "sk-alert", "{message}" } }
                        div { class: "sk-field", span { "Project" }
                            div { inert: blocked.then_some(""),
                                Dropdown { value: project_id, options: projects, aria_label: "Project",
                                    on_change: move |next: String| edit(draft, |d| if let McpTransport::Stdio { project_id, .. } = &mut d.definition.transport { *project_id = next.clone() }) }
                            }
                            small { "Local commands run in this project's folder." }
                        }
                    }
                    if let McpTransport::StreamableHttp { endpoint, bearer } = d.definition.transport.clone() {
                        label { class: "sk-field", span { "Address" }
                            Input { class: "sk-input mono", placeholder: "https://example.com/mcp", value: endpoint, disabled: blocked,
                                oninput: move |e: FormEvent| edit(draft, |d| if let McpTransport::StreamableHttp { endpoint, .. } = &mut d.definition.transport { *endpoint = e.value() }) }
                        }
                        div { class: "sk-field", span { "Sign-in" }
                            div { inert: blocked.then_some(""),
                                Dropdown { value: bearer.as_ref().map(|r| format!("{}:{}", r.id, r.revision)).unwrap_or_default(),
                                    options: sign_in_options(&refs(), &d.definition.id, bearer.as_ref()), aria_label: "Sign-in",
                                    on_change: move |next: String| edit(draft, |d| if let McpTransport::StreamableHttp { bearer, .. } = &mut d.definition.transport {
                                        *bearer = next.rsplit_once(':').and_then(|(id, rev)| rev.parse().ok().map(|revision| SecretRef { id: id.into(), revision }))
                                    }) }
                            }
                            if partial() { small { "Only the first 100 secrets are listed. Secrets shows the rest." } }
                        }
                    }
                }
                if let Some(message) = error() { p { role: "alert", class: "sk-alert", "{message}" } }
            }
        }
    }
}

fn sign_in_options(
    refs: &[SecretView],
    server: &str,
    saved: Option<&SecretRef>,
) -> Vec<DropdownOption> {
    let usable = eligible(refs, server);
    let mut options = vec![DropdownOption {
        value: String::new(),
        label: "None".into(),
    }];
    if let Some(r) = saved.filter(|r| !usable.iter().any(|v| &v.reference == *r)) {
        options.push(DropdownOption {
            value: format!("{}:{}", r.id, r.revision),
            label: "Saved secret (unavailable)".into(),
        });
    }
    options.extend(usable.into_iter().map(|secret| DropdownOption {
        value: format!("{}:{}", secret.reference.id, secret.reference.revision),
        label: secret.definition.name,
    }));
    options
}

/// One server: turn it on, find its tools, allow them one by one.
#[allow(clippy::too_many_arguments)]
fn grants_modal(
    app: Signal<AppState>,
    g: Grants,
    mut draft: Signal<Option<Draft>>,
    mut grants: Signal<Option<Grants>>,
    mut action: Signal<Option<(run_view::Source, Action)>>,
    error: Signal<Option<String>>,
    blocked: bool,
    // Busy saving, and the view is still current.
    cancel_locked: bool,
    on_close: impl FnMut(()) + Clone + 'static,
    save_grants: EventHandler<()>,
) -> Element {
    let dirty = g.dirty();
    let at = location(&g.view.definition);
    let runnable = !at.is_empty();
    let subtitle = if runnable {
        at
    } else {
        "Needs a command".into()
    };
    let found = if g.view.discovery == DiscoveryState::Confirmed {
        format!("{} found", g.view.tools.len())
    } else {
        "Not checked yet".into()
    };
    let confirmed = g.view.discovery == DiscoveryState::Confirmed;
    let reference = g.view.reference.clone();
    let removal = g.view.reference.clone();
    let view = g.view.clone();
    let mut close = on_close.clone();
    let mut cancel = on_close;
    rsx! {
        SettingsModal { title: g.view.definition.label.clone(), subtitle, open: true, on_close: move |_| close(()),
            head_end: rsx! {
                SkSwitch { label: "On", value: g.enabled, disabled: blocked || !runnable,
                    on_change: move |on: bool| grants.with_mut(|g| if let Some(g) = g { g.enabled = on; g.activity.edited() }) }
            },
            footer: rsx! {
                Button { r#type: "button", class: "sk-btn danger", disabled: blocked || dirty,
                    onclick: move |_| action.set(Some((run_view::capture(app), Action::Remove(removal.clone())))), "Remove" }
                span { class: "settings-modal-grow" }
                Button { r#type: "button", class: "sk-btn", disabled: blocked || dirty || draft.peek().is_some(),
                    onclick: move |_| {
                        let (arguments, environment) = match &view.definition.transport {
                            McpTransport::Stdio { arguments, environment, .. } => (arguments.join("\n"), serde_json::to_string_pretty(environment).unwrap_or_else(|_| "[]".into())),
                            _ => (String::new(), "[]".into()),
                        };
                        draft.set(Some(Draft { source: run_view::capture(app), activity: Default::default(), expected: Some(view.reference.revision), definition: view.definition.clone(), json: None, arguments, environment }));
                    },
                    "Edit definition" }
                Button { r#type: "button", class: "sk-btn", disabled: cancel_locked, onclick: move |_| cancel(()), "Cancel" }
                Button { r#type: "button", class: "sk-btn primary", disabled: blocked || !dirty || g.activity.composing, onclick: move |_| save_grants.call(()), "Save" }
            },
            div { class: "sk-form mcp-tools",
                SkCard {
                    SkRow { title: "Tools", meta: found,
                        end: rsx! {
                            Button { r#type: "button", class: "sk-btn",
                                disabled: blocked || dirty || !g.view.enabled || !runnable || g.view.discovery == DiscoveryState::Pending,
                                onclick: move |_| action.set(Some((run_view::capture(app), Action::Discover(reference.clone(), crate::features::secrets::new_id())))),
                                "Find tools" }
                        } }
                }
                if !g.view.tools.is_empty() {
                    SkCard {
                        for tool in g.view.tools.clone() {
                            SkRow { key: "{tool.name}", title: tool_label(&tool.name), icon: "wrench", meta: tool.description.clone(),
                                end: rsx! {
                                    SkSwitch { label: format!("Allow {}", tool_label(&tool.name)), value: g.tools.contains(&tool.name), disabled: blocked || !confirmed,
                                        on_change: { let name = tool.name.clone(); move |on: bool| grants.with_mut(|g| if let Some(g) = g {
                                            g.tools.retain(|v| v != &name);
                                            if on { g.tools.push(name.clone()) }
                                            g.activity.edited()
                                        }) } }
                                } }
                        }
                    }
                }
                if let Some(message) = error() { p { role: "alert", class: "sk-alert", "{message}" } }
            }
        }
    }
}
