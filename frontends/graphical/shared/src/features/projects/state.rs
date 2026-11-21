//! Project/directory sidebar state owned by the projects feature.
use crate::features::conversations::state::SidebarChat;
use crate::models::AppState;
use kanto_contracts::conversations::sessions::StoredProject;

/// Invalidate the cached chat list epoch after a membership/order change.
pub(crate) fn invalidate_chat_list_epoch(state: &mut AppState) {
    state.projects.chat_list_epoch = crate::features::draft::Edit::default();
}

#[derive(Clone, PartialEq, Default)]
pub(crate) struct ProjectState {
    pub(crate) directory_path: String,
    pub(crate) directory_title: String,
    pub(crate) directory_activity: crate::features::draft::Activity,
    pub(crate) selected_id: Option<String>,
    pub(crate) registered: Vec<kanto_contracts::projects::ProjectDirectory>,
    pub(crate) pending: Option<crate::features::draft::Edit>,
    pub(crate) error: Option<String>,
    pub(crate) chats: Vec<SidebarChat>,
    pub(crate) chat_list_epoch: crate::features::draft::Edit,
    pub(crate) chat_order_revision: i64,
    /// When each listed chat last moved and which bots are in it, by chat id.
    pub(crate) chat_activity:
        std::collections::BTreeMap<usize, crate::features::conversations::browse::ChatActivity>,
    pub(crate) items: Vec<SidebarItem>,
    pub(crate) editor_tabs: crate::features::projects::editor::EditorTabs,
}

#[derive(Clone, PartialEq)]
pub(crate) struct SidebarItem {
    pub(crate) id: usize,
    pub(crate) directory_id: Option<String>,
    pub(crate) title: String,
    pub(crate) location: Option<String>,
}

pub(crate) fn sidebar_project_from_store(project: StoredProject) -> SidebarItem {
    SidebarItem {
        directory_id: None,
        id: project.id as usize,
        title: project.title,
        location: project.location,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_project_projection_keeps_store_identity_and_location() {
        let project = sidebar_project_from_store(StoredProject {
            id: 4,
            title: "Kanto".into(),
            location: Some("/srv/kanto".into()),
        });
        assert_eq!(project.id, 4);
        assert_eq!(project.title, "Kanto");
        assert_eq!(project.location.as_deref(), Some("/srv/kanto"));
        assert_eq!(project.directory_id, None);
    }
}
