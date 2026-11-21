//! Wide Extensions section: installed extensions as rows, an "Add" menu that also
//! opens the MCP dialogs, and a dialog per extension with its tools and versions.
use super::*;
use crate::features::mcp_settings::tool_label;
use crate::features::settings::kit::{
    MenuButton, MenuItem, MoreMenu, SkCard, SkRow, SkSection, SkSwitch,
};
use crate::features::settings_controls::SettingsModal;

pub(super) struct Page {
    pub app: Signal<AppState>,
    pub active: bool,
    pub items: Signal<Option<ExtensionPage>>,
    pub search: Signal<String>,
    pub package: Signal<Option<PackageDraft>>,
    pub editor_open: Signal<bool>,
    pub config: Signal<Option<ConfigDraft>>,
    pub error: Signal<Option<String>>,
    pub pending: Signal<bool>,
    pub refresh: Signal<u64>,
    pub flight: Signal<Edit>,
    pub loads: Signal<Edit>,
    pub removal: Signal<Option<(run_view::Source, Removal)>>,
    pub blocked: bool,
    pub retained: bool,
    pub stale: bool,
    pub mcp_intent: Option<Signal<Option<bool>>>,
    pub begin: EventHandler<bool>,
    pub save_package: EventHandler<()>,
    pub save_config: EventHandler<()>,
    pub start_update: EventHandler<ExtensionView>,
    pub load_versions: EventHandler<()>,
    pub removal_dialog: Element,
}

/// The row's second line: how many tools are allowed, then the version.
pub(super) fn row_meta(view: &ExtensionView) -> String {
    let what = if view.kind == ExtensionKind::Instructions {
        "Instructions".to_owned()
    } else {
        format!(
            "{} of {} tools allowed",
            view.granted_tools.len(),
            view.available_tools.len()
        )
    };
    format!("{what} · {}", view.version)
}

pub(super) fn page(page: Page) -> Element {
    let Page {
        app,
        active,
        items,
        mut search,
        package,
        mut editor_open,
        mut config,
        mut error,
        mut pending,
        mut refresh,
        mut flight,
        loads,
        removal,
        blocked,
        retained,
        stale,
        mcp_intent,
        begin,
        save_package,
        save_config,
        start_update,
        load_versions,
        removal_dialog,
    } = page;
    let busy = pending();
    let query = search().to_lowercase();
    let listed = items();
    let mut add_items = vec![MenuItem {
        value: "file".into(),
        label: "Extension from file…".into(),
        icon: None,
    }];
    if mcp_intent.is_some() {
        add_items.push(MenuItem {
            value: "server".into(),
            label: "MCP server…".into(),
            icon: None,
        });
        add_items.push(MenuItem {
            value: "json".into(),
            label: "Import JSON…".into(),
            icon: None,
        });
    }
    let open_package = editor_open().then(|| package()).flatten();
    let open_config = (editor_open() && open_package.is_none())
        .then(|| config())
        .flatten();
    let mut package = package;
    let mut discard_package = move |_: ()| {
        flight.set(Default::default());
        pending.set(false);
        package.set(None);
        editor_open.set(false);
        error.set(None);
        refresh += 1;
    };
    let discard_config = move |_: ()| {
        flight.set(Default::default());
        pending.set(false);
        config.set(None);
        editor_open.set(false);
        refresh += 1;
    };
    rsx! {
        style { dangerous_inner_html: crate::features::permissions_settings::TOOLS_CSS }
        section { class: "sk-page", inert: (!active).then_some(""),
            oncompositionstart: move |_| { package.with_mut(|d| if let Some(d) = d { d.activity.composition(true) }); config.with_mut(|d| if let Some(d) = d { d.activity.composition(true) }) },
            oncompositionend: move |_| { package.with_mut(|d| if let Some(d) = d { d.activity.composition(false) }); config.with_mut(|d| if let Some(d) = d { d.activity.composition(false) }) },
            SkSection { title: "Extensions",
                actions: rsx! {
                    MenuButton { label: "Add", items: add_items, disabled: blocked || retained,
                        on_pick: move |value: String| match value.as_str() {
                            "file" => begin.call(true),
                            "json" => if let Some(mut intent) = mcp_intent { intent.set(Some(true)) },
                            _ => if let Some(mut intent) = mcp_intent { intent.set(Some(false)) },
                        } }
                },
                if stale {
                    div { class: "sk-toolbar",
                        p { role: "alert", class: "sk-alert", "The machine changed. Discard your edits to continue." }
                        Button { r#type: "button", class: "sk-btn", onclick: move |_| { package.set(None); config.set(None); editor_open.set(false); refresh += 1; }, "Reload" }
                    }
                } else if let Some(message) = error().filter(|_| open_package.is_none() && open_config.is_none()) {
                    div { class: "sk-toolbar",
                        p { role: "alert", class: "sk-alert", "{message}" }
                        Button { r#type: "button", class: "sk-btn", disabled: busy, onclick: move |_| refresh += 1, "Retry" }
                    }
                }
                if let Some(listed) = listed {
                    if listed.items.len() > 4 || !query.is_empty() {
                        Input { class: "sk-input sk-list-search", r#type: "search", aria_label: "Search installed extensions", placeholder: "Search extensions",
                            value: search(), oninput: move |e: FormEvent| search.set(e.value()) }
                    }
                    SkCard {
                        for v in listed.items.iter().filter(|v| format!("{} {} {}", v.name, v.reference.id, v.version).to_lowercase().contains(&query)).cloned() {
                            SkRow { key: "{v.reference.id}", title: v.name.clone(), icon: "puzzle", meta: row_meta(&v),
                                onclick: (!blocked && !retained).then(|| { let v = v.clone(); EventHandler::new(move |()| {
                                    editor_open.set(true);
                                    config.set(Some(ConfigDraft { source: run_view::capture(app), activity: Default::default(), enabled: v.enabled, grants: v.granted_tools.clone(), instructions: v.instructions_granted, versions_more: v.versions.len() == 32, view: v.clone() }));
                                }) }),
                                end: rsx! { if !v.enabled { span { class: "sk-chip", "Off" } } },
                            }
                        }
                        if listed.items.is_empty() { div { class: "sk-empty", "No extensions" } }
                    }
                    if let Some(after) = listed.next_after {
                        Button { r#type: "button", class: "sk-btn ghost sk-more", disabled: busy,
                            onclick: move |_| {
                                let source = run_view::capture(app);
                                let after = after.clone();
                                let generation = loads.peek().clone();
                                let mut items = items;
                                spawn(async move {
                                    let r = match source.endpoint() { Ok(e) => e.list_extensions(Some(after)).await, Err(e) => Err(e) };
                                    if !source.current() || *loads.peek() != generation { return; }
                                    match r {
                                        Ok(next) => items.with_mut(|p| if let Some(p) = p {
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
                    p { role: "status", class: "sk-note", "Loading installed extensions…" }
                }
            }
        }
        if let Some(d) = open_package {
            SettingsModal {
                title: if d.expected.is_some() { "Update extension" } else if d.wasm { "Extension from file" } else { "Add extension" },
                large: true, open: true, on_close: move |_| if !busy || stale { discard_package(()) },
                footer: rsx! {
                    span { class: "settings-modal-grow" }
                    Button { r#type: "button", class: "sk-btn", disabled: busy && !stale, onclick: move |_| discard_package(()), "Cancel" }
                    Button { r#type: "button", class: "sk-btn primary", disabled: blocked || d.activity.composing || (d.wasm && d.json.trim().is_empty()),
                        onclick: move |_| save_package.call(()), if d.expected.is_some() { "Save" } else { "Add" } }
                },
                div { class: "sk-form",
                    if d.wasm {
                        ExtensionFileInput { package, error, disabled: blocked, desktop: true }
                    } else {
                        div { class: "sk-grid",
                            label { class: "sk-field", span { "Name" }
                                Input { class: "sk-input", value: d.name.clone(), disabled: blocked,
                                    oninput: move |e: FormEvent| package.with_mut(|d| if let Some(d) = d { d.name = e.value(); d.activity.edited() }) }
                            }
                            label { class: "sk-field", span { "Version" }
                                Input { class: "sk-input", value: d.version.clone(), disabled: blocked,
                                    oninput: move |e: FormEvent| package.with_mut(|d| if let Some(d) = d { d.version = e.value(); d.activity.edited() }) }
                            }
                        }
                        label { class: "sk-field", span { "Instructions" }
                            Textarea { class: "sk-input", rows: "9", value: d.text.clone(), disabled: blocked || d.text.contains('\r'),
                                oninput: move |e: FormEvent| package.with_mut(|d| if let Some(d) = d { d.text = e.value(); d.activity.edited() }) }
                        }
                    }
                    if let Some(message) = error() { p { role: "alert", class: "sk-alert", "{message}" } }
                }
            }
        }
        if let Some(d) = open_config {
            {config_modal(app, d, config, removal, error, blocked, busy && !stale, discard_config, save_config, start_update, load_versions)}
        }
        {removal_dialog}
    }
}

/// One extension: On in the header with Update and Uninstall behind "⋯", its
/// tools to allow, and earlier installs to restore.
#[allow(clippy::too_many_arguments)]
fn config_modal(
    app: Signal<AppState>,
    d: ConfigDraft,
    mut config: Signal<Option<ConfigDraft>>,
    mut removal: Signal<Option<(run_view::Source, Removal)>>,
    error: Signal<Option<String>>,
    blocked: bool,
    cancel_locked: bool,
    on_close: impl FnMut(()) + Clone + 'static,
    save_config: EventHandler<()>,
    start_update: EventHandler<ExtensionView>,
    load_versions: EventHandler<()>,
) -> Element {
    let dirty = d.dirty();
    let instructions = d.view.kind == ExtensionKind::Instructions;
    let view = d.view.clone();
    let reference = d.view.reference.clone();
    let mut close = on_close.clone();
    let mut cancel = on_close;
    let mut menu = vec![MenuItem {
        value: "update".into(),
        label: "Update".into(),
        icon: None,
    }];
    menu.push(MenuItem {
        value: "uninstall".into(),
        label: "Uninstall".into(),
        icon: None,
    });
    rsx! {
        SettingsModal { title: d.view.name.clone(), open: true, on_close: move |_| close(()),
            head_end: rsx! {
                span { class: "ext-version", "{d.view.version}" }
                SkSwitch { label: "On", value: d.enabled, disabled: blocked,
                    on_change: move |on: bool| config.with_mut(|d| if let Some(d) = d {
                        d.enabled = on;
                        if d.view.kind == ExtensionKind::Instructions { d.instructions = on; }
                        d.activity.edited()
                    }) }
                MoreMenu { items: menu, disabled: blocked || dirty,
                    on_pick: move |value: String| if value == "update" {
                        start_update.call(view.clone())
                    } else {
                        removal.set(Some((run_view::capture(app), Removal::Uninstall(reference.clone()))))
                    } }
            },
            footer: rsx! {
                span { class: "settings-modal-grow" }
                Button { r#type: "button", class: "sk-btn", disabled: cancel_locked, onclick: move |_| cancel(()), "Cancel" }
                Button { r#type: "button", class: "sk-btn primary", disabled: blocked || !dirty || d.activity.composing, onclick: move |_| save_config.call(()), "Save" }
            },
            div { class: "sk-form",
                if instructions {
                    InstructionsText { app, reference: d.view.reference.clone() }
                }
                if !d.view.available_tools.is_empty() {
                    SkCard {
                        for tool in d.view.available_tools.clone() {
                            SkRow { key: "{tool}", title: tool_label(&tool), icon: "wrench",
                                end: rsx! {
                                    SkSwitch { label: format!("Allow {}", tool_label(&tool)), value: d.grants.contains(&tool), disabled: blocked,
                                        on_change: { let tool = tool.clone(); move |on: bool| config.with_mut(|d| if let Some(d) = d {
                                            d.grants.retain(|v| v != &tool);
                                            if on { d.grants.push(tool.clone()) }
                                            d.activity.edited()
                                        }) } }
                                } }
                        }
                    }
                }
                if !d.view.versions.is_empty() {
                    div { class: "sk-section-head", h2 { "Versions" } }
                    SkCard {
                        SkRow { title: d.view.version.clone(), meta: format!("Install {}", d.view.reference.revision),
                            end: rsx! { span { class: "sk-note", "Current" } } }
                        for revision in d.view.versions.iter().copied().filter(|r| *r != d.view.reference.revision) {
                            SkRow { key: "{revision}", title: format!("Install {revision}"),
                                end: rsx! {
                                    Button { r#type: "button", class: "sk-btn", disabled: blocked || dirty,
                                        onclick: { let r = d.view.reference.clone(); move |_| removal.set(Some((run_view::capture(app), Removal::Rollback(r.clone(), revision)))) },
                                        "Restore" }
                                } }
                        }
                    }
                    if d.versions_more {
                        Button { r#type: "button", class: "sk-btn ghost", disabled: blocked, onclick: move |_| load_versions.call(()), "Load older versions" }
                    }
                }
                if let Some(message) = error() { p { role: "alert", class: "sk-alert", "{message}" } }
            }
        }
    }
}

/// The saved instruction text, read when the dialog opens.
#[component]
fn InstructionsText(app: Signal<AppState>, reference: ExtensionRef) -> Element {
    let text = use_resource(use_reactive!(|reference| async move {
        let source = run_view::capture(app);
        match source.endpoint() {
            Ok(e) => e.inspect_extension_instructions(reference).await,
            Err(e) => Err(e),
        }
    }));
    let body = match text() {
        None => return rsx! {},
        Some(Ok(text)) if text.trim().is_empty() => "No instructions".to_owned(),
        Some(Ok(text)) => text,
        Some(Err(_)) => {
            return rsx! { p { role: "alert", class: "sk-alert", "Couldn't load the instructions." } }
        }
    };
    rsx! { div { class: "sk-field", span { "Instructions" } pre { class: "sk-code ext-instructions", "{body}" } } }
}
