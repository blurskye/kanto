mod search;
use search::SearchModal;

use crate::primitives::controls::{Button, Div, Input};
use dioxus::prelude::*;

use crate::components::shared::icons::{IconClose, MatchIcon};
pub(crate) use crate::features::agents::AgentsModal;
pub(crate) use crate::features::dialogs::NoSubagentsDialog;
use crate::features::projects::state::SidebarItem;
pub(crate) use crate::features::settings::SettingsPage;
use crate::models::AppState;
use crate::models::ModalView;

#[cfg(test)]
use crate::features::exported_tools::group_exported_tools;
#[cfg(test)]
use crate::features::provider_settings::ProviderLogo;
#[cfg(test)]
use crate::features::settings_controls::{
    parse_settings_model_value, settings_group_matches, settings_match, settings_model_value,
    SettingsTab,
};
#[cfg(test)]
use kanto_contracts::providers::tools::ExportedToolBindingView;

#[component]
pub(crate) fn ModalLayer(
    mut app: Signal<AppState>,
    on_open_modal: EventHandler<ModalView>,
    on_close: EventHandler<()>,
    on_load_chat: EventHandler<usize>,
) -> Element {
    let current = app.read().ui.active_modal;
    let mut previous = use_signal(|| current);
    use_effect(use_reactive!(|current| {
        if current.is_some() {
            previous.set(current);
        }
    }));
    let reduced = try_consume_context::<crate::features::appearance::Appearance>()
        .is_some_and(|a| a.value().reduce_motion(*a.system.read()));
    use_resource(use_reactive!(|current, reduced| async move {
        if current.is_none() {
            if !reduced {
                futures_timer::Delay::new(std::time::Duration::from_millis(240)).await;
            }
            previous.set(None);
        }
    }));
    let leaving = current.is_none();
    let leaving = use_memo(use_reactive!(|leaving| leaving));
    use_context_provider(|| crate::primitives::motion::Exit(leaving));
    let mobile = crate::routes::use_adaptive_layout()() == crate::routes::AdaptiveLayout::Mobile;
    rsx! {if let Some(modal)=current.or_else(||previous()) {
        Div {class:"native-modal-presentation","data-open":current.is_some().to_string(),"data-mobile":mobile.to_string(),
            inert:if current.is_some(){None}else{Some("")},aria_hidden:current.is_none().to_string(),
            ModalContent {key:"{modal as usize}",app,modal,mobile,on_open_modal,on_close,on_load_chat}
        }
    }}
}

#[component]
fn ModalContent(
    app: Signal<AppState>,
    modal: ModalView,
    mobile: bool,
    on_open_modal: EventHandler<ModalView>,
    on_close: EventHandler<()>,
    on_load_chat: EventHandler<usize>,
) -> Element {
    let snapshot = app.read();
    // Phones get the platform surfaces, never the desktop dialog shell.
    if mobile {
        match modal {
            ModalView::Settings => {
                return rsx! {
                    crate::components::shared::modals::SettingsPage { app, on_close, mobile_layout: true }
                };
            }
            ModalView::Agents => {
                return rsx! {
                    crate::components::mobile::MobileAgentDrawer { open: true, app, on_close }
                };
            }
            ModalView::CreateBot => {
                return rsx! {
                    crate::components::shared::bots::BotPage { app, on_close }
                };
            }
            _ => {}
        }
    }

    rsx! {
        Div {
            class: "kanto-search-overlay fixed inset-0 z-[2000] flex items-center justify-center p-3",
            onclick: move |_| if modal == ModalView::Agents { on_open_modal.call(ModalView::Settings) } else { on_close.call(()) },
            onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape {
                event.prevent_default();
                event.stop_propagation();
                if modal == ModalView::Agents { on_open_modal.call(ModalView::Settings) } else { on_close.call(()) }
            },
            match modal {
                ModalView::Settings => rsx! {
                    SettingsPage { app, on_close, mobile_layout: mobile }
                },
                ModalView::Search => rsx! {
                    SearchModal {
                        projects: snapshot.projects.items.clone(),
                        on_close,
                        on_load_chat,
                    }
                },
                ModalView::Projects => rsx! {
                    ProjectListModal {
                        app,
                        on_close,
                    }
                },
                // Wide layouts edit bots in Settings › Bots.
                ModalView::CreateBot => rsx! {},
                ModalView::Agents => rsx! {
                    AgentsModal {
                        app,
                        on_close: move |_| on_open_modal.call(ModalView::Settings),
                    }
                },
                ModalView::OpenDirectory => rsx! {
                    crate::features::projects::OpenDirectoryModal { app, on_close }
                },
                ModalView::CreateProject => rsx! {
                    crate::features::projects::OpenDirectoryModal { app, on_close }
                },
            }
        }
    }
}

#[component]
fn ProjectListModal(app: Signal<AppState>, on_close: EventHandler<()>) -> Element {
    let mut query = use_signal(String::new);
    let mut activity = use_signal(crate::features::draft::Activity::default);
    let mut highlighted = use_signal(|| 0_usize);
    let mut mounted =
        use_signal(std::collections::BTreeMap::<usize, std::rc::Rc<MountedData>>::new);
    let state = app.read();
    let needle = query().trim().to_lowercase();
    let projects = crate::features::projects::catalog(&state)
        .into_iter()
        .filter(|p| p.title.to_lowercase().contains(&needle))
        .take(10)
        .collect::<Vec<_>>();
    let selected = crate::features::projects::selected_value(&state);
    let blocker = crate::features::projects::blocker(&state);
    let disabled =
        blocker.is_some() || state.projects.pending.is_some() || activity.read().composing;
    let keys = projects
        .iter()
        .map(crate::features::projects::key)
        .collect::<Vec<_>>();
    let selected_index = highlighted().min(projects.len().saturating_sub(1));
    let pending = state.projects.pending.is_some();
    let select = move |id| {
        if disabled {
            return;
        }
        let Ok(current) = activity.try_peek() else {
            return;
        };
        if current.composing || app.peek().ui.active_modal != Some(ModalView::Projects) {
            return;
        }
        let edit = current.edit.clone();
        let view = app.peek().ui.project_selection_view.clone();
        drop(current);
        crate::features::projects::select_value(app, id, move || {
            // A dismissed/reopened dialog or a newer query is not this request's view.
            if activity.try_peek().is_ok_and(|value| value.accepts(&edit))
                && app.peek().ui.active_modal == Some(ModalView::Projects)
                && app.peek().ui.project_selection_view == view
            {
                on_close.call(());
            }
        });
    };
    rsx! {
        Div { class: "kanto-search",
            role: "dialog", aria_label: "Projects", aria_modal: "true", aria_busy: pending.to_string(),
            onclick: move |event: MouseEvent| event.stop_propagation(),
            Div { class: "kanto-search-input-row",
                Input { class: "kanto-search-input", r#type: "text", role: "combobox",
                    aria_label: "Search projects", placeholder: "Search projects", autofocus: true, value: "{query}",
                    aria_autocomplete: "list", aria_expanded: "true", aria_controls: "kanto-project-results",
                    aria_activedescendant: (!projects.is_empty()).then(||format!("kanto-project-row-{selected_index}")),
                    oninput: move |event: FormEvent| { query.set(event.value()); highlighted.set(0); activity.write().edited(); },
                    oncompositionstart: move |_| activity.write().composition(true),
                    oncompositionend: move |_| activity.write().composition(false),
                    onkeydown: move |event: KeyboardEvent| match event.key() {
                        Key::ArrowDown | Key::ArrowUp => {
                            event.prevent_default();
                            if keys.is_empty() { return; }
                            let index = if event.key() == Key::ArrowDown { (selected_index + 1).min(keys.len() - 1) } else { selected_index.saturating_sub(1) };
                            highlighted.set(index);
                            if let Some(node) = mounted.peek().get(&index).cloned() {
                                spawn(async move {
                                    let _ = node.scroll_to_with_options(ScrollToOptions {
                                        behavior: ScrollBehavior::Instant, vertical: ScrollLogicalPosition::Nearest, horizontal: ScrollLogicalPosition::Nearest,
                                    }).await;
                                });
                            }
                        }
                        Key::Enter => {
                            event.prevent_default();
                            if let Some(key) = keys.get(selected_index) { select(key.clone()); }
                        }
                        _ => {}
                    },
                }
                Button { class: "kanto-search-close", r#type: "button", aria_label: "Close projects", onclick: move |_| on_close.call(()), IconClose {} }
            }
            if let Some(message) = blocker { p { class: "m-0 px-3 py-2 text-xs text-kanto-muted", role: "status", "{message}" } }
            if let Some(error) = &state.projects.error { p { class: "m-0 px-3 py-2 text-xs text-kanto-danger", role: "alert", crate::features::errors::InlineError { message: error.to_string() } } }
            Div { class: "kanto-search-results", id: "kanto-project-results", role: "listbox", aria_label: "Projects",
                if projects.is_empty() { p { class: "kanto-search-empty", role: "status", "No matching projects." } }
                for (index, project) in projects.into_iter().enumerate() {
                    Div { key: "{crate::features::projects::key(&project)}", role: "presentation",
                        if index == 0 { h2 { class: "kanto-search-heading", role: "presentation", "Projects" } }
                        Button { class: "kanto-search-row project-select-row", id: "kanto-project-row-{index}", r#type: "button", role: "option", tabindex: "-1",
                            aria_label: "Select project {project.title}", aria_selected: index == selected_index,
                            aria_current: if selected == crate::features::projects::key(&project) { Some("true") } else { None }, disabled,
                            onmounted: move |event: MountedEvent| { mounted.write().insert(index, event.data()); },
                            onmouseenter: move |_| highlighted.set(index),
                            onclick: { let value = crate::features::projects::key(&project); move |_| select(value.clone()) },
                            span { class: "kanto-search-icon", aria_hidden: "true", MatchIcon { name: "folder" } }
                            span { class: "kanto-search-title", title: "{project.title}", "{project.title}" }
                            if let Some(ref location) = project.location { span { class: "kanto-search-project", title: "{location}", "{location}" } }
                            if selected == crate::features::projects::key(&project) { span { aria_hidden: "true", "✓" } }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_are_selectable_buttons_with_current_state() {
        fn fixture() -> Element {
            let app = use_signal(|| {
                let mut state = AppState::default();
                state.ui.active_modal = Some(ModalView::Projects);
                state.chat.pinned_project_id = Some(7);
                state.projects.items.push(SidebarItem {
                    directory_id: None,
                    id: 7,
                    title: "d".into(),
                    location: Some("~/dev".into()),
                });
                state
            });
            rsx! { ProjectListModal { app, on_close: |_| {} } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("role=\"dialog\""));
        assert!(html.contains("aria-label=\"Select project d\""));
        assert!(html.contains("aria-current=\"true\""));
        assert!(html.contains("class=\"kanto-search\""));
        assert!(html.contains("kanto-search-row project-select-row"));
        assert!(html.contains("role=\"combobox\""));
        assert!(!html.contains("static-result"));
        assert!(!html.contains("Select the project and its working directory."));
    }

    #[test]
    fn project_search_is_ten_compact_results_without_quick_actions() {
        fn fixture() -> Element {
            let app = use_signal(|| {
                let mut state = AppState::default();
                state.ui.active_modal = Some(ModalView::Projects);
                state.projects.items = (1..=15)
                    .map(|id| SidebarItem {
                        id,
                        directory_id: None,
                        title: format!("Project {id}"),
                        location: None,
                    })
                    .collect();
                state
            });
            rsx! {ProjectListModal {app,on_close:|_|{}}}
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert_eq!(html.matches("role=\"option\"").count(), 10);
        assert!(!html.contains("Quick actions"));
        assert!(!html.contains("Create project"));
    }

    #[test]
    fn settings_model_values_round_trip_provider_and_model() {
        let encoded = settings_model_value("provider", "model:variant");
        assert_eq!(
            parse_settings_model_value(&encoded),
            Some(("provider".into(), "model:variant".into()))
        );
    }

    #[test]
    fn settings_information_architecture_has_distinct_titles() {
        let tabs = SettingsTab::all().collect::<Vec<_>>();
        assert_eq!(tabs.len(), 27);
        assert_eq!(SettingsTab::Browser.title(), "Browser");
        let titles = tabs.iter().copied().map(SettingsTab::title);
        let unique = titles
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(unique.len(), tabs.len());
    }

    #[test]
    fn settings_search_matches_all_words_and_any_group_item() {
        assert!(settings_match(
            "dark scale",
            "appearance theme dark scale font motion"
        ));
        assert!(!settings_match(
            "dark provider",
            "appearance theme dark scale font motion"
        ));
        assert!(settings_group_matches(
            "oauth",
            &["models providers accounts oauth api keys", "provider tools"]
        ));
    }

    #[test]
    fn provider_logo_keeps_the_adapter_svg_as_an_unescaped_leaf() {
        let mut dom = VirtualDom::new(
            || rsx! {ProviderLogo {logo_svg:r#"<svg viewBox="0 0 24 24"><path id="adapter-mark" d="M1 1h2v2z"/></svg>"#}},
        );
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("<svg viewBox="));
        assert!(html.contains("id=\"adapter-mark\""));
    }

    #[test]
    fn provider_tools_are_grouped_without_reordering_providers() {
        let view = |name: &str, provider: &str| ExportedToolBindingView {
            name: name.into(),
            label: name.into(),
            description: String::new(),
            provider_id: provider.into(),
            provider_label: provider.into(),
            experimental: false,
            enabled: true,
            account_id: None,
            authorization_policy: "account_enabled".into(),
            accounts: Vec::new(),
        };
        let groups = group_exported_tools(vec![
            view("a.one", "A"),
            view("b.one", "B"),
            view("a.two", "A"),
        ]);
        assert_eq!(groups[0].0, "A");
        assert_eq!(groups[0].1.len(), 2);
        assert_eq!(groups[1].0, "B");
    }
}
