//! The drawer's footer, one row like the desktop's: the machine on the left,
//! then Dashboard (with how many things need you) and Settings.
use crate::components::desktop::sidebar::icons::Icon;
use crate::primitives::controls::{Button, Nav};
use dioxus::prelude::*;
use kanto_contracts::attention::AttentionFeed;

/// The count beside Dashboard; hidden at zero and while the list is unknown.
fn needs_count(feed: Option<&AttentionFeed>) -> Option<u32> {
    feed.map(|feed| feed.count).filter(|count| *count > 0)
}

#[component]
pub(super) fn Footer(
    attention: Memo<Option<AttentionFeed>>,
    on_dashboard: EventHandler<()>,
    on_settings: EventHandler<()>,
) -> Element {
    let count = needs_count(attention.read().as_ref());
    rsx! {
        Nav { class: "phone-drawer-actions", aria_label: "App",
            crate::components::shared::sidebar::MachineRow { phone: true }
            Button { class: "phone-tool", r#type: "button", aria_label: "Dashboard",
                onclick: move |_| on_dashboard.call(()),
                Icon { name: "dashboard" }
                if let Some(count) = count {
                    span { class: "needs-count", aria_label: "{count} need you", "{count}" }
                }
            }
            Button { id: "account-settings", class: "phone-tool", r#type: "button", aria_label: "Settings",
                onclick: move |_| on_settings.call(()),
                Icon { name: "settings" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_shows_only_when_something_needs_you() {
        let feed = |count| AttentionFeed {
            rows: Vec::new(),
            count,
        };
        assert_eq!(needs_count(None), None);
        assert_eq!(needs_count(Some(&feed(0))), None);
        assert_eq!(needs_count(Some(&feed(3))), Some(3));
    }
}
