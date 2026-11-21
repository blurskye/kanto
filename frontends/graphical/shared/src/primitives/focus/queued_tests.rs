//! Delayed native events through the real shared controls, not a reducer-only gate.
use super::*;
use crate::primitives::controls::{Div, Textarea};
use dioxus::core::{AttributeValue, ElementId, Mutation};
use dioxus::html::{PlatformEventData, SerializedCompositionData, SerializedFocusData};
use std::any::Any;

#[derive(Default)]
struct Probe {
    focus: Option<Focus>,
    a_active: Option<Signal<bool>>,
}
fn root(probe: Rc<RefCell<Probe>>) -> Element {
    let focus = provide();
    let a_active = use_signal(|| true);
    use_hook(|| {
        let mut probe = probe.borrow_mut();
        probe.focus = Some(focus);
        probe.a_active = Some(a_active);
    });
    rsx! {
        Div { hidden: !a_active(), inert: (!a_active()).then_some(""), aria_hidden: (!a_active()).to_string(),
            Textarea { id: "queued-editor-a", value: "private A 雪" }
        }
        Textarea { id: "queued-editor-b", value: "private B" }
    }
}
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
#[test]
fn queued_inactive_native_focus_and_composition_do_not_cancel_b_focus_request() {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut dom = VirtualDom::new_with_props(root, probe.clone());
    let initial = dom.rebuild_to_vec();
    let id = |name: &str| {
        initial
            .edits
            .iter()
            .find_map(|mutation| match mutation {
                Mutation::SetAttribute {
                    name: "id",
                    value: AttributeValue::Text(value),
                    id,
                    ..
                } if value == name => Some(*id),
                _ => None,
            })
            .unwrap()
    };
    let a = id("queued-editor-a");
    let b = id("queued-editor-b");
    for _ in 0..16 {
        dom.render_immediate_to_vec();
    }
    event(&dom, a, "focus", SerializedFocusData::default());
    let focus = probe.borrow().focus.clone().unwrap();
    let old = focus.0.borrow().active.unwrap();
    probe.borrow().a_active.unwrap().set(false);
    for _ in 0..16 {
        dom.render_immediate_to_vec();
    }
    event(&dom, b, "focus", SerializedFocusData::default());
    let active_b = focus.0.borrow().active.unwrap();
    assert_ne!(old, active_b);
    dom.in_scope(ScopeId::APP, || focus.request("queued-editor-b"));
    let generation = focus.0.borrow().generation;
    event(&dom, a, "focus", SerializedFocusData::default());
    event(
        &dom,
        a,
        "compositionstart",
        serde_json::from_value::<SerializedCompositionData>(serde_json::json!({"data":"雪"}))
            .unwrap(),
    );
    {
        let state = focus.0.borrow();
        assert_eq!(state.active, Some(active_b));
        assert_eq!(
            state.generation, generation,
            "old native callbacks cannot steal B's generation"
        );
        assert!(state.pending.as_ref().is_some_and(
            |pending| matches!(&pending.target, Target::Name(name) if name == "queued-editor-b")
        ));
    }
    event(
        &dom,
        b,
        "compositionstart",
        serde_json::from_value::<SerializedCompositionData>(serde_json::json!({"data":"B"}))
            .unwrap(),
    );
    assert!(
        focus.0.borrow().pending.is_none(),
        "the real active receiver still invalidates pending focus for IME"
    );
    assert_eq!(focus.0.borrow().generation, generation + 1);
}
