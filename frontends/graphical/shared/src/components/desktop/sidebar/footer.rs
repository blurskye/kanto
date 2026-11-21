//! The wide sidebar's footer: the machine row, then Dashboard (with how many
//! things need you) and Settings.
use super::icons::Icon;
use crate::models::{AppState, ModalView};
use crate::primitives::controls::{Button, Div};
use dioxus::prelude::*;
use kanto_contracts::attention::AttentionFeed;
use kanto_frontend_shared::commands::shortcuts::ShortcutAction;

/// The count beside Dashboard, waiting bot copies included; hidden at zero and
/// while the list is unknown.
pub(super) fn needs_count(feed: Option<&AttentionFeed>, changes: usize) -> Option<u32> {
    crate::features::attention::badge(feed, changes)
}

#[component]
pub(super) fn Footer(
    app: Signal<AppState>,
    attention: Memo<Option<AttentionFeed>>,
    dashboard: Option<Signal<bool>>,
    on_open_modal: EventHandler<ModalView>,
) -> Element {
    let changes = try_consume_context::<crate::features::attention::Live>()
        .map_or(0, |live| live.changes.read().len());
    let count = needs_count(attention.read().as_ref(), changes);
    let settings = super::shortcut(ShortcutAction::OpenSettings)
        .map_or_else(|| "Settings".to_owned(), |keys| format!("Settings {keys}"));
    rsx! {
        Div { class: "sidebar-footer",
            crate::components::shared::sidebar::MachineRow {}
            if let Some(mut dashboard) = dashboard {
                Button { class: if dashboard() { "sidebar-tool active" } else { "sidebar-tool" }, r#type: "button",
                    aria_label: "Dashboard", aria_pressed: dashboard().to_string(), title: "Dashboard",
                    onclick: move |_| {
                        let open = !*dashboard.peek();
                        if open { let mut app = app; app.write().ui.desktop_scheduled = false; }
                        dashboard.set(open);
                    },
                    Icon { name: "dashboard" }
                    if let Some(count) = count {
                        span { class: "needs-count", aria_label: "{count} need you", "{count}" }
                    }
                }
            }
            Button { class: "sidebar-tool", r#type: "button", aria_label: "Settings", title: settings,
                onclick: move |_| on_open_modal.call(ModalView::Settings),
                Icon { name: "settings" }
            }
        }
    }
}
