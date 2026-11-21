//! Disposable typed mounted events; no WebView window or native geometry claim.
use super::*;
use crate::platform::scroll::{self, webview::Port, ScrollTarget};
use dioxus::core::{AttributeValue, ElementId, Mutation};
use dioxus::html::{MountedData, PlatformEventData, RenderedElementBacking};
use std::{any::Any, cell::RefCell, rc::Rc};

#[derive(Default)]
struct Probe {
    shown: Option<Signal<bool>>,
    port: Option<Port>,
}
fn root(probe: Rc<RefCell<Probe>>) -> Element {
    crate::features::appearance::provide_test();
    scroll::observe("anchor-fixture".into(), |view, _| ScrollTarget {
        top: view.top,
        smooth: false,
        following: false,
    });
    let app = use_signal(AppState::default);
    let shown = use_signal(|| true);
    let port = use_context::<Port>();
    use_hook(move || {
        *probe.borrow_mut() = Probe {
            shown: Some(shown),
            port: Some(port),
        }
    });
    rsx! {
        for canonical in [false, true] {
            if !canonical || shown() {
                Message {
                    key: "{canonical}", app,
                    message: ChatMessage { plan_request: false,
                        id: 7, role: MessageRole::User, content: "anchor fixture".into(),
                        attachments: vec![], tool: None, persisted: canonical,
                    },
                    show_actions: false, plan_document: false, plan_actionable: false,
                    history_epoch: 0, selected_chat: 1, fork_pending: false,
                    thinking: ThinkingView::Compact, run_active: false,
                    page: canonical.then_some((14, false)), page_offset: 0,
                }
            }
        }
    }
}
#[derive(Clone, Copy)]
struct Mounted;
impl RenderedElementBacking for Mounted {
    fn as_any(&self) -> &dyn Any {
        self
    }
}
struct MountedEvents;
macro_rules! converter {
    (enum Event { $(
        #[convert = $convert:ident]
        #[events = [$($events:tt)*]]
        $(#[raw = [$($raw:tt)*]])?
        $group:ident($data:ident),
    )* }) => {
        impl dioxus::html::HtmlEventConverter for MountedEvents {
            $(fn $convert(&self, event: &PlatformEventData) -> dioxus::html::$data {
                converter!(@data $convert, event)
            })*
        }
    };
    (@data convert_mounted_data, $event:ident) => {
        MountedData::new(*$event.downcast::<Mounted>().expect("typed mounted fixture"))
    };
    (@data $other:ident, $event:ident) => {{
        let _ = $event;
        panic!("unexpected fixture event: {}", stringify!($other))
    }};
}
dioxus::html::with_html_event_groups!(converter);
fn mounted(dom: &VirtualDom, id: ElementId) {
    dioxus::html::set_event_converter(Box::new(MountedEvents));
    dom.runtime().handle_event(
        "mounted",
        Event::new(
            Rc::new(PlatformEventData::new(Box::new(Mounted))) as Rc<dyn Any>,
            false,
        ),
        id,
    );
}
#[test]
fn repeated_message_mount_keeps_exact_namespaced_anchors_and_scoped_cleanup() {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut dom = VirtualDom::new_with_props(root, probe.clone());
    let initial = dom.rebuild_to_vec();
    let id = |key: &str| {
        initial
            .edits
            .iter()
            .find_map(|edit| match edit {
                Mutation::SetAttribute {
                    name: "data-scroll-anchor",
                    value: AttributeValue::Text(value),
                    id,
                    ..
                } if value == key => Some(*id),
                _ => None,
            })
            .unwrap()
    };
    let received = id("received-7");
    let canonical = id("canonical-7");
    let port = probe.borrow().port.clone().unwrap();
    for _ in 0..2 {
        mounted(&dom, received);
        mounted(&dom, canonical);
        assert_eq!(port.anchor_keys(), ["canonical-7", "received-7"]);
    }
    probe.borrow().shown.unwrap().set(false);
    for _ in 0..16 {
        dom.render_immediate_to_vec();
    }
    assert_eq!(
        port.anchor_keys(),
        ["received-7"],
        "one row cannot retire another namespace's anchor"
    );
    drop(dom);
    assert!(
        port.anchor_keys().is_empty(),
        "disposed transcript releases mounted handles"
    );
}
