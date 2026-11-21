//! Shared advanced model settings. Shell/composer only open or compose this owner.
mod draft;
mod form;
mod settings;
use crate::{
    features::run_view,
    models::AppState,
    primitives::controls::{Button, Div, Section},
};
use dioxus::prelude::*;
pub(crate) use form::ModelSettingsForm;
use kanto_client::model_settings::ModelSettingsConnection;
use kanto_contracts::providers::model_settings::*;
pub(crate) use settings::ModelOverridesPanel;

#[derive(Clone, Copy)]
struct Controller(Signal<Option<OpenRequest>>);
#[derive(Clone)]
struct OpenRequest {
    id: crate::features::draft::Edit,
    source: run_view::Source,
    view: Option<ModelSettingsView>,
    nested: bool,
}
/// Root composition calls once; does not add a broad AppState feature store.
pub(crate) fn provide() {
    use_context_provider(|| Controller(Signal::new(None)));
}

/// Stable composer entry. No composer/draft/attachments are mutated or remounted.
pub(crate) fn open(app: Signal<AppState>) -> Result<(), String> {
    begin(app, false)
}
/// Phone Actions uses the same loader, but keeps presentation in its own drawer.
pub(crate) fn open_nested(app: Signal<AppState>) -> Result<(), String> {
    begin(app, true)
}
/// Drawer/header dismissal discards the local form without editing settings.
pub(crate) fn close() {
    if let Some(mut controller) = try_consume_context::<Controller>() {
        controller.0.set(None);
    }
}
fn begin(app: Signal<AppState>, nested: bool) -> Result<(), String> {
    let mut controller = try_consume_context::<Controller>()
        .ok_or("Advanced model settings are not available here.")?;
    let source = run_view::capture(app);
    let target = {
        let state = app.peek();
        let provider = state.effective_provider();
        let account = state
            .catalog_account(&provider)
            .ok_or("Choose an account first.")?;
        let catalog = state
            .account_catalogs
            .get(&(provider.clone(), account.clone()))
            .ok_or("Refresh the selected account catalog first.")?;
        ModelSettingsTarget {
            provider_id: provider,
            account_id: account,
            model_id: state.effective_model(),
            chat_id: (source.chat_id > 0).then_some(source.chat_id),
            catalog_revision: catalog.revision,
        }
    };
    source.endpoint().map_err(|e| {
        crate::features::errors::client_message(&e, "Couldn't open model settings. Try again.")
            .to_owned()
    })?;
    let id = crate::features::draft::Edit::default();
    controller.0.set(Some(OpenRequest {
        id: id.clone(),
        source: source.clone(),
        view: None,
        nested,
    }));
    source.clone().spawn(async move {
        let current = || {
            controller
                .0
                .try_peek()
                .is_ok_and(|r| r.as_ref().is_some_and(|r| r.id == id))
        };
        if let Some(view) = read_model_settings(&source, &target, current).await {
            if let Ok(mut request) = controller.0.try_write() {
                if let Some(request) = request.as_mut() {
                    request.view = Some(view);
                }
            }
        }
    });
    Ok(())
}

async fn read_model_settings(
    source: &run_view::Source,
    target: &ModelSettingsTarget,
    current: impl Fn() -> bool,
) -> Option<ModelSettingsView> {
    quiet_model_read(
        || source.current() && current(),
        || async { source.endpoint()?.load_model_settings(target.clone()).await },
    )
    .await
}

async fn quiet_model_read<F>(
    current: impl Fn() -> bool,
    read: impl FnMut() -> F,
) -> Option<ModelSettingsView>
where
    F: std::future::Future<
        Output = Result<ModelSettingsView, kanto_client::connection::ClientError>,
    >,
{
    let result = super::settings_services::retry_read(&current, read).await;
    if current() {
        result.ok()
    } else {
        None
    }
}

#[cfg(test)]
#[tokio::test]
async fn failed_model_read_retries_without_replacing_the_view() {
    let mut calls = 0;
    let result = quiet_model_read(
        || true,
        || {
            calls += 1;
            std::future::ready(Err(kanto_client::connection::ClientError::Offline))
        },
    )
    .await;
    assert_eq!(calls, 2);
    assert!(result.is_none());
}

#[component]
pub(crate) fn ModelSettingsHost(app: Signal<AppState>) -> Element {
    let mut controller = use_context::<Controller>();
    crate::features::back::use_back_handler(move || {
        let root = controller.0.peek().as_ref().is_some_and(|r| !r.nested);
        if root {
            controller.0.set(None);
            true
        } else {
            false
        }
    });
    let request = controller.0.read().clone();
    let Some(_request) = request.filter(|r| !r.nested) else {
        return rsx! {};
    };
    rsx! {
        style { {include_str!("model_settings.css")} }
        Div { class: "model-settings-backdrop", role: "presentation",
            onclick: move |_| controller.0.set(None),
            Section { class: "model-settings-surface", role: "dialog", aria_modal: "true", aria_labelledby: "model-settings-title",
                onclick: move |event: MouseEvent| event.stop_propagation(),
                onkeydown: move |event: KeyboardEvent| {
                    if event.key() == Key::Escape && !event.is_composing() {
                        event.prevent_default(); event.stop_propagation(); controller.0.set(None);
                    }
                },
                Div { class: "model-settings-heading",
                    Button { class: "model-settings-back", r#type: "button", onclick: move |_| controller.0.set(None), "Back" }
                    h2 { id: "model-settings-title", "Advanced model settings" }
                }
                ModelSettingsPage { app, on_done: move |_| controller.0.set(None) }
            }
        }
    }
}

/// Shared content for the root dialog or the phone's nested Actions page.
/// The drawer supplies its own Back/header/geometry; this owner keeps all loads,
/// local drafts, saves, cancellation and stale-response checks identical.
#[component]
pub(crate) fn ModelSettingsPage(app: Signal<AppState>, on_done: EventHandler<()>) -> Element {
    let mut controller = use_context::<Controller>();
    let request = controller.0.read().clone();
    let id = request.as_ref().map(|r| r.id.clone());
    let done = use_callback(move |()| {
        let matches = controller
            .0
            .peek()
            .as_ref()
            .is_some_and(|r| id.as_ref() == Some(&r.id));
        if matches {
            controller.0.set(None);
            on_done.call(());
        }
    });
    crate::features::back::use_back_handler(move || {
        let open = controller.0.peek().is_some();
        if open {
            done.call(());
        }
        open
    });
    let Some(request) = request else {
        return rsx! {};
    };
    // Source captures selection generations, not merely equality of labels.
    let _scope = {
        let state = app.read();
        (
            state.chat.selected_chat,
            state.chat.attachment_epoch,
            state.projects.selected_id.clone(),
            state.auth.selection_epoch.clone(),
            state.runtime.selection_epoch.clone(),
        )
    };
    let stale = !request.source.current();
    rsx! {
        style { {include_str!("model_settings.css")} }
        if stale {
             Button { autofocus: true, onclick: move |_| done.call(()), "Close" }
        } else if let Some(view) = request.view {
            ModelSettingsForm { app, view, on_done: move |_| done.call(()) }
        } else {
            Button { autofocus: true, onclick: move |_| done.call(()), "Cancel" }
        }
    }
}
