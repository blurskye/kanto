use super::*;
use dioxus::html::{
    geometry::{PixelsRect, PixelsSize},
    MountedData, MountedResult, RenderedElementBacking, SerializedFocusData,
    SerializedKeyboardData,
};
use std::{future::Future, pin::Pin};

#[derive(Clone, Default)]
struct Harness(Rc<RefCell<Fixture>>);
#[derive(Default)]
struct Fixture {
    focus: Option<Focus>,
    root: Option<ScopeId>,
    show: Option<Signal<bool>>,
    dialog: Option<Signal<bool>>,
    nested: Option<Signal<bool>>,
    probes: BTreeMap<String, (Control, ScopeId)>,
    calls: Vec<Id>,
}
struct Mounted {
    id: Id,
    state: std::rc::Weak<RefCell<State>>,
    harness: std::rc::Weak<RefCell<Fixture>>,
    visible: bool,
}
impl RenderedElementBacking for Mounted {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn get_client_rect(&self) -> Pin<Box<dyn Future<Output = MountedResult<PixelsRect>>>> {
        let height = if self.visible { 20.0 } else { 0.0 };
        Box::pin(async move { Ok(PixelsRect::from_size(PixelsSize::new(100.0, height))) })
    }
    fn set_focus(&self, enabled: bool) -> Pin<Box<dyn Future<Output = MountedResult<()>>>> {
        let id = self.id;
        let state = self.state.clone();
        let harness = self.harness.clone();
        Box::pin(async move {
            if enabled {
                if let Some(h) = harness.upgrade() {
                    h.borrow_mut().calls.push(id);
                }
                if let Some(s) = state.upgrade() {
                    let mut s = s.borrow_mut();
                    s.active = Some(id);
                    s.generation += 1;
                    s.pending = None;
                }
            }
            Ok(())
        })
    }
}
fn focus(control: &Control) {
    control.focused(Event::new(
        Rc::new(FocusData::new(SerializedFocusData::default())),
        false,
    ));
}
#[component]
fn Probe(
    name: String,
    #[props(default = "button".into())] tag: String,
    #[props(default)] modal: bool,
    #[props(default)] disabled: bool,
    #[props(default)] hidden: bool,
    #[props(default)] autofocus: bool,
    #[props(default)] editable: bool,
    children: Element,
) -> Element {
    let harness = use_context::<Harness>();
    let attrs = vec![
        Attribute::new("autofocus", autofocus, None, false),
        Attribute::new("contenteditable", editable, None, false),
        Attribute::new("id", name.clone(), None, false),
        Attribute::new("disabled", disabled, None, false),
        Attribute::new("role", if modal { "dialog" } else { "" }, None, false),
        Attribute::new(
            "aria-modal",
            if modal { "true" } else { "false" },
            None,
            false,
        ),
    ];
    let control = use_control(&attrs, &tag);
    harness.0.borrow_mut().probes.insert(
        name.clone(),
        (control.clone(), dioxus::core::current_scope_id()),
    );
    let mounted = use_hook(|| {
        Event::new(
            Rc::new(MountedData::new(Mounted {
                id: control.id,
                state: Rc::downgrade(&control.focus.0),
                harness: Rc::downgrade(&harness.0),
                visible: !hidden,
            })),
            false,
        )
    });
    use_effect(move || control.mount(mounted.clone()));
    rsx! { {children} }
}
fn root(harness: Harness) -> Element {
    use_context_provider(|| harness.clone());
    let focus = provide();
    let show = use_signal(|| false);
    let dialog = use_signal(|| false);
    let nested = use_signal(|| false);
    use_hook(|| {
        let mut h = harness.0.borrow_mut();
        h.focus = Some(focus);
        h.root = Some(dioxus::core::current_scope_id());
        h.show = Some(show);
        h.dialog = Some(dialog);
        h.nested = Some(nested);
    });
    rsx! {
        Probe { name: "kanto-focus-root", tag: "div" }
        Probe { name: "outside" }
        Probe { name: "rich", tag: "div", editable: true, Probe { name: "rich-child" } }
        if show() { Probe { name: "late", tag: "textarea" } }
        if dialog() {
            Probe { name: "dialog", tag: "section", modal: true,
                Probe { name: "first", tag: "input", autofocus: true }
                Probe { name: "disabled", disabled: true }
                Probe { name: "hidden", hidden: true }
                Probe { name: "last" }
                if nested() { Probe { name: "nested", tag: "section", modal: true, Probe { name: "inner" } } }
            }
        }
    }
}
fn settle(dom: &mut VirtualDom) {
    for _ in 0..16 {
        dom.render_immediate_to_vec();
    }
}
fn mount() -> (VirtualDom, Harness) {
    let h = Harness::default();
    let mut dom = VirtualDom::new_with_props(root, h.clone());
    dom.rebuild_in_place();
    settle(&mut dom);
    (dom, h)
}
fn probe(h: &Harness, name: &str) -> Control {
    h.0.borrow().probes[name].0.clone()
}
fn command(dom: &VirtualDom, h: &Harness, action: impl FnOnce(Focus)) {
    let (root, focus) = {
        let s = h.0.borrow();
        (s.root.unwrap(), s.focus.clone().unwrap())
    };
    dom.in_scope(root, || action(focus));
}
fn tab() -> KeyboardEvent {
    Event::new(
        Rc::new(KeyboardData::new(SerializedKeyboardData::new(
            Key::Tab,
            Code::Tab,
            Location::Standard,
            false,
            Modifiers::empty(),
            false,
        ))),
        true,
    )
}

#[test]
fn pending_mount_and_newer_intent_are_not_timers() {
    let (mut dom, h) = mount();
    command(&dom, &h, |f| f.request("late"));
    settle(&mut dom);
    assert!(h.0.borrow().calls.is_empty());
    h.0.borrow().show.unwrap().set(true);
    settle(&mut dom);
    assert_eq!(h.0.borrow().calls.last(), Some(&probe(&h, "late").id));
    command(&dom, &h, |f| {
        f.request("late");
        f.request("outside");
    });
    settle(&mut dom);
    assert_eq!(h.0.borrow().calls.last(), Some(&probe(&h, "outside").id));
}
#[test]
fn explicit_return_survives_dismissing_its_source_panel() {
    let (mut dom, h) = mount();
    h.0.borrow().show.unwrap().set(true);
    settle(&mut dom);
    let scope = h.0.borrow().probes["late"].1;
    let f = h.0.borrow().focus.clone().unwrap();
    dom.in_scope(scope, || f.request("outside"));
    h.0.borrow().show.unwrap().set(false);
    settle(&mut dom);
    assert!(dom.get_scope(scope).is_none());
    assert_eq!(h.0.borrow().calls.last(), Some(&probe(&h, "outside").id));
}
#[test]
fn disposed_return_target_is_not_reinterpreted_by_name() {
    let (mut dom, h) = mount();
    h.0.borrow().show.unwrap().set(true);
    settle(&mut dom);
    focus(&probe(&h, "late"));
    command(&dom, &h, |f| f.remember());
    let old = probe(&h, "late").id;
    h.0.borrow().show.unwrap().set(false);
    settle(&mut dom);
    h.0.borrow().show.unwrap().set(true);
    settle(&mut dom);
    assert_ne!(old, probe(&h, "late").id);
    command(&dom, &h, |f| f.restore());
    settle(&mut dom);
    assert!(h.0.borrow().calls.is_empty());
}
#[test]
fn nested_modal_isolation_is_window_local_and_unwinds() {
    let (mut dom, h) = mount();
    let (_other, b) = mount();
    h.0.borrow().dialog.unwrap().set(true);
    settle(&mut dom);
    assert!(probe(&h, "outside").blocked);
    assert!(!probe(&h, "first").blocked);
    assert!(!probe(&b, "outside").blocked);
    h.0.borrow().nested.unwrap().set(true);
    settle(&mut dom);
    assert!(probe(&h, "first").blocked);
    assert!(!probe(&h, "inner").blocked);
    h.0.borrow().nested.unwrap().set(false);
    settle(&mut dom);
    assert!(!probe(&h, "first").blocked);
    h.0.borrow().dialog.unwrap().set(false);
    settle(&mut dom);
    assert!(!probe(&h, "outside").blocked);
}
#[test]
fn tab_skips_disabled_hidden_and_wraps_without_editing_values() {
    let (mut dom, h) = mount();
    h.0.borrow().dialog.unwrap().set(true);
    settle(&mut dom);
    let first = probe(&h, "first");
    focus(&first);
    assert!(first.focus.editable());
    command(&dom, &h, |_| first.key(&tab()));
    settle(&mut dom);
    assert_eq!(h.0.borrow().calls.last(), Some(&probe(&h, "last").id));
    let last = probe(&h, "last");
    assert!(!last.focus.editable());
    command(&dom, &h, |_| last.key(&tab()));
    settle(&mut dom);
    assert_eq!(h.0.borrow().calls.last(), Some(&first.id));
}
#[test]
fn newer_user_focus_cancels_queued_tab_and_return_focus_works() {
    let (mut dom, h) = mount();
    h.0.borrow().dialog.unwrap().set(true);
    settle(&mut dom);
    let first = probe(&h, "first");
    let last = probe(&h, "last");
    focus(&first);
    command(&dom, &h, |f| {
        f.remember();
        first.key(&tab());
        focus(&last);
    });
    let count = h.0.borrow().calls.len();
    settle(&mut dom);
    assert_eq!(h.0.borrow().calls.len(), count);
    command(&dom, &h, |f| f.restore());
    settle(&mut dom);
    assert_eq!(h.0.borrow().calls.last(), Some(&first.id));
}

#[test]
fn modal_autofocus_and_outside_focus_redirect_preserve_opener() {
    let (mut dom, h) = mount();
    focus(&probe(&h, "outside"));
    h.0.borrow().dialog.unwrap().set(true);
    settle(&mut dom);
    let first = probe(&h, "first");
    assert_eq!(h.0.borrow().calls.last(), Some(&first.id));
    command(&dom, &h, |_| focus(&probe(&h, "kanto-focus-root")));
    settle(&mut dom);
    assert_eq!(h.0.borrow().calls.last(), Some(&first.id));
    h.0.borrow().dialog.unwrap().set(false);
    settle(&mut dom);
    assert_eq!(h.0.borrow().calls.last(), Some(&probe(&h, "outside").id));
}

#[test]
fn composing_tab_is_left_to_the_native_editor() {
    let (mut dom, h) = mount();
    h.0.borrow().dialog.unwrap().set(true);
    settle(&mut dom);
    let first = probe(&h, "first");
    focus(&first);
    let event = Event::new(
        Rc::new(KeyboardData::new(SerializedKeyboardData::new(
            Key::Tab,
            Code::Tab,
            Location::Standard,
            false,
            Modifiers::empty(),
            true,
        ))),
        true,
    );
    let before = h.0.borrow().calls.len();
    command(&dom, &h, |_| first.key(&event));
    settle(&mut dom);
    assert!(event.default_action_enabled());
    assert_eq!(h.0.borrow().calls.len(), before);
}

#[test]
fn webkit_unidentified_shift_tab_uses_the_physical_tab_code() {
    let (mut dom, h) = mount();
    h.0.borrow().dialog.unwrap().set(true);
    settle(&mut dom);
    let first = probe(&h, "first");
    focus(&first);
    let event = Event::new(
        Rc::new(KeyboardData::new(SerializedKeyboardData::new(
            Key::Unidentified,
            Code::Tab,
            Location::Standard,
            false,
            Modifiers::SHIFT,
            false,
        ))),
        true,
    );
    command(&dom, &h, |_| first.key(&event));
    settle(&mut dom);
    assert!(!event.default_action_enabled());
    assert_eq!(h.0.borrow().calls.last(), Some(&probe(&h, "last").id));
}

#[test]
fn editable_ancestry_filters_shortcuts_for_nested_focus_targets() {
    let (_dom, h) = mount();
    let child = probe(&h, "rich-child");
    focus(&child);
    assert!(child.focus.editable());
    let outside = probe(&h, "outside");
    focus(&outside);
    assert!(!outside.focus.editable());
}
