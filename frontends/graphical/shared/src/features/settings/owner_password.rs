//! Owner password for browser sign-in from another machine. This computer signs
//! in without one; the password only matters to a browser elsewhere.
use crate::{
    features::run_view::{self, Source},
    models::AppState,
    primitives::controls::{Button, Div, Input, Section},
};
use dioxus::prelude::*;
use kanto_client::{connection::ClientError, identity::IdentityConnection};
use kanto_frontend_shared::presentation::owner_password::{
    check_new_password, save_failure_message, SaveFailure, UNREADABLE,
};

#[component]
pub(super) fn OwnerPassword(app: Signal<AppState>, active: bool) -> Element {
    let has_password = use_signal(|| None::<bool>);
    let unreadable = use_signal(|| false);
    let mut editing = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut message = use_signal(|| None::<(bool, &'static str)>);
    let mut current = use_signal(String::new);
    let mut next = use_signal(String::new);
    let mut repeat = use_signal(String::new);
    let mut attempted = use_signal(|| false);
    use_effect(use_reactive!(|active| {
        if active && !*attempted.peek() {
            attempted.set(true);
            read(app, has_password, unreadable, attempted);
        }
    }));
    let set = has_password();
    rsx! {
        Section { class: "settings-release-section", aria_label: "Password",
            h2 { "Password" }
            if unreadable() {
                p { role: "alert", class: "settings-release-error", "{UNREADABLE}" }
            }
            Div { class: "settings-release-toolbar",
                Button { class: "settings-release-action", disabled: set.is_none() || busy(),
                    onclick: move |_| {
                        // Read again first: another client may have set a password since this page loaded.
                        read(app, has_password, unreadable, attempted);
                        message.set(None);
                        editing.set(true);
                    },
                    if set == Some(true) { "Change password" } else { "Set password" }
                }
            }
            if editing() {
                if set == Some(true) {
                    label { class: "flex flex-col gap-1", "Current password"
                        Input { class: "kanto-field", r#type: "password", autocomplete: "current-password", value: current(), oninput: move |event: FormEvent| current.set(event.value()) }
                    }
                }
                label { class: "flex flex-col gap-1", "New password"
                    Input { class: "kanto-field", r#type: "password", autocomplete: "new-password", value: next(), oninput: move |event: FormEvent| next.set(event.value()) }
                }
                label { class: "flex flex-col gap-1", "Repeat new password"
                    Input { class: "kanto-field", r#type: "password", autocomplete: "new-password", value: repeat(), oninput: move |event: FormEvent| repeat.set(event.value()) }
                }
                Button { class: "settings-release-action", disabled: busy(),
                    onclick: move |_| {
                        let replacing = has_password() == Some(true);
                        let (current_value, next_value, repeat_value) = (current(), next(), repeat());
                        if let Err(text) = check_new_password(&next_value, &repeat_value) {
                            message.set(Some((false, text)));
                            return;
                        }
                        busy.set(true);
                        message.set(None);
                        save(app, replacing.then_some(current_value), next_value, busy, message, editing, has_password, unreadable, attempted, current, next, repeat);
                    },
                    if busy() { "Saving…" } else { "Save password" }
                }
            }
            if let Some((ok, text)) = message() {
                p { role: if ok { "status" } else { "alert" }, class: if ok { "settings-release-help" } else { "settings-release-error" }, "{text}" }
            }
        }
    }
}

/// Reads whether the owner already has a password, from the selected runtime.
fn read(
    app: Signal<AppState>,
    has_password: Signal<Option<bool>>,
    unreadable: Signal<bool>,
    attempted: Signal<bool>,
) {
    read_status(run_view::capture(app), has_password, unreadable, attempted);
}

/// A failed read is shown, and the next opening of this page reads again.
fn read_status(
    source: Source,
    mut has_password: Signal<Option<bool>>,
    mut unreadable: Signal<bool>,
    mut attempted: Signal<bool>,
) {
    source.clone().spawn(async move {
        let status: Result<bool, ClientError> = async {
            source.revalidate_runtime().await?;
            let endpoint = source.connection.endpoint.as_ref().map_err(Clone::clone)?;
            let status = endpoint.auth_status().await?;
            source.revalidate_runtime().await?;
            Ok(status.has_password)
        }
        .await;
        match status {
            Ok(value) => {
                if let Ok(mut flag) = has_password.try_write() {
                    *flag = Some(value);
                }
                if let Ok(mut flag) = unreadable.try_write() {
                    *flag = false;
                }
            }
            Err(_) => {
                if let Ok(mut flag) = unreadable.try_write() {
                    *flag = true;
                }
                if let Ok(mut flag) = attempted.try_write() {
                    *flag = false;
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn save(
    app: Signal<AppState>,
    current: Option<String>,
    next: String,
    mut busy: Signal<bool>,
    mut message: Signal<Option<(bool, &'static str)>>,
    mut editing: Signal<bool>,
    mut has_password: Signal<Option<bool>>,
    unreadable: Signal<bool>,
    attempted: Signal<bool>,
    mut current_field: Signal<String>,
    mut next_field: Signal<String>,
    mut repeat_field: Signal<String>,
) {
    let source: Source = run_view::capture(app);
    source.clone().spawn(async move {
        let result: Result<(), ClientError> = async {
            source.revalidate_runtime().await?;
            let endpoint = source.connection.endpoint.as_ref().map_err(Clone::clone)?;
            let result = endpoint.set_password(next, current).await;
            source.revalidate_runtime().await?;
            result
        }
        .await;
        if let Ok(mut flag) = busy.try_write() {
            *flag = false;
        }
        match result {
            Ok(()) => {
                if let Ok(mut flag) = has_password.try_write() {
                    *flag = Some(true);
                }
                if let Ok(mut flag) = editing.try_write() {
                    *flag = false;
                }
                for field in [&mut current_field, &mut next_field, &mut repeat_field] {
                    if let Ok(mut value) = field.try_write() {
                        value.clear();
                    }
                }
                if let Ok(mut text) = message.try_write() {
                    *text = Some((true, "Password saved."));
                }
            }
            Err(error) => {
                // A refused save may mean another client changed the password: read the
                // status again, so the form asks for the current password when it must.
                read_status(source.clone(), has_password, unreadable, attempted);
                // The server answers 401 for a wrong current password, which the
                // client reports as Unauthorized, and 429 when guessing is limited.
                let failure = match error {
                    ClientError::Unauthorized => SaveFailure::WrongCurrent,
                    ClientError::Rejected(429) => SaveFailure::TooManyAttempts,
                    ClientError::Forbidden => SaveFailure::NotOwner,
                    _ => SaveFailure::Other,
                };
                if let Ok(mut slot) = message.try_write() {
                    *slot = Some((false, save_failure_message(failure)));
                }
            }
        }
    });
}

/// The owner password as one row on the wide Machines page; the fields open in a dialog.
#[component]
pub(super) fn DesktopOwnerPassword(app: Signal<AppState>, active: bool) -> Element {
    use super::kit::SkRow;
    let has_password = use_signal(|| None::<bool>);
    let unreadable = use_signal(|| false);
    let mut editing = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut message = use_signal(|| None::<(bool, &'static str)>);
    let mut current = use_signal(String::new);
    let mut next = use_signal(String::new);
    let mut repeat = use_signal(String::new);
    let mut attempted = use_signal(|| false);
    use_effect(use_reactive!(|active| {
        if active && !*attempted.peek() {
            attempted.set(true);
            read(app, has_password, unreadable, attempted);
        }
    }));
    let set = has_password();
    let mut close = move || {
        if busy() {
            return;
        }
        editing.set(false);
        message.set(None);
        for mut field in [current, next, repeat] {
            field.set(String::new());
        }
    };
    rsx! {
        SkRow { title: "Owner password", meta: "For signing in from a browser on another machine",
            end: rsx! {
                Button { r#type: "button", class: "sk-btn", disabled: set.is_none() || busy(),
                    onclick: move |_| {
                        // Read again first: another client may have set a password since this page loaded.
                        read(app, has_password, unreadable, attempted);
                        message.set(None);
                        editing.set(true);
                    },
                    if set == Some(true) { "Change password" } else { "Set password" }
                }
            }
        }
        if unreadable() { p { role: "alert", class: "sk-alert", "{UNREADABLE}" } }
        if editing() {
            crate::features::dialogs::SettingsDialog { title: if set == Some(true) { "Change password" } else { "Set password" }, desktop: true, blocked: busy(),
                on_close: move |_| close(),
                footer: rsx! {
                    span { class: "grow" }
                    Button { r#type: "button", class: "sk-btn", disabled: busy(), onclick: move |_| close(), "Cancel" }
                    Button { r#type: "button", class: "sk-btn primary", disabled: busy(),
                        onclick: move |_| {
                            let replacing = has_password() == Some(true);
                            let (current_value, next_value, repeat_value) = (current(), next(), repeat());
                            if let Err(text) = check_new_password(&next_value, &repeat_value) {
                                message.set(Some((false, text)));
                                return;
                            }
                            busy.set(true);
                            message.set(None);
                            save(app, replacing.then_some(current_value), next_value, busy, message, editing, has_password, unreadable, attempted, current, next, repeat);
                        },
                        if busy() { "Saving…" } else { "Save" }
                    }
                },
                div { class: "sk-form",
                    if set == Some(true) {
                        label { class: "sk-field", span { "Current password" }
                            Input { class: "sk-input", r#type: "password", autocomplete: "current-password", value: current(), oninput: move |event: FormEvent| current.set(event.value()) }
                        }
                    }
                    label { class: "sk-field", span { "New password" }
                        Input { class: "sk-input", r#type: "password", autocomplete: "new-password", value: next(), oninput: move |event: FormEvent| next.set(event.value()) }
                    }
                    label { class: "sk-field", span { "Repeat new password" }
                        Input { class: "sk-input", r#type: "password", autocomplete: "new-password", value: repeat(), oninput: move |event: FormEvent| repeat.set(event.value()) }
                    }
                    if let Some((false, text)) = message() { p { role: "alert", class: "sk-alert", "{text}" } }
                }
            }
        }
    }
}
