//! Device identity and machine naming are separate owners, sharing one root sheet.
use crate::{
    models::AppState,
    primitives::controls::{Button, Div, Input, Section},
};
use dioxus::prelude::*;

#[cfg(any(
    target_arch = "wasm32",
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
))]
pub(crate) enum IdentityFailure {
    Request(kanto_client::connection::ClientError),
    Blocked(String),
}

#[cfg(any(
    target_arch = "wasm32",
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
))]
impl IdentityFailure {
    pub(crate) fn setup(self) -> kanto_client::connection::ClientError {
        match self {
            Self::Request(error) => error,
            Self::Blocked(_) => kanto_client::connection::ClientError::StaleContext,
        }
    }

    pub(crate) fn message(
        self,
        request_error: impl FnOnce(kanto_client::connection::ClientError) -> String,
    ) -> String {
        match self {
            Self::Request(error) => request_error(error),
            Self::Blocked(message) => message,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Target {
    Device,
    Machine,
}
#[derive(Clone, Debug, Default, PartialEq)]
struct Device {
    name: Option<String>,
    avatar: Option<String>,
    #[cfg(any(
        all(target_os = "android", feature = "remote-client"),
        all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )
    ))]
    profile: Option<kanto_client::machines_client::profile::DeviceProfile>,
    pending: bool,
    error: Option<String>,
}
#[derive(Clone, Copy)]
struct Editors {
    target: Signal<Option<Target>>,
    device: Signal<Device>,
}

// Lives outside machine sessions and onboarding: closing Settings or switching
// machines cannot cancel identity delivery or make a PC the profile owner.
pub(crate) fn maintain() {
    #[cfg(any(
        all(target_os = "android", feature = "remote-client"),
        all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )
    ))]
    {
        let mut device = use_signal(local_device);
        use_context_provider(|| device);
        use_future(move || async move {
            loop {
                let ready = matches!(
                    kanto_client::machines_client::profile::initialize().await,
                    Ok(Some(_))
                );
                let current = local_device();
                if !device.peek().pending && *device.peek() != current {
                    device.set(current);
                }
                if ready {
                    let _ = kanto_client::machines_client::profile::reconcile().await;
                }
                let current = local_device();
                if !device.peek().pending && *device.peek() != current {
                    device.set(current);
                }
                kanto_client::machines_client::profile::wait_for_retry().await;
            }
        });
    }
}
#[cfg(any(
    all(target_os = "android", feature = "remote-client"),
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
))]
fn local_device() -> Device {
    match kanto_client::machines_client::profile::load_for_edit() {
        Ok(Some(profile)) => Device::saved(profile),
        Ok(None) => Device {
            error: Some(
                "Connect your previous machine to restore the name, or choose one here.".into(),
            ),
            ..Default::default()
        },
        Err(_) => Device {
            name: kanto_client::machines_client::profile::saved_name()
                .ok()
                .flatten(),
            error: Some("Couldn't read this device's profile.".into()),
            ..Default::default()
        },
    }
}
pub(crate) fn provide(_app: Signal<AppState>) {
    #[cfg(any(
        all(target_os = "android", feature = "remote-client"),
        all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )
    ))]
    let device = use_context::<Signal<Device>>();
    #[cfg(not(any(
        all(target_os = "android", feature = "remote-client"),
        all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )
    )))]
    let device = use_signal(Device::default);
    use_context_provider(|| Editors {
        target: Signal::new(None),
        device,
    });
    // Companion presentation owner shares this existing root lifetime, not the
    // selected machine or a clipped/sidebar-transformed component lifetime.
    crate::components::shared::sidebar::provide_account();
}

pub(crate) fn device_name() -> Option<String> {
    try_consume_context::<Editors>()
        .map(|editors| editors.device)
        .or_else(try_consume_context::<Signal<Device>>)
        .and_then(|device| device.read().name.clone())
}

pub(crate) fn device_avatar() -> Option<String> {
    try_consume_context::<Editors>()
        .map(|editors| editors.device)
        .or_else(try_consume_context::<Signal<Device>>)
        .and_then(|device| device.read().avatar.clone())
}

#[component]
pub(crate) fn DeviceImage(name: String, avatar: Option<String>) -> Element {
    let mut broken = use_signal(|| false);
    use_effect(use_reactive!(|avatar| {
        let _ = avatar;
        broken.set(false);
    }));
    rsx! {
        if let Some(value) = avatar.filter(|value| kanto_contracts::avatars::raster(value) && !broken()) {
            img { class: "size-full rounded-[inherit] object-cover", src: value, alt: "", draggable: "false", onerror: move |_| broken.set(true) }
        } else { "{initials(&name)}" }
    }
}

pub(crate) fn device_profile_available() -> bool {
    cfg!(any(
        all(target_os = "android", feature = "remote-client"),
        all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )
    )) && try_consume_context::<Editors>().is_some()
}

pub(crate) fn edit_device_profile() {
    if device_profile_available() {
        if let Some(mut editors) = try_consume_context::<Editors>() {
            editors.target.set(Some(Target::Device));
        }
    }
}

#[component]
pub(crate) fn Profile(
    target: Target,
    name: String,
    #[props(default = true)] active: bool,
    #[props(default)] compact: bool,
) -> Element {
    let editors = try_consume_context::<Editors>();
    let label = if target == Target::Device {
        "Edit device profile"
    } else {
        "Rename machine"
    };
    let mut sheets = editors.map(|e| e.target);
    use_effect(use_reactive!(|active| {
        if !active {
            if let Some(ref mut sheet) = sheets {
                if *sheet.peek() == Some(target) {
                    sheet.set(None);
                }
            }
        }
    }));
    if compact {
        return rsx! { Section { class: "settings-release-section", aria_label: "Connected machines",
            h2 { "Connected machines" }
            div { class: "settings-card",
                Button { class: "settings-row-button", aria_label: label, aria_haspopup: "dialog", disabled: !active || editors.is_none(),
                    onclick: move |_| if let Some(ref mut sheet) = sheets { sheet.set(Some(target)); },
                    span { class: "settings-row-icon", crate::features::settings_controls::SettingsMenuIcon { name: "monitor" } }
                    span { class: "settings-row-copy", strong { "Machine name" } small { "{name}" } }
                    span { class: "settings-row-chevron", "›" }
                }
            }
        } };
    }
    rsx! { Section { class: "settings-machine-identity",
        Button { class: "settings-machine-profile", aria_label: label, aria_haspopup: "dialog",
            onclick: move |_| if let Some(ref mut sheet) = sheets { sheet.set(Some(target)); },
            span { class: "settings-machine-avatar", aria_hidden: "true",
                if target == Target::Machine { crate::features::settings_controls::SettingsMenuIcon { name: "server" } }
                else { DeviceImage { name: name.clone(), avatar: device_avatar() } }
                span { class: "settings-machine-edit",
                    svg { view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE,
                        path { d: "m16 3 5 5-12 12-6 1 1-6L16 3Zm-2 2 5 5" }
                    }
                }
            }
            span { class: "settings-machine-name", "{name}" }
        }
    } }
}
#[component]
pub(crate) fn DeviceProfile(active: bool) -> Element {
    let editors = try_consume_context::<Editors>();
    let device = editors.map(|e| e.device.read().clone()).unwrap_or_default();
    rsx! {
        Profile { target: Target::Device, name: device.name.clone().unwrap_or_else(|| "Name this device".into()), active }
        if let Some(error) = device.error { p { class: "identity-notice", role: "status", "{error}" } }
    }
}
pub(crate) fn initials(name: &str) -> String {
    name.split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .take(2)
        .collect()
}

#[component]
pub(crate) fn Host(app: Signal<AppState>) -> Element {
    let editors = use_context::<Editors>();
    let target = (editors.target)();
    let mut previous = use_signal(|| target);
    use_effect(use_reactive!(|target| {
        if target.is_some() {
            previous.set(target);
        }
    }));
    let reduced = try_consume_context::<super::appearance::Appearance>()
        .is_some_and(|a| a.value().reduce_motion(*a.system.read()));
    use_resource(use_reactive!(|target, reduced| async move {
        if target.is_none() {
            if !reduced {
                futures_timer::Delay::new(std::time::Duration::from_millis(200)).await;
            }
            previous.set(None);
        }
    }));
    rsx! {
        crate::components::shared::sidebar::ShellParityStyle {}
        crate::components::shared::sidebar::AccountHost { app }
        if let Some(kind) = target.or_else(|| previous()) {
            Editor { key: "{kind:?}", app, target: kind, active: target.is_some(), reduced }
        }
    }
}

fn profile_uses_sheet(platform: crate::models::AppPlatform, compact: bool) -> bool {
    match platform {
        crate::models::AppPlatform::Mobile => true,
        crate::models::AppPlatform::Desktop => false,
        crate::models::AppPlatform::Web => compact,
    }
}

#[derive(Clone)]
struct DeviceDraft {
    saved: Device,
    name: String,
    avatar: Option<String>,
    ticket: super::draft::Edit,
}
impl DeviceDraft {
    fn new(saved: Device) -> Self {
        Self {
            name: saved.name.clone().unwrap_or_default(),
            avatar: saved.avatar.clone(),
            saved,
            ticket: Default::default(),
        }
    }
    fn changed_name(&self) -> bool {
        self.name.trim() != self.saved.name.as_deref().unwrap_or_default().trim()
    }
    fn changed_avatar(&self) -> bool {
        #[cfg(any(
            all(target_os = "android", feature = "remote-client"),
            all(
                target_os = "linux",
                feature = "desktop-client",
                not(feature = "server")
            )
        ))]
        if let Some(profile) = &self.saved.profile {
            return self.avatar != profile.avatar;
        }
        self.avatar != self.saved.avatar
    }
    fn valid_edit(&self, target: Target) -> bool {
        match target {
            Target::Device => kanto_contracts::machines::valid_device_name(&self.name),
            Target::Machine => {
                self.changed_name()
                    && kanto_contracts::configuration::valid_machine_name(&self.name)
            }
        }
    }
    fn select(&mut self, ticket: &super::draft::Edit, value: String, active: bool) -> bool {
        if !active || self.ticket != *ticket {
            return false;
        }
        if kanto_contracts::avatars::raster(&value) {
            self.avatar = Some(value);
        } else if value == "agent" {
            self.avatar = None;
        } else {
            return false;
        }
        true
    }
}
#[cfg(any(
    all(target_os = "android", feature = "remote-client"),
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
))]
impl Device {
    fn saved(profile: kanto_client::machines_client::profile::DeviceProfile) -> Self {
        Self {
            name: Some(profile.name.clone()),
            avatar: profile.display_avatar().map(str::to_owned),
            error: (profile.avatar.is_some() && profile.display_avatar().is_none())
                .then(|| "Couldn't load this device's picture. Choose a new picture or save to remove it.".into()),
            profile: Some(profile),
            ..Default::default()
        }
    }
}

#[component]
fn Editor(mut app: Signal<AppState>, target: Target, active: bool, reduced: bool) -> Element {
    let mut editors = use_context::<Editors>();
    let platform = try_consume_context::<crate::models::AppPlatform>()
        .unwrap_or(crate::models::AppPlatform::Web);
    let layout = crate::routes::use_adaptive_layout();
    let mobile = profile_uses_sheet(platform, layout() == crate::routes::AdaptiveLayout::Mobile);
    let fresh = move || {
        if target == Target::Device {
            DeviceDraft::new(editors.device.peek().clone())
        } else {
            let state = app.peek();
            let mut draft = DeviceDraft::new(Device {
                name: state
                    .configuration
                    .as_ref()
                    .and_then(|saved| saved.machine_name.clone()),
                ..Default::default()
            });
            // A failed save keeps its draft, but unchanged means the saved name.
            draft.name = state.machine_name.clone();
            draft
        }
    };
    let mut draft = use_signal(fresh);
    let mut edited = use_signal(|| false);
    let mut avatar_busy = use_signal(|| false);
    let mut avatar_epoch = use_signal(|| 0u64);
    use_effect(move || {
        let saved = editors.device.read().clone();
        if target == Target::Device && !edited() && !avatar_busy() && draft.peek().saved != saved {
            draft.set(DeviceDraft::new(saved));
        }
    });
    let mut composing = use_signal(|| false);
    let mut error = use_signal(|| {
        if target == Target::Device {
            editors.device.peek().error.clone()
        } else {
            None
        }
    });
    let mut drag = use_signal(|| None::<f64>);
    let mut was_active = use_signal(|| active);
    use_effect(use_reactive!(|active| {
        if active != *was_active.peek() {
            // Reset the draft and remount only its picker, never the composer.
            // An exiting sheet may be reused by a rapid Cancel/reopen.
            draft.set(fresh());
            avatar_epoch += 1;
            avatar_busy.set(false);
            edited.set(false);
            composing.set(false);
            drag.set(None);
            error.set(if target == Target::Device {
                editors.device.peek().error.clone()
            } else {
                None
            });
        }
        was_active.set(active);
    }));
    let busy = if target == Target::Device {
        editors.device.read().pending
    } else {
        app.read().configuration_pending
    };
    let machine_blocked = target == Target::Machine
        && (app.read().configuration.is_none() || app.read().configuration_edit.composing);
    let label = if target == Target::Device {
        "Device name"
    } else {
        "Machine name"
    };
    let mut close = move || {
        let pending = if target == Target::Device {
            editors.device.peek().pending
        } else {
            app.peek().configuration_pending
        };
        if !pending {
            // Invalidate synchronously, before an OS dialog can return and before
            // a same-target reopen is coalesced into the next render.
            draft.set(fresh());
            avatar_epoch += 1;
            avatar_busy.set(false);
            edited.set(false);
            composing.set(false);
            drag.set(None);
            error.set(if target == Target::Device {
                editors.device.peek().error.clone()
            } else {
                None
            });
            editors.target.set(None);
        }
    };
    super::back::use_back_handler(move || {
        if !active {
            return false;
        }
        close();
        true
    });
    let selected_ticket = draft.peek().ticket.clone();
    let busy_ticket = selected_ticket.clone();
    rsx! {
        Div { class: if mobile { "identity-sheet-layer mobile-sheet" } else { "identity-sheet-layer" },
            "data-phone": mobile.to_string(), "data-open": active.to_string(), "data-reduced": reduced.to_string(),
            "data-target": if target == Target::Device { "device" } else { "machine" },
            inert: if active { None } else { Some("") }, aria_hidden: (!active).to_string(),
            Button { class: "identity-sheet-backdrop", tabindex: "-1", aria_hidden: "true", onclick: move |_| close() }
            Section { class: "identity-sheet", role: "dialog", tabindex: "-1", aria_modal: active.to_string(), aria_label: if target == Target::Device { "Edit device profile" } else { "Rename machine" },
                onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape && !event.is_composing() { event.prevent_default(); event.stop_propagation(); close(); },
                onpointerup: move |event: PointerEvent| { if drag.take().is_some_and(|y| event.client_coordinates().y - y > 48.0) { close(); } },
                onpointercancel: move |_| drag.set(None),
                if mobile {
                    Div { class: "identity-sheet-grip", aria_hidden: "true", onpointerdown: move |event: PointerEvent| if event.is_primary() && !composing() { drag.set(Some(event.client_coordinates().y)); }, span {} }
                }
                if !mobile || target == Target::Machine {
                    h2 { class: "identity-dialog-title", if target == Target::Device { "Edit device profile" } else { "Rename machine" } }
                }
                if target == Target::Device {
                    Div { class: "identity-device-image", role: "group", aria_label: "Device picture",
                        super::avatars::AvatarEditor { key: "{avatar_epoch}", app, value: draft.read().avatar.clone().unwrap_or_else(|| "agent".into()),
                            fallback: initials(&draft.read().name),
                            preview_class: if mobile { "h-[120px]! w-[120px]! text-[42px]" } else { "h-[76px]! w-[76px]! text-[28px]" },
                            disabled: busy || !active,
                            on_busy: move |pending| {
                                if draft.try_peek().is_ok_and(|draft| draft.ticket == busy_ticket) { avatar_busy.set(pending); }
                            },
                            on_change: move |value| {
                                let active = *editors.target.peek() == Some(Target::Device);
                                if draft.write().select(&selected_ticket, value, active) { edited.set(true); }
                            }
                        }
                        p { class: "identity-image-hint", "Choose a photo or SVG with the camera button. Saved only on this device." }
                    }
                }
                label { class: "identity-name-field", span { "{label}" }
                    Input { value: draft.read().name.clone(), maxlength: 64, disabled: busy || !active, aria_label: label, autocomplete: "off",
                        oninput: move |event: FormEvent| { edited.set(true); draft.write().name = event.value(); },
                        oncompositionstart: move |_| { edited.set(true); composing.set(true); }, oncompositionend: move |_| composing.set(false) }
                }
                if let Some(message) = error() { p { class: "identity-notice", role: "alert", "{message}" } }
                Div { class: "identity-actions", role: "group", aria_label: if target == Target::Device { "Profile actions" } else { "Rename actions" },
                    Button { r#type: "button", class: "identity-cancel", disabled: busy || !active, autofocus: true,
                        onmounted: move |event| crate::primitives::focus::current().restore_element(event),
                        onclick: move |_| close(), "Cancel" }
                    Button { r#type: "button", class: "identity-save", aria_busy: busy, disabled: busy || avatar_busy() || composing() || machine_blocked || !active || !draft.read().valid_edit(target),
                        onclick: move |_| {
                            let pending = if target == Target::Device { editors.device.peek().pending } else { app.peek().configuration_pending };
                            let machine_blocked = target == Target::Machine && (app.peek().configuration.is_none() || app.peek().configuration_edit.composing);
                            if pending || avatar_busy() || composing() || machine_blocked || !active || !draft.peek().valid_edit(target) { return; }
                            error.set(None);
                            if target == Target::Machine {
                                let submitted = draft.peek().name.clone();
                                app.write().machine_name = submitted.clone();
                                super::configuration::edited(app);
                                let receipt = super::configuration::save_machine_name(app);
                                spawn(async move {
                                    if receipt.await.is_ok() {
                                        if draft.peek().name.trim() == submitted.trim() { editors.target.set(None); }
                                    } else { error.set(Some(app.peek().configuration_status.clone())); }
                                });
                            } else {
                                editors.device.write().pending = true;
                                // The private profile lock/file owns this local save.
                                // No selected-machine request or avatar upload occurs.
                                let result = save_device(&draft.peek());
                                editors.device.write().pending = false;
                                match result {
                                    Ok(saved) => { editors.device.set(saved);close(); }
                                    Err(message) => {
                                        #[cfg(any(all(target_os="android", feature="remote-client"), all(target_os="linux", feature="desktop-client", not(feature="server"))))]
                                        if let Ok(Some(saved)) = kanto_client::machines_client::profile::load_for_edit() { editors.device.set(Device::saved(saved)); }
                                        error.set(Some(message));
                                    },
                                }
                            }
                        },
                        if target == Target::Machine { if busy { "Renaming…" } else { "Rename" } }
                        else { if busy { "Saving…" } else { "Save profile" } }
                    }
                }
            }
        }
    }
}
fn save_device(draft: &DeviceDraft) -> Result<Device, String> {
    #[cfg(any(
        all(target_os = "android", feature = "remote-client"),
        all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )
    ))]
    {
        kanto_client::machines_client::profile::save_edits(
            draft.saved.profile.as_ref(),
            (draft.changed_name() || draft.saved.profile.is_none()).then(|| draft.name.clone()),
            draft.changed_avatar().then(|| draft.avatar.clone()),
        )
        .map(Device::saved)
        .map_err(|error| format!("Could not save this device’s profile: {error}"))
    }
    #[cfg(not(any(
        all(target_os = "android", feature = "remote-client"),
        all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )
    )))]
    {
        let _ = draft;
        Err("Device name and picture are set in the desktop and mobile apps.".into())
    }
}

#[cfg(test)]
pub(crate) fn fixture_device(app: Signal<AppState>, name: String, avatar: Option<String>) {
    use_context_provider(|| Signal::new(Device::default()));
    provide(app);
    let mut editors = use_context::<Editors>();
    use_hook(move || {
        editors.device.set(Device {
            name: Some(name),
            avatar,
            ..Default::default()
        })
    });
}

#[cfg(test)]
mod tests;
