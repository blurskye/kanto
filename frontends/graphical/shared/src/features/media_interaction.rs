//! Operation-specific foreground consumers. Root-retained buffers, exact source
//! and edit identities; dictation never sends chat or overwrites a native editor.
use crate::{
    components::shared::copy_button::CopyButton,
    features::{
        attachments::workspace, draft::Edit, media_settings::MediaDevicePreferences, run_view,
    },
    models::AppState,
    platform::{input::insertion, media_audio},
    primitives::controls::{Button, Section},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use dioxus::prelude::*;
use kanto_client::{
    attachments::AttachmentConnection, connection::ClientError,
    media_settings::MediaSettingsConnection,
};
use kanto_contracts::{
    attachments::{Attachment, StoredAttachment, UploadStart},
    media_settings::*,
};
use std::{
    future::Future,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct ForegroundMedia(pub Signal<State>);
#[derive(Clone, Default)]
pub(crate) struct State {
    owner: media_audio::MediaOwner,
    flight: Edit,
    pub(crate) pending: bool,
    pub(crate) playing: bool,
    recording: Option<Recording>,
    // Set while the microphone is open; raising it ends the clip and keeps the audio.
    stop_clip: Option<Arc<AtomicBool>>,
    dictation: Option<Dictation>,
    // The canonical operation that produced the retained text.
    dictation_operation: Option<String>,
    // Draft identity whose transcript has an insertion in flight or accepted by the
    // editor. Only a confirmed refusal clears it; the draft's input event then
    // makes the transcript non-insertable.
    insertion: Option<Edit>,
    pub(crate) operation: Option<(run_view::Source, MediaOperationView)>,
    pub(crate) submission: Option<(run_view::Source, String)>,
    pub(crate) submitted_kind: Option<MediaKind>,
    // The draft a submitted transcription may insert into, captured when it starts.
    submitted_edit: Option<Edit>,
    // Only an acknowledged runtime cancellation before admission sets this.
    pub(crate) cancelled_unaccepted: Option<String>,
    pub(crate) error: Option<String>,
}
impl State {
    fn transcript_operation_current(&self) -> bool {
        self.dictation_operation.as_deref()
            == self
                .operation
                .as_ref()
                .map(|(_, view)| view.operation_id.as_str())
            && self.submission.as_ref().is_none_or(|(_, operation)| {
                self.dictation_operation.as_deref() == Some(operation.as_str())
            })
    }
    /// The retained transcript, while the runtime that produced it is still current.
    pub(crate) fn transcript(&self) -> Option<&Dictation> {
        self.dictation.as_ref().filter(|dictation| {
            dictation.source.runtime_current() && self.transcript_operation_current()
        })
    }
}
#[derive(Clone)]
struct Recording {
    source: run_view::Source,
    edit: Edit,
    bytes: Rc<Vec<u8>>,
    attachment: Option<Attachment>,
    upload_attempted: bool,
    workspace: Option<kanto_contracts::projects::PrepareChatWorkspace>,
}
#[derive(Clone)]
pub(crate) struct Dictation {
    media: ForegroundMedia,
    // Names this transcript, so a stale clone of a replaced or discarded one is refused.
    id: Edit,
    source: run_view::Source,
    edit: Edit,
    pub text: String,
}
impl Dictation {
    pub(crate) fn new(
        media: ForegroundMedia,
        source: run_view::Source,
        edit: Edit,
        text: String,
    ) -> Self {
        Self {
            media,
            id: Edit::default(),
            source,
            edit,
            text,
        }
    }
    pub(crate) fn media(&self) -> ForegroundMedia {
        self.media
    }
    pub(crate) fn can_insert(&self) -> bool {
        self.media.0.try_peek().is_ok_and(|state| {
            state.transcript_operation_current()
                && state
                    .dictation
                    .as_ref()
                    .is_some_and(|current| current.id == self.id)
        }) && self.source.current()
            && self
                .source
                .app
                .peek()
                .chat
                .draft_activity
                .accepts(&self.edit)
    }
    /// The composer's insert action is offered only when this platform can insert,
    /// the draft still matches, and this transcript was not already accepted into it.
    pub(crate) fn can_offer_insert(&self, state: &State) -> bool {
        insertion::supported() && self.can_insert() && state.insertion.as_ref() != Some(&self.edit)
    }
    /// Parent calls its mounted editor's normal insert transaction with this
    /// exact string. This feature never sets chat.input (IME/Undo stays owned).
    pub(crate) fn text_for_current_editor(&self) -> Result<&str, ClientError> {
        if self.can_insert() {
            Ok(&self.text)
        } else {
            Err(ClientError::StaleContext)
        }
    }
    /// Release this retained text without changing recording or operation custody.
    pub(crate) fn discard(&self) -> Result<(), ClientError> {
        let mut media = self.media;
        let mut state = media.0.try_write().map_err(|_| ClientError::StaleContext)?;
        if state.pending {
            return Err(ClientError::InvalidRequest);
        }
        if !state
            .dictation
            .as_ref()
            .is_some_and(|current| current.id == self.id)
        {
            return Err(ClientError::StaleContext);
        }
        state.dictation = None;
        state.dictation_operation = None;
        Ok(())
    }
    /// Takes the insertion slot before the caller awaits anything. The slot is
    /// keyed by draft identity, so a rapid second activation, or a transcript
    /// rebuilt from the same draft, is refused until the draft changes.
    pub(crate) fn claim_insertion(&self) -> Result<(), ClientError> {
        if !self.can_insert() {
            return Err(ClientError::StaleContext);
        }
        let mut media = self.media;
        let Ok(mut state) = media.0.try_write() else {
            return Err(ClientError::StaleContext);
        };
        if !state.dictation.as_ref().is_some_and(|d| d.id == self.id) {
            return Err(ClientError::StaleContext);
        }
        if state.insertion.as_ref() == Some(&self.edit) {
            return Err(ClientError::InvalidRequest);
        }
        state.insertion = Some(self.edit.clone());
        Ok(())
    }
}
pub(crate) fn provide() -> ForegroundMedia {
    // Capture inheritance ONCE, before providing this scope's context. A later
    // render sees our own provided context; it must not change lifecycle ownership
    // or hook order. Only the real root installs foreground/disposal listeners.
    let state = use_signal(State::default);
    let preferences = use_signal(media_audio::DevicePreferences::default);
    let inherited_preferences = use_hook(try_consume_context::<MediaDevicePreferences>);
    use_context_provider(|| inherited_preferences.unwrap_or(MediaDevicePreferences(preferences)));
    let injected = use_hook(try_consume_context::<ForegroundMedia>);
    let own = injected.unwrap_or(ForegroundMedia(state));
    use_context_provider(|| own);
    if injected.is_none() {
        media_audio::foreground(resource_owner(own));
    }
    own
}
pub(crate) fn resource_owner(media: ForegroundMedia) -> media_audio::MediaOwner {
    media.0.peek().owner.clone()
}
/// The existing root retirement owner must consult this SAME retained store.
/// Physical interruption stops its lease; it never resolves Unknown or discards
/// recording/transcript custody. A disposed/unreadable owner is not an empty one.
pub(crate) fn blocks_retirement(media: ForegroundMedia) -> bool {
    media
        .0
        .try_peek()
        .map(|state| {
            state.pending
                || state.submission.is_some()
                || state.recording.is_some()
                || state.dictation.is_some()
        })
        .unwrap_or(true)
}
pub(crate) fn interrupt(mut media: ForegroundMedia) {
    media.0.write().owner.interrupt();
}
/// Ends the open clip but keeps what was recorded, unlike `interrupt`.
pub(crate) fn stop_dictation(media: ForegroundMedia) {
    if let Some(stop) = &media.0.peek().stop_clip {
        stop.store(true, Ordering::Release);
    }
}
/// Drops the recording, transcript and operation of the last dictation.
pub(crate) fn finish_dictation(mut media: ForegroundMedia) {
    let Ok(mut state) = media.0.try_write() else {
        return;
    };
    drop(state);
    if start_another_operation(media).is_err() {
        return;
    }
    let mut state = media.0.write();
    state.recording = None;
    state.dictation = None;
    state.dictation_operation = None;
    state.insertion = None;
    state.operation = None;
    state.submission = None;
    state.submitted_kind = None;
    state.submitted_edit = None;
    state.cancelled_unaccepted = None;
}
pub(crate) fn fail(mut media: ForegroundMedia, error: ClientError) {
    let Ok(mut state) = media.0.try_write() else {
        return;
    };
    state.error = Some(match error {
        ClientError::Incompatible => "Dictation isn’t available on this device.".into(),
        ClientError::InvalidRequest => {
            "Couldn’t use the microphone. Check that it’s allowed in Settings.".into()
        }
        _ => error.to_string(),
    });
}
fn begin(mut media: ForegroundMedia) -> Result<Edit, ClientError> {
    let mut state = media.0.write();
    if state.pending {
        return Err(ClientError::InvalidRequest);
    }
    let token = Edit::default();
    state.flight = token.clone();
    state.pending = true;
    state.error = None;
    Ok(token)
}
fn current(media: ForegroundMedia, source: &run_view::Source, token: &Edit) -> bool {
    source.current() && owns_flight(media, token)
}
fn owns_flight(media: ForegroundMedia, token: &Edit) -> bool {
    media.0.try_peek().is_ok_and(|state| state.flight == *token)
}
fn release(mut media: ForegroundMedia, token: &Edit) {
    if let Ok(mut state) = media.0.try_write() {
        if state.flight == *token {
            state.pending = false;
        }
    }
}
fn finish_error(media: ForegroundMedia, token: &Edit, error: ClientError) {
    if owns_flight(media, token) {
        release(media, token);
        fail(media, error);
    }
}
fn matches_operation(
    media: ForegroundMedia,
    id: &str,
    kind: MediaKind,
    view: &MediaOperationView,
) -> bool {
    view.operation_id == id
        && view.kind == kind
        && view.revision > 0
        && media.0.try_peek().is_ok_and(|state| {
            state
                .operation
                .as_ref()
                .filter(|(_, old)| old.operation_id == id)
                .is_none_or(|(_, old)| {
                    view.revision >= old.revision && (view.revision != old.revision || view == old)
                })
        })
}

pub(crate) fn capture_dictation(app: Signal<AppState>, mut media: ForegroundMedia) {
    let source = run_view::capture(app);
    if !source.current()
        || app.peek().chat.draft_activity.composing
        || media.0.peek().recording.is_some()
    {
        return;
    }
    let device =
        try_consume_context::<MediaDevicePreferences>().and_then(|p| p.0.peek().capture.clone());
    let token = match begin(media) {
        Ok(t) => t,
        Err(e) => {
            fail(media, e);
            return;
        }
    };
    let edit = app.peek().chat.draft_activity.edit.clone();
    let workspace = {
        let mut app = app;
        let request = workspace::request(&mut app.write());
        request
    };
    let generation = media.0.peek().owner.generation();
    let stop_clip = Arc::new(AtomicBool::new(false));
    media.0.write().stop_clip = Some(stop_clip.clone());
    source.clone().spawn(async move {
        let result = async {
            let generation = generation?;
            let saved = source.endpoint()?.load_media_settings().await?;
            if !current(media, &source, &token) || !saved.settings.privacy.allow_microphone {
                return Err(ClientError::InvalidRequest);
            }
            let lease = media.0.peek().owner.claim_at(&generation)?;
            let pcm = media_audio::capture_turn(
                lease,
                device,
                saved.settings.privacy.capture_limit_seconds,
                stop_clip,
            )
            .await?;
            media_audio::wav(&pcm, media_audio::TURN_RATE)
        }
        .await;
        if let Ok(mut state) = media.0.try_write() {
            if state.flight == token {
                state.stop_clip = None;
            }
        }
        // Stale acquisitions never touch the new composer. Retain owned bytes
        // against their original source for explicit retry/discard, not new scope.
        if !owns_flight(media, &token) {
            return;
        }
        release(media, &token);
        match result {
            Ok(bytes) => {
                media.0.write().recording = Some(Recording {
                    source,
                    edit,
                    bytes: Rc::new(bytes),
                    attachment: None,
                    upload_attempted: false,
                    workspace,
                });
            }
            Err(e) => {
                if source.current() {
                    fail(media, e)
                }
            }
        }
    });
}
pub(crate) fn upload_recording(mut media: ForegroundMedia) {
    let Some(recording) = media.0.peek().recording.clone() else {
        return;
    };
    if !recording.source.current() {
        fail(media, ClientError::StaleContext);
        return;
    }
    if recording.upload_attempted {
        fail(media, ClientError::InvalidRequest);
        return;
    }
    let source = recording.source.clone();
    let token = match begin(media) {
        Ok(t) => t,
        Err(e) => {
            fail(media, e);
            return;
        }
    };
    if let Some(recording) = media.0.write().recording.as_mut() {
        recording.upload_attempted = true;
    }
    source.clone().spawn(async move {
        let read = recording.bytes.clone();
        let result = async {
            let source = workspace::prepare(source.clone(), recording.workspace.clone()).await?;
            let project = project(&source)?;
            let read_source = source.clone();
            let attachment = source
                .endpoint()?
                .upload_attachment_stream(
                    UploadStart {
                        project_directory_id: project,
                        chat_id: (source.chat_id > 0).then_some(source.chat_id),
                        name: "dictation.wav".into(),
                        content_type: "audio/wav".into(),
                        size: recording.bytes.len() as u64,
                    },
                    move |offset| {
                        let read = read.clone();
                        let source = read_source.clone();
                        async move {
                            if !source.current() {
                                return Err(ClientError::StaleContext);
                            }
                            let start =
                                usize::try_from(offset).map_err(|_| ClientError::InvalidRequest)?;
                            let end = start
                                .checked_add(kanto_contracts::attachments::ATTACHMENT_CHUNK_BYTES)
                                .map(|end| end.min(read.len()))
                                .ok_or(ClientError::InvalidRequest)?;
                            read.get(start..end)
                                .map(|s| s.to_vec())
                                .ok_or(ClientError::InvalidRequest)
                        }
                    },
                    {
                        let source = source.clone();
                        move |_, _| source.current()
                    },
                )
                .await?;
            Ok::<_, ClientError>((source, attachment))
        }
        .await;
        if !owns_flight(media, &token) {
            return;
        }
        release(media, &token);
        match result {
            Ok((source, attachment)) => {
                if let Some(recording) = &mut media.0.write().recording {
                    recording.source = source;
                    recording.attachment = Some(attachment);
                }
            }
            Err(e) => fail(media, e),
        }
    });
}
/// The selected project, or None when the chat's own scratch folder is the one to use.
fn optional_project(source: &run_view::Source) -> Result<Option<String>, ClientError> {
    if !source.current() {
        return Err(ClientError::StaleContext);
    }
    Ok(source
        .app
        .peek()
        .projects
        .selected_id
        .clone()
        .filter(|s| !s.is_empty()))
}
fn project(source: &run_view::Source) -> Result<String, ClientError> {
    if !source.current() {
        return Err(ClientError::StaleContext);
    }
    workspace::directory_id(&source.app.peek()).ok_or(ClientError::InvalidRequest)
}
fn intent(
    source: &run_view::Source,
    view: MediaSettingsView,
    body: MediaBody,
) -> Result<MediaIntent, ClientError> {
    if !source.current() {
        return Err(ClientError::StaleContext);
    }
    // Only media the user supplies needs the saved upload consent, as the runtime checks.
    if sends_user_media(&body) && !view.settings.privacy.allow_provider_upload {
        return Err(ClientError::InvalidRequest);
    }
    if view.settings.selections.get(body.kind()).is_none() {
        return Err(ClientError::InvalidRequest);
    }
    let project_id = optional_project(source)?;
    // With no project, chat 0 asks the runtime to create the new chat for this request.
    let chat_id = if project_id.is_none() {
        Some(source.chat_id)
    } else {
        (source.chat_id > 0).then_some(source.chat_id)
    };
    Ok(MediaIntent {
        operation_id: format!("media-{}", crate::features::secrets::new_id()),
        project_id,
        chat_id,
        settings_revision: view.revision,
        selection: view.settings.selections.get(body.kind()).clone(),
        body,
    })
}
/// Matches the runtime's check: an edit's image, a transcription's audio and a
/// video's reference are user media. Typed prompts and speech are not.
fn sends_user_media(body: &MediaBody) -> bool {
    match body {
        MediaBody::ImageEdit { .. } | MediaBody::Transcription { .. } => true,
        MediaBody::Video { reference, .. } => reference.is_some(),
        MediaBody::Image { .. } | MediaBody::Speech { .. } => false,
    }
}
pub(crate) async fn generate(
    source: run_view::Source,
    media: ForegroundMedia,
    body: impl FnOnce(&MediaSettings) -> MediaBody,
) -> Result<MediaOperationView, ClientError> {
    let endpoint = source.endpoint()?.clone();
    let saved = endpoint.load_media_settings().await?;
    let body = body(&saved.settings);
    if matches!(&body, MediaBody::ImageEdit { .. }) {
        let choices = endpoint.media_choices().await?;
        if !choices.choices.iter().any(|choice| {
            choice.available
                && choice.supports_image_edit
                && Some(&choice.selection) == saved.settings.selections.image.as_ref()
        }) {
            return Err(ClientError::InvalidRequest);
        }
    }
    let request = intent(&source, saved, body)?;
    submit(
        source,
        media,
        request.operation_id.clone(),
        request.body.kind(),
        async move { endpoint.start_media_operation(request).await },
    )
    .await
}
/// The one owner path for a retained recording. The first upload that materializes
/// its unsent chat moves the recording with that chat. Only the chat and workspace
/// request change; the captured epoch, session, root, draft edit and bytes stay.
/// An uploaded recording is left alone.
fn carry_recording(recording: &mut Recording, mut app: Signal<AppState>, chat_id: i64) {
    if recording.upload_attempted || recording.source.chat_id != 0 {
        return;
    }
    let moved = recording.source.materialized_chat(chat_id);
    if !moved.current() {
        return;
    }
    recording.source = moved;
    recording.workspace = workspace::request(&mut app.write());
}
/// Runs when a chat's workspace acceptance changes. It moves only the recording
/// whose own workspace request was accepted, so a capture that lands after the
/// acceptance is carried as well. An unrelated chat or navigation is never followed.
fn carry_accepted_recording(mut media: ForegroundMedia, app: Signal<AppState>) {
    let mut state = media.0.write();
    let Some(recording) = state.recording.as_mut() else {
        return;
    };
    let Some(request) = recording.workspace.clone() else {
        return;
    };
    let Some(chat_id) = workspace::accepted_chat(&app.peek(), &request) else {
        return;
    };
    carry_recording(recording, app, chat_id);
}
async fn submit(
    source: run_view::Source,
    mut media: ForegroundMedia,
    id: String,
    kind: MediaKind,
    response: impl Future<Output = Result<MediaOperationView, ClientError>> + 'static,
) -> Result<MediaOperationView, ClientError> {
    if !source.current() {
        return Err(ClientError::StaleContext);
    }
    if media.0.peek().submission.is_some() {
        return Err(ClientError::InvalidRequest);
    }
    let token = begin(media)?;
    {
        let mut state = media.0.write();
        state.submission = Some((source.clone(), id.clone()));
        state.submitted_kind = Some(kind);
        state.cancelled_unaccepted = None;
    }
    // Keep waiting on the original root even if the invoking pane closes.
    let (send, receive) = futures_channel::oneshot::channel();
    source.clone().spawn(async move {
        let result = if current(media, &source, &token) {
            response.await
        } else {
            Err(ClientError::StaleContext)
        };
        if !owns_flight(media, &token) {
            let _ = send.send(Err(ClientError::StaleContext));
            return;
        }
        release(media, &token);
        let result = match result {
            Ok(view) if matches_operation(media, &id, kind, &view) => {
                // Only the captured source may adopt the canonical chat-zero
                // resolution. Late outcomes remain inspectable under their owner.
                match workspace::media_accepted(&source, &view) {
                    Ok(bound) => {
                        {
                            let mut state = media.0.write();
                            state.operation = Some((bound.clone(), view.clone()));
                            state.submission = Some((bound.clone(), id.clone()));
                            if source.chat_id == 0 && bound.current() {
                                if let Some(recording) = &mut state.recording {
                                    carry_recording(recording, bound.app, bound.chat_id);
                                }
                            }
                        }
                        if bound.current() {
                            Ok(view)
                        } else {
                            Err(ClientError::StaleContext)
                        }
                    }
                    Err(error) => {
                        fail(media, error.clone());
                        Err(error)
                    }
                }
            }
            Ok(_) => {
                fail(media, ClientError::InvalidResponse);
                Err(ClientError::InvalidResponse)
            }
            Err(e) => {
                fail(media, e.clone());
                Err(e)
            }
        };
        let _ = send.send(result);
    });
    receive.await.map_err(|_| ClientError::StaleContext)?
}
pub(crate) fn transcribe_recording(media: ForegroundMedia) {
    let Some(recording) = media.0.peek().recording.clone() else {
        return;
    };
    let Some(attachment) = recording.attachment.clone() else {
        return;
    };
    transcribe_audio(media, recording.source, recording.edit, attachment);
}
/// Transcribes one saved audio file in the draft being edited now. The outcome is
/// retained by this owner; a lost reply is inspected, never sent again.
pub(crate) fn transcribe_audio(
    mut media: ForegroundMedia,
    source: run_view::Source,
    edit: Edit,
    attachment: Attachment,
) {
    // Only an active submission blocks. A retired operation keeps its saved outcome.
    if media.0.peek().submission.is_some() {
        fail(media, ClientError::InvalidRequest);
        return;
    }
    let mut token = match begin(media) {
        Ok(t) => t,
        Err(e) => {
            fail(media, e);
            return;
        }
    };
    source.clone().spawn(async move {
        let result = async {
            let saved = source.endpoint()?.load_media_settings().await?;
            let body = MediaBody::Transcription {
                input: MediaInput {
                    attachment_id: attachment.file.id,
                    sha256: attachment.sha256,
                },
                options: saved.settings.transcription.clone(),
            };
            let request = intent(&source, saved, body)?;
            media.0.write().submitted_edit = Some(edit.clone());
            release(media, &token);
            let endpoint = source.endpoint()?.clone();
            let view = submit(
                source.clone(),
                media,
                request.operation_id.clone(),
                MediaKind::Transcription,
                async move { endpoint.start_media_operation(request).await },
            )
            .await;
            token = begin(media)?;
            let view = view?;
            if !source.current() {
                return Err(ClientError::StaleContext);
            }
            if view.state != MediaState::Completed {
                return Ok(None);
            }
            source
                .endpoint()?
                .media_transcript(MediaOperationRequest {
                    operation_id: view.operation_id,
                })
                .await
                .map(Some)
        }
        .await;
        if !owns_flight(media, &token) {
            return;
        }
        release(media, &token);
        if !source.current() {
            return;
        }
        match result {
            Ok(Some(result)) => {
                let dictation = Dictation::new(media, source, edit, result.text);
                let mut state = media.0.write();
                state.dictation = Some(dictation);
                state.dictation_operation = state.submission.as_ref().map(|(_, id)| id.clone());
            }
            Ok(None) => {}
            Err(e) => fail(media, e),
        }
    });
}
/// Actual authenticated attachment bytes; never a private provider URL.
pub(crate) fn play_speech(
    source: run_view::Source,
    attachment: StoredAttachment,
    mut media: ForegroundMedia,
) {
    if !media_audio::playback_supported() {
        fail(media, ClientError::Incompatible);
        return;
    }
    if !source.current() || attachment.size > 32 * 1024 * 1024 {
        fail(media, ClientError::InvalidRequest);
        return;
    }
    let device =
        try_consume_context::<MediaDevicePreferences>().and_then(|p| p.0.peek().playback.clone());
    let token = match begin(media) {
        Ok(t) => t,
        Err(e) => {
            fail(media, e);
            return;
        }
    };
    let generation = media.0.peek().owner.generation();
    media.0.write().playing = true;
    source.clone().spawn(async move {
        let result = async {
            let generation = generation?;
            let project = project(&source)?;
            let mut bytes = Vec::new();
            while (bytes.len() as u64) < attachment.size {
                if !current(media, &source, &token) {
                    return Err(ClientError::StaleContext);
                }
                let chunk = source
                    .endpoint()?
                    .attachment_chunk(project.clone(), attachment.id.clone(), bytes.len() as u64)
                    .await?;
                if chunk.total != attachment.size
                    || chunk.offset != bytes.len() as u64
                    || chunk.id != attachment.id
                {
                    return Err(ClientError::InvalidResponse);
                }
                let part = STANDARD
                    .decode(chunk.data_base64)
                    .map_err(|_| ClientError::InvalidResponse)?;
                if part.is_empty() || part.len() > attachment.size as usize - bytes.len() {
                    return Err(ClientError::InvalidResponse);
                }
                bytes.extend_from_slice(&part);
            }
            if !current(media, &source, &token) {
                return Err(ClientError::StaleContext);
            }
            let lease = media.0.peek().owner.claim_at(&generation)?;
            media_audio::play(lease, device, bytes).await
        }
        .await;
        if !owns_flight(media, &token) {
            return;
        }
        media.0.write().playing = false;
        release(media, &token);
        if !source.current() {
            return;
        }
        if let Err(e) = result {
            fail(media, e)
        }
    });
}
pub(crate) async fn should_autoplay(
    source: &run_view::Source,
    operation: &MediaOperationView,
    foreground: bool,
) -> Result<bool, ClientError> {
    if !media_audio::playback_supported()
        || !foreground
        || !source.current()
        || operation.kind != MediaKind::Speech
        || operation.state != MediaState::Completed
    {
        return Ok(false);
    }
    let view = source.endpoint()?.load_media_settings().await?;
    Ok(source.current() && view.settings.privacy.autoplay_speech)
}
/// An outcome that needs no inspection: the operation ended, or it was cancelled before
/// anything was sent.
pub(crate) fn is_known_outcome(state: MediaState) -> bool {
    matches!(
        state,
        MediaState::Completed | MediaState::Failed | MediaState::CancelledBeforeDispatch
    )
}
/// Explicitly retire only the local submission pointer after a known outcome.
/// Canonical journal/history, attachments, recording and staged text are kept.
pub(crate) fn start_another_operation(mut media: ForegroundMedia) -> Result<(), ClientError> {
    let mut state = media.0.write();
    if state.pending {
        return Err(ClientError::InvalidRequest);
    }
    let Some((source, id)) = &state.submission else {
        return Ok(());
    };
    if !source.authority_current() {
        return Err(ClientError::StaleContext);
    }
    let settled = state.cancelled_unaccepted.as_ref() == Some(id)
        || state
            .operation
            .as_ref()
            .is_some_and(|(result_source, view)| {
                result_source.authority_current()
                    && result_source.identity() == source.identity()
                    && view.operation_id == *id
                    && is_known_outcome(view.state)
            });
    if !settled {
        return Err(ClientError::InvalidRequest);
    }
    state.submission = None;
    state.submitted_kind = None;
    state.submitted_edit = None;
    state.cancelled_unaccepted = None;
    Ok(())
}
pub(crate) fn refresh_operation(mut media: ForegroundMedia) {
    let Some((source, id)) = media.0.peek().submission.clone() else {
        return;
    };
    let Some(kind) = media.0.peek().submitted_kind else {
        fail(media, ClientError::InvalidRequest);
        return;
    };
    let token = match begin(media) {
        Ok(t) => t,
        Err(e) => {
            fail(media, e);
            return;
        }
    };
    source.clone().spawn(async move {
        let result = async {
            // ORIGINAL typed READ only, even after root retirement. This cannot
            // authorize another submission, upload or provider invocation.
            source.revalidate_retained().await?;
            let view = source
                .retained_endpoint()?
                .inspect_media_operation(MediaOperationRequest {
                    operation_id: id.clone(),
                })
                .await?;
            source.revalidate_retained().await?;
            if !owns_flight(media, &token) {
                return Err(ClientError::StaleContext);
            }
            if !matches_operation(media, &id, kind, &view) {
                return Err(ClientError::InvalidResponse);
            }
            let source = workspace::media_accepted(&source, &view)?;
            {
                let mut state = media.0.write();
                state.operation = Some((source.clone(), view.clone()));
                state.submission = Some((source.clone(), id.clone()));
            }
            if view.kind == MediaKind::Transcription && view.state == MediaState::Completed {
                let transcript = source
                    .endpoint()?
                    .media_transcript(MediaOperationRequest { operation_id: id })
                    .await?;
                if !current(media, &source, &token) {
                    return Err(ClientError::StaleContext);
                }
                let edit = media
                    .0
                    .peek()
                    .submitted_edit
                    .clone()
                    .ok_or(ClientError::InvalidRequest)?;
                let dictation = Dictation::new(media, source.clone(), edit, transcript.text);
                let mut state = media.0.write();
                state.dictation = Some(dictation);
                state.dictation_operation = Some(view.operation_id.clone());
            }
            Ok(())
        }
        .await;
        match result {
            Ok(()) => release(media, &token),
            Err(e) => finish_error(media, &token, e),
        }
    });
}
/// Asks the submitted operation to stop before its next provider send. Only the
/// operation this panel submitted is named. A request already sent keeps its real
/// outcome, which the reply and "Check outcome" report.
pub(crate) fn cancel_operation(mut media: ForegroundMedia) {
    let Some((source, id)) = media.0.peek().submission.clone() else {
        return;
    };
    let Some(kind) = media.0.peek().submitted_kind else {
        fail(media, ClientError::InvalidRequest);
        return;
    };
    source.clone().spawn(async move {
        let result = async {
            source.revalidate_retained().await?;
            let receipt = source
                .retained_endpoint()?
                .cancel_media_operation(MediaOperationRequest {
                    operation_id: id.clone(),
                })
                .await?;
            source.revalidate_retained().await?;
            if !media
                .0
                .peek()
                .submission
                .as_ref()
                .is_some_and(|(_, current)| current == &id)
            {
                return Err(ClientError::StaleContext);
            }
            if let Some(view) = receipt.operation {
                if !matches_operation(media, &id, kind, &view) {
                    return Err(ClientError::InvalidResponse);
                }
                let admitted = workspace::media_accepted(&source, &view)?;
                let mut state = media.0.write();
                state.operation = Some((admitted.clone(), view));
                state.submission = Some((admitted, id.clone()));
            } else {
                media.0.write().cancelled_unaccepted = Some(id);
                note(media, "Cancelled. Nothing was sent.");
            }
            Ok(())
        }
        .await;
        match result {
            Ok(()) => {}
            Err(error) => fail(media, error),
        }
    });
}
/// Shows a status line in the alert slot. Like `fail`, it skips a state that is busy.
fn note(mut media: ForegroundMedia, text: &str) {
    if let Ok(mut state) = media.0.try_write() {
        state.error = Some(text.into());
    }
}
#[component]
pub(crate) fn DiscardTranscript(media: ForegroundMedia) -> Element {
    let state = media.0.read();
    rsx! {
        if let Some(dictation) = state.dictation.clone() {
            Button { class: "kanto-button", disabled: state.pending,
                onclick: move |_| if let Err(error) = dictation.discard() { fail(media, error) },
                "Discard transcript"
            }
        }
    }
}
/// What the mic should do next, from the state alone.
#[derive(Clone, Copy, PartialEq)]
enum DictationStep {
    Wait,
    Upload,
    Transcribe,
    Poll,
    Insert,
    Failed,
}
fn dictation_step(state: &State) -> DictationStep {
    if state.pending {
        return DictationStep::Wait;
    }
    if state.error.is_some() {
        return DictationStep::Failed;
    }
    if let Some(dictation) = state.transcript() {
        return if dictation.can_offer_insert(state) {
            DictationStep::Insert
        } else {
            DictationStep::Wait
        };
    }
    if let Some((_, id)) = &state.submission {
        let outcome = state
            .operation
            .as_ref()
            .filter(|(_, view)| view.operation_id == *id)
            .map(|(_, view)| view.state);
        return match outcome {
            Some(MediaState::Failed | MediaState::CancelledBeforeDispatch) => DictationStep::Failed,
            _ => DictationStep::Poll,
        };
    }
    match &state.recording {
        Some(recording) if recording.attachment.is_some() => DictationStep::Transcribe,
        Some(recording) if recording.attachment.is_none() && !recording.upload_attempted => {
            DictationStep::Upload
        }
        _ => DictationStep::Wait,
    }
}
/// One tap starts recording, the next stops it. The clip is then saved,
/// transcribed and typed into the message without further taps.
#[component]
pub(crate) fn DictationMic(
    app: Signal<AppState>,
    media: ForegroundMedia,
    class: String,
    on_insert: EventHandler<Dictation>,
) -> Element {
    let state = media.0.read().clone();
    let recording = state.stop_clip.is_some();
    let busy = state.pending && !recording;
    let step = dictation_step(&state);
    // A first upload can accept the unsent chat that a recording was captured in,
    // before or after the recording lands. The same helper then carries it.
    let accepted = state
        .recording
        .as_ref()
        .and_then(|recording| recording.workspace.clone())
        .and_then(|request| workspace::accepted_chat(&app.read(), &request));
    use_effect(use_reactive!(|accepted| {
        if accepted.is_some() {
            carry_accepted_recording(media, app);
        }
    }));
    let pending = state.pending;
    use_effect(use_reactive!(|step, pending| {
        let _ = pending;
        match step {
            DictationStep::Upload => upload_recording(media),
            DictationStep::Transcribe => transcribe_recording(media),
            DictationStep::Poll => {
                spawn(async move {
                    futures_timer::Delay::new(std::time::Duration::from_secs(1)).await;
                    if media
                        .0
                        .try_peek()
                        .is_ok_and(|s| !s.pending && s.submission.is_some())
                    {
                        refresh_operation(media);
                    }
                });
            }
            DictationStep::Insert => {
                if let Some(dictation) = media.0.peek().transcript().cloned() {
                    on_insert.call(dictation);
                }
            }
            DictationStep::Failed => {
                // Showing an error is not consent to discard a recording or
                // forget an operation whose response may have been lost.
                let message = media.0.peek().error.clone().unwrap_or_else(|| {
                    "Couldn’t turn that into text. Check the recording before trying again.".into()
                });
                if app.peek().chat.submission_notice.as_ref() != Some(&message) {
                    app.write().chat.submission_notice = Some(message);
                }
            }
            DictationStep::Wait => {}
        }
    }));
    rsx! {
        Button {
            r#type: "button",
            class: if recording { format!("{class} text-kanto-danger") } else { class },
            aria_label: if recording { "Stop dictation" } else { "Dictate" },
            aria_pressed: recording,
            aria_busy: busy,
            disabled: busy,
            onclick: move |_| {
                if recording {
                    stop_dictation(media);
                } else {
                    if media.0.peek().recording.is_none() && media.0.peek().submission.is_none() {
                        capture_dictation(app, media);
                    }
                }
            },
            crate::components::shared::icons::IconMic {}
        }
    }
}

#[cfg(test)]
mod tests;
