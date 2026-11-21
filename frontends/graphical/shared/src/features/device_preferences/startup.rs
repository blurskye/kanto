//! Explicit first-selection owner. Read saved roster before mounting a runtime;
//! no pairing/default/profile write and no live network request.
use kanto_contracts::{
    device_preferences::{GeneralPreferences, StartupMachine},
    machines::SavedMachine,
};
pub(crate) const LOCAL_ID: &str = "local-installation";
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InitialMachine {
    Local,
    Paired(String),
    Picker { reason: Option<String> },
}
#[derive(Clone)]
pub(crate) struct Bootstrap {
    pub initial: InitialMachine,
    pub choices: Vec<(String, String)>,
}
fn select(preferences: &GeneralPreferences, roster: &[SavedMachine], local: bool) -> Bootstrap {
    let mut choices = Vec::new();
    if local {
        choices.push((LOCAL_ID.into(), "This computer".into()));
    }
    for machine in roster {
        // Exact stored IDs, not labels, are passed to the existing auth owner.
        // A malformed/colliding roster is not an excuse to pick another runtime.
        let id = &machine.profile.id;
        if id == LOCAL_ID
            || id.is_empty()
            || id.len() > 128
            || id.chars().any(char::is_control)
            || choices.iter().any(|(old, _)| old == id)
        {
            return Bootstrap {
                initial: InitialMachine::Picker {
                    reason: Some(
                        "Your saved machine list couldn't be read. Choose a machine.".into(),
                    ),
                },
                choices: vec![],
            };
        }
        choices.push((id.clone(), machine.profile.label.clone()));
    }
    let initial = match &preferences.startup_machine {
        StartupMachine::Pinned(id) if local && id == LOCAL_ID => InitialMachine::Local,
        StartupMachine::Pinned(id) if roster.iter().any(|m| m.profile.id == *id) => {
            InitialMachine::Paired(id.clone())
        }
        StartupMachine::Pinned(_) => InitialMachine::Picker {
            reason: Some("Your startup machine isn't available. Choose a machine.".into()),
        },
        StartupMachine::PlatformDefault if local => InitialMachine::Local,
        StartupMachine::PlatformDefault => match roster
            .iter()
            .filter(|m| m.is_default)
            .collect::<Vec<_>>()
            .as_slice()
        {
            [machine] => InitialMachine::Paired(machine.profile.id.clone()),
            [] => InitialMachine::Picker { reason: None },
            _ => InitialMachine::Picker {
                reason: Some("More than one default machine is saved. Choose one.".into()),
            },
        },
    };
    Bootstrap { initial, choices }
}
#[cfg(all(
    any(feature = "desktop-client", feature = "remote-client"),
    any(feature = "webview", feature = "device-store"),
    not(feature = "server"),
    not(target_arch = "wasm32")
))]
pub(crate) async fn bootstrap(local_available: bool) -> Result<Bootstrap, String> {
    let preferences = crate::platform::device_preferences::startup_preferences().await?;
    let roster = blocking::unblock(kanto_client::machines_client::list_machines)
        .await
        .map_err(|_| "Your saved machine list couldn't be read. Choose a machine.".to_owned())?;
    Ok(select(&preferences, &roster, local_available))
}
#[cfg(not(all(
    any(feature = "desktop-client", feature = "remote-client"),
    any(feature = "webview", feature = "device-store"),
    not(feature = "server"),
    not(target_arch = "wasm32")
)))]
pub(crate) async fn bootstrap(_local_available: bool) -> Result<Bootstrap, String> {
    Err("Saved machines aren't available here. Choose a machine.".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn machine(id: &str, default: bool) -> SavedMachine {
        SavedMachine {
            profile: kanto_contracts::machines::RemoteServerProfile {
                id: id.into(),
                label: "Ω machine".into(),
                endpoint_id: "endpoint".into(),
                endpoint_fingerprint: "fingerprint".into(),
                device_id: "device".into(),
                user_id: "alice".into(),
                role: "admin".into(),
            },
            is_default: default,
        }
    }
    #[test]
    fn saved_pin_controls_actual_first_selection_never_falls_back_or_writes_roster() {
        let roster = vec![machine("a", true), machine("b", false)];
        let original = serde_json::to_vec(&roster).unwrap();
        let pinned = GeneralPreferences {
            startup_machine: StartupMachine::Pinned("b".into()),
        };
        assert_eq!(
            select(&pinned, &roster, true).initial,
            InitialMachine::Paired("b".into())
        );
        let missing = GeneralPreferences {
            startup_machine: StartupMachine::Pinned("missing".into()),
        };
        assert!(matches!(
            select(&missing, &roster, true).initial,
            InitialMachine::Picker { reason: Some(_) }
        ));
        assert_eq!(
            select(&GeneralPreferences::default(), &roster, false).initial,
            InitialMachine::Paired("a".into())
        );
        assert_eq!(
            select(&GeneralPreferences::default(), &roster, true).initial,
            InitialMachine::Local
        );
        assert_eq!(serde_json::to_vec(&roster).unwrap(), original);
    }
    #[test]
    fn duplicate_ids_defaults_or_unavailable_local_pin_require_explicit_picker() {
        let p = GeneralPreferences {
            startup_machine: StartupMachine::Pinned(LOCAL_ID.into()),
        };
        assert!(matches!(
            select(&p, &[], false).initial,
            InitialMachine::Picker { .. }
        ));
        assert_eq!(select(&p, &[], true).initial, InitialMachine::Local);
        assert!(matches!(
            select(
                &GeneralPreferences::default(),
                &[machine("a", true), machine("b", true)],
                false
            )
            .initial,
            InitialMachine::Picker { reason: Some(_) }
        ));
        assert!(matches!(
            select(
                &GeneralPreferences::default(),
                &[machine("a", true), machine("a", false)],
                true
            )
            .initial,
            InitialMachine::Picker { reason: Some(_) }
        ));
    }
}
