//! The Media workspace tool. It captures what the user asks for and shows the
//! state of the foreground media owner in `features::media_interaction`, which
//! keeps each operation's identity, cancel, outcome check and saved results.
mod saved;

use crate::{
    components::shared::copy_button::CopyButton,
    features::{
        attachments::workspace,
        media_interaction::{self, ForegroundMedia},
        run_view,
    },
    models::AppState,
    platform::{input::insertion, media_audio},
    primitives::controls::{Button, Div, Section, Select, Textarea},
};
use dioxus::prelude::*;
use kanto_client::{connection::ClientError, media_settings::MediaSettingsConnection};
use kanto_contracts::{
    attachments::{Attachment, StoredAttachment},
    media_settings::*,
};
use std::future::Future;

/// What the pane asks for. Each choice starts one existing owner operation.
#[derive(Clone, Copy, PartialEq)]
enum Work {
    Image,
    Video,
    Edit,
    Speech,
    Transcribe,
}

impl Work {
    fn value(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Edit => "edit",
            Self::Speech => "speech",
            Self::Transcribe => "transcribe",
        }
    }

    fn from_value(value: &str) -> Option<Self> {
        match value {
            "image" => Some(Self::Image),
            "video" => Some(Self::Video),
            "edit" => Some(Self::Edit),
            "speech" => Some(Self::Speech),
            "transcribe" => Some(Self::Transcribe),
            _ => None,
        }
    }

    fn action(self) -> &'static str {
        match self {
            Self::Image => "Generate image",
            Self::Video => "Generate video",
            Self::Edit => "Edit image",
            Self::Speech => "Speak",
            Self::Transcribe => "Transcribe audio",
        }
    }
}

#[derive(Clone)]
struct Picked {
    source: run_view::Source,
    attachment: Attachment,
}

/// The pane's own form. Nothing here touches the chat composer, its draft or
/// its attachments.
#[derive(Clone, Copy)]
struct Form {
    work: Signal<Work>,
    prompt: Signal<String>,
    speech: Signal<String>,
    /// A saved image, kept with its original chat, runtime and directory.
    input: Signal<Option<Picked>>,
    mask: Signal<Option<Picked>>,
    reference: Signal<Option<Picked>>,
    /// A saved audio file for transcription, kept with its original chat and directory.
    audio: Signal<Option<Picked>>,
    slot: Signal<Option<saved::Slot>>,
    running: Signal<bool>,
}

#[component]
pub(crate) fn MediaWorkPane(app: Signal<AppState>) -> Element {
    let media = try_consume_context::<ForegroundMedia>();
    let mut form = Form {
        work: use_signal(|| Work::Image),
        prompt: use_signal(String::new),
        speech: use_signal(String::new),
        input: use_signal(|| None::<Picked>),
        mask: use_signal(|| None::<Picked>),
        reference: use_signal(|| None::<Picked>),
        audio: use_signal(|| None::<Picked>),
        slot: use_signal(|| None::<saved::Slot>),
        running: use_signal(|| false),
    };
    workspace::use_workspace(app);
    let project = project_of(&app.read()).unwrap_or_default();
    let Some(media) = media else {
        return rsx! {
            Section { class: "grid gap-3", aria_label: "Media",
                p { class: "text-sm text-kanto-secondary", "Media is not available in this view." }
            }
        };
    };
    let mut can_edit = use_signal(|| false);
    let identity = use_memo(move || {
        let state = app.read();
        (
            state.auth.selection_epoch.clone(),
            state.runtime.selection_epoch.clone(),
            state.auth.owner_identity(),
            state.chat_sessions.authority.clone(),
        )
    });
    use_effect(move || {
        let _ = identity.read();
        let _ = form.work.read();
        can_edit.set(false);
        let source = run_view::capture(app);
        spawn(async move {
            let result = async {
                let endpoint = source.endpoint()?;
                let saved = endpoint.load_media_settings().await?;
                let choices = endpoint.media_choices().await?;
                Ok::<_, ClientError>(choices.choices.iter().any(|choice| {
                    choice.available
                        && choice.supports_image_edit
                        && Some(&choice.selection) == saved.settings.selections.image.as_ref()
                }))
            }
            .await;
            if source.current() {
                can_edit.set(result.unwrap_or(false));
            }
        });
    });
    let state = media.0.read().clone();
    let work = *form.work.read();
    let prompt_text = form.prompt.read().clone();
    let speech_text = form.speech.read().clone();
    let picked_input = chosen(&form.input.read(), &project);
    let picked_mask = chosen(&form.mask.read(), &project);
    let picked_reference = chosen(&form.reference.read(), &project);
    let picked_audio = chosen(&form.audio.read(), &project);
    let running = *form.running.read();
    let open = *form.slot.read();

    let held_id = state.submission.as_ref().map(|(_, id)| id.clone());
    let held = held_id.is_some();
    let view = state
        .operation
        .as_ref()
        .map(|(_, view)| view.clone())
        .filter(|view| held_id.as_deref() == Some(view.operation_id.as_str()));
    let view_known = view
        .as_ref()
        .is_some_and(|view| media_interaction::is_known_outcome(view.state))
        || state.cancelled_unaccepted.as_ref() == held_id.as_ref() && held;
    let outcome = view
        .as_ref()
        .map(|view| format!("{} · {}", view.kind.label(), state_label(view.state)));
    let explanation = view.as_ref().and_then(|view| view.explanation.clone());
    let speech_result = view
        .as_ref()
        .is_some_and(|view| view.kind == MediaKind::Speech);
    let files = view
        .as_ref()
        .map(|view| view.attachments.clone())
        .unwrap_or_default();
    let can_view = state.operation.as_ref().is_some_and(|(source, _)| {
        source.current() && view.as_ref().is_some_and(|view| view.project_id == project)
    });
    let working = state.pending || running;
    let typed = if work == Work::Speech {
        &speech_text
    } else {
        &prompt_text
    };
    let ready = match work {
        Work::Transcribe => picked_audio.is_some(),
        Work::Edit => *can_edit.read() && !typed.trim().is_empty() && picked_input.is_some(),
        _ => !typed.trim().is_empty(),
    };
    let unavailable = working || held || !ready;
    let input_name = name_or_none(&picked_input);
    let mask_name = name_or_none(&picked_mask);
    let reference_name = name_or_none(&picked_reference);
    let audio_name = name_or_none(&picked_audio);
    let action = work.action();
    let project_label = app
        .read()
        .projects
        .registered
        .iter()
        .find(|directory| directory.id == project)
        .map_or_else(
            || "This chat".to_owned(),
            |directory| directory.label.clone(),
        );
    let placeholder = match work {
        Work::Edit => "Describe the change",
        Work::Video => "Describe the video",
        Work::Image | Work::Speech => "Describe the image",
        Work::Transcribe => "Describe the audio",
    };

    rsx! {
        Section { class: "grid gap-3", aria_label: "Media",
            p { class: "text-xs text-kanto-muted", "Saved with: {project_label}" }
            if let Some(path) = workspace::location(&app.read()) {
                p { class: "text-xs text-kanto-muted break-all", "Location on this machine: {path}" }
            }
            label { class: "grid gap-1 text-sm", "Action",
                Select { class: "kanto-input min-h-11", value: work.value(), disabled: working || held,
                    onchange: move |event: FormEvent| {
                        if let Some(next) = Work::from_value(&event.value()) {
                            form.work.set(next);
                            form.slot.set(None);
                        }
                    },
                    option { value: "image", "Generate image" }
                    option { value: "video", "Generate video" }
                    option { value: "edit", disabled: !*can_edit.read(), "Edit saved image" }
                    option { value: "speech", "Speak text" }
                    option { value: "transcribe", "Transcribe audio" }
                }
            }
            if matches!(work, Work::Image | Work::Edit | Work::Video) {
                label { class: "grid gap-1 text-sm", "Prompt",
                    Textarea { class: "kanto-input min-h-20", value: prompt_text.clone(), placeholder, disabled: working || held,
                        oninput: move |event: FormEvent| form.prompt.set(event.value()) }
                }
            }
            if work == Work::Speech {
                label { class: "grid gap-1 text-sm", "Text",
                    Textarea { class: "kanto-input min-h-20", value: speech_text.clone(), placeholder: "Text to speak", disabled: working || held,
                        oninput: move |event: FormEvent| form.speech.set(event.value()) }
                }
            }
            if work == Work::Edit {
                Div { class: "grid gap-2",
                    Div { class: "flex flex-wrap items-center gap-2",
                        span { class: "text-sm", "Input: {input_name}" }
                        Button { class: "kanto-button", disabled: working || held,
                            onclick: move |_| form.slot.set(Some(saved::Slot::Input)),
                            if picked_input.is_some() { "Change input" } else { "Choose input" }
                        }
                    }
                    Div { class: "flex flex-wrap items-center gap-2",
                        span { class: "text-sm", "Mask (optional): {mask_name}" }
                        Button { class: "kanto-button", disabled: working || held,
                            onclick: move |_| form.slot.set(Some(saved::Slot::Mask)),
                            if picked_mask.is_some() { "Change mask" } else { "Choose mask" }
                        }
                        if picked_mask.is_some() {
                            Button { class: "kanto-button", disabled: working || held,
                                onclick: move |_| form.mask.set(None),
                                "Clear mask"
                            }
                        }
                    }
                }
            }
            if work == Work::Transcribe {
                Div { class: "grid gap-2",
                    Div { class: "flex flex-wrap items-center gap-2",
                        span { class: "text-sm", "Audio: {audio_name}" }
                        Button { class: "kanto-button", disabled: working || held,
                            onclick: move |_| form.slot.set(Some(saved::Slot::Audio)),
                            if picked_audio.is_some() { "Change audio" } else { "Choose audio" }
                        }
                    }
                    if picked_audio.is_none() {
                        p { class: "text-xs text-kanto-muted", "Attach audio to this chat or choose saved audio." }
                    }
                }
            }
            if work == Work::Video {
                Div { class: "grid gap-2",
                    Div { class: "flex flex-wrap items-center gap-2",
                        span { class: "text-sm", "Reference (optional): {reference_name}" }
                        Button { class: "kanto-button", disabled: working || held,
                            onclick: move |_| form.slot.set(Some(saved::Slot::Reference)),
                            if picked_reference.is_some() { "Change reference" } else { "Choose reference" }
                        }
                        if picked_reference.is_some() {
                            Button { class: "kanto-button", disabled: working || held,
                                onclick: move |_| form.reference.set(None),
                                "Clear reference"
                            }
                        }
                    }
                    p { class: "text-xs text-kanto-muted", "Model, size and length are set in Settings, Media & voice." }
                }
            }
            if let Some(target) = open.filter(|_| !project.is_empty()) {
                saved::SavedPicker {
                    key: "{project}",
                    app,
                    project: project.clone(),
                    slot: target,
                    on_pick: move |picked: Attachment| {
                        let Some(project) = project_of(&app.peek()) else {
                            return;
                        };
                        if picked.project_directory_id != project { return; }
                        let value = Some(Picked { source: run_view::capture(app), attachment: picked });
                        match target {
                            saved::Slot::Input => form.input.set(value),
                            saved::Slot::Mask => form.mask.set(value),
                            saved::Slot::Reference => form.reference.set(value),
                            saved::Slot::Audio => form.audio.set(value),
                        }
                        form.slot.set(None);
                    },
                    on_close: move |_| form.slot.set(None),
                }
            }
            if let Some(target) = open.filter(|_| project.is_empty()) {
                Div { class: "grid gap-2",
                    p { class: "text-xs text-kanto-muted",
                        if target == saved::Slot::Audio { "Attach audio to save it with this chat." } else { "Attach an image to save it with this chat." }
                    }
                    crate::features::attachments::FilePicker { app, class: "kanto-button", photos: target != saved::Slot::Audio,
                        if target == saved::Slot::Audio { "Attach audio" } else { "Attach image" }
                    }
                    Button { class: "kanto-button", onclick: move |_| form.slot.set(None), "Close" }
                }
            }
            if work == Work::Edit && picked_input.is_none() {
                p { class: "text-xs text-kanto-muted", "Attach an image to this chat or choose a saved image to edit." }
            }
            Button { class: "kanto-button", disabled: unavailable,
                onclick: move |_| start(form, app, media),
                "{action}"
            }
            if working {
                p { class: "text-sm text-kanto-secondary", role: "status", "Working…" }
                if state.playing {
                    Button { class: "kanto-button", onclick: move |_| media_interaction::interrupt(media),
                        "Stop playback"
                    }
                } else if held {
                    Button { class: "kanto-button", onclick: move |_| media_interaction::cancel_operation(media),
                        "Cancel"
                    }
                }
            }
            if held && !working {
                Div { class: "grid gap-2", role: "status",
                    if let Some(line) = outcome.clone() {
                        p { class: "text-sm", "{line}" }
                    }
                    if let Some(note) = explanation.clone() {
                        p { class: "text-xs text-kanto-muted", "{note}" }
                    }
                    if let Some(dictation) = state
                        .transcript()
                        .cloned()
                        .filter(|_| view.as_ref().is_some_and(|view| view.kind == MediaKind::Transcription))
                    {
                        Div { class: "grid gap-2",
                            p { class: "whitespace-pre-wrap text-sm", "{dictation.text}" }
                            CopyButton { content: dictation.text.clone(), label: "Copy transcript", copied_label: "Copied transcript" }
                            Button { class: "kanto-button", disabled: !dictation.can_offer_insert(&state),
                                onclick: {
                                    let dictation = dictation.clone();
                                    move |_| crate::features::conversations::composer::dictation::insert(app, dictation.clone())
                                },
                                "Insert transcript"
                            }
                            if !insertion::supported() {
                                p { class: "text-xs text-kanto-muted", {insertion::support_reason()} }
                            }
                            p { class: "text-xs text-kanto-muted", "Inserting text won't send a chat message." }
                        }
                    }
                    if !view_known {
                        p { class: "text-xs text-kanto-muted", "Check the status before starting another. Cancel works only before it is sent." }
                    }
                    if can_view && !files.is_empty() {
                        crate::features::attachments::ResultAttachments { app, attachments: files.clone() }
                    } else if !files.is_empty() {
                        p { class: "text-xs text-kanto-muted", "Open the chat or project they came from to see these results." }
                    }
                    for file in files.iter().filter(|_| speech_result && can_view).cloned() {
                        Div { key: "{file.id}", class: "flex flex-wrap items-center gap-2",
                            span { class: "text-sm", "{file.name}" }
                            if speech_result && media_audio::playback_supported() {
                                Button { class: "kanto-button",
                                    onclick: {
                                        let played = file.clone();
                                        move |_| play(app, media, played.clone())
                                    },
                                    "Play"
                                }
                            }
                        }
                    }
                    Div { class: "flex flex-wrap gap-2",
                        Button { class: "kanto-button", onclick: move |_| media_interaction::refresh_operation(media),
                            "Check status"
                        }
                        if view_known {
                            Button { class: "kanto-button", onclick: move |_| start_another(media), "Start another" }
                        } else {
                            Button { class: "kanto-button", onclick: move |_| media_interaction::cancel_operation(media), "Cancel" }
                        }
                    }
                }
            }
            media_interaction::DiscardTranscript { media }
            if let Some(error) = state.error.clone() {
                p { role: "alert", class: "text-xs text-kanto-danger", "{error}" }
            }
            if let Some(error) = workspace::error(&app.read()) {
                p { role: "alert", class: "text-xs text-kanto-danger", "{error}" }
                Button { class: "kanto-button", onclick: move |_| workspace::reload(app), "Retry chat files" }
            }
            saved::SavedOutputs { app }
            p { class: "text-xs text-kanto-muted", "Models and privacy are set in Settings, Media & voice." }
        }
    }
}

fn project_of(state: &AppState) -> Option<String> {
    workspace::directory_id(state)
}

/// A saved image counts only for its captured source and authorized directory.
fn chosen(picked: &Option<Picked>, project: &str) -> Option<Attachment> {
    picked
        .as_ref()
        .filter(|picked| {
            picked.source.current() && picked.attachment.project_directory_id == project
        })
        .map(|picked| picked.attachment.clone())
}

fn name_or_none(picked: &Option<Attachment>) -> String {
    picked.as_ref().map_or_else(
        || "none chosen".to_owned(),
        |attachment| attachment.file.name.clone(),
    )
}

/// Media input refers to the saved attachment by its id and content hash.
fn media_input(attachment: &Attachment) -> MediaInput {
    MediaInput {
        attachment_id: attachment.file.id.clone(),
        sha256: attachment.sha256.clone(),
    }
}

fn state_label(state: MediaState) -> &'static str {
    match state {
        MediaState::Accepted => "Queued",
        MediaState::Dispatching => "Running",
        MediaState::Importing => "Saving result",
        MediaState::Completed => "Done",
        MediaState::Failed => "Failed",
        MediaState::CancelledBeforeDispatch => "Cancelled before sending",
        MediaState::OutcomeUnknown => "Status unknown",
    }
}

/// Runs the owner's call in a task the owner settles, even if this pane closes.
/// An error the owner has not reported yet goes to the same alert slot.
fn settle(
    source: run_view::Source,
    media: ForegroundMedia,
    mut running: Signal<bool>,
    call: impl Future<Output = Result<MediaOperationView, ClientError>> + 'static,
) {
    running.set(true);
    source.spawn(async move {
        if let Err(error) = call.await {
            media_interaction::fail(media, error);
        }
        if let Ok(mut busy) = running.try_write() {
            *busy = false;
        }
    });
}

/// One click, one owner call. The source and the typed text are captured before
/// the call is spawned. A start that fails or is unknown stays held by the owner;
/// this pane never sends it again.
fn start(form: Form, app: Signal<AppState>, media: ForegroundMedia) {
    let source = run_view::capture(app);
    let project = project_of(&app.peek()).unwrap_or_default();
    let work = *form.work.peek();
    match work {
        Work::Image => {
            let prompt = form.prompt.peek().clone();
            if prompt.trim().is_empty() {
                return;
            }
            let call = media_interaction::generate(source.clone(), media, move |settings| {
                MediaBody::Image {
                    prompt,
                    options: settings.image.clone(),
                }
            });
            settle(source, media, form.running, call);
        }
        Work::Edit => {
            let prompt = form.prompt.peek().clone();
            let Some(input) = chosen(&form.input.peek(), &project) else {
                return;
            };
            if prompt.trim().is_empty() {
                return;
            }
            let mask = match chosen(&form.mask.peek(), &project) {
                Some(attachment) => Some(media_input(&attachment)),
                // A mask picked in another project is not sent in its place.
                None if form.mask.peek().is_some() => return,
                None => None,
            };
            let call = media_interaction::generate(source.clone(), media, move |settings| {
                MediaBody::ImageEdit {
                    prompt,
                    input: media_input(&input),
                    mask,
                    options: settings.image.clone(),
                }
            });
            settle(source, media, form.running, call);
        }
        Work::Video => {
            let prompt = form.prompt.peek().clone();
            if prompt.trim().is_empty() {
                return;
            }
            let reference = match chosen(&form.reference.peek(), &project) {
                Some(attachment) => Some(media_input(&attachment)),
                // A reference picked in another project is not sent in its place.
                None if form.reference.peek().is_some() => return,
                None => None,
            };
            let call = media_interaction::generate(source.clone(), media, move |settings| {
                MediaBody::Video {
                    prompt,
                    reference,
                    options: settings.video.clone(),
                }
            });
            settle(source, media, form.running, call);
        }
        Work::Speech => {
            let text = form.speech.peek().clone();
            if text.trim().is_empty() {
                return;
            }
            let call = media_interaction::generate(source.clone(), media, move |settings| {
                MediaBody::Speech {
                    text,
                    options: settings.speech.clone(),
                }
            });
            settle(source, media, form.running, call);
        }
        Work::Transcribe => {
            let Some(attachment) = chosen(&form.audio.peek(), &project) else {
                return;
            };
            let edit = app.peek().chat.draft_activity.edit.clone();
            media_interaction::transcribe_audio(media, source, edit, attachment);
        }
    }
}

fn play(app: Signal<AppState>, media: ForegroundMedia, file: StoredAttachment) {
    let source = run_view::capture(app);
    media_interaction::play_speech(source, file, media);
}

fn start_another(media: ForegroundMedia) {
    if let Err(error) = media_interaction::start_another_operation(media) {
        media_interaction::fail(media, error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn saved_inputs_keep_their_original_chat_and_epoch_even_when_directory_ids_match() {
        fn root(slot: Rc<RefCell<Option<Signal<AppState>>>>) -> Element {
            let app = use_signal(|| {
                let mut state = AppState::default();
                state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
                    runtime_id: "a".repeat(32),
                    principal_id: "owner".into(),
                    session_id: "b".repeat(64),
                });
                state.auth.principal_id = Some("owner".into());
                state.chat.selected_chat = 7;
                state
            });
            crate::features::authority_retirement::fixtures::provide(app);
            use_hook(|| *slot.borrow_mut() = Some(app));
            rsx! {}
        }
        let slot = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new_with_props(root, slot.clone());
        dom.rebuild_in_place();
        crate::features::authority_retirement::fixtures::settle(&mut dom);
        let mut app = slot.borrow().unwrap();
        dom.in_scope(ScopeId::APP, || {
            let input = Attachment {
                file: StoredAttachment {
                    id: "input".into(),
                    name: "input.png".into(),
                    content_type: "image/png".into(),
                    size: 3,
                },
                project_directory_id: "scratch".into(),
                chat_id: Some(7),
                sha256: "ab".repeat(32),
                retired: false,
            };
            let picked = Some(Picked {
                source: run_view::capture(app),
                attachment: input.clone(),
            });
            assert_eq!(chosen(&picked, "scratch"), Some(input.clone()));
            assert!(chosen(&picked, "other-project").is_none());
            app.write().chat.selected_chat = 9;
            app.write().chat.attachment_epoch += 1;
            assert!(chosen(&picked, "scratch").is_none());
            app.write().chat.selected_chat = 7;
            app.write().chat.attachment_epoch += 1;
            assert!(
                chosen(&picked, "scratch").is_none(),
                "returning to the same ID does not renew input ownership"
            );
            assert_eq!(picked.unwrap().attachment, input);
        });
    }
}
