//! Shared project catalog and root-owned selection for every graphical entry point.
use crate::{
    features::{draft::Edit, projects::state::SidebarItem, run_view},
    models::AppState,
};
use dioxus::prelude::*;
use kanto_client::{
    connection::ClientError, conversations::ConversationConnection, projects::ProjectConnection,
};
use kanto_contracts::{
    conversations::sessions::StoredProject,
    projects::{ProjectSelection, ProjectTarget},
};

pub(super) enum Intent {
    Open(ProjectTarget),
    Refresh,
}

pub(crate) fn key(project: &SidebarItem) -> String {
    if project.id > 0 {
        format!("p:{}", project.id)
    } else {
        format!("d:{}", project.directory_id.as_deref().unwrap_or_default())
    }
}

pub(crate) fn catalog(state: &AppState) -> Vec<SidebarItem> {
    let mut rows = state.projects.items.clone();
    for row in &mut rows {
        row.directory_id = state
            .projects
            .registered
            .iter()
            .find(|d| d.record_id == Some(row.id as i64))
            .map(|d| d.id.clone());
    }
    rows.extend(
        state
            .projects
            .registered
            .iter()
            .filter(|d| d.record_id.is_none())
            .map(|d| SidebarItem {
                id: 0,
                title: d.label.clone(),
                location: Some(d.path.clone()),
                directory_id: Some(d.id.clone()),
            }),
    );
    rows
}

pub(crate) fn selected_value(state: &AppState) -> String {
    if let Some(id) = state.chat.pinned_project_id {
        return format!("p:{id}");
    }
    state
        .projects
        .selected_id
        .as_ref()
        .map(|id| {
            state
                .projects
                .registered
                .iter()
                .find(|d| &d.id == id)
                .and_then(|d| d.record_id)
                .map(|record| format!("p:{record}"))
                .unwrap_or_else(|| format!("d:{id}"))
        })
        .unwrap_or_default()
}

pub(crate) fn selected_label(state: &AppState) -> String {
    let value = selected_value(state);
    if value.is_empty() {
        "Auto".into()
    } else {
        catalog(state)
            .into_iter()
            .find(|p| key(p) == value)
            .map(|p| p.title)
            .unwrap_or_else(|| "Unavailable project".into())
    }
}

pub(crate) fn refresh_chat_project(mut app: Signal<AppState>) {
    let source = run_view::capture(app);
    source.clone().spawn(async move {
        let result = async {
            source
                .endpoint()?
                .transcript_page(
                    kanto_contracts::conversations::transcript::TranscriptRequest {
                        chat_id: source.chat_id,
                        before: None,
                        through: i64::MAX,
                        limit: 1,
                    },
                )
                .await
        }
        .await;
        if !source.current() {
            return;
        }
        if let Ok(page) = result {
            if let Some(selection) = page.project {
                app.with_mut(|s| apply_chat_snapshot(s, selection));
            }
        }
    });
}

pub(crate) fn apply_chat_snapshot(state: &mut AppState, selection: ProjectSelection) {
    if state.projects.pending.is_some() {
        return;
    }
    let id = selection.record.as_ref().map(|p| p.id as usize);
    let changed = state.chat.pinned_project_id != id;
    if let Some(record) = selection.record {
        if let Some(old) = state
            .projects
            .items
            .iter_mut()
            .find(|p| p.id as i64 == record.id)
        {
            *old = item(record);
        } else {
            state.projects.items.push(item(record));
        }
    }
    state.projects.selected_id = selection.directory.as_ref().map(|d| d.id.clone());
    if let Some(directory) = selection.directory {
        if let Some(old) = state
            .projects
            .registered
            .iter_mut()
            .find(|d| d.id == directory.id)
        {
            *old = directory;
        } else {
            state.projects.registered.push(directory);
        }
    }
    state.chat.pinned_project_id = id;
    if let Some(chat) = state
        .projects
        .chats
        .iter_mut()
        .find(|c| c.id == state.chat.selected_chat)
    {
        chat.project_id = id;
    }
    if changed {
        crate::features::projects::state::invalidate_chat_list_epoch(state);
    }
}

pub(crate) fn selection_ready(state: &AppState) -> bool {
    match (&state.projects.selected_id, state.chat.pinned_project_id) {
        (None, None) => true,
        (Some(id), Some(record)) => {
            state.projects.items.iter().any(|p| p.id == record)
                && state
                    .projects
                    .registered
                    .iter()
                    .any(|d| &d.id == id && d.record_id == Some(record as i64))
        }
        _ => false,
    }
}

pub(crate) fn restore_chat_directory(state: &mut AppState) {
    state.projects.selected_id = state.chat.pinned_project_id.and_then(|record| {
        state
            .projects
            .registered
            .iter()
            .find(|d| d.record_id == Some(record as i64))
            .map(|d| d.id.clone())
    });
}

pub(crate) fn selected_record(state: &AppState) -> Option<usize> {
    state
        .projects
        .selected_id
        .as_ref()
        .and_then(|id| state.projects.registered.iter().find(|d| &d.id == id))
        .and_then(|d| d.record_id)
        .and_then(|id| usize::try_from(id).ok())
        .filter(|id| *id > 0)
}

pub(crate) fn open_catalog(mut app: Signal<AppState>) {
    app.with_mut(|state| {
        state.ui.project_selection_view = Edit::default();
        state.ui.active_modal = Some(crate::models::ModalView::Projects);
    });
}

pub(crate) fn blocker(state: &AppState) -> Option<&'static str> {
    if state.chat.loading_chat {
        Some("Wait for this chat to finish loading.")
    } else if state.projects.pending.is_some() || state.chat.conversation_pending {
        Some("A project change is still pending.")
    } else if state.chat.pending_submission.is_some() {
        Some("Wait for the message submission to finish.")
    } else if !state.chat.attachments.is_empty() || state.chat.attachment_uploads > 0 {
        Some("Remove attachments before changing projects.")
    } else if state.chat.draft_activity.composing {
        Some("Finish composing before changing projects.")
    } else {
        None
    }
}

pub(crate) fn directory_locked(state: &AppState) -> bool {
    blocker(state).is_some()
}

pub(crate) fn select_value(
    app: Signal<AppState>,
    value: String,
    acknowledged: impl FnOnce() + 'static,
) {
    let target = if value.is_empty() {
        ProjectTarget::Default
    } else if let Some(id) = value
        .strip_prefix("p:")
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|id| *id > 0)
    {
        ProjectTarget::Saved(id)
    } else if let Some(id) = value.strip_prefix("d:").filter(|id| !id.is_empty()) {
        ProjectTarget::Registered(id.into())
    } else {
        return;
    };
    submit(app, Intent::Open(target), acknowledged);
}

fn item(record: StoredProject) -> SidebarItem {
    SidebarItem {
        id: record.id as usize,
        title: record.title,
        location: record.location,
        directory_id: None,
    }
}

pub(super) fn submit(
    mut app: Signal<AppState>,
    intent: Intent,
    acknowledged: impl FnOnce() + 'static,
) {
    if app.peek().projects.pending.is_some()
        || (!matches!(&intent, Intent::Refresh) && directory_locked(&app.peek()))
    {
        return;
    }
    let source = run_view::capture(app);
    let ticket = Edit::default();
    app.with_mut(|state| {
        state.projects.pending = Some(ticket.clone());
        state.projects.error = None;
    });
    source.clone().spawn(async move {
        let result = async {
            let endpoint = source.endpoint()?;
            match intent {
                Intent::Open(target) => {
                    let selected = endpoint
                        .open_project(target, (source.chat_id > 0).then_some(source.chat_id))
                        .await?;
                    Ok::<_, ClientError>((Some(selected), None))
                }
                Intent::Refresh => {
                    let directories = endpoint.projects().await?;
                    let records = endpoint.list_projects().await?;
                    Ok((None, Some((directories, records))))
                }
            }
        }
        .await;
        if !source.authority_current() {
            return;
        }
        let current = source.current();
        let Ok(mut state) = app.try_write() else {
            return;
        };
        if state.projects.pending.as_ref() != Some(&ticket) {
            return;
        }
        state.projects.pending = None;
        match result {
            Ok((Some(ProjectSelection { record, directory }), _)) => {
                let record_id = record.as_ref().map(|p| p.id as usize);
                if let Some(record) = record {
                    if let Some(old) = state
                        .projects
                        .items
                        .iter_mut()
                        .find(|p| p.id == record.id as usize)
                    {
                        *old = item(record);
                    } else {
                        state.projects.items.insert(0, item(record));
                    }
                }
                if let Some(row) = &directory {
                    if let Some(old) = state
                        .projects
                        .registered
                        .iter_mut()
                        .find(|d| d.id == row.id)
                    {
                        *old = row.clone();
                    } else {
                        state.projects.registered.push(row.clone());
                    }
                }
                if let Some(chat) = state
                    .projects
                    .chats
                    .iter_mut()
                    .find(|c| c.id as i64 == source.chat_id)
                {
                    chat.project_id = record_id;
                }
                crate::features::projects::state::invalidate_chat_list_epoch(&mut state);
                if current {
                    // The chat leaves the bare chat list, so show where it went.
                    if record_id.is_some()
                        && state.ui.sidebar_mode == crate::models::SidebarMode::Chats
                    {
                        state.ui.sidebar_mode = crate::models::SidebarMode::Projects;
                    }
                    state.projects.selected_id = directory.map(|d| d.id);
                    state.chat.pinned_project_id = record_id;
                    state.chat.attachment_epoch = state.chat.attachment_epoch.wrapping_add(1);
                    state.chat.draft_activity.edited();
                    drop(state);
                    acknowledged();
                }
            }
            Ok((_, Some((directories, records)))) if current => {
                state.projects.registered = directories;
                state.projects.items = records.into_iter().map(item).collect();
                drop(state);
                acknowledged();
            }
            Err(ClientError::StaleContext) => {}
            Err(error) if current => {
                state.projects.error = Some(
                    crate::features::errors::client_message(
                        &error,
                        "Couldn't change the project. Try again.",
                    )
                    .into(),
                )
            }
            _ => {}
        }
    });
}
