//! Save-flow ownership tests. Controlled completion is a unit seam, not OS
//! persistence acceptance; storage tests and native/AgentFox runs cover that.
use super::*;
use crate::primitives::controls::Button;
use std::{cell::RefCell, rc::Rc};
use tokio::sync::oneshot;

#[derive(Default)]
struct Control {
    appearance: Option<Appearance>,
    feedback: Option<SaveFeedback>,
    show: Option<Signal<bool>>,
    child: Option<ScopeId>,
}

fn root(control: Rc<RefCell<Control>>) -> Element {
    let appearance = use_appearance_state(crate::platform::appearance::boot::initial());
    let feedback = use_signal(|| None);
    let show = use_signal(|| true);
    use_hook(|| {
        let mut control = control.borrow_mut();
        control.appearance = Some(appearance);
        control.feedback = Some(feedback);
        control.show = Some(show);
    });
    rsx! {
        if show() {
            Panel { on_scope: move |id| control.borrow_mut().child = Some(id) }
        }
    }
}

#[component]
fn Panel(on_scope: EventHandler<ScopeId>) -> Element {
    use_hook(|| on_scope.call(current_scope_id()));
    rsx! { Button { "Transient settings panel" } }
}

fn mount() -> (dioxus::core::VirtualDom, Rc<RefCell<Control>>) {
    let control = Rc::new(RefCell::new(Control::default()));
    let mut dom = dioxus::core::VirtualDom::new_with_props(root, control.clone());
    dom.rebuild_in_place();
    let mut appearance = control.borrow().appearance.unwrap();
    appearance.ready.set(true);
    (dom, control)
}

#[test]
fn pending_save_survives_panel_disposal_but_not_application_disposal() {
    let (mut dom, control) = mount();
    let appearance = control.borrow().appearance.unwrap();
    let feedback = control.borrow().feedback.unwrap();
    let child = control.borrow().child.unwrap();
    let mut show = control.borrow().show.unwrap();
    let next = DeviceAppearance {
        theme: Theme::Dark,
        ..Default::default()
    };
    let (complete, pending) = oneshot::channel();
    dom.in_scope(child, || {
        appearance.persist(next, feedback, Setting::Scheme, async move {
            pending.await.unwrap()
        })
    });
    dom.render_immediate_to_vec();
    assert!(*appearance.saving.peek());
    assert_eq!(*appearance.value.peek(), DeviceAppearance::default());
    show.set(false);
    dom.render_immediate_to_vec();
    assert!(dom.get_scope(child).is_none(), "panel really unmounted");
    complete
        .send(Ok(()))
        .expect("save must belong to the feature, not the panel");
    dom.render_immediate_to_vec();
    assert_eq!(*appearance.value.peek(), next);
    assert!(feedback.peek().is_none());
    assert!(!*appearance.saving.peek());

    let (complete, pending) = oneshot::channel();
    dom.in_scope(appearance.owner, || {
        appearance.persist(
            DeviceAppearance::default(),
            feedback,
            Setting::Scheme,
            async move { pending.await.unwrap() },
        )
    });
    dom.render_immediate_to_vec();
    drop(dom);
    assert!(
        complete.send(Ok(())).is_err(),
        "root disposal cancels the scoped continuation"
    );
}

#[test]
fn invalid_overlapping_and_failed_writes_cannot_replace_the_accepted_value() {
    let (mut dom, control) = mount();
    let appearance = control.borrow().appearance.unwrap();
    let feedback = control.borrow().feedback.unwrap();
    let child = control.borrow().child.unwrap();
    let next = DeviceAppearance {
        motion: Motion::On,
        ..Default::default()
    };
    dom.in_scope(child, || {
        appearance.persist(
            DeviceAppearance { scale: 99, ..next },
            feedback,
            Setting::Size,
            async { panic!("invalid preferences reached storage") },
        )
    });
    assert!(*feedback.peek() == Some(Setting::Size));
    assert!(!*appearance.saving.peek());
    let (complete, pending) = oneshot::channel();
    dom.in_scope(child, || {
        appearance.persist(next, feedback, Setting::Scheme, async move {
            pending.await.unwrap()
        });
        appearance.persist(
            DeviceAppearance::default(),
            feedback,
            Setting::Scheme,
            async { panic!("overlapping write dispatched") },
        );
    });
    dom.render_immediate_to_vec();
    complete.send(Err(())).unwrap();
    dom.render_immediate_to_vec();
    assert_eq!(*appearance.value.peek(), DeviceAppearance::default());
    assert!(*feedback.peek() == Some(Setting::Scheme));
    assert!(!*appearance.saving.peek());
    dom.in_scope(child, || {
        appearance.persist(next, feedback, Setting::Scheme, async { Ok(()) })
    });
    dom.render_immediate_to_vec();
    assert_eq!(*appearance.value.peek(), next);
    assert!(feedback.peek().is_none());
    assert!(!*appearance.saving.peek());
}

#[test]
fn two_application_roots_do_not_share_pending_saves_or_disposal() {
    let (mut first, first_control) = mount();
    let (mut second, second_control) = mount();
    let a = first_control.borrow().appearance.unwrap();
    let b = second_control.borrow().appearance.unwrap();
    let (finish_a, pending_a) = oneshot::channel();
    let (finish_b, pending_b) = oneshot::channel();
    let next = DeviceAppearance {
        theme: Theme::Light,
        ..Default::default()
    };
    first.in_scope(a.owner, || {
        a.persist(
            next,
            first_control.borrow().feedback.unwrap(),
            Setting::Scheme,
            async move { pending_a.await.unwrap() },
        )
    });
    second.in_scope(b.owner, || {
        b.persist(
            next,
            second_control.borrow().feedback.unwrap(),
            Setting::Scheme,
            async move { pending_b.await.unwrap() },
        )
    });
    first.render_immediate_to_vec();
    second.render_immediate_to_vec();
    drop(first);
    assert!(finish_a.send(Ok(())).is_err());
    assert!(*b.saving.peek());
    finish_b.send(Ok(())).unwrap();
    second.render_immediate_to_vec();
    assert_eq!(*b.value.peek(), next);
    assert!(!*b.saving.peek());
}

#[test]
fn unreadable_preferences_keep_the_boot_theme_without_save_feedback() {
    let (_dom, control) = mount();
    let mut appearance = control.borrow().appearance.unwrap();
    appearance.ready.set(false);
    appearance.value.set(DeviceAppearance {
        theme: Theme::Light,
        ..Default::default()
    });
    appearance.accept_read(DeviceAppearance::parse("{").map(Some));
    assert_eq!(appearance.value.peek().theme, Theme::Light);
    assert!(
        !*appearance.ready.peek(),
        "do not overwrite an unreadable record"
    );
    assert!(control.borrow().feedback.unwrap().peek().is_none());
}
