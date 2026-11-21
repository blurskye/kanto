//! Project selection belongs to the chat, including the lock while files or a run use it.
use super::*;
use kanto_contracts::projects::{ProjectDirectory, ProjectSelection, ProjectTarget};

impl ChatView {
    pub(super) fn load_projects(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            match connection.projects().await {
                Ok(projects) => Ok(projects),
                Err(_) => {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    connection.projects().await
                }
            }
        });
        self.tasks.projects = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| chat.on_projects(result, cx))
                .ok();
        }));
    }

    fn on_projects(
        &mut self,
        result: Result<Vec<ProjectDirectory>, ClientError>,
        cx: &mut Context<Self>,
    ) {
        if let Ok(projects) = result {
            self.projects = Some(projects);
            self.sync_composer(cx);
        }
    }

    pub(super) fn select_project(&mut self, target: ProjectTarget, cx: &mut Context<Self>) {
        if self.project_changing {
            return;
        }
        if self.run.is_some() || self.sending() || !self.chips().is_empty() {
            self.on_project_selection(Err(ClientError::Conflict), cx);
            return;
        }
        let epoch = self.epoch;
        let chat_id = self.chat_id;
        let connection = self.session.connection.clone();
        self.project_changing = true;
        self.sync_composer(cx);
        let request = net::spawn(
            cx,
            async move { connection.open_project(target, chat_id).await },
        );
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                chat.project_changing = false;
                if chat.epoch != epoch || chat.chat_id != chat_id {
                    return;
                }
                chat.on_project_selection(result, cx);
            })
            .ok();
        })
        .detach();
    }

    fn on_project_selection(
        &mut self,
        result: Result<ProjectSelection, ClientError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(selection) => {
                self.project_id = selection.record.as_ref().map(|record| record.id);
                self.project_name = selection.record.map(|record| record.title).or_else(|| {
                    selection
                        .directory
                        .as_ref()
                        .map(|directory| directory.label.clone())
                });
                self.project_folder = selection
                    .directory
                    .as_ref()
                    .map(|directory| (directory.id.clone(), directory.path.clone()));
                self.folder = selection.directory.map(|directory| directory.id);
                self.worktree = None;
                self.worktrees = None;
                self.branch = None;
                self.load_branch(cx);
                if self.folder.is_none() {
                    if let Some(chat_id) = self.chat_id {
                        self.load_chat_folder(chat_id, cx);
                    }
                }
                self.sync_sidebar(cx);
                self.composer
                    .update(cx, |composer, cx| composer.project_selected(cx));
            }
            Err(_) => self.composer.update(cx, |composer, cx| {
                composer.project_error = Some("Couldn't switch the project. Try again.");
                cx.notify();
            }),
        }
        self.sync_composer(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, TestAppContext};

    #[gpui::test]
    fn failed_project_list_read_retains_catalog_quietly(cx: &mut TestAppContext) {
        let chat = cx.new(|cx| ChatView::new(super::super::tests::session(), cx));
        chat.update(cx, |chat, cx| {
            let directory = ProjectDirectory {
                id: "directory".into(),
                label: "Research".into(),
                path: "/research".into(),
                record_id: Some(7),
            };
            chat.on_projects(Ok(vec![directory.clone()]), cx);
            chat.on_projects(Err(ClientError::Offline), cx);
            assert_eq!(chat.projects, Some(vec![directory]));
            assert!(chat.notice.is_none() && chat.composer.read(cx).project_error.is_none());
        });
    }

    #[gpui::test]
    fn rejected_project_choice_keeps_membership_and_reports_in_picker(cx: &mut TestAppContext) {
        let chat = cx.new(|cx| ChatView::new(super::super::tests::session(), cx));
        chat.update(cx, |chat, cx| {
            chat.project_id = Some(7);
            chat.on_project_selection(Err(ClientError::Rejected(409)), cx);
            assert_eq!(chat.project_id, Some(7));
            assert!(chat.notice.is_none());
            assert_eq!(
                chat.composer.read(cx).project_error,
                Some("Couldn't switch the project. Try again.")
            );
            chat.composer
                .update(cx, |composer, cx| composer.dismiss_menu(cx));
            assert!(chat.composer.read(cx).project_error.is_none());
        });
    }
}
