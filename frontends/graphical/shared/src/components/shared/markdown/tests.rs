use super::*;

fn markdown(content: String) -> Element {
    render(&content)
}

#[test]
fn markdown_images_never_fetch_before_explicit_load() {
    for url in [
        "https://images.example.test/private?text=secret",
        "http://images.example.test/photo.png",
    ] {
        let mut dom = VirtualDom::new_with_props(markdown, format!("![Example]({url})"));
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(!html.contains("<img"), "{html}");
        assert!(!html.contains("src="), "{html}");
        assert!(html.contains("Example"), "{html}");
        assert!(html.contains("Load external image"), "{html}");
        assert!(html.contains("Loading this image contacts"), "{html}");
    }
}

#[test]
fn markdown_images_reject_dangerous_and_implicit_schemes() {
    for url in [
        "javascript:alert(1)",
        "data:image/svg+xml;base64,PHN2Zz4=",
        "file:///etc/passwd",
        "//images.example.test/tracker.png",
        "/api/private/image",
        "https://user:password@images.example.test/tracker.png",
        "https://images.example.test\\@other.example.test/tracker.png",
    ] {
        let mut dom = VirtualDom::new_with_props(markdown, format!("![Example](<{url}>)"));
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(!html.contains("<img"), "{url}: {html}");
        assert!(!html.contains("src="), "{url}: {html}");
        assert!(!html.contains("Load external image"), "{url}: {html}");
        assert!(html.contains("image unavailable"), "{url}: {html}");
    }
}

// The native renderer supplies the same serialized click adapter as the app.
#[cfg(all(target_os = "linux", feature = "webview"))]
#[test]
fn markdown_image_click_loads_only_the_confirmed_url() {
    use dioxus::core::Mutation;
    use dioxus::html::{PlatformEventData, SerializedMouseData};
    use std::{cell::Cell, rc::Rc};

    fn fixture(capture: Rc<Cell<Option<Signal<String>>>>) -> Element {
        let src = use_signal(|| "https://images.example.test/first.png".to_owned());
        use_hook(|| capture.set(Some(src)));
        render(&format!("![Example]({})", src()))
    }

    let capture = Rc::new(Cell::new(None));
    let mut dom = VirtualDom::new_with_props(fixture, capture.clone());
    let initial = dom.rebuild_to_vec();
    let html = dioxus::ssr::render(&dom);
    assert!(!html.contains("<img"), "{html}");
    let button = initial
        .edits
        .iter()
        .find_map(|edit| match edit {
            Mutation::NewEventListener { name, id } if name == "click" => Some(*id),
            _ => None,
        })
        .expect("external image must have a load button");
    dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
    let data: Rc<dyn std::any::Any> = Rc::new(PlatformEventData::new(Box::new(
        SerializedMouseData::default(),
    )));
    dom.runtime()
        .handle_event("click", Event::new(data, true), button);
    dom.render_immediate_to_vec();
    let html = dioxus::ssr::render(&dom);
    assert!(
        html.contains("src=\"https://images.example.test/first.png\""),
        "{html}"
    );
    assert!(html.contains("referrerpolicy=\"no-referrer\""), "{html}");

    let mut src = capture.get().unwrap();
    src.set("https://images.example.test/second.png".into());
    dom.render_immediate_to_vec();
    let html = dioxus::ssr::render(&dom);
    assert!(
        !html.contains("<img"),
        "new URL needs its own consent: {html}"
    );
    assert!(html.contains("Load external image"), "{html}");

    src.set("javascript:alert(1)".into());
    dom.render_immediate_to_vec();
    let html = dioxus::ssr::render(&dom);
    assert!(!html.contains("<img"), "{html}");
    assert!(!html.contains("Load external image"), "{html}");
}
