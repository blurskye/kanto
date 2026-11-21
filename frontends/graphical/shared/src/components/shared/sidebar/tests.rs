use super::*;

#[test]
fn unassigned_chat_list_has_no_unfile_drop_area() {
    fn fixture() -> Element {
        use_context_provider(|| Signal::new(crate::models::AppState::default()));
        rsx! { browse::PagedChatList {
            group: kanto_contracts::conversations::browse::ChatGroup::Unassigned,
            label: "Chats", selected_chat: 0, on_load_chat: |_| {},
        } }
    }
    let mut dom = VirtualDom::new(fixture);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("sidebar-reorder-list"));
    assert!(!html.contains("sidebar-folder-drop"));
    assert!(!html.contains("sidebar-unfile"));
    assert!(!html.contains("Drop here"));
}
