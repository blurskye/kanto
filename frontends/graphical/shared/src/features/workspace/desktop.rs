//! Desktop workspace choices. Phone chrome keeps its separate composition.
use super::{state, tab_id, Contexts, Scope, Tool};
use crate::{
    models::AppState,
    primitives::controls::{Button, Div},
};
use dioxus::prelude::*;

pub(super) const CHOICES: [Tool; 4] =
    [Tool::Browser, Tool::Terminal, Tool::Editor, Tool::Subagents];

fn shortcut(tool: Tool) -> &'static str {
    match tool {
        Tool::Browser => "B",
        Tool::Terminal => "T",
        Tool::Editor => "E",
        Tool::Subagents => "S",
        _ => "",
    }
}

#[component]
pub(super) fn ToolIcon(tool: Tool) -> Element {
    rsx! {
        svg { width: "15", height: "15", view_box: "0 0 24 24", fill: "none", stroke: "currentColor",
            stroke_width: "1.65", stroke_linecap: "round", stroke_linejoin: "round", "aria-hidden": "true",
            match tool {
                Tool::Browser => rsx! {
                    circle { cx: "12", cy: "12", r: "9" }
                    path { d: "M3 12h18M12 3a16 16 0 0 1 0 18 16 16 0 0 1 0-18" }
                },
                Tool::Terminal => rsx! { path { d: "m4 5 7 7-7 7m9 0h7" } },
                Tool::Editor => rsx! { path { d: "m8 6-6 6 6 6m8-12 6 6-6 6" } },
                Tool::Subagents => rsx! {
                    path { d: "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2m20 0v-2a4 4 0 0 0-3-3.87M16 3.13a4 4 0 0 1 0 7.75" }
                    circle { cx: "9", cy: "7", r: "4" }
                },
                _ => rsx! {},
            }
        }
    }
}

#[component]
pub(super) fn TabIcon(tool: Tool, icon: Option<String>) -> Element {
    let mut failed = use_signal(|| None::<String>);
    let source = icon.filter(|icon| {
        tool == Tool::Browser
            && (icon.starts_with("https://")
                || icon.starts_with("http://")
                || icon.starts_with("data:image/"))
            && failed.read().as_ref() != Some(icon)
    });
    rsx! {
        if let Some(source) = source {
            img { width: "14", height: "14", src: source.clone(), alt: "", draggable: "false",
                referrerpolicy: "no-referrer", onerror: move |_| failed.set(Some(source.clone())) }
        } else {
            ToolIcon { tool }
        }
    }
}

/// Ctrl+T opens the panel's New tab menu, as the + button does.
pub(crate) fn opens_new_tab(event: &KeyboardEvent) -> bool {
    event.modifiers() == Modifiers::CONTROL
        && !event.is_composing()
        && event.key().to_string().eq_ignore_ascii_case("t")
}

/// Opens the surface whose letter was pressed. True when the key was used.
pub(super) fn open_shortcut(
    app: Signal<AppState>,
    scope: &Scope,
    pane: u64,
    event: &KeyboardEvent,
) -> bool {
    if event.is_composing()
        || event
            .modifiers()
            .intersects(Modifiers::CONTROL | Modifiers::META | Modifiers::ALT)
    {
        return false;
    }
    let key = event.key().to_string();
    let Some(tool) = CHOICES
        .into_iter()
        .find(|tool| key.eq_ignore_ascii_case(shortcut(*tool)))
    else {
        return false;
    };
    if !Contexts::capture(&app.peek(), 0).available(tool) {
        return false;
    }
    event.prevent_default();
    event.stop_propagation();
    open(app, scope, pane, tool);
    true
}

fn open(mut app: Signal<AppState>, scope: &Scope, pane: u64, tool: Tool) {
    if !scope.current(&app.peek()) || state::blocked(&app.peek()) {
        return;
    }
    if let Some(next) = app.write().workspace.add(scope, tool) {
        crate::primitives::focus::current().request(&tab_id(pane, next));
    }
}

#[component]
pub(super) fn Surfaces(
    app: Signal<AppState>,
    scope: Scope,
    pane: u64,
    enabled: bool,
    composing: bool,
    menu: bool,
    on_pick: EventHandler<()>,
) -> Element {
    let context = Contexts::capture(&app.read(), 0);
    let key_scope = scope.clone();
    let choices: Vec<_> = CHOICES
        .into_iter()
        .filter(|tool| context.available(*tool))
        .collect();
    let key_choices = choices.clone();
    let mut highlighted = use_signal(|| 0_usize);
    rsx! {
        Div { class: if menu { "kanto-workspace-new-menu" } else { "kanto-desktop-surfaces" },
            role: if menu { "menu" } else { "group" }, aria_label: if menu { "New tab" } else { "Open a surface" },
            onkeydown: move |event: KeyboardEvent| {
                if !enabled || composing || event.is_composing() || event.modifiers().intersects(Modifiers::CONTROL | Modifiers::META | Modifiers::ALT) { return; }
                if menu && !key_choices.is_empty() {
                    let next = match event.key() {
                        Key::ArrowDown => Some((highlighted() + 1) % key_choices.len()),
                        Key::ArrowUp => Some((highlighted() + key_choices.len() - 1) % key_choices.len()),
                        Key::Home => Some(0),
                        Key::End => Some(key_choices.len() - 1),
                        _ => None,
                    };
                    if let Some(next) = next {
                        event.prevent_default(); event.stop_propagation(); highlighted.set(next);
                        crate::primitives::focus::current().request(&format!("workspace-{pane}-choice-{}", shortcut(key_choices[next])));
                        return;
                    }
                }
                if open_shortcut(app, &key_scope, pane, &event) { on_pick.call(()); }
            },
            if !menu { h2 { "Open a surface" } }
            for tool in CHOICES {
                {
                    let available = choices.contains(&tool);
                    let scope = scope.clone();
                    rsx! {
                        // The empty page lists the same surfaces; distinct ids keep the menu's focus in the menu.
                        Button { key: "{tool.label()}", id: format!("workspace-{pane}-{}-{}", if menu { "choice" } else { "surface" }, shortcut(tool)),
                            r#type: "button", role: if menu { "menuitem" } else { "button" },
                            disabled: !enabled || composing || !available,
                            title: if available { tool.label() } else { context.launch_note(tool).unwrap_or(tool.label()) },
                            onfocus: { let choices = choices.clone(); move |_| {
                                if let Some(index) = choices.iter().position(|choice| *choice == tool) { highlighted.set(index); }
                            } },
                            onclick: move |_| { open(app, &scope, pane, tool); on_pick.call(()); },
                            ToolIcon { tool }
                            span { "{tool.label()}" }
                            if let Some(hint) = context.launch_note(tool) {
                                small { class: "workspace-launch-hint", "{hint}" }
                            } else { kbd { "{shortcut(tool)}" } }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn NewTab(
    app: Signal<AppState>,
    scope: Scope,
    pane: u64,
    enabled: bool,
    composing: bool,
    /// Owned by the pane, so Ctrl+T anywhere in it opens this menu.
    expanded: Signal<bool>,
    #[props(default)] on_pick: Option<EventHandler<()>>,
) -> Element {
    let mut expanded = expanded;
    let trigger = format!("workspace-{pane}-new");
    let escape_trigger = trigger.clone();
    let close_trigger = trigger.clone();
    use_effect(use_reactive!(|enabled, composing| {
        if !enabled || composing {
            expanded.set(false);
        }
    }));
    use_effect(move || {
        if expanded() {
            crate::primitives::focus::current().request(&format!("workspace-{pane}-choice-B"));
        }
    });
    rsx! {
        Div { class: "kanto-workspace-new-wrap",
            onkeydown: move |event: KeyboardEvent| {
                if event.is_composing() || composing || !expanded() { return; }
                if event.key() == Key::Escape {
                    event.prevent_default(); event.stop_propagation(); expanded.set(false);
                    crate::primitives::focus::current().request(&escape_trigger);
                }
            },
            if expanded() {
                Button { class: "kanto-workspace-menu-backdrop", aria_label: "Close new tab menu", tabindex: "-1",
                    onclick: move |_| { expanded.set(false); crate::primitives::focus::current().request(&close_trigger); } }
            }
            Button { id: trigger, class: "kanto-workbench-new-tab", r#type: "button", aria_label: "New tab", title: "New tab",
                aria_haspopup: "menu", aria_expanded: expanded().to_string(), disabled: !enabled || composing,
                onclick: move |_| expanded.set(!expanded()), "+" }
            if expanded() {
                Surfaces { app, scope, pane, enabled, composing, menu: true, on_pick: move |_| { expanded.set(false); if let Some(on_pick) = on_pick { on_pick.call(()); } } }
            }
        }
    }
}
