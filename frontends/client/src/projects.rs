pub mod git;
use crate::connection::ClientError;
use kanto_contracts::projects::{
    ForgetProject, ForgottenProject, ProjectBotCopyMethod, ProjectDirectory, ProjectSelection,
    RenameProject, SaveProjectBotCopyMethod, SavedProjectIdentity,
};
use std::future::Future;
pub mod language;
pub trait ProjectConnection {
    fn chat_workspace(
        &self,
        chat_id: i64,
    ) -> impl Future<Output = Result<Option<kanto_contracts::projects::ChatWorkspace>, ClientError>>;
    fn prepare_chat_workspace(
        &self,
        request: kanto_contracts::projects::PrepareChatWorkspace,
    ) -> impl Future<Output = Result<kanto_contracts::projects::ChatWorkspace, ClientError>>;
    fn open_project(
        &self,
        target: kanto_contracts::projects::ProjectTarget,
        chat_id: Option<i64>,
    ) -> impl Future<Output = Result<kanto_contracts::projects::ProjectSelection, ClientError>>;
    fn forget_project(
        &self,
        request: ForgetProject,
    ) -> impl Future<Output = Result<ForgottenProject, ClientError>>;
    fn rename_project(
        &self,
        request: RenameProject,
    ) -> impl Future<Output = Result<ProjectSelection, ClientError>>;
    fn project_bot_copy_method(
        &self,
        request: SavedProjectIdentity,
    ) -> impl Future<Output = Result<ProjectBotCopyMethod, ClientError>>;
    fn save_project_bot_copy_method(
        &self,
        request: SaveProjectBotCopyMethod,
    ) -> impl Future<Output = Result<ProjectBotCopyMethod, ClientError>>;
    fn projects(&self) -> impl Future<Output = Result<Vec<ProjectDirectory>, ClientError>>;
    fn register_project(
        &self,
        path: String,
    ) -> impl Future<Output = Result<ProjectDirectory, ClientError>>;
    fn selected_project(&self) -> impl Future<Output = Result<Option<String>, ClientError>>;
}

#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use crate::service::{ServiceConnection, Transport};
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use kanto_contracts::projects::{OpenedProject, ProjectTarget};
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use serde_json::json;
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: Transport> ProjectConnection for ServiceConnection<T> {
    async fn chat_workspace(
        &self,
        chat_id: i64,
    ) -> Result<Option<kanto_contracts::projects::ChatWorkspace>, ClientError> {
        let view: Option<kanto_contracts::projects::ChatWorkspace> = self
            .json("/api/workspaces/chat/read", json!({"chat_id":chat_id}))
            .await?;
        if view.as_ref().is_some_and(|view| {
            view.chat_id != chat_id || view.directory_id.is_empty() || view.path.is_empty()
        }) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(view)
    }
    async fn prepare_chat_workspace(
        &self,
        request: kanto_contracts::projects::PrepareChatWorkspace,
    ) -> Result<kanto_contracts::projects::ChatWorkspace, ClientError> {
        let view: kanto_contracts::projects::ChatWorkspace = self
            .json("/api/workspaces/chat/prepare", json!({"request":request}))
            .await?;
        if view.chat_id <= 0
            || (request.chat_id > 0 && view.chat_id != request.chat_id)
            || view.directory_id.is_empty()
            || view.path.is_empty()
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(view)
    }
    async fn open_project(
        &self,
        target: kanto_contracts::projects::ProjectTarget,
        chat_id: Option<i64>,
    ) -> Result<kanto_contracts::projects::ProjectSelection, ClientError> {
        let opened: OpenedProject = self
            .json(
                "/api/projects/open",
                json!({"target":target,"chat_id":chat_id}),
            )
            .await?;
        if opened.target != target || opened.chat_id != chat_id {
            return Err(ClientError::InvalidResponse);
        }
        let selection = opened.selection;
        let matches = match (&target, &selection.record, &selection.directory) {
            (ProjectTarget::Default, None, None) => true,
            (ProjectTarget::Default, ..) => false,
            (target, Some(record), Some(directory))
                if record.id > 0
                    && directory.record_id == Some(record.id)
                    && !directory.id.is_empty()
                    && !directory.path.is_empty() =>
            {
                match target {
                    ProjectTarget::Saved(id) => record.id == *id,
                    ProjectTarget::Registered(id) => directory.id == *id,
                    ProjectTarget::Directory(_) | ProjectTarget::Create { .. } => true,
                    ProjectTarget::Default => false,
                }
            }
            _ => false,
        };
        if !matches {
            return Err(ClientError::InvalidResponse);
        }
        Ok(selection)
    }
    async fn forget_project(
        &self,
        request: ForgetProject,
    ) -> Result<ForgottenProject, ClientError> {
        if !request.valid() {
            return Err(ClientError::InvalidRequest);
        }
        let saved: ForgottenProject = self
            .json("/api/projects/forget", json!({"request": request}))
            .await?;
        check_forgotten(&request, saved)
    }

    async fn rename_project(
        &self,
        request: RenameProject,
    ) -> Result<ProjectSelection, ClientError> {
        let saved: ProjectSelection = self
            .json("/api/projects/rename", json!({"request":request}))
            .await?;
        if !saved.record.as_ref().is_some_and(|record| {
            record.id == request.project.project_id && record.title == request.title.trim()
        }) || !saved.directory.as_ref().is_some_and(|directory| {
            directory.id == request.project.directory_id
                && directory.record_id == Some(request.project.project_id)
        }) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(saved)
    }
    async fn project_bot_copy_method(
        &self,
        request: SavedProjectIdentity,
    ) -> Result<ProjectBotCopyMethod, ClientError> {
        let saved: ProjectBotCopyMethod = self
            .json(
                "/api/projects/bot-copy-method/read",
                json!({"request":request}),
            )
            .await?;
        if saved.project != request {
            return Err(ClientError::InvalidResponse);
        }
        Ok(saved)
    }
    async fn save_project_bot_copy_method(
        &self,
        request: SaveProjectBotCopyMethod,
    ) -> Result<ProjectBotCopyMethod, ClientError> {
        let saved: ProjectBotCopyMethod = self
            .json(
                "/api/projects/bot-copy-method/save",
                json!({"request":request}),
            )
            .await?;
        if saved.project != request.project || saved.method != request.method {
            return Err(ClientError::InvalidResponse);
        }
        Ok(saved)
    }
    async fn projects(&self) -> Result<Vec<ProjectDirectory>, ClientError> {
        self.json("/api/workspaces/list", json!({})).await
    }
    async fn register_project(&self, path: String) -> Result<ProjectDirectory, ClientError> {
        self.json("/api/workspaces/register", json!({"path":path}))
            .await
    }
    async fn selected_project(&self) -> Result<Option<String>, ClientError> {
        self.json("/api/workspaces/selected", json!({})).await
    }
}

#[cfg(all(test, feature = "in-process-client"))]
mod tests {
    use super::*;
    use crate::in_process::{InProcessBody, InProcessConnection};
    use kanto_contracts::conversations::sessions::StoredProject;

    #[tokio::test]
    async fn explicit_directory_requires_an_acknowledgement_for_its_request() {
        for (reply_chat, expected_error) in [
            (Some(4), None),
            (Some(5), Some(ClientError::InvalidResponse)),
            (None, Some(ClientError::Forbidden)),
        ] {
            let connection = InProcessConnection::from_dispatch(move |route, body, _| {
                assert_eq!(route, "/api/projects/open");
                assert_eq!(body, json!({"target":{"Directory":"~/work"},"chat_id":4}));
                Box::pin(async move {
                    if reply_chat.is_none() {
                        return Err(ClientError::Forbidden);
                    }
                    let opened = OpenedProject {
                        target: ProjectTarget::Directory("~/work".into()),
                        chat_id: reply_chat,
                        selection: ProjectSelection {
                            record: Some(StoredProject {
                                id: 8,
                                title: "Work".into(),
                                location: None,
                            }),
                            directory: Some(ProjectDirectory {
                                id: "dir".into(),
                                label: "Work".into(),
                                path: "/home/me/work".into(),
                                record_id: Some(8),
                            }),
                        },
                    };
                    Ok(InProcessBody::from_bytes(
                        serde_json::to_vec(&opened).unwrap(),
                    ))
                })
            });
            let opened = connection
                .open_project(ProjectTarget::Directory("~/work".into()), Some(4))
                .await;
            match expected_error {
                Some(error) => assert_eq!(opened, Err(error)),
                None => assert_eq!(opened.unwrap().directory.unwrap().path, "/home/me/work"),
            }
        }
    }
}

fn check_forgotten(
    request: &ForgetProject,
    saved: ForgottenProject,
) -> Result<ForgottenProject, ClientError> {
    if saved.project != request.project || saved.visible {
        return Err(ClientError::InvalidResponse);
    }
    Ok(saved)
}

#[cfg(test)]
mod forget_tests {
    use super::*;

    #[test]
    fn forget_acknowledges_the_exact_hidden_link() {
        let project = SavedProjectIdentity {
            project_id: 7,
            directory_id: "original".into(),
        };
        let request = ForgetProject {
            project: project.clone(),
            expected_visible: true,
        };
        let mut response = ForgottenProject {
            project,
            visible: false,
        };
        assert!(check_forgotten(&request, response.clone()).is_ok());
        response.visible = true;
        assert!(check_forgotten(&request, response.clone()).is_err());
        response.visible = false;
        response.project.directory_id = "other".into();
        assert!(check_forgotten(&request, response).is_err());
    }
}
