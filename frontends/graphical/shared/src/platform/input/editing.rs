//! Menuless Linux WebView editing uses WebKit's native command API, not eval.
use dioxus::prelude::*;
fn command(key: &Key, modifiers: Modifiers, composing: bool) -> Option<&'static str> {
    if composing
        || !modifiers.contains(Modifiers::CONTROL)
        || modifiers.intersects(Modifiers::ALT | Modifiers::META)
    {
        return None;
    }
    let Key::Character(key) = key else {
        return None;
    };
    match (
        key.to_ascii_lowercase().as_str(),
        modifiers.contains(Modifiers::SHIFT),
    ) {
        ("z", false) => Some("Undo"),
        ("z", true) | ("y", false) => Some("Redo"),
        _ => None,
    }
}
#[cfg(all(target_os = "linux", feature = "webview", not(feature = "server")))]
pub(crate) fn handle(window: &dioxus_desktop::DesktopContext, event: &KeyboardEvent) {
    use dioxus_desktop::wry::WebViewExtUnix;
    use webkit2gtk::WebViewExt;
    if !event.default_action_enabled() {
        return;
    }
    if let Some(command) = command(&event.key(), event.modifiers(), event.is_composing()) {
        event.prevent_default();
        window.webview.webview().execute_editing_command(command);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editor_shortcuts_leave_composition_and_other_modifiers_to_the_os() {
        let z = Key::Character("z".into());
        assert_eq!(command(&z, Modifiers::CONTROL, false), Some("Undo"));
        assert_eq!(
            command(&z, Modifiers::CONTROL | Modifiers::SHIFT, false),
            Some("Redo")
        );
        assert_eq!(
            command(&Key::Character("y".into()), Modifiers::CONTROL, false),
            Some("Redo")
        );
        assert_eq!(command(&z, Modifiers::CONTROL, true), None);
        assert_eq!(
            command(&z, Modifiers::CONTROL | Modifiers::ALT, false),
            None
        );
        assert_eq!(command(&z, Modifiers::empty(), false), None);
    }
}
