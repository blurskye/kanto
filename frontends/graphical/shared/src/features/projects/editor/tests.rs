use super::*;
use super::{buffer::Buffer, store::Document};
use kanto_contracts::{
    identity::SessionBinding,
    projects::editor::{FileRevision, FileSnapshot, FileTarget},
};
fn fixture() -> Element {
    let app = use_signal(|| {
        let mut state = AppState::default();
        state.auth.binding = Some(SessionBinding {
            runtime_id: "ab".repeat(16),
            principal_id: "owner".into(),
            session_id: "cd".repeat(32),
        });
        state.projects.selected_id = Some("grant".into());
        state
    });
    let scope = EditorScope::capture(&app.peek()).unwrap();
    let seed_scope = scope.clone();
    let store = use_signal(move || {
        let mut state = EditorStore::default();
        state.documents.push(Document {
            resource: seed_scope.resource(),
            buffer: Buffer::open(FileSnapshot {
                target: FileTarget {
                    project_directory_id: "grant".into(),
                    path: "src/main.rs".into(),
                },
                revision: FileRevision("ab".repeat(32)),
                content: "fn main() {}\n日本語\n".into(),
            })
            .unwrap(),
            language: Default::default(),
            closed: false,
            pending_save: None,
            pending_inspect: None,
            observed: None,
            error: None,
            custody: None,
        });
        state.workspace(&seed_scope).selected = Some(0);
        state
    });
    rsx! { EditorPane { app, scope: Some(scope), store, active: true } }
}
#[test]
fn unverified_labels_do_not_expose_retained_source_including_hidden_dom() {
    let mut dom = VirtualDom::new(fixture);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("class=\"kanto-editor-visible-lines\""));
    // The stylesheet names glyphs even when NONE exist. Inspect actual nodes,
    // and separately forbid every seeded source/path/preedit byte in the DOM.
    assert!(!html.contains("class=\"kanto-editor-glyph\""));
    assert!(!html.contains("fn main") && !html.contains("日本語"));
    assert!(!html.contains("src/main.rs"));
    assert!(!html.contains("UTF-8 · revision 0"));
    assert!(html.contains("Editor contents are hidden"));
    let receiver = html
        .split("<textarea")
        .nth(1)
        .unwrap()
        .split("</textarea>")
        .next()
        .unwrap();
    assert!(receiver.contains("Source text input"));
    assert!(!receiver.contains("fn main"));
    assert!(!receiver.contains("日本"));
    assert!(!html.contains("Syntax ready"));
}
#[test]
fn terminal_does_not_expose_command_entry_or_claim_a_session() {
    fn unavailable() -> Element {
        rsx! { UnavailableTerminal {} }
    }
    let mut dom = VirtualDom::new(unavailable);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("Open a project"));
    assert!(!html.contains("<textarea"));
    assert!(!html.contains("<input"));
}

#[test]
fn a_link_to_a_saved_project_selects_it_by_its_picker_value() {
    let mut state = crate::models::AppState::default();
    state.projects.registered = vec![
        kanto_contracts::projects::ProjectDirectory {
            id: "d1".into(),
            label: "Saved".into(),
            path: "/a".into(),
            record_id: Some(3),
        },
        kanto_contracts::projects::ProjectDirectory {
            id: "d2".into(),
            label: "Loose".into(),
            path: "/b".into(),
            record_id: None,
        },
    ];
    assert_eq!(super::project_value(&state, "d1").as_deref(), Some("p:3"));
    assert_eq!(super::project_value(&state, "d2").as_deref(), Some("d:d2"));
    assert_eq!(super::project_value(&state, "missing"), None);
}
