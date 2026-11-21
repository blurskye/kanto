//! Phone-only settings navigation. Feature panels and drafts stay in SettingsPage.
mod connectors;
use crate::{
    features::{
        settings::{catalog, SettingsTab},
        settings_controls::{SettingsBackIcon, SettingsChevronIcon, SettingsMenuIcon},
    },
    primitives::controls::{Button, Div, Header, Input, Section},
};
pub(crate) use connectors::PhoneConnectorServices;
use dioxus::prelude::*;

pub(crate) fn title(tab: SettingsTab) -> &'static str {
    match tab {
        SettingsTab::App => "General",
        SettingsTab::BackupImport => "Import & export",
        _ => tab.title(),
    }
}

fn primary(tab: SettingsTab) -> bool {
    !matches!(
        tab,
        SettingsTab::Skills
            | SettingsTab::Schedules
            | SettingsTab::Devices
            | SettingsTab::Diagnostics
    )
}

#[component]
pub(crate) fn PhoneSettingsIndexBar(
    mut query: Signal<String>,
    on_close: EventHandler<()>,
) -> Element {
    rsx! {
        style { {include_str!("phone.css")} }
        style { {include_str!("panels.css")} }
        Header { class: "phone-settings-bar phone-settings-index-bar",
            Button { class: "phone-settings-back", aria_label: "Back to app", onclick: move |_| on_close.call(()), SettingsBackIcon {} }
            label { class: "phone-settings-search",
                SettingsMenuIcon { name: "search" }
                Input { r#type: "search", aria_label: "Search settings", placeholder: "Search settings", value: query(),
                    oninput: move |event: FormEvent| query.set(event.value()) }
            }
        }
    }
}

#[component]
pub(crate) fn PhoneSettingsPageBar(
    tab: SettingsTab,
    unknown: bool,
    on_back: EventHandler<()>,
) -> Element {
    rsx! {
        Header { class: "phone-settings-bar phone-settings-page-bar",
            Button { class: "phone-settings-back", aria_label: "Back to settings", onclick: move |_| on_back.call(()), SettingsBackIcon {} }
            h1 { id: "phone-settings-section-heading", tabindex: "-1",
                if unknown { "Settings section not found" } else { "{title(tab)}" }
            }
        }
    }
}

pub(crate) fn has_machine_bar(tab: SettingsTab) -> bool {
    matches!(
        tab,
        SettingsTab::QuotaUsage
            | SettingsTab::Providers
            | SettingsTab::PoolsModels
            | SettingsTab::ModelOverrides
            | SettingsTab::Memory
            | SettingsTab::Tools
            | SettingsTab::ExtensionsMcp
            | SettingsTab::Connectors
            | SettingsTab::Machines
            | SettingsTab::Secrets
            | SettingsTab::Storage
            | SettingsTab::BackupImport
            | SettingsTab::MediaVoice
            | SettingsTab::Hooks
            | SettingsTab::NetworkProxies
    )
}

#[component]
pub(crate) fn PhoneSettingsMachineBar() -> Element {
    rsx! { Div { class: "phone-settings-machine", crate::features::machines::MachinesPanel { picker: true } } }
}

#[component]
pub(crate) fn PhoneSettingsNav(query: String, on_select: EventHandler<SettingsTab>) -> Element {
    let searching = !query.trim().is_empty();
    let visible = |destination: &&catalog::Destination| {
        (primary(destination.tab) || searching) && catalog::matches(&query, destination)
    };
    let count = catalog::GROUPS
        .iter()
        .flat_map(|group| group.destinations)
        .filter(visible)
        .count();
    rsx! {
        Div { class: "phone-settings-list",
            for group in catalog::GROUPS.iter().filter(|group| group.destinations.iter().filter(visible).count() > 0) {
                Section { key: "{group.title}", class: "phone-settings-group", aria_label: group.title,
                    h2 { "{group.title}" }
                    Div { class: "phone-settings-card",
                        for destination in group.destinations.iter().filter(visible) {
                            Button { key: "{destination.slug}", id: "phone-settings-destination-{destination.slug}", class: "phone-settings-link",
                                onclick: { let tab = destination.tab; move |_| on_select.call(tab) },
                                span { class: "phone-settings-icon", PhoneSettingsIcon { tab: destination.tab } }
                                span { "{title(destination.tab)}" }
                                SettingsChevronIcon {}
                            }
                        }
                    }
                }
            }
            if count == 0 { p { class: "phone-settings-note", role: "status", "No settings found" } }
        }
    }
}

#[component]
fn PhoneSettingsIcon(tab: SettingsTab) -> Element {
    use SettingsTab::*;
    let path = match tab {
        App => "M9.7 4.3a2.3 2.3 0 0 1 4.6 0l.2.8.8.5.8-.2a2.3 2.3 0 0 1 2.3 4l-.6.6v1l.6.6a2.3 2.3 0 0 1-2.3 4l-.8-.2-.8.5-.2.8a2.3 2.3 0 0 1-4.6 0l-.2-.8-.8-.5-.8.2a2.3 2.3 0 0 1-2.3-4l.6-.6v-1l-.6-.6a2.3 2.3 0 0 1 2.3-4l.8.2.8-.5.2-.8ZM15 10.5a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z",
        Appearance => "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Zm4 0v18",
        Providers | Connectors => "M8 2v6m8-6v6M5 8h14v4a7 7 0 0 1-14 0V8Zm7 11v3",
        PoolsModels => "m12 3 10 5-10 5L2 8l10-5Zm-10 9 10 5 10-5M2 16l10 5 10-5",
        QuotaUsage => "M3 3v18h18M7 16v-4m5 4V9m5 7v-5M7 8l5-4 5 3 4-5",
        MediaVoice => "M3 3h18v18H3V3Zm4 4h.01M3 16l5-5 4 4 4-6 5 7",
        EditorTerminal => "m4 5 6 6-6 6m8 0h8",
        Hooks => "m13 2-10 12h8l-1 8L21 9h-8l1-7Z",
        Machines => "M3 3h18v14H3V3Zm9 14v4m-4 0h8",
        BackupImport => "M12 3v12m-5-5 5 5 5-5M3 15v6h18v-6",
        NetworkProxies => "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM2 12h20M12 2a18 18 0 0 1 0 20 18 18 0 0 1 0-20Z",
        Agents => "M5 8h14v11H5V8Zm4 4v2m6-2v2M9 17h6M12 8V4M10 4h4M2 12v4m20-4v4",
        Memory => "M9 3a3 3 0 0 0-3 3v1a4 4 0 0 0-2 7 4 4 0 0 0 5 6h1V3H9Zm6 0a3 3 0 0 1 3 3v1a4 4 0 0 1 2 7 4 4 0 0 1-5 6h-1V3h1ZM6 7l2 2m-4 5 4-1m10-6-2 2m4 5-4-1",
        _ => return rsx! { SettingsMenuIcon { name: tab.metadata().icon } },
    };
    rsx! { svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, view_box: "0 0 24 24", "aria-hidden": "true", path { d: path } } }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(query: String) -> Element {
        rsx! { PhoneSettingsNav { query, on_select: |_| {} } }
    }

    fn render(query: &str) -> String {
        let mut dom = VirtualDom::new_with_props(scene, query.to_owned());
        dom.rebuild_in_place();
        dioxus::ssr::render(&dom)
    }

    #[test]
    fn phone_index_groups_supported_pages_into_full_width_cards() {
        let html = render("");
        assert_eq!(html.matches("class=\"phone-settings-card\"").count(), 5);
        assert_eq!(html.matches("class=\"phone-settings-link\"").count(), 23);
        assert!(html.contains("phone-settings-destination-model-overrides"));
        assert!(html.contains(">General<"), "{html}");
        assert!(html.contains("Import &#38; export"), "{html}");
        assert!(!html.contains("General &#38; profile"));
        assert!(!html.contains("aria-current") && !html.contains("Workflows"));
        for tab in SettingsTab::all().filter(|tab| primary(*tab)) {
            assert_eq!(
                html.matches(&format!("id=\"phone-settings-destination-{}\"", tab.slug()))
                    .count(),
                1
            );
        }
    }

    #[test]
    fn search_keeps_nested_settings_reachable_and_filters_all_words() {
        for (query, tab) in [
            ("quiet HOURS", SettingsTab::Notifications),
            ("clipboard", SettingsTab::App),
            ("skill.md", SettingsTab::Skills),
            ("timezone", SettingsTab::Schedules),
            ("paired clients", SettingsTab::Devices),
            ("redacted logs", SettingsTab::Diagnostics),
        ] {
            assert!(render(query).contains(&format!("phone-settings-destination-{}", tab.slug())));
        }
        assert!(render("unmatched-📄").contains("No settings found"));
    }

    #[test]
    fn phone_settings_machine_bar_is_limited_to_the_reference_pages() {
        let tabs: Vec<_> = SettingsTab::all()
            .filter(|tab| has_machine_bar(*tab))
            .collect();
        assert_eq!(tabs.len(), 15);
        assert!(!has_machine_bar(SettingsTab::EditorTerminal));
        for tab in [
            SettingsTab::QuotaUsage,
            SettingsTab::Providers,
            SettingsTab::PoolsModels,
            SettingsTab::ModelOverrides,
            SettingsTab::Memory,
            SettingsTab::Tools,
            SettingsTab::ExtensionsMcp,
            SettingsTab::Connectors,
            SettingsTab::Machines,
            SettingsTab::Secrets,
            SettingsTab::Storage,
            SettingsTab::BackupImport,
            SettingsTab::MediaVoice,
            SettingsTab::Hooks,
            SettingsTab::NetworkProxies,
        ] {
            assert!(tabs.contains(&tab));
        }
    }

    #[test]
    fn phone_header_has_a_back_arrow_and_left_aligned_page_title() {
        fn scene() -> Element {
            rsx! { PhoneSettingsPageBar { tab: SettingsTab::App, unknown: false, on_back: |_| {} } }
        }
        let mut dom = VirtualDom::new(scene);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Back to settings") && html.contains(">General</h1>"));
        assert!(html.contains("tabindex=\"-1\"") && !html.contains("Computer"));
    }
}
