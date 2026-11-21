//! Media-specific filtering and selection over the attachment feature's Saved library.
use crate::{
    features::{
        attachments::{library, workspace},
        run_view,
    },
    models::AppState,
    primitives::controls::{Button, Section},
};
use dioxus::prelude::*;
use kanto_client::attachments::AttachmentConnection;
use kanto_contracts::attachments::Attachment;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Slot {
    Input,
    Mask,
    Reference,
    Audio,
}

const IMAGE_TYPES: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];
const AUDIO_TYPES: [&str; 9] = [
    "audio/wav",
    "audio/x-wav",
    "audio/mpeg",
    "audio/mp4",
    "audio/ogg",
    "audio/flac",
    "audio/webm",
    "video/mp4",
    "video/webm",
];
impl Slot {
    fn accepts(self, content_type: &str) -> bool {
        match self {
            Self::Audio => AUDIO_TYPES.contains(&content_type),
            Self::Mask => content_type == "image/png",
            Self::Input | Self::Reference => IMAGE_TYPES.contains(&content_type),
        }
    }
}

#[test]
fn masks_require_png_but_inputs_and_references_allow_other_images() {
    assert!(Slot::Mask.accepts("image/png"));
    for mime in ["image/jpeg", "image/webp"] {
        assert!(!Slot::Mask.accepts(mime));
        assert!(Slot::Input.accepts(mime));
        assert!(Slot::Reference.accepts(mime));
    }
}

#[component]
pub(super) fn SavedPicker(
    app: Signal<AppState>,
    project: String,
    slot: Slot,
    on_pick: EventHandler<Attachment>,
    on_close: EventHandler<()>,
) -> Element {
    library::use_prefetch(app);
    let uploads = app
        .read()
        .chat
        .attachments
        .iter()
        .map(|file| file.id.clone())
        .collect::<Vec<_>>();
    use_effect(use_reactive!(|uploads| {
        library::load(app, false);
    }));
    let state = library::snapshot(&app.read());
    let has_items = state
        .library
        .iter()
        .any(|attachment| slot.accepts(&attachment.file.content_type));
    let (heading, attach, refresh) = match slot {
        Slot::Audio => ("Saved audio", "Attach audio", "Refresh audio"),
        _ => ("Saved images", "Attach image", "Refresh images"),
    };
    let rendered = run_view::capture(app);
    rsx! {
        Section { class: "grid gap-2", aria_label: heading,
            div { class: "flex flex-wrap items-center justify-between gap-2",
                h3 { class: "text-sm font-medium", "{heading}" }
                Button { class: "kanto-button", onclick: move |_| on_close.call(()), "Close" }
            }
            if slot == Slot::Mask {
                p { class: "text-xs text-kanto-muted", "Masks must be PNG images with an alpha channel and the same dimensions as the input image." }
            }
            div { class: "flex flex-wrap gap-2",
                crate::features::attachments::FilePicker { app, class: "kanto-button", photos: slot != Slot::Audio, "{attach}" }
                Button { class: "kanto-button", disabled: state.library_loading,
                    onclick: move |_| library::restart(app), "{refresh}" }
            }
            if let Some(error) = state.cache.error.clone() {
                p { role: "alert", class: "text-xs text-kanto-danger", "{error}" }
            }
            for file in state.library.iter().filter(|attachment| slot.accepts(&attachment.file.content_type)).cloned() {
                Button { key: "{file.file.id}", class: "kanto-button",
                    aria_label: format!("Use {}", file.file.name),
                    onclick: {
                        let picked = file.clone();
                        let rendered = rendered.clone();
                        move |_| if rendered.current() && workspace::directory_id(&app.peek()).as_deref() == Some(picked.project_directory_id.as_str()) { on_pick.call(picked.clone()); }
                    },
                    "{file.file.name}"
                }
            }
            if !state.library_loading && !has_items && state.cache.error.is_none() {
                p { class: "text-xs text-kanto-muted",
                    if state.library_more { "No matching files in this window. Load more to keep looking." }
                    else if state.library_start.is_some() { "No matching files in this window. Refresh to return to the beginning." }
                    else { "No matching saved files here. Attach a file to this chat to use it." }
                }
            }
            if state.library_start.is_some() {
                p { class: "text-xs text-kanto-muted", "Showing a later window of Saved files. Refresh returns to the beginning." }
            }
            if state.library_more && !state.library_loading {
                Button { class: "kanto-button", onclick: move |_| library::load(app, true), "Load more" }
            }
        }
    }
}

#[component]
pub(super) fn SavedOutputs(app: Signal<AppState>) -> Element {
    let directory = workspace::directory_id(&app.read());
    let refresh = try_consume_context::<crate::features::media_interaction::ForegroundMedia>()
        .and_then(|media| {
            media
                .0
                .read()
                .operation
                .as_ref()
                .map(|(_, view)| format!("{}:{}", view.operation_id, view.revision))
        })
        .unwrap_or_default();
    rsx! {
        if let Some(directory) = directory { OutputLibrary { key: "{directory}", app, directory, refresh } }
    }
}

#[component]
fn OutputLibrary(app: Signal<AppState>, directory: String, refresh: String) -> Element {
    library::use_prefetch(app);
    use_effect(use_reactive!(|refresh| {
        library::load(app, false);
    }));
    let state = library::snapshot(&app.read());
    rsx! {
        Section { class: "grid gap-2", aria_label: "Saved chat files",
            div { class: "flex items-center justify-between gap-2",
                h3 { class: "text-sm font-medium", "Saved files" }
                Button { class: "kanto-button", disabled: state.library_loading,
                    onclick: move |_| library::restart(app), "Refresh files" }
            }
            if let Some(error) = state.cache.error.clone() { p { role: "alert", class: "text-xs text-kanto-danger", "{error}" } }
            if !state.library.is_empty() {
                crate::features::attachments::ResultAttachments { app, attachments: state.library.iter().map(|a| a.file.clone()).collect::<Vec<_>>() }
            }
            for file in state.library.iter().cloned() { CopyOutput { key: "{file.file.id}", app, file } }
            if !state.library_loading && state.library.is_empty() && state.cache.error.is_none() {
                p { class: "text-xs text-kanto-muted", "Files you create or attach here appear in Saved." }
            }
            if state.library_start.is_some() {
                p { class: "text-xs text-kanto-muted", "Showing a later window of Saved files. Refresh returns to the beginning." }
            }
            if state.library_more && !state.library_loading {
                Button { class: "kanto-button", onclick: move |_| library::load(app, true), "Load more" }
            }
        }
    }
}

/// A per-file copy chooses a destination without rebinding the chat or moving
/// its inputs. The API repeats both grants inside the original caller's writer.
#[component]
fn CopyOutput(app: Signal<AppState>, file: Attachment) -> Element {
    use crate::primitives::controls::Select;
    let mut destination = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut status = use_signal(|| None::<String>);
    let targets = app
        .read()
        .projects
        .registered
        .iter()
        .filter(|row| row.id != file.project_directory_id)
        .cloned()
        .collect::<Vec<_>>();
    let captured = run_view::capture(app);
    rsx! {
        div { class: "grid gap-1",
            span { class: "text-xs", "{file.file.name}" }
            div { class: "flex flex-wrap items-center gap-2",
                Select { class: "kanto-input min-h-11", aria_label: format!("Copy {} to project", file.file.name),
                    value: destination(), disabled: busy() || targets.is_empty(),
                    onchange: move |event: FormEvent| { destination.set(event.value()); status.set(None); },
                    option { value: "", "Choose destination project" }
                    for target in targets { option { value: target.id, "{target.label}" } }
                }
                Button { class: "kanto-button", disabled: busy() || destination().is_empty(),
                    onclick: move |_| {
                        if busy() || !captured.current() || workspace::directory_id(&app.peek()).as_deref() != Some(file.project_directory_id.as_str()) { return; }
                        let target = destination.peek().clone();
                        if !app.peek().projects.registered.iter().any(|row| row.id == target) { return; }
                        let source = captured.clone();
                        let request = kanto_contracts::attachments::CopyAttachment {
                            source_directory_id: file.project_directory_id.clone(), id: file.file.id.clone(), target_directory_id: target,
                        };
                        busy.set(true); status.set(None);
                        source.clone().spawn(async move {
                            let result = async {
                                source.revalidate().await?;
                                source.endpoint()?.copy_attachment(request).await
                            }.await;
                            if let Ok(mut value) = busy.try_write() { *value = false; }
                            if !source.current() { return; }
                            if let Ok(mut value) = status.try_write() {
                                *value = Some(match result {
                                    Ok(_) => "Copied to the project's Saved files.".into(),
                                    Err(error) => format!("Copy could not be confirmed: {error}"),
                                });
                            }
                        });
                    }, "Copy to project Saved"
                }
            }
            if let Some(status) = status() { p { role: "status", class: "text-xs text-kanto-muted", "{status}" } }
        }
    }
}
