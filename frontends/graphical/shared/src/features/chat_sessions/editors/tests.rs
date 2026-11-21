//! Production shell/composer mutation fixtures, not stand-in textarea markup.
//! These cannot establish physical WebView Undo, IME, selection or frame pacing.
use super::*;
use dioxus::core::{AttributeValue, ElementId, Mutation, Mutations};
use std::collections::BTreeMap;

#[derive(Default)]
struct Probe {
    app: Option<Signal<AppState>>,
    active: Option<Signal<bool>>,
    viewport: Option<Signal<(f64, f64)>>,
    back: Option<crate::features::back::Back>,
    sends: Rc<Cell<usize>>,
}
fn root((platform, probe): (crate::models::AppPlatform, Rc<RefCell<Probe>>)) -> Element {
    let relay = crate::features::authority_retirement::provide();
    crate::features::authority_retirement::provide_root_authority(&relay.capture());
    focus::provide();
    let back = crate::features::back::provide();
    let app = use_signal(|| {
        let mut state = AppState::default();
        state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
            runtime_id: "a".repeat(32),
            principal_id: "owner".into(),
            session_id: "b".repeat(64),
        });
        state.auth.principal_id = Some("owner".into());
        state.chat.input = "A: 雪 draft".into();
        state.projects.selected_id = Some("fixture-project".into());
        state
            .projects
            .registered
            .push(kanto_contracts::projects::ProjectDirectory {
                id: "fixture-project".into(),
                label: "Project".into(),
                path: "/fixture/not-opened".into(),
                record_id: Some(1),
            });
        state::synchronize(&mut state);
        state
    });
    let active = use_signal(|| true);
    let viewport = use_signal(|| (1200.0, 844.0));
    use_context_provider(|| crate::Viewport(viewport.into()));
    use_context_provider(|| platform);
    use_context_provider(|| app);
    use_context_provider(|| crate::features::session::Connection {
        endpoint: Err(kanto_client::connection::ClientError::Unauthorized),
        owner: dioxus::core::current_scope_id(),
        run_observer: Default::default(),
    });
    #[cfg(all(
        target_os = "linux",
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    ))]
    {
        crate::platform::device_preferences::fixtures::provide();
        let device = crate::features::device_preferences::provide(app);
        let _ = device.ready.read();
        let _ = device.error.read();
    }
    #[cfg(feature = "webview")]
    crate::features::appearance::provide_test();
    crate::features::goal::provide(
        Err(kanto_client::connection::ClientError::Unauthorized),
        String::new(),
    );
    crate::features::conversations::transcript::provide(app);
    crate::platform::clipboard::provide();
    crate::features::chat_sessions::provide(app);
    crate::features::conversations::composer::access::provide();
    crate::features::model_settings::provide();
    crate::features::workspace::provide(app);
    let sends = probe.borrow().sends.clone();
    use_hook(|| {
        let mut p = probe.borrow_mut();
        p.app = Some(app);
        p.active = Some(active);
        p.viewport = Some(viewport);
        p.back = Some(back);
    });
    rsx! {
        Div { class: "application-chat-surface", inert: (!active()).then_some(""), aria_hidden: (!active()).to_string(),
            crate::routes::RetainedShell { app, active: active(), compact: viewport().0 <= 768.0, has_messages: false,
                on_send: move |_| sends.set(sends.get() + 1), on_new_chat: |_| {}, on_load_chat: |_| {},
                on_open_modal: |_| {}, on_close_sidebar: |_| {}, on_toggle_sidebar: |_| {} }
        }
        crate::features::workspace::OperationHost { app, suspended: !active(), phone: viewport().0 <= 768.0 }
        crate::features::model_settings::ModelSettingsHost { app }
    }
}

#[derive(Default)]
struct Receivers(BTreeMap<EditorOwner, ElementId>);
impl Receivers {
    fn observe(&mut self, mutations: Mutations) {
        let existing: Vec<_> = self.0.values().copied().collect();
        for mutation in mutations.edits {
            match mutation {
                Mutation::SetAttribute {
                    name: "data-message-editor-owner",
                    value: AttributeValue::Text(owner),
                    id,
                    ..
                } => {
                    let owner = owner.parse().unwrap();
                    if let Some(previous) = self.0.insert(owner, id) {
                        assert_eq!(previous, id, "native receiver was replaced");
                    }
                }
                Mutation::Remove { id } => {
                    assert!(
                        !existing.contains(&id),
                        "retained native editor was removed"
                    );
                }
                Mutation::RemoveEventListener { id, name } if name == "input" => {
                    assert!(
                        !existing.contains(&id),
                        "retained native editor listener was removed"
                    );
                }
                Mutation::NewEventListener { id, name } if name == "input" => {
                    assert!(
                        !existing.contains(&id),
                        "retained native editor listener was recreated"
                    );
                }
                _ => {}
            }
        }
    }
    fn receiver(&self, owner: EditorOwner) -> ElementId {
        self.0[&owner]
    }
}
fn settle(dom: &mut VirtualDom, receivers: &mut Receivers) {
    for _ in 0..16 {
        receivers.observe(dom.render_immediate_to_vec());
    }
}
fn mount(platform: crate::models::AppPlatform) -> (VirtualDom, Rc<RefCell<Probe>>, Receivers) {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut dom = VirtualDom::new_with_props(root, (platform, probe.clone()));
    let mut receivers = Receivers::default();
    receivers.observe(dom.rebuild_to_vec());
    #[cfg(all(
        target_os = "linux",
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    ))]
    crate::features::authority_retirement::fixtures::settle_with(&mut dom, |edits| {
        receivers.observe(edits)
    });
    settle(&mut dom, &mut receivers);
    (dom, probe, receivers)
}
fn textarea_tag(dom: &VirtualDom, owner: EditorOwner) -> String {
    let html = dioxus::ssr::render(dom);
    html.split('>')
        .find(|tag| tag.contains(&format!("id=\"chat-message-editor-{owner}\"")))
        .unwrap()
        .into()
}

#[test]
fn recovered_multiline_text_reserves_rows_without_replacing_native_receiver() {
    for platform in [
        crate::models::AppPlatform::Web,
        crate::models::AppPlatform::Desktop,
        crate::models::AppPlatform::Mobile,
    ] {
        let (mut dom, probe, mut receivers) = mount(platform);
        let mut app = probe.borrow().app.unwrap();
        let owner = super::super::active_owner(&app.peek()).unwrap();
        let receiver = receivers.receiver(owner);
        for (text, rows) in [
            ("café menu\nnaïve", 2),
            ("café menu\nnaïve\n", 3),
            ("one line", 1),
        ] {
            app.with_mut(|state| {
                state::edit(state, owner, text.into());
            });
            settle(&mut dom, &mut receivers);
            assert_eq!(app.peek().chat.input, text);
            assert!(
                textarea_tag(&dom, owner).contains(&format!("rows=\"{rows}\"")),
                "explicit draft lines must reserve fallback rows"
            );
            assert_eq!(receivers.receiver(owner), receiver);
        }
    }
}

#[test]
fn actual_platform_composers_retain_a_b_a_and_accepted_draft_receivers() {
    for platform in [
        crate::models::AppPlatform::Web,
        crate::models::AppPlatform::Desktop,
        crate::models::AppPlatform::Mobile,
    ] {
        let (mut dom, probe, mut receivers) = mount(platform);
        let mut app = probe.borrow().app.unwrap();
        let owner_a = super::super::active_owner(&app.peek()).unwrap();
        let native_a = receivers.receiver(owner_a);
        let original_edit = app.peek().chat.draft_activity.edit.clone();
        app.with_mut(|s| {
            assert!(state::activate(s, 7).unwrap());
            s.chat.input = "B draft".into();
        });
        settle(&mut dom, &mut receivers);
        let owner_b = super::super::active_owner(&app.peek()).unwrap();
        assert_ne!(owner_a, owner_b);
        assert_ne!(native_a, receivers.receiver(owner_b));
        let html = dioxus::ssr::render(&dom);
        let hidden = html
            .split('>')
            .find(|tag| tag.contains("class=\"chat-message-editor-owner\""))
            .unwrap();
        assert!(
            hidden.contains("hidden")
                && hidden.contains("inert")
                && hidden.contains("aria-hidden=\"true\""),
            "{hidden}"
        );
        assert!(textarea_tag(&dom, owner_a).contains("tabindex=\"-1\""));
        app.with_mut(|s| {
            assert!(state::activate(s, 0).unwrap());
        });
        let mutations = dom.render_immediate_to_vec();
        assert!(
            mutations.edits.iter().any(|mutation| matches!(
                mutation,
                Mutation::SetAttribute {
                    name: "inert",
                    value: AttributeValue::None,
                    ..
                }
            )),
            "reactivating the retained editor must remove inert, not set inert=false"
        );
        receivers.observe(mutations);
        settle(&mut dom, &mut receivers);
        assert_eq!(app.peek().chat.input, "A: 雪 draft");
        assert_eq!(app.peek().chat.draft_activity.edit, original_edit);
        let ticket = crate::features::draft::Edit::default();
        app.write().chat.pending_submission = Some(ticket.clone());
        let send = super::super::pending_send::Send {
            source: dom.in_scope(dioxus::core::ScopeId::ROOT, || {
                crate::features::run_view::capture(app)
            }),
            owner: owner_a,
            ticket,
            edit: original_edit.clone(),
            epoch: app.peek().chat.attachment_epoch,
            retained: crate::features::run_view::RetainedSubmission {
                binding: app.peek().auth.owner_identity(),
                chat_id: 0,
                project_directory_id: app.peek().projects.selected_id.clone(),
                prompt: app.peek().chat.input.clone(),
                attachments: app.peek().chat.attachments.clone(),
            },
            composer: None,
            clears: true,
            old_workspace: None,
            project_view: app.peek().ui.project_selection_view.clone(),
            pinned_project: None,
        };
        let admission = kanto_contracts::runs::submissions::ComposerAdmission {
            receipt: kanto_contracts::runs::submissions::ComposerSubmissionReceipt {
                reference: kanto_contracts::runs::submissions::ComposerSubmissionReference {
                    runtime_id: "a".repeat(32),
                    nonce: "mounted-original-nonce-108".into(),
                },
                run: kanto_contracts::runs::StartedAgentRun {
                    run_id: "accepted-fixture-run".into(),
                    chat_id: 11,
                    title: "Accepted".into(),
                },
                user_message_id: 12,
                accepted_at: 42,
                draft: kanto_contracts::runs::submissions::ComposerDraftDisposition::Consumed {
                    chat_id: 0,
                    submitted_revision: 4,
                    resulting_revision: 5,
                },
            },
            startup: kanto_contracts::runs::submissions::ComposerStartup::BoundaryReturned,
        };
        app.with_mut(|s| assert!(state::finish_send(s, &send, &admission)));
        assert!(
            app.peek().chat.input.is_empty(),
            "Only the matched ORIGINAL draft was consumed"
        );
        settle(&mut dom, &mut receivers);
        assert_eq!(super::super::active_owner(&app.peek()), Some(owner_a));
        assert_eq!(receivers.receiver(owner_a), native_a);
        assert_eq!(dioxus::ssr::render(&dom).matches("<textarea").count(), 2);
        // A fresh unsent owner must not inherit the admitted owner's DOM/Undo.
        app.with_mut(|s| {
            state::activate(s, 0).unwrap();
        });
        settle(&mut dom, &mut receivers);
        let fresh = super::super::active_owner(&app.peek()).unwrap();
        assert_ne!(fresh, owner_a);
        assert_ne!(receivers.receiver(fresh), native_a);
        assert!(app.peek().chat.input.is_empty());
    }
}

#[test]
fn settings_workspace_loading_and_breakpoints_keep_actual_native_receivers() {
    for platform in [
        crate::models::AppPlatform::Web,
        crate::models::AppPlatform::Desktop,
        crate::models::AppPlatform::Mobile,
    ] {
        let (mut dom, probe, mut receivers) = mount(platform);
        let mut app = probe.borrow().app.unwrap();
        let mut active = probe.borrow().active.unwrap();
        let mut viewport = probe.borrow().viewport.unwrap();
        let owner = super::super::active_owner(&app.peek()).unwrap();
        let native = receivers.receiver(owner);
        let scope = crate::features::workspace::Scope::capture(&app.peek()).unwrap();
        for (width, shown, workspace, loading) in [
            (390.0, true, false, false),
            (390.0, false, false, false),
            (390.0, true, true, false),
            (1200.0, true, true, false),
            (1200.0, false, false, true),
            (1200.0, true, false, false),
        ] {
            active.set(shown);
            viewport.set((width, 844.0));
            app.with_mut(|s| {
                s.chat.loading_chat = loading;
                if crate::features::workspace::is_open(s) != workspace {
                    s.workspace.toggle(scope.clone());
                }
            });
            settle(&mut dom, &mut receivers);
            assert_eq!(receivers.receiver(owner), native);
            assert_eq!(dioxus::ssr::render(&dom).matches("<textarea").count(), 1);
            assert_eq!(app.peek().chat.input, "A: 雪 draft");
        }
    }
}

#[test]
fn a_new_principal_never_mirrors_its_draft_into_the_old_receiver() {
    let (mut dom, probe, mut receivers) = mount(crate::models::AppPlatform::Web);
    let mut app = probe.borrow().app.unwrap();
    let old = super::super::active_owner(&app.peek()).unwrap();
    app.with_mut(|s| {
        s.auth.binding.as_mut().unwrap().principal_id = "other".into();
        state::synchronize(s);
        s.chat.input = "private other-principal text".into();
    });
    settle(&mut dom, &mut receivers);
    let new = super::super::active_owner(&app.peek()).unwrap();
    assert_ne!(old, new);
    let old_tag = textarea_tag(&dom, old);
    assert!(!old_tag.contains("private other-principal"));
    assert!(old_tag.contains("tabindex=\"-1\""));
    assert_eq!(
        app.peek()
            .chat_sessions
            .editor(old, &app.peek().chat)
            .unwrap()
            .0,
        "A: 雪 draft"
    );
}

// Pinned WebView's serialized event feature provides the real DOM bridge data
// conversion. Mutation fixtures above also compile without that feature.
#[cfg(all(target_os = "linux", feature = "webview"))]
mod events {
    use super::*;
    use dioxus::html::{
        PlatformEventData, SerializedFormData, SerializedFormObject, SerializedKeyboardData,
    };
    use std::any::Any;
    fn event(dom: &VirtualDom, id: ElementId, name: &str, data: impl Any) {
        dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
        dom.runtime().handle_event(
            name,
            Event::new(
                Rc::new(PlatformEventData::new(Box::new(data))) as Rc<dyn Any>,
                true,
            ),
            id,
        );
    }
    fn input(dom: &VirtualDom, id: ElementId, value: &str) {
        event(
            dom,
            id,
            "input",
            SerializedFormData::new(value.into(), Vec::new()),
        );
    }
    fn composition(dom: &VirtualDom, id: ElementId, name: &str) {
        event(
            dom,
            id,
            name,
            serde_json::from_value::<dioxus::html::SerializedCompositionData>(
                serde_json::json!({"data":"雪"}),
            )
            .unwrap(),
        );
    }
    fn enter(dom: &VirtualDom, id: ElementId) {
        event(
            dom,
            id,
            "keydown",
            SerializedKeyboardData::new(
                Key::Enter,
                Code::Enter,
                Location::Standard,
                false,
                Modifiers::empty(),
                false,
            ),
        );
    }
    #[test]
    fn inactive_keys_and_final_ime_settlement_address_only_the_original_owner() {
        for platform in [
            crate::models::AppPlatform::Web,
            crate::models::AppPlatform::Mobile,
        ] {
            let (mut dom, probe, mut receivers) = mount(platform);
            let mut app = probe.borrow().app.unwrap();
            let a = super::super::super::active_owner(&app.peek()).unwrap();
            let receiver = receivers.receiver(a);
            composition(&dom, receiver, "compositionstart");
            input(&dom, receiver, "preedit 雪");
            settle(&mut dom, &mut receivers);
            assert!(app.peek().chat.draft_activity.composing);
            assert!(
                state::blocker(&app.peek()).is_some(),
                "normal tab navigation must still refuse preedit"
            );
            // An externally changed presented principal is an unavoidable owner
            // interruption. Normal activate remains blocked by the live IME;
            // use the real synchronize/retain path, not a navigation bypass.
            app.with_mut(|s| {
                s.auth.binding.as_mut().unwrap().principal_id = "interrupted-owner".into();
                s.auth.principal_id = Some("interrupted-owner".into());
                state::synchronize(s);
                s.chat.input = "B remains untouched".into();
            });
            assert_ne!(super::super::super::active_owner(&app.peek()), Some(a));
            settle(&mut dom, &mut receivers);
            let b_edit = app.peek().chat.draft_activity.edit.clone();
            enter(&dom, receiver);
            composition(&dom, receiver, "compositionend");
            input(&dom, receiver, "committed 雪");
            input(&dom, receiver, "inactive synthetic edit must be rejected");
            settle(&mut dom, &mut receivers);
            assert_eq!(app.peek().chat.input, "B remains untouched");
            assert_eq!(app.peek().chat.draft_activity.edit, b_edit);
            assert_eq!(probe.borrow().sends.get(), 0);
            app.with_mut(|s| {
                s.auth.binding.as_mut().unwrap().principal_id = "owner".into();
                s.auth.principal_id = Some("owner".into());
                state::synchronize(s);
                state::activate(s, 0).unwrap();
            });
            settle(&mut dom, &mut receivers);
            assert_eq!(app.peek().chat.input, "committed 雪");
            assert!(!app.peek().chat.draft_activity.composing);
            assert_eq!(receivers.receiver(a), receiver);
            let mut active = probe.borrow().active.unwrap();
            active.set(false);
            settle(&mut dom, &mut receivers);
            input(&dom, receiver, "Settings cannot edit");
            enter(&dom, receiver);
            assert_eq!(app.peek().chat.input, "committed 雪");
            assert_eq!(probe.borrow().sends.get(), 0);
        }
    }

    #[test]
    fn production_enter_dispatch_preserves_shift_repeat_and_preedit_semantics() {
        for platform in [
            crate::models::AppPlatform::Web,
            crate::models::AppPlatform::Mobile,
        ] {
            let (mut dom, probe, mut receivers) = mount(platform);
            let app = probe.borrow().app.unwrap();
            let a = super::super::super::active_owner(&app.peek()).unwrap();
            let receiver = receivers.receiver(a);
            // Goal commands need no invented provider/model capabilities. This
            // tests semantic dispatch only; no backend acceptance is fabricated.
            input(&dom, receiver, "/goal inspect fixture");
            settle(&mut dom, &mut receivers);
            for (repeating, modifiers, composing) in [
                (false, Modifiers::SHIFT, false),
                (true, Modifiers::empty(), false),
                (false, Modifiers::empty(), true),
            ] {
                event(
                    &dom,
                    receiver,
                    "keydown",
                    SerializedKeyboardData::new(
                        Key::Enter,
                        Code::Enter,
                        Location::Standard,
                        repeating,
                        modifiers,
                        composing,
                    ),
                );
            }
            assert_eq!(probe.borrow().sends.get(), 0);
            composition(&dom, receiver, "compositionstart");
            settle(&mut dom, &mut receivers);
            enter(&dom, receiver);
            assert_eq!(probe.borrow().sends.get(), 0);
            composition(&dom, receiver, "compositionend");
            settle(&mut dom, &mut receivers);
            enter(&dom, receiver);
            assert_eq!(probe.borrow().sends.get(), 1);
            assert_eq!(
                app.peek().chat.input,
                "/goal inspect fixture",
                "dispatch alone is not durable acceptance"
            );
            settle(&mut dom, &mut receivers);
            assert_eq!(receivers.receiver(a), receiver);
        }
    }

    #[test]
    fn aba_before_render_cannot_lend_a_new_epoch_to_old_input_or_keys() {
        let (mut dom, probe, mut receivers) = mount(crate::models::AppPlatform::Web);
        let mut app = probe.borrow().app.unwrap();
        let a = super::super::super::active_owner(&app.peek()).unwrap();
        let receiver = receivers.receiver(a);
        app.with_mut(|s| {
            state::activate(s, 7).unwrap();
            state::activate(s, 0).unwrap();
        });
        input(&dom, receiver, "stale ABA callback");
        enter(&dom, receiver);
        assert_eq!(app.peek().chat.input, "A: 雪 draft");
        assert_eq!(probe.borrow().sends.get(), 0);
        settle(&mut dom, &mut receivers);
        input(&dom, receiver, "fresh native input");
        assert_eq!(app.peek().chat.input, "fresh native input");
        settle(&mut dom, &mut receivers);
        assert_eq!(receivers.receiver(a), receiver);
    }

    #[cfg(not(feature = "server"))]
    #[test]
    fn native_local_echo_uses_the_existing_value_bridge_without_dom_replacements() {
        let (mut dom, probe, mut receivers) = mount(crate::models::AppPlatform::Desktop);
        let mut app = probe.borrow().app.unwrap();
        let a = super::super::super::active_owner(&app.peek()).unwrap();
        let receiver = receivers.receiver(a);
        for value in ["N", "Native", "Native 雪", "Native 雪\nsecond line"] {
            input(&dom, receiver, value);
            for _ in 0..16 {
                let edits = dom.render_immediate_to_vec();
                assert!(
                    !edits.edits.iter().any(|edit| matches!(edit,
                        Mutation::SetAttribute { name: "value", id, .. } if *id == receiver
                    )),
                    "a local input echo became an external native value write"
                );
                receivers.observe(edits);
            }
            assert_eq!(app.peek().chat.input, value);
        }
        app.write().chat.loading_chat = true;
        settle(&mut dom, &mut receivers);
        input(&dom, receiver, "local editing during transcript reload");
        assert_eq!(
            app.peek().chat.input,
            "local editing during transcript reload"
        );
        enter(&dom, receiver);
        assert_eq!(probe.borrow().sends.get(), 0);
        assert_eq!(receivers.receiver(a), receiver);
    }

    #[test]
    fn actual_file_input_captures_before_dialog_and_rejects_a_b_a_return() {
        let probe = Rc::new(RefCell::new(Probe::default()));
        let mut dom =
            VirtualDom::new_with_props(root, (crate::models::AppPlatform::Web, probe.clone()));
        let initial = dom.rebuild_to_vec();
        let trigger = initial
            .edits
            .iter()
            .find_map(|edit| match edit {
                Mutation::SetAttribute {
                    name: "id",
                    value: AttributeValue::Text(value),
                    id,
                    ..
                } if value == "desktop-add-files" => Some(*id),
                _ => None,
            })
            .unwrap();
        let mut receivers = Receivers::default();
        receivers.observe(initial);
        settle(&mut dom, &mut receivers);
        event(
            &dom,
            trigger,
            "click",
            dioxus::html::SerializedMouseData::default(),
        );
        let mut picker = None;
        for _ in 0..16 {
            let edits = dom.render_immediate_to_vec();
            for edit in &edits.edits {
                if let Mutation::SetAttribute {
                    name: "name",
                    value: AttributeValue::Text(value),
                    id,
                    ..
                } = edit
                {
                    if value.starts_with("kanto-attachment-picker-") {
                        picker = Some((*id, value.clone()));
                    }
                }
            }
            receivers.observe(edits);
        }
        let (file_receiver, return_name) =
            picker.expect("the real Upload files input must have a client return ticket");
        let mut app = probe.borrow().app.unwrap();
        let a = super::super::super::active_owner(&app.peek()).unwrap();
        let native = receivers.receiver(a);
        let before_dialog = app.peek().attachment_state.clone();
        let mut active = probe.borrow().active.unwrap();
        active.set(false);
        settle(&mut dom, &mut receivers);
        event(
            &dom,
            file_receiver,
            "click",
            dioxus::html::SerializedMouseData::default(),
        );
        assert!(
            app.peek().attachment_state == before_dialog,
            "an inactive focus branch cannot open a picker"
        );
        active.set(true);
        settle(&mut dom, &mut receivers);
        event(
            &dom,
            file_receiver,
            "click",
            dioxus::html::SerializedMouseData::default(),
        );
        assert!(
            app.peek().attachment_state != before_dialog,
            "the actual input click must create its acquisition ticket BEFORE a dialog return"
        );
        // The renderer's default picker follows the synchronous click. No OS
        // dialog/files/provider are invoked here; we deliver its tagged cancel.
        let edit = app.peek().chat.draft_activity.edit.clone();
        app.with_mut(|s| {
            state::activate(s, 7).unwrap();
            state::activate(s, 0).unwrap();
            s.projects.selected_id = None;
            s.chat.attachment_error = Some("keep newer acquisition error".into());
        });
        let before_stale_click = app.peek().attachment_state.clone();
        event(
            &dom,
            file_receiver,
            "click",
            dioxus::html::SerializedMouseData::default(),
        );
        assert!(
            app.peek().attachment_state == before_stale_click,
            "a queued old click cannot recapture today's owner before rerender"
        );
        event(
            &dom,
            file_receiver,
            "change",
            SerializedFormData::new(
                String::new(),
                vec![SerializedFormObject {
                    key: "kanto-attachment-return-ticket".into(),
                    text: Some(return_name),
                    file: None,
                }],
            ),
        );
        assert_eq!(app.peek().chat.input, "A: 雪 draft");
        assert_eq!(app.peek().chat.draft_activity.edit, edit);
        assert!(app.peek().chat.attachments.is_empty());
        assert_eq!(app.peek().chat.attachment_uploads, 0);
        assert_eq!(
            app.peek().chat.attachment_error.as_deref(),
            Some("keep newer acquisition error")
        );
        settle(&mut dom, &mut receivers);
        assert_eq!(receivers.receiver(a), native);
    }

    #[test]
    fn compact_plus_uses_real_nested_drawer_and_keeps_editor_inert_without_replacement() {
        let (mut dom, probe, mut receivers) = mount(crate::models::AppPlatform::Web);
        let mut viewport = probe.borrow().viewport.unwrap();
        viewport.set((390.0, 844.0));
        let mut trigger = None;
        for _ in 0..16 {
            let edits = dom.render_immediate_to_vec();
            for edit in &edits.edits {
                if let Mutation::SetAttribute {
                    name: "id",
                    value: AttributeValue::Text(value),
                    id,
                    ..
                } = edit
                {
                    if value == "mobile-composer-trigger" {
                        trigger = Some(*id);
                    }
                }
            }
            receivers.observe(edits);
        }
        let mut app = probe.borrow().app.unwrap();
        let owner = super::super::super::active_owner(&app.peek()).unwrap();
        let receiver = receivers.receiver(owner);
        event(
            &dom,
            trigger.unwrap(),
            "click",
            dioxus::html::SerializedMouseData::default(),
        );
        settle(&mut dom, &mut receivers);
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Advanced model settings") && html.contains("Message options"));
        assert_eq!(html.matches("id=\"mobile-composer-drawer\"").count(), 1);
        assert!(
            html.find("id=\"mobile-composer-drawer\"").unwrap() > html.rfind("</main>").unwrap(),
            "production phone sheet must be outside Main/workspace overflow and container"
        );
        assert!(
            html.contains("data-composer-open=\"true\""),
            "the original foreground phone gesture owner must present the sheet"
        );
        assert!(textarea_tag(&dom, owner).contains("tabindex=\"-1\""));
        input(&dom, receiver, "drawer background edit");
        enter(&dom, receiver);
        assert_eq!(app.peek().chat.input, "A: 雪 draft");
        assert_eq!(receivers.receiver(owner), receiver);
        // Exercise the real one-shot shortcut request and nested Back contract.
        app.write().runtime.picker =
            Some(crate::features::provider_catalog::state::RuntimePickerView::Project);
        settle(&mut dom, &mut receivers);
        assert!(dioxus::ssr::render(&dom).contains("Back to composer actions"));
        let back = probe.borrow().back.unwrap();
        assert!(crate::features::back::press(&back));
        settle(&mut dom, &mut receivers);
        assert!(crate::features::back::press(&back));
        settle(&mut dom, &mut receivers);
        assert!(!crate::features::back::press(&back));
        input(&dom, receiver, "returned native draft");
        assert_eq!(app.peek().chat.input, "returned native draft");
        assert_eq!(receivers.receiver(owner), receiver);
    }
}
