use super::*;
use futures_channel::oneshot;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Default)]
struct Harness(Rc<RefCell<Option<(Shortcuts, Signal<bool>, ScopeId)>>>);
fn fixture(harness: Harness) -> Element {
    let mut shortcuts = state();
    let show = use_signal(|| true);
    use_hook(|| {
        shortcuts.ready.set(true);
        *harness.0.borrow_mut() = Some((shortcuts, show, current_scope_id()));
    });
    if show() {
        rsx! { Panel {} }
    } else {
        rsx! {}
    }
}
#[component]
fn Panel() -> Element {
    let app = use_signal(crate::models::AppState::default);
    rsx! { ShortcutSettingsPanel { app } }
}
fn mount() -> (VirtualDom, Harness) {
    let harness = Harness::default();
    let mut dom = VirtualDom::new_with_props(fixture, harness.clone());
    dom.rebuild_in_place();
    (dom, harness)
}
fn custom(shortcuts: Shortcuts) -> Bindings {
    shortcuts
        .value
        .peek()
        .changed(
            ShortcutAction::NewChat,
            Some(0),
            Some(Chord {
                key: "j".into(),
                control: true,
                meta: false,
                alt: true,
                shift: false,
            }),
            ShortcutPlatform::WindowsLinux,
        )
        .unwrap()
}
#[test]
fn settings_render_descriptions_edit_remove_add_and_reset_without_fake_actions() {
    let (dom, _) = mount();
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("shortcut-search"));
    assert!(html.contains("Start a new conversation"));
    assert!(html.contains("Edit Ctrl+Shift+O for New chat"));
    assert!(html.contains("Remove Ctrl+Shift+O for New chat"));
    assert!(html.contains("Add another shortcut for New chat"));
    assert!(html.contains("Restore default shortcuts"));
    assert!(!html.contains("Edit Esc"));
    assert!(!html.contains("Archive chat"));
    assert!(!html.contains("New Temporary Chat"));
}
#[test]
fn saved_map_survives_settings_disposal_and_failed_writes_keep_previous_bindings() {
    let (mut dom, harness) = mount();
    let (shortcuts, mut show, owner) = harness.0.borrow().unwrap();
    use kanto_client::shortcut_bindings::{Resolution, ShortcutSequence};
    use kanto_frontend_shared::commands::shortcuts::{EffectiveBinding, ShortcutContext};
    let platform = ShortcutPlatform::WindowsLinux;
    let chord = Chord {
        key: "j".into(),
        control: true,
        meta: false,
        alt: true,
        shift: false,
    };
    let candidate = Bindings::default()
        .changed(
            ShortcutAction::Leader,
            Some(0),
            Some(chord.clone()),
            platform,
        )
        .unwrap();
    let next = candidate.clone();
    let feedback = dom.in_scope(owner, || Signal::new(None));
    let (complete, pending) = oneshot::channel();
    dom.in_scope(owner, || {
        assert!(shortcuts.persist(
            next.clone(),
            ShortcutPlatform::WindowsLinux,
            feedback,
            async move { pending.await.unwrap() }
        ))
    });
    dom.render_immediate_to_vec();
    assert_eq!(*shortcuts.value.peek(), Bindings::default());
    assert!(*shortcuts.saving.peek());
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("Edit Leader key") && html.contains("disabled"));
    dom.in_scope(owner, || {
        assert!(!shortcuts.persist(
            Bindings::default(),
            ShortcutPlatform::WindowsLinux,
            feedback,
            async { panic!("overlapping save") }
        ))
    });
    show.set(false);
    dom.render_immediate_to_vec();
    complete.send(Ok(())).unwrap();
    dom.render_immediate_to_vec();
    assert_eq!(*shortcuts.value.peek(), next);
    dom.in_scope(owner, || {
        shortcuts.persist(
            Bindings::default(),
            ShortcutPlatform::WindowsLinux,
            feedback,
            async { Err("Storage denied".into()) },
        );
    });
    dom.render_immediate_to_vec();
    assert_eq!(*shortcuts.value.peek(), next);
    // Storage wording is intentionally not forwarded to the dialog.
    assert_eq!(feedback.peek().as_deref(), Some(SAVE_ERROR));
    assert_eq!(
        candidate.chords(ShortcutAction::Leader, ShortcutPlatform::WindowsLinux)[0].key,
        "j"
    );
    let mut sequence = ShortcutSequence::default();
    let map = shortcuts.value.peek();
    let context = ShortcutContext {
        editable: true,
        ..Default::default()
    };
    let resolve = |sequence: &mut ShortcutSequence, event| {
        sequence.resolve(&map, platform, context, 1, event, |_| true)
    };
    let defaults = Bindings::default().chords(ShortcutAction::Leader, platform);
    assert_eq!(
        resolve(&mut sequence, defaults[0].effective()),
        Resolution::Pass
    );
    assert_eq!(
        resolve(&mut sequence, chord.effective()),
        Resolution::LeaderPending
    );
    assert_eq!(
        resolve(
            &mut sequence,
            EffectiveBinding {
                key: ":",
                control: false,
                meta: false,
                alt: false,
                shift: true
            }
        ),
        Resolution::Action(ShortcutAction::CommandPalette)
    );
}
#[test]
fn unreadable_keymap_keeps_effective_bindings_and_blocks_writes_quietly() {
    let (mut dom, harness) = mount();
    let (mut shortcuts, _, owner) = harness.0.borrow().unwrap();
    let previous = custom(shortcuts);
    shortcuts.value.set(previous.clone());
    shortcuts.ready.set(false);
    shortcuts.accept_read(Err("Storage denied".into()));
    assert_eq!(*shortcuts.value.peek(), previous);
    assert!(!*shortcuts.ready.peek());
    dom.in_scope(owner, || {
        assert!(!shortcuts.persist(
            Bindings::default(),
            ShortcutPlatform::WindowsLinux,
            Signal::new(None),
            async { panic!("unread keymap must not be overwritten") }
        ));
    });
    dom.render_immediate_to_vec();
    assert!(!dioxus::ssr::render(&dom).contains("role=\"alert\""));
}

#[test]
fn application_disposal_cancels_publication_not_another_windows_state() {
    let (mut first, a) = mount();
    let (second, b) = mount();
    let (shortcuts, _, owner) = a.0.borrow().unwrap();
    let (complete, pending) = oneshot::channel();
    first.in_scope(owner, || {
        shortcuts.persist(
            custom(shortcuts),
            ShortcutPlatform::WindowsLinux,
            Signal::new(None),
            async move { pending.await.unwrap() },
        );
    });
    first.render_immediate_to_vec();
    drop(first);
    assert!(complete.send(Ok(())).is_err());
    assert_eq!(*b.0.borrow().unwrap().0.value.peek(), Bindings::default());
    drop(second);
}

#[cfg(feature = "webview")]
#[test]
fn actual_listener_uses_saved_bindings_and_pauses_during_recording() {
    use crate::primitives::focus::{self, Focus};
    use dioxus::html::SerializedKeyboardData;
    #[derive(Clone, Default)]
    struct ListenerHarness {
        state: Rc<RefCell<Option<(Shortcuts, Focus, ScopeId)>>>,
        actions: Rc<RefCell<Vec<ShortcutAction>>>,
    }
    fn root(harness: ListenerHarness) -> Element {
        let mut shortcuts = state();
        let focus = focus::provide();
        let app = use_signal(crate::models::AppState::default);
        use_hook(|| {
            shortcuts.value.set(custom(shortcuts));
            *harness.state.borrow_mut() = Some((shortcuts, focus, current_scope_id()));
        });
        rsx! { crate::components::shared::command_picker::ShortcutListener { app, on_action: move |action| harness.actions.borrow_mut().push(action) } }
    }
    let harness = ListenerHarness::default();
    let mut dom = VirtualDom::new_with_props(root, harness.clone());
    dom.rebuild_in_place();
    let (mut shortcuts, focus, owner) = harness.state.borrow().clone().unwrap();
    let event = || {
        Event::new(
            Rc::new(KeyboardData::new(SerializedKeyboardData::new(
                Key::Character("j".into()),
                Code::KeyJ,
                Location::Standard,
                false,
                Modifiers::CONTROL | Modifiers::ALT,
                false,
            ))),
            true,
        )
    };
    dom.in_scope(owner, || focus.dispatch(event()));
    assert_eq!(*harness.actions.borrow(), [ShortcutAction::NewChat]);
    shortcuts.recording.set(true);
    dom.in_scope(owner, || focus.dispatch(event()));
    assert_eq!(harness.actions.borrow().len(), 1);
    shortcuts.recording.set(false);
    dom.in_scope(owner, || focus.dispatch(event()));
    assert_eq!(harness.actions.borrow().len(), 2);
}
