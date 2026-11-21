use crate::primitives::controls::{Button, Div, Input};
use dioxus::prelude::*;

use crate::features::provider_catalog::state::RuntimePickerView as RuntimePickerKind;

pub(crate) mod access;
pub(crate) mod context;
pub(crate) mod dictation;
pub(crate) mod layout;
pub(crate) mod slash;
pub(crate) mod usage;

/// Context flag provided by the desktop runtime control so nested pickers can
/// render their cascading submenu state. Shared because RuntimePicker reads it.
#[derive(Clone, Copy)]
pub(crate) struct Cascading {
    pub available: Memo<bool>,
    pub selected: Memo<Option<RuntimePickerKind>>,
    pub hovered: Signal<bool>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct RuntimePickerOption {
    pub value: String,
    pub label: String,
    pub detail: String,
    pub notice: Option<String>,
}

#[derive(Clone)]
struct VisibleRuntimeOption {
    value: String,
    label: String,
    detail: String,
    group: String,
    shortcut: String,
    starts_group: bool,
    notice: Option<String>,
}

pub(crate) fn model_picker_value(provider_id: &str, model_id: &str) -> String {
    serde_json::to_string(&(provider_id, model_id)).unwrap_or_default()
}

pub(crate) fn parse_model_picker_value(value: &str) -> Option<(String, String)> {
    serde_json::from_str(value).ok()
}

#[component]
pub(crate) fn RuntimePicker(
    kind: RuntimePickerKind,
    label: String,
    aria_label: String,
    open: bool,
    disabled: bool,
    options: Vec<RuntimePickerOption>,
    selected_value: String,
    on_toggle: EventHandler<()>,
    on_close: EventHandler<()>,
    on_select: EventHandler<String>,
    #[props(default)] app: Option<Signal<crate::models::AppState>>,
    #[props(default)] action_error: Option<String>,
    #[props(default)] reports: Vec<String>,
    #[props(default)] refreshing: bool,
    #[props(default)] selection_disabled: bool,
    #[props(default)] nested: bool,
    /// Hide the trigger (mobile shows the value in its own sheet) while keeping
    /// the menu; the hidden-trigger menu becomes a centered mobile sheet.
    #[props(default = true)]
    trigger: bool,
    #[props(default)] initial_focus: bool,
    #[props(default)] pool_selected: bool,
    #[props(default)] has_pools: bool,
    #[props(default = VNode::empty())] pool_choices: Element,
    #[props(default = VNode::empty())] footer: Element,
    /// A muted note after the trigger label; the worktree trigger uses it to
    /// say the chat writes in its own worktree.
    #[props(default)]
    trigger_note: Option<String>,
) -> Element {
    let wide = crate::routes::use_wide_layout();
    let mut query = use_signal(String::new);
    let mut provider_group = use_signal(|| {
        if pool_selected {
            "__pools__".into()
        } else {
            parse_model_picker_value(&selected_value)
                .map(|(provider, _)| provider)
                .unwrap_or_default()
        }
    });
    let mut favorites = use_signal(Vec::<String>::new);
    let mut favorites_ready = use_signal(|| false);
    let mut favorites_saving = use_signal(|| false);
    let mut favorites_error = use_signal(|| None::<String>);
    let favorites_scope = app.map(|app| {
        let state = app.read();
        (
            state.auth.owner_identity(),
            state.auth.selection_epoch.clone(),
            state.runtime.selection_epoch.clone(),
            state.chat.selected_chat,
            state.chat.attachment_epoch,
            state.projects.selected_id.clone(),
        )
    });
    let _favorites_read = use_resource(use_reactive!(|(favorites_scope, nested, kind)| {
        let _ = &favorites_scope;
        let source = app.map(crate::features::run_view::capture);
        async move {
            if !nested || kind != RuntimePickerKind::Model {
                return;
            }
            let mut delay = std::time::Duration::from_millis(250);
            while source.as_ref().is_none_or(|source| source.current()) {
                use crate::platform::preferences::{self, Preference};
                let result = match preferences::load(Preference::FavoriteModels).await {
                    Ok(Some(raw)) => {
                        serde_json::from_str::<Vec<String>>(&raw).map_err(|_| String::new())
                    }
                    Ok(None) => Ok(Vec::new()),
                    Err(error) => Err(error),
                };
                if source.as_ref().is_some_and(|source| !source.current()) {
                    return;
                }
                if apply_favorites_read(&mut favorites.write(), result) {
                    favorites_ready.set(true);
                    return;
                }
                futures_timer::Delay::new(delay).await;
                delay = (delay * 2).min(std::time::Duration::from_secs(5));
            }
        }
    }));
    let toggle_favorite = use_callback(move |value: String| {
        if !favorites_ready() || favorites_saving() {
            return;
        }
        let next = toggled_favorite(&favorites.peek(), &value);
        favorites_saving.set(true);
        spawn(async move {
            use crate::platform::preferences::{self, Preference};
            let result = match serde_json::to_string(&next) {
                Ok(raw) => preferences::save(Preference::FavoriteModels, raw).await,
                Err(error) => Err(error.to_string()),
            };
            match result {
                Ok(()) => {
                    favorites.set(next);
                    favorites_error.set(None);
                }
                Err(_) => {
                    favorites_error.set(Some("Couldn't save your favorites. Try again.".into()))
                }
            }
            favorites_saving.set(false);
        });
    });
    let mut highlighted_index = use_signal(|| 0_usize);
    let initial_selected = selected_value.clone();
    let initial_options = options.clone();
    use_effect(use_reactive!(|open| {
        if open && nested {
            if kind == RuntimePickerKind::Model {
                let group = if pool_selected {
                    "__pools__".to_owned()
                } else {
                    parse_model_picker_value(&initial_selected)
                        .map(|(provider, _)| provider)
                        .unwrap_or_default()
                };
                let index = initial_options
                    .iter()
                    .filter(|option| {
                        parse_model_picker_value(&option.value)
                            .is_some_and(|(provider, _)| provider == group)
                    })
                    .position(|option| option.value == initial_selected)
                    .unwrap_or(0);
                provider_group.set(group);
                highlighted_index.set(index);
            } else {
                highlighted_index.set(
                    initial_options
                        .iter()
                        .position(|option| option.value == initial_selected)
                        .unwrap_or(0),
                );
            }
        }
    }));
    let mut composing = use_signal(|| false);
    let mut trigger_element = use_signal(|| None::<MountedEvent>);
    let mut mounted = use_signal(std::collections::BTreeMap::<String, MountedEvent>::new);
    use_effect(use_reactive!(|open| {
        if !open {
            composing.set(false);
            mounted.write().clear();
        }
    }));
    let cascading = try_use_context::<Cascading>();
    let replacing = nested
        && cascading.is_some_and(|layout| !(layout.available)() && (layout.selected)().is_some());
    let inactive = replacing && cascading.is_some_and(|layout| (layout.selected)() != Some(kind));
    let searchable = nested
        || matches!(
            kind,
            RuntimePickerKind::Project
                | RuntimePickerKind::Agent
                | RuntimePickerKind::Model
                | RuntimePickerKind::Worktree
        );
    let trigger_label = if kind == RuntimePickerKind::Project && !wide {
        format!("Project: {label}")
    } else {
        label.clone()
    };
    let needle = query().trim().to_lowercase();
    let with_strip = nested && kind == RuntimePickerKind::Model;
    let mut providers = Vec::<(String, String)>::new();
    if with_strip {
        for option in &options {
            if let Some((id, _)) = parse_model_picker_value(&option.value) {
                if !providers.iter().any(|(provider, _)| provider == &id) {
                    providers.push((id, runtime_option_metadata(kind, &option.detail).0));
                }
            }
        }
    }
    let filter_provider = with_strip && providers.iter().any(|(id, _)| *id == provider_group());
    let keyboard_groups = std::iter::once(String::new())
        .chain(has_pools.then(|| "__pools__".to_owned()))
        .chain(providers.iter().map(|(id, _)| id.clone()))
        .collect::<Vec<_>>();
    let pool_keyboard_groups = keyboard_groups.clone();
    let mut previous_group = String::new();
    let visible_options = options
        .into_iter()
        .filter(|option| {
            if with_strip && provider_group().is_empty() && needle.is_empty() {
                favorites.read().contains(&option.value)
            } else {
                !filter_provider
                    || !needle.is_empty()
                    || parse_model_picker_value(&option.value)
                        .is_some_and(|(provider, _)| provider == provider_group())
            }
        })
        .filter(|option| {
            needle.is_empty()
                || option.label.to_lowercase().contains(&needle)
                || option.detail.to_lowercase().contains(&needle)
                || (nested
                    && kind == RuntimePickerKind::Model
                    && option.value.to_lowercase().contains(&needle))
        })
        .take(if nested { usize::MAX } else { 10 })
        .map(|option| {
            let (group, shortcut) = runtime_option_metadata(kind, &option.detail);
            let starts_group = group != previous_group;
            previous_group.clone_from(&group);
            let label = option.label;
            VisibleRuntimeOption {
                value: option.value,
                label,
                detail: option.detail,
                group,
                shortcut,
                starts_group,
                notice: option.notice,
            }
        })
        .collect::<Vec<_>>();
    let visible_ids = visible_options
        .iter()
        .map(|option| option.value.clone())
        .collect::<Vec<_>>();
    use_effect(use_reactive!(|visible_ids| {
        mounted.write().retain(|id, _| visible_ids.contains(id));
    }));
    let has_visible_options = !visible_options.is_empty();
    let highlighted = highlighted_index().min(visible_options.len().saturating_sub(1));
    let keyboard_options = visible_options.clone();
    let trigger_options = visible_options.clone();
    let (root_class, menu_class, heading) = match kind {
        RuntimePickerKind::Project => (
            "composer-picker composer-picker-project",
            "dropdown-menu-up absolute bottom-[calc(100%+5px)] left-0 z-30 w-[360px] max-w-[calc(100vw-48px)] origin-bottom-left overflow-hidden rounded-xl border border-kanto-border bg-kanto-panel p-1.5 text-kanto-primary shadow-[0_18px_50px_rgb(0_0_0/.22)]",
            "Project",
        ),
        RuntimePickerKind::Agent => (
            "composer-picker",
            "dropdown-menu-up absolute bottom-[calc(100%+5px)] right-0 z-30 w-[360px] max-w-[calc(100vw-24px)] max-[1000px]:w-[210px] origin-bottom-right overflow-hidden rounded-xl border border-kanto-border bg-kanto-panel p-1.5 text-kanto-primary shadow-[0_18px_50px_rgb(0_0_0/.22)]",
            "Agent",
        ),
        RuntimePickerKind::Model => (
            "composer-picker composer-picker-model",
            "dropdown-menu-up absolute bottom-[calc(100%+5px)] right-0 z-30 w-[400px] max-w-[calc(100vw-24px)] max-[1000px]:w-[210px] origin-bottom-right overflow-hidden rounded-xl border border-kanto-border bg-kanto-panel p-1.5 text-kanto-primary shadow-[0_18px_50px_rgb(0_0_0/.22)]",
            "Model",
        ),
        RuntimePickerKind::Variant => (
            "composer-picker",
            "dropdown-menu-up absolute bottom-[calc(100%+4px)] right-0 z-30 max-h-[min(280px,calc(var(--kanto-viewport-height,_100dvh)_-_160px))] w-[220px] max-[1000px]:w-[210px] origin-bottom-right overflow-y-auto rounded-md border border-kanto-border bg-kanto-panel p-1 text-kanto-primary shadow-[0_12px_38px_rgb(0_0_0/.20)]",
            "Thinking variant",
        ),
        RuntimePickerKind::Speed => (
            "composer-picker",
            "dropdown-menu-up absolute bottom-[calc(100%+4px)] right-0 z-30 max-h-[min(280px,calc(var(--kanto-viewport-height,_100dvh)_-_160px))] w-[220px] max-[1000px]:w-[210px] origin-bottom-right overflow-y-auto rounded-md border border-kanto-border bg-kanto-panel p-1 text-kanto-primary shadow-[0_12px_38px_rgb(0_0_0/.20)]",
            "Speed",
        ),
        RuntimePickerKind::Worktree => (
            "composer-picker composer-picker-worktree",
            "dropdown-menu-up absolute bottom-[calc(100%+5px)] right-0 z-30 w-[360px] max-w-[calc(100vw-48px)] origin-bottom-right overflow-hidden rounded-xl border border-kanto-border bg-kanto-panel p-1.5 text-kanto-primary shadow-[0_18px_50px_rgb(0_0_0/.22)]",
            "Worktree",
        ),
    };
    let (root_class, menu_class, heading) = if !trigger {
        (
            "contents",
            "mobile-project-sheet fixed inset-x-2 bottom-[calc(env(safe-area-inset-bottom,0px)+10px)] z-[3300] max-h-[70vh] overflow-y-auto rounded-2xl border border-kanto-border bg-kanto-panel p-1.5 text-kanto-primary shadow-[0_18px_50px_rgb(0_0_0/.35)]",
            heading,
        )
    } else if nested {
        (
            "runtime-row-picker",
            "runtime-submenu",
            match kind {
                RuntimePickerKind::Variant => "Effort",
                RuntimePickerKind::Speed => "Speed",
                _ => heading,
            },
        )
    } else {
        (root_class, menu_class, heading)
    };
    let list_id = format!("runtime-{heading}-options");
    let search_heading = match kind {
        RuntimePickerKind::Project => "projects",
        RuntimePickerKind::Worktree => "worktrees",
        _ => heading,
    };

    rsx! {
        Div { class: root_class, inert: inactive.then_some("true"),
            onkeydown: move |event: KeyboardEvent| {
                if event.is_composing() || composing() { return; }
                let key = if nested { crate::components::desktop::navigation::picker_key(event.key(), event.modifiers()) } else { event.key() };
                if open && with_strip && provider_group.peek().as_str() == "__pools__" && event.default_action_enabled()
                    && matches!(key, Key::Tab | Key::ArrowLeft | Key::ArrowRight) {
                    let next = next_runtime_group(&pool_keyboard_groups, &provider_group.peek(), key == Key::ArrowLeft || (key == Key::Tab && event.modifiers().contains(Modifiers::SHIFT)), key == Key::Tab);
                    if let Some(next) = next {
                        event.prevent_default(); event.stop_propagation();
                        provider_group.set(next); query.set(String::new()); highlighted_index.set(0);
                        crate::primitives::focus::request("Search Model");
                    }
                }
                if open && (key == Key::Escape || (nested && key == Key::ArrowLeft && query.peek().is_empty())) && event.default_action_enabled() {
                    event.prevent_default();
                    event.stop_propagation();
                    on_close.call(());
                    restore_mounted_focus(trigger_element());
                }
            },
            if open && !nested {
                Button {
                    class: "fixed inset-0 z-20 cursor-default border-0 bg-transparent",
                    aria_label: "Close {heading} picker",
                    onclick: move |_| {
                        on_close.call(());
                        restore_mounted_focus(trigger_element());
                    },
                }
            }
            Button {
                class: if !trigger { "hidden" } else if nested { "runtime-category" } else if open {
                    "composer-picker-trigger relative z-30 inline-flex h-8 w-full cursor-pointer items-center gap-1.5 rounded-md border border-kanto-border bg-kanto-raised px-2 text-[13px] text-kanto-primary outline-none shadow-[0_0_0_2px_rgb(47_128_237/.10)] focus-visible:border-kanto-accent disabled:cursor-default disabled:opacity-50"
                } else {
                    "composer-picker-trigger relative z-30 inline-flex h-8 w-full cursor-pointer items-center gap-1.5 rounded-md border border-transparent bg-transparent px-2 text-[13px] text-kanto-secondary outline-none transition-[background-color,border-color] duration-150 hover:border-kanto-border hover:bg-kanto-hover hover:text-kanto-primary focus-visible:border-kanto-accent disabled:cursor-default disabled:opacity-50 disabled:hover:bg-transparent"
                },
                r#type: "button", inert: replacing.then_some("true"),
                title: format!("{aria_label}: {label}"),
                aria_label: aria_label,
                aria_haspopup: if kind == RuntimePickerKind::Project { "dialog" } else { "menu" },
                aria_expanded: open,
                autofocus: initial_focus,
                disabled,
                onmounted: move |event: MountedEvent| trigger_element.set(Some(event)),
                onmouseenter: move |_| {
                    if nested && !disabled && !open && cascading.is_some_and(|layout| (layout.available)()) {
                        if let Some(mut layout) = cascading { layout.hovered.set(true); }
                        query.set(String::new());
                        highlighted_index.set(0);
                        on_toggle.call(());
                    }
                },
                onclick: move |event: MouseEvent| {
                    event.stop_propagation();
                    if let Some(mut layout) = cascading { layout.hovered.set(false); }
                    if !open {
                        query.set(String::new());
                        highlighted_index.set(0);
                    }
                    // Hover can precede a mouse click or a synthesized touch click.
                    // Clicking an already-open category must not toggle it shut.
                    if !nested || !open { on_toggle.call(()); }
                },
                onkeydown: move |event: KeyboardEvent| {
                    if event.is_composing() { return; }
                    if let Some(mut layout) = cascading { layout.hovered.set(false); }
                    match event.key() {
                    Key::Character(key) if nested && !open && !key.trim().is_empty()
                        && !event.modifiers().intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META) => {
                        event.prevent_default(); event.stop_propagation();
                        query.set(key); highlighted_index.set(0); on_toggle.call(());
                    }
                    Key::ArrowRight if nested && !open => {
                        event.prevent_default(); event.stop_propagation();
                        query.set(String::new()); highlighted_index.set(0); on_toggle.call(());
                    }
                    Key::ArrowDown => {
                        event.prevent_default();
                        if open && !trigger_options.is_empty() {
                            highlighted_index.set(
                                (highlighted_index() + 1).min(trigger_options.len() - 1),
                            );
                        } else if !open {
                            query.set(String::new());
                            highlighted_index.set(0);
                            on_toggle.call(());
                        }
                    }
                    Key::ArrowUp => {
                        event.prevent_default();
                        if open {
                            highlighted_index.set(highlighted_index().saturating_sub(1));
                        } else {
                            query.set(String::new());
                            highlighted_index.set(trigger_options.len().saturating_sub(1));
                            on_toggle.call(());
                        }
                    }
                    Key::Enter if open && !searchable && !selection_disabled => {
                        event.prevent_default();
                        if let Some(option) = trigger_options.get(highlighted_index()) {
                            on_select.call(option.value.clone());
                            restore_mounted_focus(trigger_element());
                        }
                    }
                    _ => {}
                    }
                },
                if nested { span { class: "runtime-category-name", "{heading}" } }
                if kind == RuntimePickerKind::Worktree && trigger_note.is_some() { WorktreeIcon {} }
                else if matches!(kind, RuntimePickerKind::Project | RuntimePickerKind::Worktree) { RuntimeCommandIcon { kind } }
                span { class: "composer-picker-label", "{trigger_label}" }
                if let Some(note) = &trigger_note { span { class: "composer-worktree", "{note}" } }
                svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, class: if open { "size-3 shrink-0 rotate-180 text-kanto-muted transition-transform duration-150" } else { "size-3 shrink-0 text-kanto-muted transition-transform duration-150" }, view_box: "0 0 24 24",
                    path { d: "m7 10 5 5 5-5" }
                }
            }
            if open {
                Div { class: "composer-runtime-menu {menu_class}", "data-provider-strip": with_strip.to_string(), role: if nested { "group" } else if matches!(kind, RuntimePickerKind::Project | RuntimePickerKind::Worktree) { "dialog" } else { "menu" }, aria_label: heading,
                    if with_strip {
                        Div { class: "runtime-strip", role: "group", aria_label: "Providers",
                            Button { class: "runtime-strip-item", tabindex: "-1", aria_label: "Favorites", title: "Favorites", aria_pressed: provider_group().is_empty() && query().is_empty(),
                                onclick: move |_| { provider_group.set(String::new()); query.set(String::new()); highlighted_index.set(0); crate::primitives::focus::request("Search Model"); },
                                svg { view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.65", width: "16", height: "16", path { d: "m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-3-5.6 3 1.1-6.2L3 9.6l6.2-.9L12 3Z" } }
                            }
                            span { class: "runtime-strip-line", aria_hidden: "true" }
                            if has_pools {
                                Button { class: "runtime-strip-item", tabindex: "-1", aria_label: "Pools", title: "Pools", aria_pressed: provider_group() == "__pools__",
                                    onclick: move |_| { provider_group.set("__pools__".into()); query.set(String::new()); highlighted_index.set(0); },
                                    svg { view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.65", width: "16", height: "16", path { d: "m12 3 10 5-10 5L2 8l10-5Zm-10 9 10 5 10-5M2 16l10 5 10-5" } }
                                }
                            }
                            for (provider, name) in providers {
                                Button { class: "runtime-strip-item", tabindex: "-1", aria_label: name.clone(), title: name.clone(), aria_pressed: provider_group() == provider && query().is_empty(),
                                    onclick: { let provider = provider.clone(); move |_| { provider_group.set(provider.clone()); query.set(String::new()); highlighted_index.set(0); crate::primitives::focus::request("Search Model"); } },
                                    if let Some(provider) = kanto_contracts::providers::inventory::find_provider(&provider) {
                                        crate::features::provider_settings::ProviderLogo { logo_svg: provider.logo_svg }
                                    } else { span { "{name.chars().next().unwrap_or('?')}" } }
                                }
                            }
                        }
                    }
                    Div { class: if with_strip { "runtime-submenu-main" } else { "contents" },
                    if with_strip && provider_group() == "__pools__" {
                        Button { class: "runtime-back", onclick: move |_| { provider_group.set(String::new()); crate::primitives::focus::request("Search Model"); }, "‹ Back" }
                        {pool_choices}
                    } else {
                    if nested {
                        Button { class: "runtime-back", r#type: "button", onclick: move |_| { on_close.call(()); restore_mounted_focus(trigger_element()); }, "‹ Back" }
                    }
                    if !searchable { Div { class: "composer-picker-heading px-2 pb-1.5 pt-1 text-[10px] font-medium tracking-[0.03em] text-kanto-muted", "{heading}" } }
                    if searchable {
                        Div { class: if nested { "runtime-search" } else { "composer-project-search mb-1.5 flex h-10 items-center gap-2 rounded-lg border border-kanto-border bg-kanto-input px-3" },
                            svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, class: "pointer-events-none size-4 shrink-0 text-kanto-muted", view_box: "0 0 24 24",
                                circle { cx: "11", cy: "11", r: "7" }
                                path { d: "m20 20-3.4-3.4" }
                            }
                        Input {
                            class: "h-5 min-w-0 flex-1 border-0 bg-transparent p-0 text-[13px] leading-5 text-kanto-primary outline-none placeholder:text-kanto-muted",
                            r#type: "search",
                            aria_label: "Search {search_heading}",
                            placeholder: if kind == RuntimePickerKind::Model { "Search models…".to_owned() } else if wide && matches!(kind, RuntimePickerKind::Project | RuntimePickerKind::Worktree) { format!("Search {search_heading}") } else { format!("Search {search_heading}…") },
                            autofocus: true,
                            role: if nested { Some("combobox") } else { None },
                            aria_autocomplete: if nested { Some("list") } else { None },
                            aria_expanded: if nested { Some("true") } else { None },
                            aria_controls: if nested { Some(list_id.clone()) } else { None },
                            aria_activedescendant: if nested && has_visible_options { Some(format!("{list_id}-{highlighted}")) } else { None },
                            value: "{query}",
                            oncompositionstart: move |_| composing.set(true),
                            oncompositionend: move |_| composing.set(false),
                            oninput: move |event: FormEvent| {
                                query.set(event.value());
                                highlighted_index.set(0);
                            },
                            onkeydown: move |event: KeyboardEvent| {
                                if event.is_composing() || composing() { return; }
                                let key = if nested { crate::components::desktop::navigation::picker_key(event.key(), event.modifiers()) } else { event.key() };
                                match key.clone() {
                                Key::Tab if with_strip => {
                                    event.prevent_default(); event.stop_propagation();
                                    let next = next_runtime_group(&keyboard_groups, &provider_group.peek(), event.modifiers().contains(Modifiers::SHIFT), true);
                                    if let Some(next) = next {
                                        provider_group.set(next); query.set(String::new()); highlighted_index.set(0);
                                    }
                                }
                                Key::ArrowLeft | Key::ArrowRight if with_strip && query.peek().is_empty() => {
                                    let next = next_runtime_group(&keyboard_groups, &provider_group.peek(), key == Key::ArrowLeft, false);
                                    if let Some(next) = next {
                                        event.prevent_default(); event.stop_propagation();
                                        provider_group.set(next); highlighted_index.set(0);
                                    }
                                }
                                Key::Character(key) if with_strip && !selection_disabled && !event.is_auto_repeating() && event.modifiers().intersects(Modifiers::CONTROL | Modifiers::META) => {
                                    if key.eq_ignore_ascii_case("d") {
                                        event.prevent_default(); event.stop_propagation();
                                        if let Some(option) = keyboard_options.get(highlighted) { toggle_favorite.call(option.value.clone()); }
                                    } else if let Some(index) = key.parse::<usize>().ok().filter(|index| (1..=9).contains(index)) {
                                        event.prevent_default();
                                        if let Some(option) = keyboard_options.get(index - 1) { on_select.call(option.value.clone()); restore_mounted_focus(trigger_element()); }
                                    }
                                }
                                Key::Enter if !selection_disabled && !event.is_auto_repeating() => {
                                    event.prevent_default();
                                    if let Some(option) = keyboard_options.get(highlighted) {
                                        on_select.call(option.value.clone());
                                        restore_mounted_focus(trigger_element());
                                    }
                                }
                                Key::ArrowDown | Key::ArrowUp => {
                                    event.prevent_default();
                                    if keyboard_options.is_empty() { return; }
                                    let index = if key == Key::ArrowDown { (highlighted + 1).min(keyboard_options.len() - 1) } else { highlighted.saturating_sub(1) };
                                    highlighted_index.set(index);
                                    if let Some(node) = keyboard_options.get(index).and_then(|option| mounted.peek().get(&option.value).cloned()) {
                                        spawn(async move {
                                            let _ = node.scroll_to_with_options(ScrollToOptions {
                                                behavior: ScrollBehavior::Instant, vertical: ScrollLogicalPosition::Nearest, horizontal: ScrollLogicalPosition::Nearest,
                                            }).await;
                                        });
                                    }
                                }
                                _ => {}
                                }
                            },
                            onclick: move |event: MouseEvent| event.stop_propagation(),
                        }
                        }
                    }
                    Div { class: if searchable { "composer-picker-options min-h-0 overflow-x-hidden overflow-y-auto scroll-py-1" } else { "composer-picker-options min-h-0 overflow-x-hidden overflow-y-auto" },
                        id: if nested { Some(list_id.clone()) } else { None },
                        role: if nested { Some("listbox") } else if kind == RuntimePickerKind::Project { Some("menu") } else { None }, aria_label: heading,
                    for (index, option) in visible_options.into_iter().enumerate() {
                        // The key belongs to the first node of the block.
                        Fragment {
                            key: "{option.value}",
                        // The wide project list has no group heading; its rows say enough.
                        if searchable && !nested && option.starts_group && !(wide && kind == RuntimePickerKind::Project) {
                            if index > 0 { Div { class: "composer-picker-separator mx-1 my-1 h-px bg-kanto-border" } }
                            Div { class: "composer-picker-group px-2 py-1.5 text-[11px] font-medium text-kanto-muted", "{option.group}" }
                        }
                        Button {
                            id: if nested { Some(format!("{list_id}-{index}")) } else { None },
                            "data-highlighted": index == highlighted,
                            class: if nested { "runtime-option" } else if index == highlighted {
                                "composer-picker-option flex min-h-9 w-full cursor-default select-none items-center gap-2 rounded-md border-0 bg-kanto-selected px-2 py-1.5 text-left text-kanto-primary outline-none focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-kanto-accent"
                            } else {
                                "composer-picker-option flex min-h-9 w-full cursor-default select-none items-center gap-2 rounded-md border-0 bg-transparent px-2 py-1.5 text-left text-kanto-primary outline-none hover:bg-kanto-hover focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-kanto-accent"
                            },
                            onmounted: { let value = option.value.clone(); move |event| { if nested { mounted.write().insert(value.clone(), event); } } },
                            onmouseenter: move |_| highlighted_index.set(index),
                            disabled: selection_disabled,
                            title: option.detail.clone(),
                            r#type: "button",
                            role: if nested { "option" } else { "menuitemradio" },
                            tabindex: if nested { Some("-1") } else { None },
                            aria_selected: if nested { Some((option.value == selected_value).to_string()) } else { None },
                            aria_checked: if nested { None } else { Some(option.value == selected_value) },
                            onclick: { let value = option.value.clone(); move |event: MouseEvent| {
                                event.stop_propagation();
                                on_select.call(value.clone());
                                restore_mounted_focus(trigger_element());
                            } },
                            if searchable && !nested && wide && kind == RuntimePickerKind::Project && option.value.is_empty() { BotIcon {} }
                            else if searchable && !nested { RuntimeCommandIcon { kind } }
                            span { class: "menu-label min-w-0 flex-1 text-[13px]",
                                span { class: "block truncate", "{option.label}" }
                                if !option.detail.is_empty() && (kind == RuntimePickerKind::Project || (wide && kind == RuntimePickerKind::Worktree)) {
                                    small { class: "block break-words text-[11px] text-kanto-muted", "{option.detail}" }
                                }
                                if let Some(notice) = &option.notice {
                                    span { class: "runtime-option-notice block whitespace-normal text-xs text-kanto-secondary", "{notice}" }
                                }
                            }
                            if with_strip && !needle.is_empty() {
                                small { class: "runtime-option-from", "{option.group}" }
                            }
                            if with_strip && index < 9 {
                                kbd { class: "runtime-option-key", if crate::platform::input::shortcut_platform() == kanto_frontend_shared::commands::shortcuts::ShortcutPlatform::MacOs { "⌘{index + 1}" } else { "Ctrl+{index + 1}" } }
                            }
                            if with_strip {
                                span { class: "runtime-option-check",
                                    if option.value == selected_value {
                                        svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, width: "13", height: "13", view_box: "0 0 24 24", path { d: "m5 12 4 4L19 6" } }
                                    }
                                }
                            } else if !searchable && !option.detail.is_empty() {
                                span { class: "ml-auto min-w-0 break-words text-[11px] text-kanto-muted", "{option.detail}" }
                            } else if option.value == selected_value {
                                svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, class: "size-4 shrink-0 text-kanto-primary", view_box: "0 0 24 24", path { d: "m5 12 4 4L19 6" } }
                            } else if !nested && !option.shortcut.is_empty() {
                                span { class: "ml-auto shrink-0 text-[11px] tracking-wide text-kanto-muted", "{option.shortcut}" }
                            }
                        }
                        }
                    }
                    if searchable && !has_visible_options {
                        Div { class: "py-8 text-center text-[13px] text-kanto-muted",
                            if with_strip && provider_group().is_empty() && needle.is_empty() {
                                if crate::platform::input::shortcut_platform() == kanto_frontend_shared::commands::shortcuts::ShortcutPlatform::MacOs { "No favorites yet. Press ⌘D on a model to add it." }
                                else { "No favorites yet. Press Ctrl+D on a model to add it." }
                            } else { "No results found." }
                        }
                    }
                    }
                    }
                    {footer}
                    if let Some(error) = action_error {
                        p { class: "px-2 py-2 text-xs text-kanto-danger", role: "alert", "{error}" }
                    }
                    if with_strip {
                        if let Some(error) = favorites_error() { p { class: "px-2 py-2 text-xs text-kanto-warning", role: "alert", "{error}" } }
                    }
                    if kind != RuntimePickerKind::Model && !reports.is_empty() {
                        Div { class: "max-h-28 overflow-y-auto border-t border-kanto-border px-2 py-2 text-xs text-kanto-secondary", role: "status", aria_live: "polite", aria_busy: refreshing,
                            for report in &reports { p { "{report}" } }
                        }
                    }
                    }
                }
            }
        }
    }
}

fn next_runtime_group(
    groups: &[String],
    current: &str,
    previous: bool,
    wrap: bool,
) -> Option<String> {
    let index = groups.iter().position(|group| group == current)?;
    let next = if previous {
        index
            .checked_sub(1)
            .or_else(|| wrap.then(|| groups.len() - 1))?
    } else if index + 1 < groups.len() {
        index + 1
    } else if wrap {
        0
    } else {
        return None;
    };
    groups.get(next).cloned()
}

pub(crate) fn model_action_error(error: Option<&str>) -> Option<&'static str> {
    error.map(|error| {
        if error == "Choose another model." {
            "Choose another model."
        } else {
            "Couldn't save the model. Try again."
        }
    })
}

fn apply_favorites_read(favorites: &mut Vec<String>, result: Result<Vec<String>, String>) -> bool {
    if let Ok(value) = result {
        *favorites = value;
        true
    } else {
        false
    }
}

fn toggled_favorite(favorites: &[String], value: &str) -> Vec<String> {
    let mut next = favorites.to_vec();
    if next.iter().any(|favorite| favorite == value) {
        next.retain(|favorite| favorite != value);
    } else {
        next.push(value.to_owned());
    }
    next
}

#[component]
pub(crate) fn ComposerStyles() -> Element {
    rsx! { style { {include_str!("composer/composer.css")} } }
}

pub(crate) fn restore_mounted_focus(element: Option<MountedEvent>) {
    if let Some(element) = element {
        crate::primitives::focus::current().restore_element(element);
    }
}

fn runtime_option_metadata(kind: RuntimePickerKind, detail: &str) -> (String, String) {
    match kind {
        RuntimePickerKind::Model => {
            let mut parts = detail.split(" · ");
            let group = parts.next().unwrap_or("Models").to_owned();
            let shortcut = parts
                .find(|part| part.ends_with(" context"))
                .and_then(|part| part.strip_suffix(" context"))
                .unwrap_or_default()
                .to_owned();
            (group, shortcut)
        }
        RuntimePickerKind::Agent => ("Agents".into(), detail.to_owned()),
        RuntimePickerKind::Project => ("Projects".into(), String::new()),
        RuntimePickerKind::Variant => ("Thinking".into(), String::new()),
        RuntimePickerKind::Speed => ("Speed".into(), String::new()),
        RuntimePickerKind::Worktree => ("Worktrees".into(), String::new()),
    }
}

#[component]
fn RuntimeCommandIcon(kind: RuntimePickerKind) -> Element {
    let path = match kind {
        RuntimePickerKind::Agent => {
            "M16 21v-2a4 4 0 0 0-4-4H7a4 4 0 0 0-4 4v2M9.5 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8"
        }
        RuntimePickerKind::Project => "M3 7h7l2 2h9v10H3V7Z",
        RuntimePickerKind::Worktree => "M6 3v12M18 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM18 9a9 9 0 0 1-9 9",
        RuntimePickerKind::Model | RuntimePickerKind::Variant | RuntimePickerKind::Speed => {
            "M9 3h6v3h3v6h-3v3H9v-3H6V6h3V3ZM9 8v2h6V8H9Z"
        }
    };
    rsx! { svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, class: "size-4 shrink-0 text-kanto-muted", view_box: "0 0 24 24", path { d: path } } }
}

/// The empty project row: the agent chooses where to work.
#[component]
fn BotIcon() -> Element {
    rsx! { svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, class: "size-4 shrink-0 text-kanto-muted", view_box: "0 0 24 24",
        path { d: "M12 8V4H8M6 8h12a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2ZM2 14h2M20 14h2M15 13v2M9 13v2" }
    } }
}

/// A forked branch: the chat writes in its own worktree.
#[component]
fn WorktreeIcon() -> Element {
    rsx! { svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, class: "size-4 shrink-0 text-kanto-muted", view_box: "0 0 24 24",
        path { d: "M12 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM6 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM18 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM18 9v2c0 .6-.4 1-1 1H7c-.6 0-1-.4-1-1V9M12 12v3" }
    } }
}

#[cfg(test)]
mod tests {
    #[test]
    fn failed_favorites_read_keeps_saved_choices() {
        let mut favorites = vec!["saved".into()];
        assert!(!super::apply_favorites_read(
            &mut favorites,
            Err("private detail".into())
        ));
        assert_eq!(favorites, vec!["saved"]);
        assert!(super::apply_favorites_read(
            &mut favorites,
            Ok(vec!["next".into()])
        ));
        assert_eq!(favorites, vec!["next"]);
    }

    #[test]
    fn model_action_failure_is_safe_and_clears_on_recovery() {
        assert_eq!(
            super::model_action_error(Some("private detail")),
            Some("Couldn't save the model. Try again.")
        );
        assert_eq!(super::model_action_error(None), None);
    }

    use super::{model_picker_value, parse_model_picker_value};

    #[cfg(feature = "server")]
    #[test]
    fn fast_picker_row_shows_its_usage_notice_before_selection() {
        use super::*;
        fn fixture() -> Element {
            rsx! { RuntimePicker {
                kind: RuntimePickerKind::Model, label: "Fixture", aria_label: "Model",
                open: true, disabled: false, selected_value: "fixture".to_owned(),
                options: vec![
                    RuntimePickerOption { value: "fixture".into(), label: "Fixture".into(), detail: "Provider".into(), notice: None },
                    RuntimePickerOption { value: "fixture-fast".into(), label: "Fixture (Fast)".into(), detail: "Provider".into(), notice: Some("Fast mode uses more allowance.".into()) },
                ],
                on_toggle: |_| {}, on_close: |_| {}, on_select: |_| {},
            } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Fixture (Fast)"));
        assert!(html.contains("Fast mode uses more allowance."));
        assert_eq!(html.matches("role=\"menuitemradio\"").count(), 2);
        // Pinned Dioxus SSR emits boolean attribute values without quotes.
        assert_eq!(html.matches("aria-checked=true").count(), 1, "{html}");
        assert_eq!(html.matches("aria-checked=false").count(), 1, "{html}");
    }

    #[test]
    fn provider_arrows_stop_at_edges_and_tab_wraps_in_strip_order() {
        let groups = ["", "__pools__", "a", "b"].map(str::to_owned);
        assert_eq!(super::next_runtime_group(&groups, "", true, false), None);
        assert_eq!(super::next_runtime_group(&groups, "b", false, false), None);
        assert_eq!(
            super::next_runtime_group(&groups, "", true, true),
            Some("b".into())
        );
        assert_eq!(
            super::next_runtime_group(&groups, "b", false, true),
            Some(String::new())
        );
        assert_eq!(
            super::next_runtime_group(&groups, "", false, false),
            Some("__pools__".into())
        );
        assert_eq!(
            super::next_runtime_group(&groups, "a", true, false),
            Some("__pools__".into())
        );
    }

    #[test]
    fn favorites_keep_provider_identity_and_toggle_without_duplicates() {
        let first = model_picker_value("a", "same-model");
        let second = model_picker_value("b", "same-model");
        let favorites = super::toggled_favorite(&[], &first);
        let favorites = super::toggled_favorite(&favorites, &second);
        assert_eq!(favorites, vec![first.clone(), second.clone()]);
        assert_eq!(super::toggled_favorite(&favorites, &first), vec![second]);
    }

    #[test]
    fn model_picker_identity_includes_provider() {
        let encoded = model_picker_value("provider-a", "shared/model:id");
        assert_eq!(
            parse_model_picker_value(&encoded),
            Some(("provider-a".into(), "shared/model:id".into()))
        );
    }
}
