use super::*;
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
struct State {
    open: Option<Signal<bool>>,
    input: Option<Signal<String>>,
    back: Option<crate::features::back::Back>,
    mounts: usize,
}

fn scene(state: Rc<RefCell<State>>) -> Element {
    crate::primitives::focus::provide();
    let back = crate::features::back::provide();
    use_context_provider(|| state.clone());
    let mut open = use_signal(|| true);
    use_hook(move || {
        let mut state = state.borrow_mut();
        state.open = Some(open);
        state.back = Some(back);
    });
    rsx! {
        SettingsModal { title: "Edit connection", open: open(), on_close: move |_| open.set(false),
            RetainedInput {}
        }
    }
}

#[component]
fn RetainedInput() -> Element {
    let state = use_context::<Rc<RefCell<State>>>();
    let mut input = use_signal(String::new);
    use_hook(move || {
        let mut state = state.borrow_mut();
        state.input = Some(input);
        state.mounts += 1;
    });
    rsx! { crate::primitives::controls::Input {
        aria_label: "Name", value: input(), oninput: move |event: FormEvent| input.set(event.value())
    } }
}

#[test]
fn editor_tabs_support_arrow_home_end_and_one_keyboard_stop() {
    fn tabs(selected: String) -> Element {
        rsx! { SettingsModal { title: "Secret", open: true, on_close: move |_| {},
            tabs: Some(rsx! { SettingsEditorTabs {
                labels: vec!["Details".into(), "Activity".into()], selected,
                onchange: move |_| {}
            } }),
            "Retained editor"
        } }
    }
    let labels = ["Details", "Activity"];
    for (index, key, expected) in [
        (0, Key::ArrowLeft, 1),
        (1, Key::Home, 0),
        (0, Key::End, 1),
        (1, Key::ArrowRight, 0),
    ] {
        let next = editor_tab_index(index, labels.len(), &key).unwrap();
        assert_eq!(next, expected);
        let mut dom = VirtualDom::new_with_props(tabs, labels[next].to_owned());
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert_eq!(html.matches("tabindex=\"0\"").count(), 1);
        assert_eq!(html.matches("aria-selected=\"true\"").count(), 1);
        assert!(html.contains("Retained editor"));
    }
    assert_eq!(editor_tab_index(0, 2, &Key::Tab), None);
    assert_eq!(editor_tab_index(0, 2, &Key::Escape), None);
    assert_eq!(editor_tab_index(0, 0, &Key::Home), None);
}

#[test]
fn dialog_back_closes_without_unmounting_or_erasing_input_and_releases_back() {
    let state = Rc::new(RefCell::new(State::default()));
    let mut dom = VirtualDom::new_with_props(scene, state.clone());
    dom.rebuild_in_place();
    for _ in 0..16 {
        dom.render_immediate_to_vec();
    }
    let back = state.borrow().back.unwrap();
    let mut input = state.borrow().input.unwrap();
    input.set("日本語\r\n draft 👩‍💻".into());
    for _ in 0..16 {
        dom.render_immediate_to_vec();
    }
    assert!(crate::features::back::press(&back));
    for _ in 0..16 {
        dom.render_immediate_to_vec();
    }
    assert!(!state.borrow().open.unwrap()());
    assert!(!crate::features::back::press(&back));
    assert_eq!(input(), "日本語\r\n draft 👩‍💻");
    state.borrow().open.unwrap().set(true);
    for _ in 0..16 {
        dom.render_immediate_to_vec();
    }
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("role=\"dialog\""));
    assert!(html.contains("aria-modal=\"true\""));
    assert!(html.contains("aria-label=\"Close\""));
    assert_eq!(state.borrow().mounts, 1);
    assert_eq!(input(), "日本語\r\n draft 👩‍💻");
    assert!(crate::features::back::press(&back));
}
