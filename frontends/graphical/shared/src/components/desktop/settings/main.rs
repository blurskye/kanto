//! Desktop settings: the rail sits on the chrome like the left sidebar, pages
//! sit in the inset panel. Each page stacks the phone sections it covers, so
//! drafts stay with the feature that owns them.
use crate::features::settings::catalog::{
    page_matches, row_hits, DesktopPage, SettingsTab, DESKTOP_GROUPS,
};
use crate::features::settings::kit::{
    DesktopSettingsState, PageScope, SearchTarget, SkIcon, SubCrumb,
};
use crate::features::settings::{Navigation, RetainedSection, SettingsFeedback};
use crate::models::AppState;
use crate::primitives::controls::{Aside, Button, Div, Header, Input, Main, Nav, Section};
use dioxus::prelude::*;

#[derive(Clone, PartialEq)]
struct Hit {
    title: &'static str,
    meta: &'static str,
    icon: &'static str,
    page: DesktopPage,
    row: Option<&'static str>,
}

/// Pages first, then up to twelve rows, each row labelled with its page.
fn hits(query: &str) -> Vec<Hit> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    let pages = DESKTOP_GROUPS
        .iter()
        .flat_map(|group| group.pages)
        .filter(|entry| page_matches(query, entry))
        .map(|entry| Hit {
            title: entry.title,
            meta: "",
            icon: entry.icon,
            page: entry.page,
            row: None,
        });
    let rows = row_hits(query).into_iter().map(|row| {
        let entry = row.page.entry();
        Hit {
            title: row.title,
            meta: entry.title,
            icon: entry.icon,
            page: row.page,
            row: Some(row.title),
        }
    });
    pages.chain(rows).collect()
}

#[component]
pub(crate) fn DesktopSettings(
    app: Signal<AppState>,
    active: bool,
    navigation: Signal<Navigation>,
    query: Signal<String>,
    on_page: EventHandler<DesktopPage>,
    on_navigate: EventHandler<SettingsTab>,
    on_back: EventHandler<()>,
    on_close: EventHandler<()>,
) -> Element {
    let crumb = use_signal(|| None::<(DesktopPage, String)>);
    let mut target = use_signal(|| None::<SearchTarget>);
    let sub = use_signal(|| None::<SubCrumb>);
    use_context_provider(|| DesktopSettingsState {
        navigation,
        crumb,
        target,
        sub,
    });
    let mut hit = use_signal(|| 0usize);
    let text = query();
    use_effect(use_reactive!(|text| {
        let _ = text;
        hit.set(0);
    }));
    let results = hits(&text);
    let searching = !text.trim().is_empty();
    let no_results = results.is_empty();
    let nav = navigation.read().clone();
    let page = nav.page;
    let entry = page.entry();
    let unknown = nav.unknown_route;
    let navigator = use_navigator();
    let mut open_hit = move |found: Hit| {
        on_page.call(found.page);
        if let Some(title) = found.row {
            let nonce = target.peek().map_or(1, |previous| previous.nonce + 1);
            target.set(Some(SearchTarget {
                page: found.page,
                title,
                nonce,
            }));
        }
    };
    let search_keys = {
        let results = results.clone();
        move |event: KeyboardEvent| match event.key() {
            Key::Escape if !query.peek().is_empty() => {
                event.prevent_default();
                event.stop_propagation();
                query.set(String::new());
            }
            Key::ArrowDown | Key::ArrowUp if !results.is_empty() => {
                event.prevent_default();
                let step = if event.key() == Key::ArrowDown {
                    1
                } else {
                    results.len() - 1
                };
                hit.set((hit() + step) % results.len());
            }
            Key::Enter if !results.is_empty() => {
                event.prevent_default();
                if let Some(found) = results.get(hit()).cloned() {
                    open_hit(found);
                }
            }
            _ => {}
        }
    };
    let crumb_label = nav.item.as_ref().map(|item| {
        crumb()
            .filter(|(at, _)| *at == page)
            .map(|(_, label)| label)
            .unwrap_or_else(|| item.clone())
    });
    rsx! {
        style { dangerous_inner_html: include_str!("../../../../assets/settings-crisp.css") }
        Div { class: "settings-release", "data-compact": "false", "data-section-open": "true",
            inert: if active { None } else { Some("") }, aria_hidden: (!active).to_string(),
            onkeydown: move |event: KeyboardEvent| {
                if event.key() == Key::Escape && !event.is_composing() && event.default_action_enabled() {
                    event.prevent_default();
                    on_back.call(());
                }
            },
            Aside { class: "settings-release-index",
                Header { class: "settings-release-index-header",
                    h1 { "Settings" }
                    Button { class: "settings-release-back", aria_label: "Back to app", onclick: move |_| on_close.call(()),
                        SkIcon { name: "back" } span { "Back to app" }
                    }
                }
                Div { class: "settings-release-search",
                    SkIcon { name: "search" }
                    Input { r#type: "search", aria_label: "Search settings", placeholder: "Search settings", value: text.clone(),
                        oninput: move |event: FormEvent| query.set(event.value()), onkeydown: search_keys }
                }
                Nav { class: "settings-release-nav", aria_label: "Settings sections",
                    if searching {
                        for (index, found) in results.into_iter().enumerate() {
                            Button { key: "{found.page.slug()}:{found.row.unwrap_or_default()}",
                                class: if index == hit() { "settings-release-nav-row hit" } else { "settings-release-nav-row" },
                                aria_current: if found.row.is_none() && found.page == page { Some("page") } else { None },
                                onmouseenter: move |_| hit.set(index),
                                onclick: { let found = found.clone(); move |_| open_hit(found.clone()) },
                                SkIcon { name: found.icon }
                                span { class: "settings-release-nav-copy",
                                    span { "{found.title}" }
                                    if !found.meta.is_empty() { small { "{found.meta}" } }
                                }
                            }
                        }
                        if no_results { p { class: "settings-release-no-match", role: "status", "No results for {text.trim()}" } }
                    } else {
                        for group in DESKTOP_GROUPS {
                            Section { key: "{group.label}", class: "settings-release-group", aria_label: group.label,
                                // A group that is one page of the same name needs no label.
                                if group.pages.len() > 1 || group.pages[0].title != group.label { h2 { "{group.label}" } }
                                for item in group.pages {
                                    Button { key: "{item.slug}", id: "settings-destination-{item.slug}", class: "settings-release-nav-row",
                                        aria_current: if item.page == page && !unknown { Some("page") } else { None },
                                        onclick: { let target = item.page; move |_| on_page.call(target) },
                                        SkIcon { name: item.icon }
                                        span { class: "settings-release-nav-copy", span { "{item.title}" } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Main { class: "settings-release-detail",
                Header { class: "settings-release-detail-header", "data-wide": page.wide().to_string(),
                    Div { id: "settings-release-section-heading", tabindex: "-1", class: "settings-release-title",
                        if unknown {
                            h1 { "Settings section not found" }
                        } else if let Some(label) = crumb_label {
                            nav { class: "settings-crumbs", aria_label: "Breadcrumb",
                                Button { r#type: "button", onclick: move |_| on_back.call(()), "{entry.title}" }
                                span { class: "settings-crumb-slash", aria_hidden: "true", "/" }
                                if let Some(sub) = sub() {
                                    Button { r#type: "button", onclick: move |_| sub.close.call(()), "{label}" }
                                    span { class: "settings-crumb-slash", aria_hidden: "true", "/" }
                                    h1 { aria_current: "page", "{sub.title}" }
                                } else {
                                    h1 { aria_current: "page", "{label}" }
                                }
                            }
                        } else {
                            h1 { "{entry.title}" }
                        }
                        // App pages always use this device; the others follow the chosen machine.
                        if entry.machine && !unknown { crate::features::machines::MachinesPanel { header: true } }
                    }
                }
                SettingsFeedback { app }
                if unknown {
                    Section { class: "settings-release-unknown", role: "status",
                        p { "This settings link doesn't match a section." }
                        Button { class: "settings-release-action", onclick: move |_| { navigator.replace(crate::routes::AppRoute::Settings {}); }, "Settings index" }
                    }
                }
                // Visited pages stay mounted in catalog order; their drafts survive switching.
                for visited in DesktopPage::all().filter(|visited| nav.pages.contains(visited)) {
                    DesktopPageView { key: "{visited.slug()}", page: visited, app,
                        active: active && !unknown && visited == page, visible: !unknown && visited == page, on_navigate }
                }
            }
        }
    }
}

#[component]
fn DesktopPageView(
    page: DesktopPage,
    app: Signal<AppState>,
    active: bool,
    visible: bool,
    on_navigate: EventHandler<SettingsTab>,
) -> Element {
    use_context_provider(|| PageScope(page));
    rsx! {
        Div { class: "settings-release-panel", "data-destination": page.slug(), "data-wide": page.wide().to_string(),
            hidden: !visible, inert: if active { None } else { Some("") }, aria_hidden: (!active).to_string(),
            Div { class: "settings-release-page",
                if page == DesktopPage::Chat {
                    div { class: "sk-part", "data-part": "chat",
                        div { class: "settings-release-body", crate::features::settings::DesktopChatPanel { app } }
                    }
                }
                if page == DesktopPage::Projects {
                    div { class: "sk-part", "data-part": "projects",
                        div { class: "settings-release-body", crate::features::settings::DesktopProjectsPanel { app, active } }
                    }
                }
                if page == DesktopPage::Browser {
                    div { class: "sk-part", "data-part": "browser",
                        div { class: "settings-release-body", crate::features::browser::DesktopBrowserSettings { app } }
                    }
                }
                for tab in page.sections().iter().copied().filter(|tab| *tab != SettingsTab::Browser) {
                    div { key: "{tab.slug()}", class: "sk-part", "data-part": tab.slug(),
                        RetainedSection { tab, app, active, compact: false, on_navigate }
                    }
                }
            }
        }
    }
}
