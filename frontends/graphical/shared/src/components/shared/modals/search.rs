use super::*;
use std::{collections::BTreeMap, rc::Rc};

struct SearchRow {
    id: usize,
    title: String,
    project: Option<String>,
}

// Keep server-side content matches even when the title doesn't contain the query.
fn results(
    chats: &[crate::features::conversations::state::SidebarChat],
    projects: &[SidebarItem],
) -> Vec<SearchRow> {
    chats
        .iter()
        .map(|chat| SearchRow {
            id: chat.id,
            title: chat.title.clone(),
            project: chat
                .project_id
                .and_then(|id| projects.iter().find(|p| p.id == id))
                .map(|p| p.title.clone()),
        })
        .collect()
}

#[derive(Debug, PartialEq)]
enum SearchKey {
    Highlight(usize),
    Open(usize),
    Close,
}

fn search_key(key: &Key, composing: bool, selected: usize, ids: &[usize]) -> Option<SearchKey> {
    if composing {
        return None;
    }
    match key {
        Key::Escape => Some(SearchKey::Close),
        Key::Enter => ids.get(selected).copied().map(SearchKey::Open),
        Key::ArrowDown if !ids.is_empty() => {
            Some(SearchKey::Highlight((selected + 1).min(ids.len() - 1)))
        }
        Key::ArrowUp if !ids.is_empty() => Some(SearchKey::Highlight(selected.saturating_sub(1))),
        _ => None,
    }
}

#[component]
pub(super) fn SearchModal(
    projects: Vec<SidebarItem>,
    on_close: EventHandler<()>,
    on_load_chat: EventHandler<usize>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut highlighted = use_signal(|| 0_usize);
    let mut activity = use_signal(crate::features::draft::Activity::default);
    let mut mounted = use_signal(BTreeMap::<usize, Rc<MountedData>>::new);
    let pager = crate::features::conversations::browse::use_pages(
        kanto_contracts::conversations::browse::ChatGroup::All,
        query(),
        Some(10),
    );
    let page = pager.snapshot(
        &kanto_contracts::conversations::browse::ChatGroup::All,
        &query(),
    );
    let rows = results(&page.rows, &projects);
    let ids = rows.iter().map(|row| row.id).collect::<Vec<_>>();
    let selected = highlighted().min(rows.len().saturating_sub(1));
    let source = crate::features::run_view::capture(use_context::<Signal<AppState>>());
    let highlight_source = source.clone();
    let activate = use_callback(move |id| {
        if activity.peek().composing || !source.current() {
            return;
        }
        on_close.call(());
        on_load_chat.call(id);
    });

    rsx! {
        Div { class: "kanto-search", role: "dialog", aria_modal: "true", aria_label: "Search chat",
            onclick: move |event: MouseEvent| event.stop_propagation(),
            Div { class: "kanto-search-input-row",
                Input { class: "kanto-search-input", r#type: "text", role: "combobox",
                    aria_label: "Search chat", aria_autocomplete: "list", aria_expanded: "true",
                    aria_controls: "kanto-search-results",
                    aria_activedescendant: (!rows.is_empty()).then(|| format!("kanto-search-row-{selected}")),
                    placeholder: "Search chat", autofocus: true, value: "{query}",
                    oninput: move |event: FormEvent| { query.set(event.value()); highlighted.set(0); activity.write().edited(); },
                    oncompositionstart: move |_| activity.write().composition(true),
                    oncompositionend: move |_| activity.write().composition(false),
                    onkeydown: move |event: KeyboardEvent| {
                        if activity.peek().composing || event.is_composing() {
                            // Candidate-window Escape/Enter must not bubble into
                            // the root dialog's dismissal or chat shortcuts.
                            event.stop_propagation();
                            return;
                        }
                        let Some(action) = search_key(&event.key(), false, selected, &ids) else { return; };
                        event.prevent_default();
                        event.stop_propagation();
                        match action {
                            SearchKey::Highlight(index) => {
                                highlighted.set(index);
                                if let Some(node) = mounted.peek().get(&ids[index]).cloned() {
                                    let source = highlight_source.clone();
                                    spawn(async move {
                                        if !source.current() { return; }
                                        let _ = node.scroll_to_with_options(ScrollToOptions {
                                            behavior: ScrollBehavior::Instant, vertical: ScrollLogicalPosition::Nearest, horizontal: ScrollLogicalPosition::Nearest,
                                        }).await;
                                    });
                                }
                            }
                            SearchKey::Open(id) => activate.call(id),
                            SearchKey::Close => on_close.call(()),
                        }
                    },
                }
            }
            Div { class: "kanto-search-results", id: "kanto-search-results", role: "listbox", aria_label: "Chats",
                onmounted:move |event|pager.mount(event),
                if rows.is_empty() && page.started && !page.loading && page.error.is_none() {
                    p { class: "kanto-search-empty", role: "status", if query().trim().is_empty() { "No recent chats." } else { "No results for “{query}”." } }
                }
                for (index, row) in rows.into_iter().enumerate() {
                    Div { key: "{row.id}", role: "presentation",
                        if index == 0 { h2 { class: "kanto-search-heading", role: "presentation", if query().trim().is_empty() { "Recent chats" } else { "Chats" } } }
                        Button { class: "kanto-search-row", id: "kanto-search-row-{index}", r#type: "button", role: "option",
                            aria_selected: index == selected, tabindex: "-1", title: "{row.title}",
                            onmounted: move |event: MountedEvent| { mounted.write().insert(row.id, event.data()); },
                            onmouseenter: move |_| highlighted.set(index), onclick: move |_| activate.call(row.id),
                            span { class: "kanto-search-icon", aria_hidden: "true" }
                            span { class: "kanto-search-title", "{row.title}" }
                            if let Some(project) = row.project { span { class: "kanto-search-project", title: "{project}", "{project}" } }
                        }
                    }
                }
                crate::components::shared::sidebar::browse::PageStatus {pager}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::conversations::state::SidebarChat;
    #[test]
    fn search_navigation_does_not_select_or_dismiss_during_ime() {
        let ids = [7, 11];
        for key in [Key::Enter, Key::Escape, Key::ArrowDown, Key::ArrowUp] {
            assert_eq!(search_key(&key, true, 0, &ids), None);
        }
        assert_eq!(
            search_key(&Key::Enter, false, 1, &ids),
            Some(SearchKey::Open(11))
        );
        assert_eq!(search_key(&Key::Enter, false, 0, &[]), None);
        assert_eq!(
            search_key(&Key::ArrowDown, false, 1, &ids),
            Some(SearchKey::Highlight(1))
        );
        assert_eq!(
            search_key(&Key::ArrowUp, false, 0, &ids),
            Some(SearchKey::Highlight(0))
        );
        assert_eq!(
            search_key(&Key::Escape, false, 0, &[]),
            Some(SearchKey::Close)
        );
    }

    #[test]
    fn server_content_matches_keep_their_project_metadata_without_inventing_actions() {
        let chats = vec![SidebarChat {
            id: 101,
            title: "Different title".into(),
            project_id: Some(2),
        }];
        let projects = vec![SidebarItem {
            id: 2,
            directory_id: None,
            title: "Example".into(),
            location: None,
        }];
        let rows = results(&chats, &projects);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, 101);
        assert_eq!(rows[0].project.as_deref(), Some("Example"));
        assert!(results(&[], &projects).is_empty());
    }
}
