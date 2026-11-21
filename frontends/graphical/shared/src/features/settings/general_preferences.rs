//! Device-local startup and new-chat choices. Existing chats keep their own access.
use crate::platform::preferences::{self, Preference};
use dioxus::{
    core::{current_scope_id, Runtime},
    prelude::*,
};
use kanto_contracts::runs::access::AccessScope;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum OpenWith {
    #[default]
    LastChat,
    NewChat,
    Dashboard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Choices {
    pub open_with: OpenWith,
    pub access: AccessScope,
    pub confirm_delete: bool,
}
impl Default for Choices {
    fn default() -> Self {
        Self {
            open_with: OpenWith::LastChat,
            access: AccessScope::WorkspaceWrite,
            confirm_delete: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Setting {
    OpenWith,
    Access,
    ConfirmDelete,
}

#[derive(Clone, Copy)]
pub(crate) struct GeneralPreferences {
    pub value: Signal<Choices>,
    pub ready: Signal<bool>,
    pub saving: Signal<bool>,
    pub(super) failed: Signal<Option<Setting>>,
    owner: ScopeId,
}
pub(crate) fn provide() {
    let mut owner = GeneralPreferences {
        value: use_signal(Choices::default),
        ready: use_signal(|| false),
        saving: use_signal(|| false),
        failed: use_signal(|| None),
        owner: current_scope_id(),
    };
    use_context_provider(|| owner);
    let app = try_consume_context::<Signal<crate::models::AppState>>();
    let selection = crate::features::device_preferences::use_read_selection(app);
    use_effect(move || {
        let _ = selection();
        if *owner.ready.peek() {
            return;
        }
        let current = crate::features::device_preferences::read_is_current(app);
        spawn(async move {
            let result = crate::features::appearance::retry_device_read(|| async {
                if !current() {
                    return Err(());
                }
                preferences::load(Preference::General)
                    .await
                    .map_err(|_| ())?
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(|_| ())
            })
            .await;
            if current() {
                owner.accept_read(result);
            }
        });
    });
}
impl GeneralPreferences {
    fn accept_read(&mut self, result: Result<Option<Choices>, ()>) {
        if let Ok(value) = result {
            if let Some(value) = value {
                self.value.set(value);
            }
            self.ready.set(true);
        }
    }

    pub(super) fn change(mut self, value: Choices, setting: Setting) {
        if !*self.ready.peek() || *self.saving.peek() {
            return;
        }
        self.saving.set(true);
        self.failed.set(None);
        Runtime::current().spawn(self.owner, async move {
            let saved = match serde_json::to_string(&value) {
                Ok(raw) => preferences::save(Preference::General, raw).await.is_ok(),
                Err(_) => false,
            };
            self.finish_save(value, setting, saved);
        });
    }

    fn finish_save(&mut self, value: Choices, setting: Setting, saved: bool) {
        if saved {
            self.value.set(value);
        } else {
            self.failed.set(Some(setting));
        }
        self.saving.set(false);
    }
}
pub(crate) fn confirm_delete() -> bool {
    try_consume_context::<GeneralPreferences>()
        .is_none_or(|p| !*p.ready.peek() || p.value.peek().confirm_delete)
}

pub(crate) fn default_access() -> AccessScope {
    try_consume_context::<GeneralPreferences>()
        .map(|p| p.value.read().access)
        .unwrap_or(AccessScope::WorkspaceWrite)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_startup_read_is_quiet_and_not_ready() {
        fn scene() -> Element {
            provide();
            let mut owner = use_context::<GeneralPreferences>();
            let saved = Choices {
                open_with: OpenWith::Dashboard,
                ..Choices::default()
            };
            owner.value.set(saved);
            owner.accept_read(Err(()));
            assert_eq!(*owner.value.peek(), saved);
            assert!(!*owner.ready.peek());
            assert!(owner.failed.peek().is_none());
            rsx! {}
        }
        VirtualDom::new(scene).rebuild_in_place();
    }

    #[test]
    fn failed_explicit_startup_save_marks_only_that_control_and_keeps_the_old_choice() {
        fn scene() -> Element {
            provide();
            let mut owner = use_context::<GeneralPreferences>();
            let old = *owner.value.peek();
            owner.finish_save(
                Choices {
                    open_with: OpenWith::Dashboard,
                    ..old
                },
                Setting::OpenWith,
                false,
            );
            assert_eq!(*owner.value.peek(), old);
            assert!(matches!(*owner.failed.peek(), Some(Setting::OpenWith)));
            rsx! {}
        }
        VirtualDom::new(scene).rebuild_in_place();
    }

    #[test]
    fn startup_choices_round_trip_without_changing_access_implicitly() {
        for open_with in [OpenWith::LastChat, OpenWith::NewChat, OpenWith::Dashboard] {
            let chosen = Choices {
                open_with,
                access: AccessScope::FullAccess,
                confirm_delete: false,
            };
            assert_eq!(
                serde_json::from_str::<Choices>(&serde_json::to_string(&chosen).unwrap()).unwrap(),
                chosen
            );
        }
        assert_eq!(
            serde_json::from_str::<Choices>("{}").unwrap(),
            Choices::default()
        );
        assert!(serde_json::from_str::<Choices>(r#"{"access":"invalid"}"#).is_err());
    }

    #[test]
    fn deletion_confirmation_is_safe_until_preferences_load() {
        fn scene() -> Element {
            provide();
            let mut owner = use_context::<GeneralPreferences>();
            use_hook(move || {
                assert!(confirm_delete());
                owner.value.write().confirm_delete = false;
                assert!(confirm_delete(), "unloaded preferences must still ask");
                owner.ready.set(true);
                assert!(!confirm_delete());
                owner.value.write().confirm_delete = true;
                assert!(confirm_delete());
            });
            rsx! {}
        }
        let mut dom = VirtualDom::new(scene);
        dom.rebuild_in_place();
    }
}
