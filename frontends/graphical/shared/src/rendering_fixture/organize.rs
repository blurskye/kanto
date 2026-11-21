//! Test-only sidebar data and a same-origin transport. The driver intercepts
//! every API request; no daemon, real project path or inference is involved.
use crate::features::conversations::state::SidebarChat;
use crate::features::projects::state::SidebarItem;
use crate::models::AppState;
use dioxus::prelude::*;

pub(super) fn binding() -> kanto_contracts::identity::SessionBinding {
    kanto_contracts::identity::SessionBinding {
        runtime_id: "1".repeat(32),
        principal_id: "sidebar-fixture".into(),
        session_id: "2".repeat(64),
    }
}
#[cfg(target_arch = "wasm32")]
pub(super) fn provide() {
    let owner = dioxus::core::current_scope_id();
    use_context_provider(|| crate::features::session::Connection {
        endpoint: kanto_client::browser::BrowserConnection::same_origin()
            .and_then(|c| c.for_session(binding())),
        owner,
        run_observer: Default::default(),
    });
}
pub(super) fn seed(mut app: Signal<AppState>) {
    app.with_mut(|s| {
        s.chat.selected_chat = 1;
        s.chat.pinned_project_id = Some(1);
        s.chat.attachment_epoch = s.chat.attachment_epoch.wrapping_add(1);
        s.projects.items = [(1, "Example"), (2, "Archive"), (3, "Empty")]
            .into_iter()
            .map(|(id, title)| SidebarItem {
                id,
                title: title.into(),
                location: Some(format!("/fixture/{id}")),
                directory_id: None,
            })
            .collect();
        s.projects.registered = s
            .projects
            .items
            .iter()
            .map(|p| kanto_contracts::projects::ProjectDirectory {
                id: format!("fixture-directory-{}", p.id),
                label: p.title.clone(),
                path: p.location.clone().unwrap(),
                record_id: Some(p.id as i64),
            })
            .collect();
        s.projects.selected_id = Some("fixture-directory-1".into());
        s.projects.chats = [(1, Some(1)), (2, None), (3, Some(1)), (4, Some(2))]
            .into_iter()
            .map(|(id, project_id)| SidebarChat {
                id,
                title: format!("Chat {id}"),
                project_id,
            })
            .collect();
        s.ui.project_load_error = None;
    });
}
