//! Owns registered project directories, access checks, selection and protected file operations.
//! `Projects::register`, `list`, `authorize` and `open_frozen` bind
//! operations to a user's registered directory and its recorded filesystem identity.
//! It does not run shell commands or plan agent work; `execution` and `runs`
//! own those jobs.
use crate::storage::db::queries::projects as project_queries;
use crate::{identity::Principal, storage::db::Database};
use anyhow::{ensure, Context, Result};
use kanto_contracts::{
    bots::CopyMethod,
    events::{AppEvent, ChangeDomain},
    projects::{
        ForgetProject, ForgottenProject, ProjectBotCopyMethod, ProjectDirectory, ProjectSelection,
        RenameProject, SaveProjectBotCopyMethod, SavedProjectIdentity,
    },
};
use sha2::{Digest, Sha256};
use std::path::Path;

#[cfg(unix)]
pub mod files;
#[cfg(unix)]
pub use files::Directory;
#[cfg(unix)]
pub(crate) use files::ExpectedFile;
#[cfg(unix)]
pub mod editor;
pub mod edits;
#[cfg(unix)]
pub mod effect;
#[cfg(unix)]
pub mod listing;
pub mod read;

#[cfg(test)]
mod tests;

#[cfg(unix)]
pub mod language;
pub mod lease;
pub mod scratch;
pub mod selection;
pub mod service;

pub struct Projects {
    database: Database,
}
impl Projects {
    pub fn new(database: Database) -> Self {
        Self { database }
    }
    pub async fn migrate(&self) -> Result<()> {
        crate::storage::db::queries::projects::migrate_workspaces(&self.database).await
    }
    /// Replaces a project's saved secret names. Only its owner may change them, and
    /// the names follow the same rules as a bot's list.
    pub async fn set_secret_names(
        &self,
        principal: &Principal,
        project: i64,
        names: &[String],
    ) -> Result<()> {
        let names = crate::credentials::named::normalize_secret_names(names)?;
        ensure!(
            crate::storage::db::queries::projects::set_secret_names(
                &self.database,
                principal.user_id(),
                project,
                &names
            )
            .await?,
            "That project isn't available to you."
        );
        Ok(())
    }
    pub async fn register(&self, principal: &Principal, path: &str) -> Result<ProjectDirectory> {
        ensure!(
            principal.is_admin(),
            "Project registration is not authorized."
        );
        ensure!(path.len() <= 4096, "Project path exceeds 4096 bytes.");
        ensure!(
            Path::new(path).is_absolute(),
            "Choose an absolute directory on this runtime."
        );
        #[cfg(not(unix))]
        anyhow::bail!("Project file grants are unavailable on this platform.");
        #[cfg(unix)]
        {
            let path = std::fs::canonicalize(path)?;
            let path = path
                .to_str()
                .context("Project path must be UTF-8.")?
                .to_owned();
            let (device, inode) = Directory::identity(&path)?;
            let id = data_encoding::HEXLOWER.encode(&Sha256::digest(format!(
                "{}\0{path}\0{device}\0{inode}",
                principal.user_id()
            )));
            let label = Path::new(&path)
                .file_name()
                .and_then(|v| v.to_str())
                .unwrap_or(&path)
                .to_owned();
            crate::storage::db::queries::projects::upsert_workspace(
                &self.database,
                &id,
                principal.user_id(),
                &label,
                &path,
                &device,
                &inode,
            )
            .await?;
            Ok(ProjectDirectory {
                id,
                label,
                path,
                record_id: None,
            })
        }
    }
    pub async fn list(&self, principal: &Principal) -> Result<Vec<ProjectDirectory>> {
        ensure!(principal.is_admin(), "Project access is not authorized.");
        let rows = crate::storage::db::queries::projects::list_workspaces(
            &self.database,
            principal.user_id(),
        )
        .await?;
        Ok(rows
            .into_iter()
            .map(|(id, label, path)| ProjectDirectory {
                id,
                label,
                path,
                record_id: None,
            })
            .collect())
    }
    pub async fn selected(&self, principal: &Principal) -> Result<Option<String>> {
        ensure!(principal.is_admin(), "Project access is not authorized.");
        crate::storage::db::queries::projects::selected_workspace(
            &self.database,
            principal.user_id(),
        )
        .await
    }
    /// Recheck the current role and grant, then open its recorded identity once.
    #[cfg(unix)]
    pub async fn open_authorized(&self, principal: &Principal, id: &str) -> Result<Directory> {
        ensure!(
            principal.is_admin()
                && crate::identity::IdentityService::new(self.database.clone())
                    .user_role(principal.user_id())
                    .await?
                    .as_deref()
                    == Some("admin"),
            "Project access is no longer authorized."
        );
        self.open_frozen(principal.user_id(), id).await
    }
    pub async fn authorize(&self, principal: &Principal, id: &str) -> Result<()> {
        ensure!(principal.is_admin(), "Project access is not authorized.");
        self.record(principal.user_id(), id).await?;
        Ok(())
    }
    pub async fn rename(
        &self,
        principal: &Principal,
        request: RenameProject,
    ) -> Result<ProjectSelection> {
        self.authorize(principal, &request.project.directory_id)
            .await?;
        let title = request.title.trim();
        if title.is_empty() {
            return Err(selection::InvalidProjectInput("Enter a project name.".into()).into());
        }
        if title.len() > 256 {
            return Err(
                selection::InvalidProjectInput("Choose a shorter project name.".into()).into(),
            );
        }
        let mut tx = self.database.write_transaction().await?;
        let saved = project_queries::rename_owned_project(
            &mut tx,
            principal.user_id(),
            &request.project,
            &request.expected_title,
            title,
        )
        .await?
        .context("The project changed or is no longer accessible.")?;
        tx.publish(
            principal.user_id(),
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar,
            },
        );
        tx.commit().await?;
        Ok(saved)
    }

    #[cfg(unix)]
    pub async fn forget(
        &self,
        principal: &Principal,
        authority: effect::LiveAuthority,
        request: ForgetProject,
    ) -> Result<ForgottenProject> {
        ensure!(request.valid(), "Choose a project from the list.");
        ensure!(principal.is_admin(), "Project access is not authorized.");
        authority().await?;
        let tx = self.database.write_transaction().await?;
        Self::forget_in(tx, principal, request).await
    }

    pub async fn forget_for_caller(
        caller: &crate::identity::caller::AuthenticatedCaller,
        request: ForgetProject,
    ) -> Result<ForgottenProject> {
        ensure!(request.valid(), "Choose a project from the list.");
        let mut tx = caller
            .resources()
            .store
            .database
            .write_transaction()
            .await?;
        caller.verify_in_transaction(&mut tx).await?;
        Self::forget_in(tx, caller.principal(), request).await
    }

    async fn forget_in(
        mut tx: crate::storage::db::Transaction<'_>,
        principal: &Principal,
        request: ForgetProject,
    ) -> Result<ForgottenProject> {
        let changed =
            project_queries::forget_owned_project(&mut tx, principal.user_id(), &request.project)
                .await?
                .context("The project changed or is no longer accessible.")?;
        if changed {
            tx.publish(
                principal.user_id(),
                AppEvent::DataChanged {
                    domain: ChangeDomain::Sidebar,
                },
            );
        }
        tx.commit().await?;
        Ok(ForgottenProject {
            project: request.project,
            visible: false,
        })
    }

    /// The project override only; `None` inherits the machine default.
    pub async fn bot_copy_method(
        &self,
        principal: &Principal,
        project: SavedProjectIdentity,
    ) -> Result<ProjectBotCopyMethod> {
        self.authorize(principal, &project.directory_id).await?;
        let mut tx = self.database.transaction().await?;
        let method = project_queries::saved_bot_copy_method(&mut tx, principal.user_id(), &project)
            .await?
            .context("The project is no longer accessible.")?
            .map(|key| {
                let method = CopyMethod::from_key(&key);
                ensure!(method.key() == key, "Unrecognized saved copy method.");
                Ok(method)
            })
            .transpose()?;
        tx.commit().await?;
        Ok(ProjectBotCopyMethod { project, method })
    }

    pub async fn set_bot_copy_method(
        &self,
        principal: &Principal,
        request: SaveProjectBotCopyMethod,
    ) -> Result<ProjectBotCopyMethod> {
        let SaveProjectBotCopyMethod {
            project,
            expected_method,
            method,
        } = request;
        self.authorize(principal, &project.directory_id).await?;
        let mut tx = self.database.write_transaction().await?;
        // Resolve the exact saved link under the writer lock, not from a previous read.
        project_queries::saved_bot_copy_method(&mut tx, principal.user_id(), &project)
            .await?
            .context("The project is no longer accessible.")?;
        ensure!(
            project_queries::set_bot_copy_method(
                &mut tx,
                principal.user_id(),
                &project.directory_id,
                expected_method.map(CopyMethod::key),
                method.map(CopyMethod::key),
            )
            .await?,
            "The project's copy method changed."
        );
        tx.publish(
            principal.user_id(),
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar,
            },
        );
        tx.commit().await?;
        Ok(ProjectBotCopyMethod { project, method })
    }
    async fn record(&self, principal: &str, id: &str) -> Result<(String, String, String)> {
        crate::storage::db::queries::projects::workspace_identity(&self.database, principal, id)
            .await?
            .context("Project is not authorized for this principal.")
    }
    /// The authorized project root path, after its recorded identity is checked
    /// against the directory on disk. External engines start in this directory.
    #[cfg(unix)]
    pub async fn frozen_root(&self, principal: &str, id: &str) -> Result<std::path::PathBuf> {
        let (path, device, inode) = self.record(principal, id).await?;
        Directory::open(&path, &device, &inode)?;
        Ok(std::path::PathBuf::from(path))
    }
    /// Principal and ID here must come from backend-persisted frozen run intent,
    /// never from agent tool arguments or an ambient selection/environment.
    #[cfg(unix)]
    pub async fn open_frozen(&self, principal: &str, id: &str) -> Result<Directory> {
        let (path, device, inode) = self.record(principal, id).await?;
        Directory::open(&path, &device, &inode)
    }
}
