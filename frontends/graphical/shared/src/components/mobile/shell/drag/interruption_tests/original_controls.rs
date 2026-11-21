//! Real original DrawerMotion/NavigationDrawer/TopBar/control listeners in VDOM.
//! Renderer mocks supply mounted handles only, never auth/effect authority.
//! Native hit-testing and Enter's default activation are NOT simulated passes.
use super::*;
use crate::{
    components::mobile::{shell::MobileTopBar, sidebar::MobileNavigationDrawer},
    features::back::{self, Back},
    models::AppState,
    primitives::{
        controls::{Button, Div, Main, Textarea},
        focus::{self, Control},
    },
};
use dioxus::core::{AttributeValue, ElementId, Mutation, Mutations};
use dioxus::html::{
    HtmlEventConverter, MountedData, MountedResult, PlatformEventData, RenderedElementBacking,
    SerializedFocusData, SerializedHtmlEventConverter, SerializedKeyboardData, SerializedMouseData,
    SerializedPointerData,
};
use std::{any::Any, collections::BTreeMap, future::Future, pin::Pin};

const DRAFT: &str = "日本語 e\u{301} ▎\r\nCR only\rEnd\n";
#[derive(Default)]
struct Probe {
    app: Option<Signal<AppState>>,
    covering: Option<Signal<bool>>,
    back: Option<Back>,
    control: Option<Control>,
    motion: Option<Rc<RefCell<Motion>>>,
    mounts: usize,
    changes: usize,
    focus_calls: Rc<RefCell<Vec<String>>>,
}
type Capture = Rc<RefCell<Probe>>;

#[component]
fn RetainedProbe() -> Element {
    let capture = use_context::<Capture>();
    let mut app = use_context::<Signal<AppState>>();
    let control = focus::use_control(&[], "div");
    let motion = use_context::<ClickGate>().0;
    use_hook(move || {
        let mut probe = capture.borrow_mut();
        probe.mounts += 1;
        probe.control = Some(control);
        probe.motion = Some(motion);
    });
    rsx! { Textarea { id: "interruption-editor", value: app.read().chat.input.clone(),
        oninput: move |event: FormEvent| app.write().chat.input = event.value(),
    } }
}

#[component]
fn Cover(mut shown: Signal<bool>) -> Element {
    back::use_back_handler(move || {
        shown.set(false);
        true
    });
    rsx! { Div { id: "covering-dialog", role: "dialog", aria_modal: "true", Button { "Close covering dialog" } } }
}

fn root(capture: Capture) -> Element {
    use_context_provider(|| capture.clone());
    focus::provide();
    let back = back::provide();
    let mut app = use_signal(|| {
        let mut state = AppState::default();
        state.chat.input = DRAFT.into();
        state
    });
    use_context_provider(|| app);
    // No authenticated client, provider, principal or grants in this UI fixture.
    let width = use_signal(|| 304.2);
    let covering = use_signal(|| false);
    use_hook(|| {
        let mut probe = capture.borrow_mut();
        probe.app = Some(app);
        probe.covering = Some(covering);
        probe.back = Some(back);
    });
    back::use_back_handler(move || {
        if !app.peek().ui.sidebar_open {
            return false;
        }
        app.write().ui.sidebar_open = false;
        true
    });
    let open = app.read().ui.sidebar_open;
    let changes = capture.clone();
    rsx! {
        Div { id: "kanto-focus-root", tabindex: "-1",
            DrawerMotion { open, width: width(), blocked: covering(), reduced: false,
                on_change: move |open| {
                    changes.borrow_mut().changes += 1;
                    app.write().ui.sidebar_open = open;
                },
                MobileNavigationDrawer { app, open, width,
                    projects: vec![], selected_chat: 0,
                    on_new_chat: |_| {}, on_load_chat: |_| {}, on_open_modal: |_| {},
                    on_close: move |_| app.write().ui.sidebar_open = false,
                }
                Main { id: "original-pane", class: "mobile-main-pane",
                    MobileTopBar { app, on_new_chat: |_| {}, on_toggle_sidebar: move |_| {
                        let open = app.peek().ui.sidebar_open;
                        app.write().ui.sidebar_open = !open;
                        focus::request("mobile-navigation-drawer");
                    } }
                    RetainedProbe {}
                }
            }
            if covering() { Cover { shown: covering } }
        }
    }
}

#[derive(Default)]
struct Receivers {
    ids: BTreeMap<String, ElementId>,
    labels: BTreeMap<String, ElementId>,
    retained: Vec<ElementId>,
}
impl Receivers {
    fn observe(&mut self, mutations: Mutations) {
        for mutation in mutations.edits {
            match mutation {
                Mutation::SetAttribute {
                    name: "id",
                    value: AttributeValue::Text(name),
                    id,
                    ..
                } => {
                    if self.retained.contains(&id) {
                        assert_eq!(
                            self.ids.get(&name),
                            Some(&id),
                            "a retained native ID changed"
                        );
                    }
                    self.ids.insert(name, id);
                }
                Mutation::SetAttribute {
                    name: "aria-label",
                    value: AttributeValue::Text(label),
                    id,
                    ..
                } => {
                    self.labels.insert(label, id);
                }
                Mutation::Remove { id } => assert!(
                    !self.retained.contains(&id),
                    "the original plane/receiver was removed"
                ),
                Mutation::RemoveEventListener { id, name }
                | Mutation::NewEventListener { id, name }
                    if name == "input" =>
                {
                    assert!(
                        !self.retained.contains(&id),
                        "the retained editor listener was recreated"
                    );
                }
                _ => {}
            }
        }
    }
}
fn settle(dom: &mut VirtualDom, receivers: &mut Receivers) {
    for _ in 0..16 {
        receivers.observe(dom.render_immediate_to_vec());
    }
}
fn mount() -> (VirtualDom, Capture, Receivers) {
    let capture = Capture::default();
    let mut dom = VirtualDom::new_with_props(root, capture.clone());
    let initial = dom.rebuild_to_vec();
    assert!(initial.edits.iter().any(|m| matches!(m,
        Mutation::SetAttribute { name: "value", value: AttributeValue::Text(value), .. } if value.as_bytes() == DRAFT.as_bytes()
    )), "the original requested editor bytes must be exact");
    let mut receivers = Receivers::default();
    receivers.observe(initial);
    receivers.retained = [
        "mobile-navigation-drawer",
        "mobile-navigation-trigger",
        "original-pane",
        "interruption-editor",
    ]
    .map(|name| receivers.ids[name])
    .to_vec();
    settle(&mut dom, &mut receivers);
    (dom, capture, receivers)
}
fn tag(dom: &VirtualDom, id: &str) -> String {
    dioxus::ssr::render(dom)
        .split('>')
        .find(|tag| tag.contains(&format!("id=\"{id}\"")))
        .unwrap()
        .into()
}

#[test]
fn original_drawer_close_reopen_and_cover_keep_one_plane_and_background_isolation() {
    let (mut dom, capture, mut receivers) = mount();
    let mut app = capture.borrow().app.unwrap();
    let control = capture.borrow().control.clone().unwrap();
    let editor = receivers.ids["interruption-editor"];
    let edit = app.peek().chat.draft_activity.edit.clone();
    for open in [true, false, true, false, true, false] {
        app.write().ui.sidebar_open = open;
        settle(&mut dom, &mut receivers);
        assert_eq!(control.can_focus(), !open);
        assert_eq!(tag(&dom, "original-pane").contains(" inert"), open);
        assert_eq!(
            tag(&dom, "mobile-navigation-drawer").contains("aria-modal=\"true\""),
            open
        );
        assert_eq!(
            tag(&dom, "mobile-navigation-drawer").contains(" inert"),
            !open
        );
        assert_eq!(receivers.ids["interruption-editor"], editor);
        assert_eq!(app.peek().chat.input.as_bytes(), DRAFT.as_bytes());
        assert_eq!(app.peek().chat.draft_activity.edit, edit);
        assert_eq!(capture.borrow().mounts, 1);
    }
    let mut covering = capture.borrow().covering.unwrap();
    covering.set(true);
    settle(&mut dom, &mut receivers);
    assert!(!control.can_focus());
    assert!(tag(&dom, "original-pane").contains(" inert"));
    covering.set(false);
    settle(&mut dom, &mut receivers);
    assert!(control.can_focus());
    assert_eq!(capture.borrow().mounts, 1);
}

#[derive(Clone)]
struct Mounted {
    name: String,
    calls: Rc<RefCell<Vec<String>>>,
}
impl RenderedElementBacking for Mounted {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn set_focus(&self, enabled: bool) -> Pin<Box<dyn Future<Output = MountedResult<()>>>> {
        let this = self.clone();
        Box::pin(async move {
            if enabled {
                this.calls.borrow_mut().push(this.name);
            }
            Ok(())
        })
    }
}
struct Converter;
macro_rules! converter {
    (enum Event { $(
        #[convert = $convert:ident]
        #[events = [$($events:tt)*]]
        $(#[raw = [$($raw:tt)*]])?
        $group:ident($data:ident),
    )* }) => {
        impl HtmlEventConverter for Converter {
            $(fn $convert(&self, event: &PlatformEventData) -> dioxus::html::$data {
                converter!(@data $convert, event)
            })*
        }
    };
    (@data convert_mounted_data, $event:ident) => {
        MountedData::new($event.downcast::<Mounted>().unwrap().clone())
    };
    (@data $convert:ident, $event:ident) => {
        SerializedHtmlEventConverter.$convert($event)
    };
}
dioxus::html::with_html_event_groups!(converter);
fn event(dom: &VirtualDom, id: ElementId, name: &str, data: impl Any) {
    dioxus::html::set_event_converter(Box::new(Converter));
    // Renderer0.7.10 sends mounted WITHOUT bubbling. Otherwise a late child's
    // fake handle replaces its retained ancestor's handle in this test only.
    dom.runtime().handle_event(
        name,
        Event::new(
            Rc::new(PlatformEventData::new(Box::new(data))) as Rc<dyn Any>,
            name != "mounted",
        ),
        id,
    );
}
fn mounted(dom: &VirtualDom, capture: &Capture, id: ElementId, name: &str) {
    event(
        dom,
        id,
        "mounted",
        Mounted {
            name: name.into(),
            calls: capture.borrow().focus_calls.clone(),
        },
    );
}
fn click(dom: &VirtualDom, receivers: &Receivers, label: &str) {
    event(
        dom,
        receivers.labels[label],
        "click",
        SerializedMouseData::default(),
    );
}
fn pointer(dom: &VirtualDom, id: ElementId, name: &str, x: f64) {
    let data: SerializedPointerData = serde_json::from_value(serde_json::json!({
        "alt_key":false,"ctrl_key":false,"meta_key":false,"shift_key":false,
        "button":0,"buttons":1,"client_x":x,"client_y":400.0,"page_x":x,"page_y":400.0,
        "offset_x":x,"offset_y":400.0,"screen_x":x,"screen_y":400.0,
        "pointer_id":1,"width":1.0,"height":1.0,"pressure":0.5,"tangential_pressure":0.0,
        "tilt_x":0,"tilt_y":0,"twist":0,"pointer_type":"touch","is_primary":true
    }))
    .unwrap();
    event(dom, id, name, data);
}

#[test]
fn original_pointer_listener_publishes_only_release_and_keeps_the_editor() {
    let (mut dom, capture, mut receivers) = mount();
    let app = capture.borrow().app.unwrap();
    // The real shell listener receives bubbled child pointer events; do not
    // fabricate a renderer ID for its static template attributes.
    let source = receivers.ids["mobile-navigation-trigger"];
    pointer(&dom, source, "pointerdown", 0.0);
    for x in [40.0, 120.0, 180.0] {
        pointer(&dom, source, "pointermove", x);
        settle(&mut dom, &mut receivers);
        assert!(!app.peek().ui.sidebar_open);
        assert_eq!(capture.borrow().changes, 0, "moves must not write AppState");
    }
    pointer(&dom, source, "pointerup", 300.0);
    settle(&mut dom, &mut receivers);
    assert!(app.peek().ui.sidebar_open);
    assert_eq!(capture.borrow().changes, 1);
    pointer(&dom, source, "pointerup", 300.0);
    settle(&mut dom, &mut receivers);
    assert_eq!(capture.borrow().changes, 1, "release settles once");
    assert_eq!(capture.borrow().mounts, 1);
    assert_eq!(app.peek().chat.input.as_bytes(), DRAFT.as_bytes());
}

#[test]
fn original_click_gate_keeps_compatibility_clicks_out_but_fresh_key_and_down_reopen() {
    let (mut dom, capture, mut receivers) = mount();
    let mut app = capture.borrow().app.unwrap();
    let motion = capture.borrow().motion.clone().unwrap();
    for keyboard in [true, false] {
        app.write().ui.sidebar_open = false;
        settle(&mut dom, &mut receivers);
        motion.borrow_mut().suppress_until = f64::INFINITY;
        click(&dom, &receivers, "Open navigation");
        settle(&mut dom, &mut receivers);
        assert!(
            !app.peek().ui.sidebar_open,
            "drag compatibility click must stay suppressed"
        );
        let trigger = receivers.ids["mobile-navigation-trigger"];
        if keyboard {
            event(
                &dom,
                trigger,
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
        } else {
            pointer(&dom, trigger, "pointerdown", 20.0);
            pointer(&dom, trigger, "pointerup", 20.0);
        }
        // Tests the original Rust listeners, NOT browser Enter default activation.
        click(&dom, &receivers, "Open navigation");
        settle(&mut dom, &mut receivers);
        assert!(app.peek().ui.sidebar_open);
        assert!(!capture.borrow().control.as_ref().unwrap().can_focus());
        assert_eq!(capture.borrow().mounts, 1);
    }
}

#[test]
fn original_search_back_cover_and_close_reopen_retain_topmost_ownership() {
    let (mut dom, capture, mut receivers) = mount();
    let mut app = capture.borrow().app.unwrap();
    let back = capture.borrow().back.unwrap();
    app.write().ui.sidebar_open = true;
    settle(&mut dom, &mut receivers);
    click(&dom, &receivers, "Open search");
    settle(&mut dom, &mut receivers);
    assert!(tag(&dom, "mobile-navigation-search").contains("autofocus"));
    let mut covering = capture.borrow().covering.unwrap();
    covering.set(true);
    settle(&mut dom, &mut receivers);
    assert!(back::press(&back));
    settle(&mut dom, &mut receivers);
    assert!(!covering());
    assert!(app.peek().ui.sidebar_open);
    assert!(dioxus::ssr::render(&dom).contains("id=\"mobile-navigation-search\""));
    assert!(
        back::press(&back),
        "Search owns the next Back, not its covered composer"
    );
    settle(&mut dom, &mut receivers);
    assert!(app.peek().ui.sidebar_open);
    assert!(!dioxus::ssr::render(&dom).contains("id=\"mobile-navigation-search\""));
    assert!(back::press(&back));
    settle(&mut dom, &mut receivers);
    assert!(!app.peek().ui.sidebar_open);
    assert!(!back::press(&back));
    app.write().ui.sidebar_open = true;
    settle(&mut dom, &mut receivers);
    assert!(
        back::press(&back),
        "the retained drawer must still close after reopening"
    );
    settle(&mut dom, &mut receivers);
    assert_eq!(capture.borrow().mounts, 1);
    assert_eq!(app.peek().chat.input.as_bytes(), DRAFT.as_bytes());
}

#[test]
fn original_search_mount_cannot_steal_the_newer_close_and_reopen_focus_request() {
    let (mut dom, capture, mut receivers) = mount();
    let mut app = capture.borrow().app.unwrap();
    let trigger = receivers.ids["mobile-navigation-trigger"];
    let drawer = receivers.ids["mobile-navigation-drawer"];
    mounted(&dom, &capture, trigger, "trigger");
    app.write().ui.sidebar_open = true;
    settle(&mut dom, &mut receivers);
    mounted(&dom, &capture, drawer, "drawer");
    settle(&mut dom, &mut receivers);
    event(&dom, drawer, "focus", SerializedFocusData::default());
    click(&dom, &receivers, "Open search");
    settle(&mut dom, &mut receivers);
    let search = receivers.ids["mobile-navigation-search"];
    mounted(&dom, &capture, search, "search");
    settle(&mut dom, &mut receivers);
    assert_eq!(
        capture
            .borrow()
            .focus_calls
            .borrow()
            .last()
            .map(String::as_str),
        Some("search")
    );
    click(&dom, &receivers, "Close search");
    settle(&mut dom, &mut receivers);
    click(&dom, &receivers, "Open search");
    settle(&mut dom, &mut receivers);
    let late = receivers.ids["mobile-navigation-search"];
    capture.borrow().focus_calls.borrow_mut().clear();
    // Native Search mount arrives after accepted close intent, before its DOM
    // removal is rendered. The same focus owner must reject the old request.
    click(&dom, &receivers, "Close navigation");
    mounted(&dom, &capture, late, "late search");
    settle(&mut dom, &mut receivers);
    assert_eq!(
        &*capture.borrow().focus_calls.borrow(),
        &["trigger".to_owned()]
    );
    click(&dom, &receivers, "Open navigation");
    settle(&mut dom, &mut receivers);
    assert!(app.peek().ui.sidebar_open);
    assert_eq!(
        capture
            .borrow()
            .focus_calls
            .borrow()
            .last()
            .map(String::as_str),
        Some("drawer")
    );
    assert!(!capture
        .borrow()
        .focus_calls
        .borrow()
        .iter()
        .any(|name| name == "late search"));
    assert_eq!(capture.borrow().mounts, 1);
    assert_eq!(app.peek().chat.input.as_bytes(), DRAFT.as_bytes());
}
