//! Quick file selection across the project, reusing the Explorer's paged listings.
use super::{controller, explorer, file_tab_id, EditorScope, EditorStore};
use crate::{
    models::AppState,
    primitives::controls::{Button, Div, Input},
};
use dioxus::prelude::*;

fn matching(mut paths: Vec<String>, query: &str) -> Vec<String> {
    paths.sort();
    paths.dedup();
    let query = query.trim().to_lowercase();
    paths.retain(|path| path.to_lowercase().contains(&query));
    paths.sort_by_key(|path| {
        (
            !path
                .rsplit('/')
                .next()
                .unwrap_or(path)
                .to_lowercase()
                .starts_with(&query),
            path.clone(),
        )
    });
    paths.truncate(100);
    paths
}

#[component]
pub(super) fn QuickOpen(
    app: Signal<AppState>,
    store: Signal<EditorStore>,
    scope: EditorScope,
    selected: Option<usize>,
    active: bool,
    on_close: EventHandler<()>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut cursor = use_signal(|| 0_usize);
    let next = store.read().view(&scope).map_or_else(
        || Some((String::new(), None)),
        |workspace| workspace.explorer.search_load(),
    );
    use_effect(use_reactive!(|active, next, scope| {
        if active {
            if let Some((path, cursor)) = next {
                explorer::list(app, store, scope, path, cursor);
            }
        }
    }));
    let state = store.read();
    let workspace = state.view(&scope);
    let mut paths = workspace
        .map(|workspace| workspace.explorer.files())
        .unwrap_or_default();
    paths.extend(
        state
            .documents
            .iter()
            .filter(|document| document.resource == scope.resource() && !document.closed)
            .map(|document| document.buffer.target.path.clone()),
    );
    let paths = matching(paths, &query());
    let selected_row = cursor().min(paths.len().saturating_sub(1));
    let key_paths = paths.clone();
    let key_scope = scope.clone();
    let restore_scope = scope.clone();
    let close = move || {
        on_close.call(());
        if let Some(index) = selected {
            crate::primitives::focus::current().request(&file_tab_id(&restore_scope, index));
        }
    };
    let key_close = close.clone();
    let backdrop_close = close.clone();
    let loading = workspace.is_none_or(|workspace| workspace.explorer.searching());
    let problems = workspace
        .map(|workspace| workspace.explorer.search_problems())
        .unwrap_or_default();
    let list = format!(
        "editor-quick-{}-{}",
        scope.retained_owner.unwrap_or(0),
        scope.view
    );
    drop(state);
    rsx! {
        Button { class: "kanto-quick-backdrop", r#type: "button", tabindex: "-1", aria_label: "Close go to file", onclick: move |_| backdrop_close() }
        Div { class: "kanto-quick-open",
            Input { class: "kanto-quick-field", role: "combobox", aria_expanded: "true", aria_controls: list.clone(), aria_autocomplete: "list",
                aria_activedescendant: (!paths.is_empty()).then(|| format!("{list}-{selected_row}")),
                aria_label: "Go to file", placeholder: "Go to file…", autocomplete: "off", spellcheck: "false", value: query(),
                onmounted: move |event: MountedEvent| { spawn(async move { let _ = event.data().set_focus(true).await; }); },
                oninput: move |event: FormEvent| { query.set(event.value()); cursor.set(0); },
                onkeydown: move |event: KeyboardEvent| {
                    if event.is_composing() || !active { return; }
                    match event.key() {
                        Key::Escape => key_close(),
                        Key::ArrowDown => cursor.set((selected_row + 1).min(key_paths.len().saturating_sub(1))),
                        Key::ArrowUp => cursor.set(selected_row.saturating_sub(1)),
                        Key::Enter => {
                            let path = key_paths.get(selected_row).cloned().unwrap_or_else(|| query.peek().trim().to_owned());
                            if !path.is_empty() {
                                controller::open_path(app, store, key_scope.clone(), path);
                                key_close();
                            }
                        }
                        _ => return,
                    }
                    event.prevent_default(); event.stop_propagation();
                },
            }
            Div { class: "kanto-quick-list", id: list.clone(), role: "listbox", aria_label: "Matching files",
                for (index, path) in paths.iter().enumerate() {
                    { let path = path.clone(); let open_path = path.clone(); let scope = scope.clone(); let close = close.clone(); rsx! {
                        Button { key: "{path}", id: "{list}-{index}", class: "kanto-quick-item", r#type: "button", role: "option", tabindex: "-1",
                            aria_selected: (index == selected_row).to_string(),
                            onmouseenter: move |_| cursor.set(index),
                            onclick: move |_| { if active { controller::open_path(app, store, scope.clone(), open_path.clone()); close(); } },
                            crate::components::shared::icons::MatchIcon { name: "file" }
                            span { class: "kanto-quick-name", "{super::file_name(&path)}" }
                            if path.contains('/') { span { class: "kanto-quick-path", "{path}" } }
                        }
                    } }
                }
                if loading { p { class: "kanto-quick-empty", role: "status", "Searching project files…" } }
                else if paths.is_empty() { p { class: "kanto-quick-empty", role: "status", "No matching files." } }
                for (path, error) in problems {
                    { let scope = scope.clone(); rsx! {
                        p { class: "kanto-editor-error", role: "alert", "{path}: {error}" }
                        Button { r#type: "button", class: "kanto-quick-item", onclick: move |_| explorer::list(app, store, scope.clone(), path.clone(), None), "Retry folder" }
                    } }
                }
            }
            small { class: "kanto-quick-hint", "↑↓ to navigate · Enter to open · Esc to close" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matching_deduplicates_paths_and_prefers_file_name_prefixes() {
        let paths = vec!["src/main.rs", "main/test.rs", "src/main.rs", "README.md"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(matching(paths, "MAIN"), ["src/main.rs", "main/test.rs"]);
        assert!(matching(vec!["src/main.rs".into()], "missing").is_empty());
    }
}
