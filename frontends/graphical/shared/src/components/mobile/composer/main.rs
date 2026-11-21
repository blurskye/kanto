//! Phone presentation of the retained composer. Native IME stays native-owned;
//! draft/slash/send/editor behavior has one implementation shared with wide Web.
use crate::models::AppState;
use dioxus::prelude::*;

mod choices;
mod drawer;
pub(crate) mod subagent_bar;
pub(crate) use drawer::{page_height, ComposerDrawer, DrawerPage};

#[component]
pub(crate) fn PhoneAccess(
    app: Signal<AppState>,
    mut controls: crate::components::responsive::PhoneComposer,
) -> Element {
    use crate::features::conversations::composer::access;
    let preference = try_consume_context::<access::Store>().map(|store| store.view(&app.read()));
    let label = preference
        .as_ref()
        .filter(|(_, pending, error)| !pending && error.is_none())
        .map(|(scope, _, _)| access::label(*scope))
        .unwrap_or("Access");
    rsx! {
        crate::primitives::controls::Button {
            class: "phone-composer-access",
            aria_label: "Choose access scope", aria_haspopup: "dialog",
            disabled: app.read().chat.loading_chat,
            onclick: move |_| {
                controls.page.set(DrawerPage::Access);
                controls.open.set(true);
                crate::primitives::focus::request("mobile-composer-drawer");
            },
            "{label}"
            svg { width: "12", height: "12", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.5", "aria-hidden": "true", path { d: "m6 9 6 6 6-6" } }
        }
    }
}

// Keep the question scrollable without moving the toolbar and its Stop button.
#[component]
pub(crate) fn PhoneRequestBar(children: Element) -> Element {
    rsx! { div { class: "phone-request-slot", {children} } }
}

#[component]
pub(crate) fn MobileComposer(
    app: Signal<AppState>,
    on_send: EventHandler<()>,
    height: Signal<f64>,
    drawer_open: Signal<bool>,
    drawer_page: Signal<DrawerPage>,
) -> Element {
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    let ime = use_context::<crate::platform::android::ime::Ime>();
    let prepare_ime = {
        #[cfg(all(
            target_os = "android",
            feature = "remote-client",
            not(feature = "server")
        ))]
        let (navigation, composer) = (
            use_context::<super::shell::ClickGate>(),
            use_context::<super::shell::ComposerGesture>(),
        );
        use_callback(move |()| {
            #[cfg(all(
                target_os = "android",
                feature = "remote-client",
                not(feature = "server")
            ))]
            if navigation.allowed() && composer.click_allowed() {
                ime.prepare();
            }
        })
    };
    rsx! {
        crate::components::responsive::RetainedComposer {
            app, on_send, has_messages: true, shell_sheet: true,
            phone: Some(crate::components::responsive::PhoneComposer {
                height, open: drawer_open, page: drawer_page,
            }),
            on_editor_pointer: move |_| prepare_ime.call(()),
            on_editor_focus: move |_| prepare_ime.call(()),
            on_editor_blur: move |_| {
                #[cfg(all(target_os = "android", feature = "remote-client", not(feature = "server")))]
                ime.blur();
            },
        }
    }
}
