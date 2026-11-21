//! Original mounted owners. No provider, OS audio or installation.
use super::*;
use futures_util::FutureExt;
use std::cell::RefCell;

#[derive(Default)]
struct Probe {
    app: Option<Signal<AppState>>,
    media: Option<ForegroundMedia>,
    relay: Option<crate::features::authority_retirement::Relay>,
    scope: Option<ScopeId>,
}
fn root(probe: Rc<RefCell<Probe>>) -> Element {
    use_context_provider(crate::platform::clipboard::Clipboard::default);
    let app = use_signal(|| {
        let mut state = AppState::default();
        state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
            runtime_id: "a".repeat(32),
            principal_id: "media-owner".into(),
            session_id: "b".repeat(64),
        });
        state.auth.principal_id = Some("media-owner".into());
        state.projects.selected_id = Some("project".into());
        state
    });
    let relay = crate::features::authority_retirement::fixtures::provide(app);
    // Do not invoke foreground OS hooks in a disposable model fixture. The real
    // MediaOwner is held by the same root-owned feature state.
    let media = ForegroundMedia(use_signal(State::default));
    use_hook(|| {
        *probe.borrow_mut() = Probe {
            app: Some(app),
            media: Some(media),
            relay: Some(relay),
            scope: Some(dioxus::core::current_scope_id()),
        };
    });
    rsx! { DictationMic { app, media, class: String::new(), on_insert: move |_: Dictation| {} } }
}
fn mount() -> (VirtualDom, Rc<RefCell<Probe>>) {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut dom = VirtualDom::new_with_props(root, probe.clone());
    dom.rebuild_in_place();
    crate::features::authority_retirement::fixtures::settle(&mut dom);
    (dom, probe)
}
fn pump(dom: &mut VirtualDom) {
    for _ in 0..12 {
        dom.render_immediate_to_vec();
    }
}
fn view(id: &str, state: MediaState) -> MediaOperationView {
    MediaOperationView {
        operation_id: id.into(),
        revision: 1,
        kind: MediaKind::Transcription,
        state,
        attachments: vec![],
        explanation: None,
        usage: Default::default(),
        selection: kanto_contracts::providers::pools::ModelSelection::PoolAlias {
            pool_id: "p".into(),
            alias_id: "a".into(),
            revision: 1,
        },
        provider_id: "openai".into(),
        account_id: "account".into(),
        model_id: "whisper-1".into(),
        project_id: "project".into(),
        chat_id: None,
    }
}
#[test]
fn dictation_cannot_overwrite_new_edit_or_ime_and_never_sends_chat() {
    let (dom, probe) = mount();
    let mut app = probe.borrow().app.unwrap();
    dom.in_scope(probe.borrow().scope.unwrap(), || {
        app.write().chat.input = "old🦀\r\nfinal\n".into();
        let d = Dictation::new(
            probe.borrow().media.unwrap(),
            run_view::capture(app),
            app.peek().chat.draft_activity.edit.clone(),
            "字\r\n dictated\n".into(),
        );
        probe.borrow().media.unwrap().0.write().dictation = Some(d.clone());
        assert_eq!(d.text_for_current_editor().unwrap(), "字\r\n dictated\n");
        app.write().chat.draft_activity.composition(true);
        assert!(!d.can_insert());
        app.write().chat.draft_activity.composition(false);
        assert!(!d.can_insert());
        assert_eq!(app.peek().chat.input, "old🦀\r\nfinal\n");
    });
}
#[test]
fn new_operation_requires_known_outcome_and_keeps_staged_bytes() {
    let (dom, probe) = mount();
    let mut app = probe.borrow().app.unwrap();
    let mut media = probe.borrow().media.unwrap();
    dom.in_scope(probe.borrow().scope.unwrap(), || {
        let source = run_view::capture(app);
        let bytes = Rc::new(vec![0, 255, 2, 3]);
        let dictation = Dictation::new(
            media,
            source.clone(),
            Edit::default(),
            "字\r\nlast\n".into(),
        );
        {
            let mut state = media.0.write();
            state.submission = Some((source.clone(), "one".into()));
            state.submitted_kind = Some(MediaKind::Transcription);
            state.operation = Some((source.clone(), view("one", MediaState::OutcomeUnknown)));
            state.recording = Some(Recording {
                source: source.clone(),
                edit: Edit::default(),
                bytes: bytes.clone(),
                attachment: None,
                upload_attempted: false,
                workspace: None,
            });
            state.dictation = Some(dictation);
        }
        assert!(start_another_operation(media).is_err());
        // A chat round trip invalidates the captured volatile epoch, but it does
        // not change who owns a settled receipt. Unknown remains held.
        app.write().chat.attachment_epoch += 1;
        assert!(!source.current());
        assert!(start_another_operation(media).is_err());
        media.0.write().operation.as_mut().unwrap().1.state = MediaState::Completed;
        start_another_operation(media).unwrap();
        assert!(media.0.peek().submission.is_none());
        assert_eq!(*media.0.peek().recording.as_ref().unwrap().bytes, *bytes);
        assert_eq!(
            media.0.peek().dictation.as_ref().unwrap().text,
            "字\r\nlast\n"
        );
        assert!(media.0.peek().operation.is_some());
    });
}
#[test]
fn cancelled_before_dispatch_is_a_known_outcome_for_a_new_operation() {
    let (dom, probe) = mount();
    let app = probe.borrow().app.unwrap();
    let mut media = probe.borrow().media.unwrap();
    dom.in_scope(probe.borrow().scope.unwrap(), || {
        let source = run_view::capture(app);
        {
            let mut state = media.0.write();
            state.submission = Some((source.clone(), "cancelled".into()));
            state.submitted_kind = Some(MediaKind::Speech);
            state.operation = Some((
                source.clone(),
                view("cancelled", MediaState::CancelledBeforeDispatch),
            ));
        }
        start_another_operation(media).unwrap();
        assert!(media.0.peek().submission.is_none());
    });
}
#[test]
fn runtime_aba_keeps_recording_bytes_but_refuses_cross_context_insertion() {
    let (dom, probe) = mount();
    let mut app = probe.borrow().app.unwrap();
    dom.in_scope(probe.borrow().scope.unwrap(), || {
        let bytes = Rc::new(vec![0, 255, 2, 3]);
        let recording = Recording {
            source: run_view::capture(app),
            edit: app.peek().chat.draft_activity.edit.clone(),
            bytes: bytes.clone(),
            attachment: None,
            upload_attempted: false,
            workspace: None,
        };
        assert!(recording.source.current());
        app.write().runtime.selection_epoch = Default::default();
        app.write().runtime.selection_epoch = Default::default();
        assert!(!recording.source.current());
        assert_eq!(*recording.bytes, *bytes);
    });
}
#[derive(Default)]
struct LifecycleProbe {
    media: Option<ForegroundMedia>,
    inherited: Option<ForegroundMedia>,
    show: Option<Signal<bool>>,
}
impl PartialEq for LifecycleProbe {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}
fn lifecycle_root(probe: Rc<RefCell<LifecycleProbe>>) -> Element {
    let media = provide();
    let show = use_signal(|| true);
    use_hook(|| {
        let mut p = probe.borrow_mut();
        p.media = Some(media);
        p.show = Some(show);
    });
    rsx! { if show() { InheritedMedia { probe } } }
}
#[component]
fn InheritedMedia(probe: Rc<RefCell<LifecycleProbe>>) -> Element {
    let inherited = provide();
    use_hook(|| probe.borrow_mut().inherited = Some(inherited));
    rsx! {}
}
#[test]
fn inherited_consumer_disposal_does_not_retire_the_original_physical_owner() {
    let probe = Rc::new(RefCell::new(LifecycleProbe::default()));
    let mut dom = VirtualDom::new_with_props(lifecycle_root, probe.clone());
    dom.rebuild_in_place();
    let media = probe.borrow().media.unwrap();
    assert!(probe.borrow().inherited == Some(media));
    let physical = resource_owner(media);
    physical.set_foreground(true);
    let lease = physical.claim().unwrap();
    probe.borrow().show.unwrap().set(false);
    pump(&mut dom);
    assert!(
        lease.active(),
        "removing an inherited consumer must not background/interrupt the real root"
    );
    drop(dom);
    assert!(
        !lease.active(),
        "the actual root still owns physical cleanup"
    );
}
#[test]
fn duplicate_activation_does_not_release_an_original_pending_flight() {
    let (dom, probe) = mount();
    let media = probe.borrow().media.unwrap();
    dom.in_scope(probe.borrow().scope.unwrap(), || {
        let original = begin(media).unwrap();
        fail(media, begin(media).unwrap_err());
        assert!(media.0.peek().pending && owns_flight(media, &original));
        release(media, &Edit::default());
        assert!(media.0.peek().pending);
        release(media, &original);
        assert!(!media.0.peek().pending);
    });
}
#[test]
fn original_submission_settles_after_caller_future_disposal_and_retirement_without_replay() {
    for retired in [false, true] {
        let (mut dom, probe) = mount();
        let mut app = probe.borrow().app.unwrap();
        let media = probe.borrow().media.unwrap();
        let calls = Rc::new(RefCell::new(0));
        let seen = calls.clone();
        let (send, receive) = futures_channel::oneshot::channel();
        let receive = Rc::new(RefCell::new(Some(receive)));
        dom.in_scope(probe.borrow().scope.unwrap(), || {
            assert!(submit(
                run_view::capture(app),
                media,
                "original".into(),
                MediaKind::Transcription,
                async move {
                    *seen.borrow_mut() += 1;
                    receive.borrow_mut().take().unwrap().await.unwrap()
                },
            )
            .now_or_never()
            .is_none());
        });
        pump(&mut dom);
        assert_eq!(*calls.borrow(), 1);
        app.write().chat.input = "newer 字\r\n\rlast\n".into();
        app.write().chat.draft_activity.composition(true);
        if retired {
            let relay = probe.borrow().relay.clone().unwrap();
            relay.suspend(&relay.capture()).unwrap();
        }
        send.send(Ok(view("original", MediaState::Completed)))
            .unwrap();
        pump(&mut dom);
        assert!(
            !media.0.peek().pending,
            "late same-flight settlement cannot latch the form forever"
        );
        assert_eq!(
            media.0.peek().operation.as_ref().unwrap().1.operation_id,
            "original"
        );
        assert_eq!(app.peek().chat.input, "newer 字\r\n\rlast\n");
        assert!(app.peek().chat.draft_activity.composing);
        assert_eq!(*calls.borrow(), 1);
        assert!(media.0.peek().dictation.is_none());
        // This only retires a settled local receipt. It neither admits another
        // effect nor restores the retired editor or its captured authority.
        start_another_operation(media).unwrap();
        assert!(media.0.peek().submission.is_none());
    }
}
#[test]
fn original_media_custody_blocks_retirement_until_explicit_resolution_not_physical_interrupt() {
    let (dom, probe) = mount();
    let app = probe.borrow().app.unwrap();
    let mut media = probe.borrow().media.unwrap();
    dom.in_scope(probe.borrow().scope.unwrap(), || {
        assert!(!blocks_retirement(media));
        let flight = begin(media).unwrap();
        assert!(blocks_retirement(media));
        release(media, &flight);
        assert!(!blocks_retirement(media));
        let source = run_view::capture(app);
        media.0.write().submission = Some((source.clone(), "one".into()));
        media.0.write().submitted_kind = Some(MediaKind::Transcription);
        media.0.write().operation = Some((source.clone(), view("one", MediaState::OutcomeUnknown)));
        assert!(blocks_retirement(media));
        interrupt(media);
        assert!(blocks_retirement(media));
        assert!(start_another_operation(media).is_err());
        media.0.write().operation.as_mut().unwrap().1.state = MediaState::Completed;
        assert!(blocks_retirement(media));
        start_another_operation(media).unwrap();
        assert!(!blocks_retirement(media));
        let bytes = Rc::new(vec![0, 255, 2, 3]);
        media.0.write().recording = Some(Recording {
            source,
            edit: Edit::default(),
            bytes: bytes.clone(),
            attachment: None,
            upload_attempted: false,
            workspace: None,
        });
        assert!(blocks_retirement(media));
        interrupt(media);
        assert!(blocks_retirement(media));
        assert_eq!(*media.0.peek().recording.as_ref().unwrap().bytes, *bytes);
        assert!(media.0.peek().operation.is_some());
    });
}
#[test]
fn operation_status_rejects_other_reference_kind_revision_and_equal_revision_drift() {
    let (dom, probe) = mount();
    let app = probe.borrow().app.unwrap();
    let mut media = probe.borrow().media.unwrap();
    dom.in_scope(probe.borrow().scope.unwrap(), || {
        let old = view("one", MediaState::OutcomeUnknown);
        media.0.write().operation = Some((run_view::capture(app), old.clone()));
        assert!(matches_operation(
            media,
            "one",
            MediaKind::Transcription,
            &old
        ));
        let mut wrong = old.clone();
        wrong.operation_id = "other".into();
        assert!(!matches_operation(
            media,
            "one",
            MediaKind::Transcription,
            &wrong
        ));
        wrong = old.clone();
        wrong.kind = MediaKind::Speech;
        assert!(!matches_operation(
            media,
            "one",
            MediaKind::Transcription,
            &wrong
        ));
        wrong = old.clone();
        wrong.revision = 0;
        assert!(!matches_operation(
            media,
            "one",
            MediaKind::Transcription,
            &wrong
        ));
        wrong = old;
        wrong.state = MediaState::Completed;
        assert!(!matches_operation(
            media,
            "one",
            MediaKind::Transcription,
            &wrong
        ));
        wrong.revision = 2;
        assert!(matches_operation(
            media,
            "one",
            MediaKind::Transcription,
            &wrong
        ));
    });
}
#[test]
fn insertion_claim_refuses_repeat_and_stale_transcripts() {
    let (dom, probe) = mount();
    let mut app = probe.borrow().app.unwrap();
    let mut media = probe.borrow().media.unwrap();
    dom.in_scope(probe.borrow().scope.unwrap(), || {
        let edit = app.peek().chat.draft_activity.edit.clone();
        let dictation = Dictation::new(media, run_view::capture(app), edit, "dictated".into());
        media.0.write().dictation = Some(dictation.clone());
        dictation.claim_insertion().unwrap();
        // A rapid second activation is refused before any input acknowledgement.
        assert!(dictation.claim_insertion().is_err());
        // A transcript rebuilt from the same draft is refused while the claim stands,
        // and the replaced clone is stale.
        let rebuilt = Dictation::new(
            media,
            run_view::capture(app),
            dictation.edit.clone(),
            "dictated".into(),
        );
        media.0.write().dictation = Some(rebuilt.clone());
        assert!(rebuilt.claim_insertion().is_err());
        assert!(dictation.claim_insertion().is_err());
        media.0.write().dictation = None;
        assert!(
            !rebuilt.can_insert(),
            "discard revokes a captured transcript before insertion"
        );
        media.0.write().dictation = Some(rebuilt.clone());
        // The draft's input event makes every transcript from that draft non-insertable.
        app.write().chat.draft_activity.edited();
        assert!(!rebuilt.can_insert());
        assert!(rebuilt.claim_insertion().is_err());
    });
}
#[test]
fn uploaded_transcript_can_be_discarded_without_a_recording_or_losing_its_operation() {
    let (dom, probe) = mount();
    let app = probe.borrow().app.unwrap();
    let mut media = probe.borrow().media.unwrap();
    dom.in_scope(probe.borrow().scope.unwrap(), || {
        let source = run_view::capture(app);
        let transcript = Dictation::new(
            media,
            source.clone(),
            app.peek().chat.draft_activity.edit.clone(),
            "saved audio text".into(),
        );
        {
            let mut state = media.0.write();
            state.dictation = Some(transcript.clone());
            state.dictation_operation = Some("uploaded".into());
            state.operation = Some((source.clone(), view("uploaded", MediaState::Completed)));
            state.submission = Some((source.clone(), "uploaded".into()));
            state.submitted_kind = Some(MediaKind::Transcription);
        }
        start_another_operation(media).unwrap();
        assert!(blocks_retirement(media));
        transcript.discard().unwrap();
        assert!(!blocks_retirement(media));
        assert!(!transcript.can_insert());
        assert_eq!(
            media.0.peek().operation.as_ref().unwrap().1.operation_id,
            "uploaded"
        );
        let replacement = Dictation::new(
            media,
            source,
            app.peek().chat.draft_activity.edit.clone(),
            "new retained text".into(),
        );
        media.0.write().dictation = Some(replacement);
        assert!(
            transcript.discard().is_err(),
            "a stale discard cannot remove replacement text"
        );
        assert_eq!(
            media.0.peek().dictation.as_ref().unwrap().text,
            "new retained text"
        );
    });
}

#[test]
fn a_new_transcription_receipt_cannot_show_or_insert_the_previous_transcript() {
    let (dom, probe) = mount();
    let app = probe.borrow().app.unwrap();
    let mut media = probe.borrow().media.unwrap();
    dom.in_scope(probe.borrow().scope.unwrap(), || {
        let source = run_view::capture(app);
        let old = Dictation::new(
            media,
            source.clone(),
            app.peek().chat.draft_activity.edit.clone(),
            "first recording".into(),
        );
        {
            let mut state = media.0.write();
            state.dictation = Some(old.clone());
            state.dictation_operation = Some("first".into());
            state.operation = Some((source.clone(), view("first", MediaState::Completed)));
            state.submission = Some((source.clone(), "first".into()));
            state.submitted_kind = Some(MediaKind::Transcription);
        }
        assert!(old.can_insert());
        assert!(media.0.peek().transcript().is_some());
        start_another_operation(media).unwrap();
        // The second receipt arrives before its transcript read has completed.
        // Keep the first text, but never present it as the second operation's result.
        {
            let mut state = media.0.write();
            state.submission = Some((source.clone(), "second".into()));
            state.submitted_kind = Some(MediaKind::Transcription);
            state.operation = Some((source, view("second", MediaState::Completed)));
        }
        assert!(media.0.peek().transcript().is_none());
        assert!(!old.can_insert());
        assert!(
            old.claim_insertion().is_err(),
            "a queued old Insert event must be refused"
        );
        assert_eq!(
            media.0.peek().dictation.as_ref().unwrap().text,
            "first recording"
        );
    });
}

#[test]
fn retired_operation_does_not_block_the_next_transcription() {
    let (dom, probe) = mount();
    let app = probe.borrow().app.unwrap();
    let mut media = probe.borrow().media.unwrap();
    dom.in_scope(probe.borrow().scope.unwrap(), || {
        let source = run_view::capture(app);
        {
            let mut state = media.0.write();
            state.recording = Some(Recording {
                source: source.clone(),
                edit: app.peek().chat.draft_activity.edit.clone(),
                bytes: Rc::new(vec![0, 255, 2, 3]),
                attachment: Some(Attachment {
                    file: StoredAttachment {
                        id: "owned".into(),
                        name: "voice.wav".into(),
                        content_type: "audio/wav".into(),
                        size: 4,
                    },
                    project_directory_id: "project".into(),
                    chat_id: None,
                    sha256: "ab".repeat(32),
                    retired: false,
                }),
                upload_attempted: true,
                workspace: None,
            });
            state.submission = Some((source.clone(), "one".into()));
            state.submitted_kind = Some(MediaKind::Transcription);
            state.operation = Some((source.clone(), view("one", MediaState::Completed)));
        }
        // An active submission still refuses a second transcription.
        transcribe_recording(media);
        assert!(!media.0.peek().pending);
        assert!(media.0.peek().error.is_some());
        // Retiring it keeps the saved outcome and frees the next transcription.
        start_another_operation(media).unwrap();
        media.0.write().error = None;
        transcribe_recording(media);
        assert!(media.0.peek().pending);
        assert!(media.0.peek().error.is_none());
    });
}

#[test]
fn scratch_media_acceptance_materializes_only_the_original_new_chat_and_keeps_its_editor() {
    for left_before_ack in [false, true] {
        let (mut dom, probe) = mount();
        let mut app = probe.borrow().app.unwrap();
        let media = probe.borrow().media.unwrap();
        dom.in_scope(probe.borrow().scope.unwrap(), || {
            app.with_mut(|state| {
                state.projects.selected_id = None;
                crate::features::chat_sessions::state::synchronize(state);
                state.chat.input = "unsent 字\r\nkeep this".into();
                state.chat.attachments.push(StoredAttachment {
                    id: "existing-upload".into(),
                    name: "keep.png".into(),
                    size: 3,
                    content_type: "image/png".into(),
                });
            });
        });
        let owner = app.peek().chat_sessions.active;
        let epoch = app.peek().chat.attachment_epoch;
        let edit = app.peek().chat.draft_activity.edit.clone();
        let (send, receive) = futures_channel::oneshot::channel();
        let receive = Rc::new(RefCell::new(Some(receive)));
        dom.in_scope(probe.borrow().scope.unwrap(), || {
            assert!(submit(
                run_view::capture(app),
                media,
                "original".into(),
                MediaKind::Transcription,
                async move { receive.borrow_mut().take().unwrap().await.unwrap() },
            )
            .now_or_never()
            .is_none());
        });
        pump(&mut dom);
        if left_before_ack {
            app.with_mut(|state| {
                crate::features::chat_sessions::state::activate(state, 9).unwrap();
                state.chat.input = "newer chat draft".into();
            });
        }
        let mut accepted = view("original", MediaState::Completed);
        accepted.project_id = "scratch-directory".into();
        accepted.chat_id = Some(42);
        send.send(Ok(accepted)).unwrap();
        pump(&mut dom);
        assert_eq!(
            app.peek().projects.selected_id,
            None,
            "scratch is never a selected project"
        );
        assert!(!media.0.peek().pending);
        if left_before_ack {
            assert_eq!(app.peek().chat.selected_chat, 9);
            assert_eq!(app.peek().chat.input, "newer chat draft");
            assert_eq!(media.0.peek().operation.as_ref().unwrap().0.chat_id, 0);
        } else {
            assert_eq!(app.peek().chat.selected_chat, 42);
            assert_eq!(app.peek().chat_sessions.active, owner);
            assert_eq!(app.peek().chat.attachment_epoch, epoch);
            assert_eq!(app.peek().chat.draft_activity.edit, edit);
            assert_eq!(app.peek().chat.input, "unsent 字\r\nkeep this");
            assert_eq!(app.peek().chat.attachments[0].id, "existing-upload");
            assert_eq!(
                workspace::directory_id(&app.peek()).as_deref(),
                Some("scratch-directory")
            );
            assert!(media.0.peek().operation.as_ref().unwrap().0.current());
        }
    }
}
fn view_with_upload_consent(allow_upload: bool) -> MediaSettingsView {
    let selection = kanto_contracts::providers::pools::ModelSelection::PoolAlias {
        pool_id: "p".into(),
        alias_id: "a".into(),
        revision: 1,
    };
    let mut settings = MediaSettings::default();
    settings
        .selections
        .set(MediaKind::Image, Some(selection.clone()));
    settings
        .selections
        .set(MediaKind::Transcription, Some(selection));
    settings.privacy.allow_provider_upload = allow_upload;
    MediaSettingsView {
        revision: 1,
        settings,
    }
}
#[test]
fn typed_generation_needs_no_upload_consent_but_uploaded_audio_does() {
    let (dom, probe) = mount();
    let app = probe.borrow().app.unwrap();
    dom.in_scope(probe.borrow().scope.unwrap(), || {
        let source = run_view::capture(app);
        let typed = MediaBody::Image {
            prompt: "a fox".into(),
            options: Default::default(),
        };
        let uploaded = || MediaBody::Transcription {
            input: MediaInput {
                attachment_id: "owned".into(),
                sha256: "ab".repeat(32),
            },
            options: Default::default(),
        };
        assert!(intent(&source, view_with_upload_consent(false), typed).is_ok());
        assert!(intent(&source, view_with_upload_consent(false), uploaded()).is_err());
        assert!(intent(&source, view_with_upload_consent(true), uploaded()).is_ok());
    });
}
#[test]
fn recording_saved_after_another_first_upload_materializes_still_uploads() {
    let (mut dom, probe) = mount();
    let mut app = probe.borrow().app.unwrap();
    let mut media = probe.borrow().media.unwrap();
    let scope = probe.borrow().scope.unwrap();
    // The recording is captured in a new chat that has no project yet.
    let request = dom.in_scope(scope, || {
        app.with_mut(|state| {
            state.projects.selected_id = None;
            crate::features::chat_sessions::state::synchronize(state);
        });
        let request = workspace::request(&mut app.write()).unwrap();
        let recording = Recording {
            source: run_view::capture(app),
            edit: app.peek().chat.draft_activity.edit.clone(),
            bytes: Rc::new(vec![0, 255, 2, 3]),
            attachment: None,
            upload_attempted: false,
            workspace: Some(request.clone()),
        };
        media.0.write().recording = Some(recording);
        request
    });
    // Another file's first upload accepts that same unsent chat as chat 42.
    dom.in_scope(scope, || {
        let accepted = kanto_contracts::projects::ChatWorkspace {
            chat_id: 42,
            directory_id: "scratch".into(),
            path: String::new(),
        };
        workspace::accept(&run_view::capture(app), &request, &accepted).unwrap();
    });
    pump(&mut dom);
    // The mic carries the recording into chat 42 and uploads it by itself. The
    // fixture has no runtime, so the upload ends at the network, not as a stale chat.
    let notice = app
        .peek()
        .chat
        .submission_notice
        .clone()
        .unwrap_or_default();
    assert!(notice.contains("Can't reach Kanto"), "{notice}");
    let retained = media.0.peek();
    let recording = retained
        .recording
        .as_ref()
        .expect("a failed upload keeps the only recording");
    assert_eq!(*recording.bytes, vec![0, 255, 2, 3]);
    assert!(recording.upload_attempted);
    assert!(retained.error.is_some());
}
