//! Settings › Machines on the wide layout: the machines, this machine's name and
//! owner password, and the devices paired with it. The phone keeps its own page.
use super::kit::{SkCard, SkPage, SkRow, SkSection};
use crate::models::AppState;
use crate::primitives::controls::{Button, Input};
use dioxus::prelude::*;

#[component]
pub(super) fn DesktopMachinesPanel(app: Signal<AppState>, active: bool) -> Element {
    let mut renaming = use_signal(|| None::<String>);
    let mut error = use_signal(|| None::<String>);
    let name = machine_name(&app.read());
    let no_configuration = app.read().configuration.is_none();
    rsx! {
        style { dangerous_inner_html: super::MACHINE_DATA_STYLE }
        SkPage { label: "Machines",
            crate::features::machines::MachinesPanel { rows: true }
            SkSection { title: name.clone(),
                SkCard {
                    SkRow { title: "Name", meta: name.clone(),
                        onclick: (!no_configuration).then(|| {
                            let name = name.clone();
                            EventHandler::new(move |_| { error.set(None); renaming.set(Some(name.clone())); })
                        }) }
                    super::owner_password::DesktopOwnerPassword { app, active }
                }
            }
            super::access::DesktopPairedDevices { app, active }
        }
        if let Some(draft) = renaming().filter(|_| active) {
            RenameMachine { app, draft, error, on_close: move |_| renaming.set(None) }
        }
    }
}

/// The saved machine name, or a plain stand-in before it loads.
fn machine_name(state: &AppState) -> String {
    state
        .configuration
        .as_ref()
        .and_then(|c| c.machine_name.clone())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "This machine".into())
}

#[component]
fn RenameMachine(
    mut app: Signal<AppState>,
    draft: String,
    mut error: Signal<Option<String>>,
    on_close: EventHandler<()>,
) -> Element {
    let mut name = use_signal(|| draft.clone());
    let busy = app.read().configuration_pending;
    let save = move || {
        let submitted = name.peek().trim().to_owned();
        if !kanto_contracts::configuration::valid_machine_name(&submitted) {
            error.set(Some("Use 1–64 characters.".into()));
            return;
        }
        if app.peek().configuration_pending || app.peek().configuration.is_none() {
            return;
        }
        error.set(None);
        app.write().machine_name = submitted;
        crate::features::configuration::edited(app);
        let receipt = crate::features::configuration::save_machine_name(app);
        spawn(async move {
            if receipt.await.is_ok() {
                on_close.call(());
            } else {
                error.set(Some(app.peek().configuration_status.clone()));
            }
        });
    };
    let mut save_click = save;
    let mut save_key = save;
    rsx! {
        crate::features::dialogs::SettingsDialog { title: "Machine name", desktop: true, blocked: busy, on_close,
            footer: rsx! {
                span { class: "grow" }
                Button { r#type: "button", class: "sk-btn", disabled: busy, onclick: move |_| on_close.call(()), "Cancel" }
                Button { r#type: "button", class: "sk-btn primary", disabled: busy, onclick: move |_| save_click(), if busy { "Saving…" } else { "Save" } }
            },
            div { class: "sk-form",
                label { class: "sk-field", span { "Name" }
                    Input { class: "sk-input", aria_label: "Machine name", value: name(), maxlength: 64, autocomplete: "off", autofocus: true,
                        oninput: move |event: FormEvent| name.set(event.value()),
                        onkeydown: move |event: KeyboardEvent| if event.key() == Key::Enter && !event.is_composing() { event.prevent_default(); save_key(); } }
                }
                if let Some(message) = error() { p { role: "alert", class: "sk-alert", "{message}" } }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::settings::{catalog::DesktopPage, Navigation};

    #[test]
    fn paired_devices_open_on_the_machines_page() {
        assert_eq!(DesktopPage::parse("devices"), Some(DesktopPage::Machines));
        assert_eq!(Navigation::new("devices", true).page, DesktopPage::Machines);
        fn scene() -> Element {
            let app = use_signal(AppState::default);
            rsx! { super::super::access::DesktopPairedDevices { app, active: false } }
        }
        let mut dom = VirtualDom::new(scene);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(
            html.contains("Paired devices") && html.contains("Add device"),
            "{html}"
        );
        assert!(!html.contains("<select"), "{html}");
    }
}
