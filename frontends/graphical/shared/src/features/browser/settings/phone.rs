//! Compact Browser settings, in the phone's Browsing group.
use super::*;

#[component]
pub(crate) fn PhoneBrowserSettings(app: Signal<AppState>) -> Element {
    let (model, change, current) = use_profiles(app);
    rsx! { PhoneBrowserView { model, change, current } }
}

#[component]
pub(super) fn PhoneBrowserView(
    model: Signal<Model>,
    change: EventHandler<Change>,
    current: bool,
) -> Element {
    let view = model.read();
    let blocked = !current || view.roster.is_none() || view.pending.is_some();
    rsx! {
        SkPage { label: "Browser",
            SkSection { title: "Browsing",
                SkCard {
                    div { class: "browser-profiles-header",
                        SkRow { title: "Profiles", meta: "Each keeps its own cookies and sign-ins",
                            end: rsx! { AddProfile { model, blocked } } }
                    }
                    if let Some(roster) = view.roster.as_ref() {
                        for profile in roster.profiles.iter().cloned() {
                            ProfileRow { key: "{profile.id}", is_default: roster.default_profile == profile.id,
                                grant: None, profile, model, change, blocked, desktop: false }
                        }
                    }
                }
                if let Some(roster) = view.roster.as_ref() {
                    div { style: "margin-top:12px",
                        SkCard { AgentProfile { roster: roster.clone(), change, blocked,
                            busy: matches!(view.pending, Some(Change::Roster(BrowserProfileChange::SetAgent { .. }))), desktop: false }
                            SettingsFailure { model, in_dialog: false }
                        }
                    }
                }
            }
            if view.dialog.is_some() { ProfileEditor { model, change, blocked, desktop: false } }
        }
    }
}
