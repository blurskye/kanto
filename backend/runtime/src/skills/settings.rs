//! The Skills settings operations. Each one checks the caller is an
//! administrator and resolves "This project" from a project directory the
//! caller may use, then hands the file work to `store`.
use super::{store, Locations};
use crate::identity::{IdentityService, Principal};
use crate::projects::Directory;
use crate::storage::db::{
    queries::{projects, skills as queries},
    Database,
};
use anyhow::{ensure, Context};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use kanto_contracts::skills::{
    FileAgent, InstallSkill, SetSkillEnabled, SkillListingEntry, SkillListingPage,
    SkillListingRequest, SkillListingScope, SkillPreview, SkillScope, SkillSource, SkillTarget,
    TransferSkill,
};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::PathBuf};

#[derive(Default, Serialize, Deserialize)]
struct SkillSeek {
    /// None is the personal group. A directory ID is never used as a path.
    directory: Option<String>,
    after: Option<(String, u8)>,
}

pub struct SkillSettings {
    database: Database,
    data_dir: PathBuf,
}

impl SkillSettings {
    pub fn new(database: Database, data_dir: PathBuf) -> Self {
        Self { database, data_dir }
    }

    async fn locations(
        &self,
        principal: &Principal,
        project_directory_id: Option<&str>,
    ) -> anyhow::Result<Locations> {
        ensure!(
            principal.is_admin(),
            "Skills require an enabled administrator."
        );
        let mut locations = Locations::current(&self.data_dir, None);
        if let Some(id) = project_directory_id {
            let dir = crate::projects::Projects::new(self.database.clone())
                .open_authorized(principal, id)
                .await?;
            let path = crate::projects::selection::directories(&self.database, principal)
                .await?
                .into_iter()
                .find(|directory| directory.id == id)
                .map(|directory| PathBuf::from(directory.path))
                .ok_or_else(|| anyhow::anyhow!("Project is not authorized for this principal."))?;
            locations.opened_project = Some(super::files::Root::from_directory(path.clone(), dir));
            locations.project = Some(path);
        }
        Ok(locations)
    }

    /// Lists copies in one registered directory or the personal locations at a time.
    /// Each directory is reauthorized on resume; a removed grant cannot be read.
    pub async fn list_page(
        &self,
        principal: &Principal,
        request: SkillListingRequest,
    ) -> anyhow::Result<SkillListingPage> {
        self.list_page_at(principal, request, Locations::current(&self.data_dir, None))
            .await
    }

    pub(super) async fn list_page_at(
        &self,
        principal: &Principal,
        request: SkillListingRequest,
        mut locations: Locations,
    ) -> anyhow::Result<SkillListingPage> {
        use SkillListingScope::{AllProjects, Personal, Project};

        let identity = IdentityService::new(self.database.clone());
        ensure!(
            principal.is_admin()
                && identity.user_role(principal.user_id()).await?.as_deref() == Some("admin"),
            "Only an administrator can open Skills."
        );
        let limit = usize::from(request.limit);
        ensure!(
            (1..=100).contains(&limit),
            "Choose between 1 and 100 copies."
        );
        let seek: SkillSeek = match request.cursor {
            Some(cursor) => {
                let invalid = "Open Skills again to start over.";
                ensure!(cursor.len() <= 512, invalid);
                let bytes = URL_SAFE_NO_PAD.decode(cursor).ok().context(invalid)?;
                serde_json::from_slice(&bytes).ok().context(invalid)?
            }
            None => SkillSeek {
                directory: match &request.scope {
                    Project(id) => Some(id.clone()),
                    _ => None,
                },
                after: None,
            },
        };
        ensure!(
            match &request.scope {
                Personal => seek.directory.is_none(),
                Project(id) => seek.directory.as_ref() == Some(id),
                AllProjects => true,
            },
            "Open Skills again to start over."
        );

        // These are the installation owner's machine folders, not folders shared
        // with another administrator. This installation has one personal location set.
        let personal = (seek.directory.is_none() || matches!(&request.scope, Project(_)))
            && identity.owner_user_id().await?.as_deref() == Some(principal.user_id());
        let mut current = None;
        let mut next_directory = None;
        let mut after = seek.after;
        let mut project_readable = false;
        if seek.directory.is_some() || request.scope == AllProjects {
            let at_or_after = seek.directory.as_deref().unwrap_or_default();
            let mut rows =
                projects::skill_directories(&self.database, principal.user_id(), at_or_after)
                    .await?
                    .into_iter();
            if seek.directory.is_some() {
                current = rows.next();
                if let Project(id) = &request.scope {
                    ensure!(
                        current.as_ref().is_some_and(|row| &row.directory_id == id),
                        "Choose a project you can open."
                    );
                } else {
                    next_directory = rows.next().map(|row| row.directory_id);
                    if current.as_ref().map(|row| &row.directory_id) != seek.directory.as_ref() {
                        after = None;
                    }
                }
                if let Some(row) = &current {
                    match Directory::open(&row.path, &row.device, &row.inode) {
                        Ok(directory) => {
                            locations.opened_project = Some(super::files::Root::from_directory(
                                PathBuf::from(&row.path),
                                directory,
                            ));
                            project_readable = true;
                        }
                        Err(_) if request.scope == AllProjects => {}
                        Err(_) => anyhow::bail!("Open the project again to use its skills."),
                    }
                }
            } else {
                next_directory = rows.next().map(|row| row.directory_id);
            }
        }

        let mut scopes = Vec::with_capacity(2);
        if project_readable {
            scopes.push(SkillScope::Project);
        }
        if personal {
            scopes.push(SkillScope::Personal);
        }
        let directory_id = current.as_ref().map(|row| row.directory_id.clone());
        let mut entries = tokio::task::spawn_blocking(move || {
            let mut entries = Vec::with_capacity(limit + 1);
            'skills: for view in super::list_scopes(&locations, &HashSet::new(), &scopes) {
                for copy in view.copies {
                    let precedence = u8::from(copy.scope == SkillScope::Personal);
                    if after.as_ref().is_some_and(|(last, rank)| {
                        (view.name.as_str(), precedence) <= (last.as_str(), *rank)
                    }) {
                        continue;
                    }
                    let project = current
                        .as_ref()
                        .filter(|_| copy.scope == SkillScope::Project);
                    entries.push(SkillListingEntry {
                        target: SkillTarget {
                            name: view.name.clone(),
                            scope: copy.scope,
                            project_directory_id: project.map(|row| row.directory_id.clone()),
                        },
                        project_id: project.and_then(|row| row.project_id),
                        path: copy.path,
                        precedence,
                        description: view.description.clone(),
                        enabled: view.enabled,
                        updatable: copy.updatable,
                    });
                    if entries.len() > limit {
                        break 'skills;
                    }
                }
            }
            entries
        })
        .await?;
        let next = if entries.len() > limit {
            entries.truncate(limit);
            entries.last().map(|entry| SkillSeek {
                directory: directory_id,
                after: Some((entry.target.name.clone(), entry.precedence)),
            })
        } else {
            next_directory.map(|id| SkillSeek {
                directory: Some(id),
                after: None,
            })
        };
        let disabled = queries::disabled_on_page(&self.database, &entries).await?;
        for entry in &mut entries {
            entry.enabled = !disabled.contains(&entry.target.name);
        }
        Ok(SkillListingPage {
            entries,
            next_cursor: next
                .map(|seek| serde_json::to_vec(&seek).map(|bytes| URL_SAFE_NO_PAD.encode(bytes)))
                .transpose()?,
        })
    }

    pub async fn file_agents(
        &self,
        principal: &Principal,
        project_directory_id: Option<String>,
    ) -> anyhow::Result<Vec<FileAgent>> {
        let locations = self
            .locations(principal, project_directory_id.as_deref())
            .await?;
        Ok(tokio::task::spawn_blocking(move || crate::agent_files::load(&locations)).await?)
    }

    pub async fn preview(
        &self,
        principal: &Principal,
        source: SkillSource,
    ) -> anyhow::Result<Vec<SkillPreview>> {
        let locations = self.locations(principal, None).await?;
        store::preview(&locations, &source.source).await
    }

    fn changed(&self, principal: &Principal) {
        use kanto_contracts::events::{AppEvent, ChangeDomain};
        self.database.signals().publish(
            principal.user_id(),
            AppEvent::DataChanged {
                domain: ChangeDomain::Configuration,
            },
        );
    }

    pub async fn install(
        &self,
        principal: &Principal,
        request: InstallSkill,
    ) -> anyhow::Result<()> {
        let locations = self
            .locations(principal, request.project_directory_id.as_deref())
            .await?;
        store::install(&locations, &request.source, &request.name, request.scope).await?;
        self.changed(principal);
        Ok(())
    }

    pub async fn update(&self, principal: &Principal, target: SkillTarget) -> anyhow::Result<()> {
        let locations = self
            .locations(principal, target.project_directory_id.as_deref())
            .await?;
        store::update(&locations, &target.name, target.scope).await?;
        self.changed(principal);
        Ok(())
    }

    pub async fn remove(&self, principal: &Principal, target: SkillTarget) -> anyhow::Result<()> {
        let locations = self
            .locations(principal, target.project_directory_id.as_deref())
            .await?;
        store::remove(&locations, &target.name, target.scope).await?;
        self.changed(principal);
        Ok(())
    }

    pub async fn transfer(
        &self,
        principal: &Principal,
        request: TransferSkill,
    ) -> anyhow::Result<()> {
        let locations = self
            .locations(principal, request.project_directory_id.as_deref())
            .await?;
        store::transfer(
            &locations,
            &request.name,
            request.from,
            request.to,
            request.remove_original,
        )
        .await?;
        self.changed(principal);
        Ok(())
    }

    pub async fn set_enabled(
        &self,
        principal: &Principal,
        request: SetSkillEnabled,
    ) -> anyhow::Result<()> {
        ensure!(
            principal.is_admin(),
            "Skills require an enabled administrator."
        );
        ensure!(
            super::valid_name(&request.name),
            "That is not a valid skill name."
        );
        queries::set_skill_enabled(&self.database, &request.name, request.enabled).await?;
        self.changed(principal);
        Ok(())
    }
}
