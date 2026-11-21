//! Routed Settings composition. Features retain their own drafts and mutations.
mod assembly;
pub(crate) mod bots;
pub(crate) mod catalog;
mod consumer_catalogs;
mod release;
pub(crate) use release::release_panels;
mod appearance;
mod chat_input;
mod general;
pub(crate) mod general_preferences;
pub(crate) mod kit;
mod navigation;
pub(crate) use chat_input::DesktopChatPanel;
pub(crate) use navigation::Navigation;
pub(crate) use panels::SettingsFeedback;
mod about;
mod access;
mod machines;
mod notifications;
mod owner_password;
pub(crate) mod ownership;
mod panels;
/// Styles for the wide Machines, Projects, Secrets, Network and Data & updates pages.
pub(crate) const MACHINE_DATA_STYLE: &str = include_str!("../../assets/settings-machine-data.css");
mod projects;
pub(crate) use projects::DesktopProjectsPanel;
mod backup;
pub(crate) mod defaults;
mod diagnostics;
pub(crate) use defaults::MachineDefaultsPanel;
#[cfg(test)]
mod feedback_tests;
#[cfg(all(
    test,
    target_os = "linux",
    not(target_arch = "wasm32"),
    any(
        feature = "server",
        not(any(
            feature = "desktop-client",
            feature = "webview",
            feature = "device-store"
        ))
    )
))]
mod paired_tests;
#[cfg(test)]
mod tests;
use crate::features::settings_controls::{SettingsBackIcon, SettingsMenuIcon};
use crate::{
    models::{AppPlatform, AppState},
    primitives::controls::{Aside, Button, Div, Header, Input, Main, Nav, Section},
};
use assembly::AssembledPanel;
pub(crate) use assembly::{SettingsPanelAssembly, SettingsPanelProps, SettingsPanelRenderer};
pub(crate) use catalog::SettingsTab;
use catalog::{SettingsScope, GROUPS};
use dioxus::prelude::*;

#[component]
pub(crate) fn SettingsPage(
    app: Signal<AppState>,
    on_close: EventHandler<()>,
    #[props(default = true)] active: bool,
    #[props(default)] initial_section: String,
    #[props(default)] initial_item: Option<String>,
    #[props(default)] mobile_section_route: bool,
    #[props(default)] mobile_layout: bool,
) -> Element {
    let platform = try_consume_context::<AppPlatform>().unwrap_or(AppPlatform::Web);
    let mut navigation = use_signal(|| Navigation::new(&initial_section, mobile_section_route));
    let mut query = use_signal(String::new);
    let navigator = use_navigator();
    let mut route_state = navigation;
    use_effect(use_reactive!(|(
        initial_section,
        initial_item,
        mobile_section_route,
        mobile_layout,
        active,
    )| {
        if active {
            let mut next = route_state.peek().clone();
            next.route(
                &initial_section,
                mobile_section_route,
                mobile_layout,
                initial_item.clone(),
            );
            if next != *route_state.peek() {
                route_state.set(next);
            }
        }
    }));
    let on_select = EventHandler::new(move |tab: SettingsTab| {
        if !active {
            return;
        }
        navigation.with_mut(|nav| nav.select(tab));
        navigator.push(crate::routes::AppRoute::SettingsSection {
            section: tab.slug().into(),
        });
        crate::primitives::focus::request(if mobile_layout {
            "phone-settings-section-heading"
        } else {
            "settings-release-section-heading"
        });
    });
    // Wide pages: a link to any section opens the page that shows it.
    let on_page = EventHandler::new(move |page: catalog::DesktopPage| {
        if !active {
            return;
        }
        navigation.with_mut(|nav| nav.open_page(page));
        navigator.push(crate::routes::AppRoute::SettingsSection {
            section: page.slug().into(),
        });
        crate::primitives::focus::request("settings-release-section-heading");
    });
    let on_navigate = EventHandler::new(
        move |tab: SettingsTab| match catalog::DesktopPage::holding(tab) {
            Some(page) if !mobile_layout => on_page.call(page),
            _ => on_select.call(tab),
        },
    );
    let on_back = EventHandler::new(move |()| {
        if !active {
            return;
        }
        let open_item =
            (!mobile_layout && navigation.peek().item.is_some()).then(|| navigation.peek().page);
        if let Some(page) = open_item {
            // Back from an item to its list.
            navigator.push(crate::routes::AppRoute::SettingsSection {
                section: page.slug().into(),
            });
            return;
        }
        if mobile_layout && navigation.peek().section_open {
            navigation.with_mut(Navigation::back);
            navigator.replace(crate::routes::AppRoute::Settings {});
            crate::primitives::focus::request(&format!(
                "phone-settings-destination-{}",
                navigation.peek().selected.slug()
            ));
        } else {
            on_close.call(());
        }
    });
    crate::features::back::use_back_handler(move || {
        if !active {
            return false;
        }
        on_back.call(());
        true
    });
    let nav = navigation.read().clone();
    let index_active = active && (!mobile_layout || !nav.section_open);
    let section_active = active && (!mobile_layout || nav.section_open);
    let selected = nav.selected;
    consumer_catalogs::provide(app, active, selected);
    let styles = rsx! {
        style { dangerous_inner_html: include_str!("../../assets/settings-kit.css") }
        if mobile_layout { style { dangerous_inner_html: include_str!("../../assets/settings-crisp.css") } }
        style { dangerous_inner_html: include_str!("../../assets/settings-desktop-integrations.css") }
        style { dangerous_inner_html: include_str!("../../assets/settings-first-half.css") }
    };
    // Phone and desktop are separate trees. Navigation, the query and each
    // feature's own drafts survive a resize; mounted panels remount.
    if !mobile_layout {
        return rsx! {
            {styles}
            crate::components::desktop::settings::DesktopSettings { app, active, navigation, query, on_page, on_navigate, on_back, on_close }
        };
    }
    rsx! {
        {styles}
        Div { class: "settings-release", "data-compact": mobile_layout.to_string(), "data-section-open": nav.section_open.to_string(),
            inert: if active { None } else { Some("") }, aria_hidden: (!active).to_string(),
            Aside { class: "settings-release-index", inert: if index_active { None } else { Some("") }, aria_hidden: (!index_active).to_string(),
                if mobile_layout { crate::components::mobile::settings::PhoneSettingsIndexBar { query, on_close } }
                Header { class: "settings-release-index-header",
                    h1 { "Settings" }
                    Button { class: "settings-release-back", aria_label: "Back to app", onclick: move |_| on_close.call(()), SettingsBackIcon {} span { "Back to app" } }
                }
                // A browser has no native installation profile. Never show the
                // daemon's machine name as this device's editable identity.
                if platform != AppPlatform::Web && crate::features::identity::device_profile_available() {
                    Div { class: "settings-release-index-profile", inert: if mobile_layout && index_active { None } else { Some("") }, aria_hidden: (!(mobile_layout && index_active)).to_string(),
                        crate::features::identity::DeviceProfile { active: mobile_layout && index_active }
                    }
                }
                Div { class: "settings-release-search",
                    SettingsMenuIcon { name: "search" }
                    Input { r#type: "search", aria_label: "Search settings", placeholder: "Search settings…", value: query(),
                        oninput: move |event: FormEvent| query.set(event.value()) }
                }
                Nav { class: "settings-release-nav", aria_label: "Settings sections",
                    if mobile_layout { crate::components::mobile::settings::PhoneSettingsNav { query: query(), on_select } }
                    Div { class: "settings-release-wide-nav",
                        SettingsNavList { query: query(), selected: Some(selected), on_select, compact: mobile_layout }
                    }
                }
            }
            Main { class: "settings-release-detail", inert: if section_active { None } else { Some("") }, aria_hidden: (!section_active).to_string(),
                if mobile_layout { crate::components::mobile::settings::PhoneSettingsPageBar { tab: selected, unknown: nav.unknown_route, on_back } }
                Header { class: "settings-release-detail-header", "data-wide": wide_panel(selected).to_string(),
                    Button { class: "settings-release-back settings-release-section-back", disabled: !mobile_layout, aria_label: "Back to settings", onclick: move |_| on_back.call(()), SettingsBackIcon {} }
                    Div { id: "settings-release-section-heading", tabindex: "-1", class: "settings-release-title",
                        h1 { if nav.unknown_route { "Settings section not found" } else { "{selected.title()}" } }
                        if !nav.unknown_route { ScopeLabel { app, scope: selected.metadata().scope, platform, compact: mobile_layout } }
                    }
                }
                if mobile_layout && !nav.unknown_route && crate::components::mobile::settings::has_machine_bar(selected) {
                    crate::components::mobile::settings::PhoneSettingsMachineBar {}
                }
                panels::SettingsFeedback { app }
                if nav.unknown_route {
                    Section { class: "settings-release-unknown", role: "status",
                        p { "This settings link doesn't match a section." }
                        Button { class: "settings-release-action", onclick: move |_| { navigation.with_mut(Navigation::back); navigator.replace(crate::routes::AppRoute::Settings {}); }, "Settings index" }
                    }
                }
                // Keep every visited destination in stable catalog order rather
                // than visit order; selected/search/layout are never keys.
                for tab in SettingsTab::all().filter(|tab| nav.visited.contains(tab)) {
                    RetainedPanel { key: "{tab.slug()}", tab, app, compact: mobile_layout,
                        active: nav.panel_active(tab, active, mobile_layout), visible: !nav.unknown_route && nav.selected == tab, on_navigate: on_select }
                }
            }
        }
    }
}

/// Tables and lists that need more room than the reading column.
/// Usage reports and pool tables need room (DESIGN.md); every other page uses
/// the standard reading column.
fn wide_panel(tab: SettingsTab) -> bool {
    matches!(tab, SettingsTab::QuotaUsage | SettingsTab::Providers)
}

#[component]
fn RetainedPanel(
    tab: SettingsTab,
    app: Signal<AppState>,
    active: bool,
    visible: bool,
    compact: bool,
    on_navigate: EventHandler<SettingsTab>,
) -> Element {
    let wide = wide_panel(tab);
    rsx! {
        Div { class: "settings-release-panel", "data-destination": tab.slug(), "data-wide": wide.to_string(),
            hidden: !visible, inert: if active { None } else { Some("") }, aria_hidden: (!active).to_string(),
            RetainedSection { tab, app, active, compact, on_navigate }
        }
    }
}

/// One section with its owner guard: edits made for a machine or project you
/// left are never applied to the current one.
#[component]
pub(crate) fn RetainedSection(
    tab: SettingsTab,
    app: Signal<AppState>,
    active: bool,
    compact: bool,
    on_navigate: EventHandler<SettingsTab>,
) -> Element {
    let scope = tab.metadata().scope;
    let mut owner = use_signal(|| ownership::PanelOwner::capture(app, scope));
    let mut generation = use_signal(|| 0u64);
    let mut confirm_discard = use_signal(|| false);
    let current = owner.read().current(&app.read(), scope);
    rsx! {
            if !current {
                Section { class: "settings-release-scope-guard", role: "status",
                    p { "This page is for a machine or project you left. Its edits weren't applied." }
                    Button { class: "settings-release-action", onclick: move |_| if active { confirm_discard.set(true); }, "Discard these edits and open the current one…" }
                }
            }
            Div { class: "settings-release-body", hidden: !current, inert: if active && current { None } else { Some("") }, aria_hidden: (!(active && current)).to_string(),
                // Only deliberate scope-discard can change this key. Navigation,
                // refresh, resize, filters and close never do.
                AssembledPanel { key: "settings-owner-{generation}", tab, props: SettingsPanelProps { app, active: active && current, compact, on_navigate } }
            }
            crate::primitives::motion::Presented { open: confirm_discard() && active,
            if confirm_discard() && active {
                crate::features::dialogs::ConfirmSettingsActionDialog {
                    title: "Discard these unsaved settings?".to_owned(),
                    description: "Discard this page's changes and open the current machine or project? Chat drafts and open files aren't affected.".to_owned(),
                    action: "Discard edits and open current".to_owned(),
                    on_cancel: move |_| confirm_discard.set(false),
                    on_confirm: move |_| {
                        if !active { return; }
                        owner.set(ownership::PanelOwner::capture(app, scope));
                        generation += 1;
                        confirm_discard.set(false);
                    },
                }
            }
            }
    }
}

#[component]
fn ScopeLabel(
    app: Signal<AppState>,
    scope: SettingsScope,
    platform: AppPlatform,
    #[props(default = true)] compact: bool,
) -> Element {
    let state = app.read();
    let machine =
        kanto_frontend_shared::presentation::scope_label::machine_label(&state.machine_name);
    let project = state.projects.selected_id.as_deref().map(|id| {
        state
            .projects
            .registered
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.label.as_str())
            .unwrap_or(id)
    });
    if !compact && scope != SettingsScope::Device {
        return rsx! {
            Div { class: "settings-desktop-scope",
                Div { class: "settings-desktop-scope-machines", span { "{machine}" } }
                if state.auth.owner_identity().is_none() { span { "Not authenticated" } }
                if scope == SettingsScope::Project {
                    if let Some(project) = project { span { "{project}" } }
                }
            }
        };
    }
    rsx! {
        p { class: "settings-release-scope",
            if scope == SettingsScope::Device {
                "{scope.label(platform)}"
            } else {
                "{machine}"
                if state.auth.owner_identity().is_none() { " · Not authenticated" }
            }
            if scope == SettingsScope::Project {
                if let Some(id) = project { " · {id}" }
                else { " · No project selected (machine defaults only)" }
            }
        }
    }
}

#[component]
fn SettingsNavList(
    query: String,
    selected: Option<SettingsTab>,
    on_select: EventHandler<SettingsTab>,
    #[props(default = true)] compact: bool,
) -> Element {
    // Secondary pages remain searchable and routable without crowding the
    // desktop index. Phone keeps its existing complete list.
    let visible = |d: &&catalog::Destination| {
        catalog::matches(&query, d)
            && (compact
                || !query.trim().is_empty()
                || !matches!(
                    d.tab,
                    SettingsTab::Skills
                        | SettingsTab::Schedules
                        | SettingsTab::Devices
                        | SettingsTab::Diagnostics
                ))
    };
    let count = GROUPS
        .iter()
        .flat_map(|g| g.destinations)
        .filter(visible)
        .count();
    rsx! {
        for group in GROUPS.iter().filter(|group| group.destinations.iter().filter(visible).next().is_some()) {
            Section { key: "{group.title}", class: "settings-release-group", aria_label: group.title,
                h2 { "{group.title}" }
                for destination in group.destinations.iter().filter(visible) {
                    Button { key: "{destination.slug}", id: "settings-destination-{destination.slug}", class: "settings-release-nav-row",
                        aria_current: if selected == Some(destination.tab) { Some("page") } else { None },
                        onclick: { let tab = destination.tab; move |_| on_select.call(tab) },
                        SettingsMenuIcon { name: if !compact { match destination.tab { SettingsTab::Machines => "monitor", SettingsTab::NetworkProxies => "globe", SettingsTab::Hooks => "bolt", SettingsTab::EditorTerminal => "prompt", SettingsTab::ExtensionsMcp => "puzzle", SettingsTab::BackupImport => "download", _ => destination.icon } } else { destination.icon } }
                        span { class: "settings-release-nav-copy", span { "{destination.title}" } }
                        span { class: "settings-release-chevron", aria_hidden: "true", "›" }
                    }
                }
            }
        }
        if count == 0 { p { class: "settings-release-no-match", role: "status", "No settings match ‘{query}’." } }
    }
}
