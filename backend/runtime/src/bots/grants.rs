//! Which folders a bot may use. A grant names a registered project and says
//! whether the bot works in that folder itself or in its own copy.
use super::copies;
use crate::identity::Principal;
use crate::projects::Projects;
use crate::storage::db::{queries, Database};
use anyhow::{bail, Context, Result};
use kanto_contracts::bots::{Bot, BotProjects, GrantMode};
use kanto_contracts::projects::ProjectDirectory;
use std::path::{Path, PathBuf};

/// One project a bot can reach. `path` is the project folder for a live grant
/// and the bot's copy for a copy grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantedRoot {
    pub project_id: String,
    pub name: String,
    pub path: PathBuf,
    pub mode: GrantMode,
}

/// Where a bot's copy of one project lives.
pub fn copy_path(data_dir: &Path, bot_id: &str, project_id: &str) -> PathBuf {
    data_dir
        .join("bots")
        .join(bot_id)
        .join("projects")
        .join(project_id)
}

/// The principal for a user's project reads, with the role read now.
pub(crate) async fn principal_of(database: &Database, user_id: &str) -> Result<Principal> {
    let role = crate::identity::IdentityService::new(database.clone())
        .user_role(user_id)
        .await?
        .context("Project access is not authorized.")?;
    Ok(Principal::verified(user_id.to_owned(), role))
}

/// Each project a bot's grants reach, with its live record. A grant to a project
/// that no longer exists reaches nothing, so no cleanup is needed.
pub(crate) async fn reachable(
    projects: &Projects,
    principal: &Principal,
    bot: &Bot,
) -> Result<Vec<(ProjectDirectory, GrantMode)>> {
    let available = projects.list(principal).await?;
    Ok(match &bot.projects {
        BotProjects::Some(grants) => grants
            .iter()
            .filter_map(|grant| {
                available
                    .iter()
                    .find(|project| project.id == grant.project_id)
                    .map(|project| (project.clone(), grant.mode))
            })
            .collect(),
        BotProjects::All { copy } => {
            let mode = if *copy {
                GrantMode::Copy
            } else {
                GrantMode::Live
            };
            available
                .into_iter()
                .map(|project| (project, mode))
                .collect()
        }
    })
}

/// The one reachable project with this id, or the refusal a run receives.
pub(super) async fn find_grant(
    projects: &Projects,
    principal: &Principal,
    bot: &Bot,
    project_id: &str,
) -> Result<(ProjectDirectory, GrantMode)> {
    reachable(projects, principal, bot)
        .await?
        .into_iter()
        .find(|(project, _)| project.id == project_id)
        .ok_or_else(|| anyhow::anyhow!("This bot can't use that project."))
}

/// The folders this bot can read and write, for its grants right now. Copy
/// paths are named here; the copies themselves are made on first use.
pub async fn granted_roots(
    projects: &Projects,
    principal: &Principal,
    bot: &Bot,
    data_dir: &Path,
) -> Result<Vec<GrantedRoot>> {
    Ok(reachable(projects, principal, bot)
        .await?
        .into_iter()
        .map(|(project, mode)| GrantedRoot {
            path: match mode {
                GrantMode::Live => PathBuf::from(&project.path),
                GrantMode::Copy => copy_path(data_dir, &bot.id, &project.id),
            },
            project_id: project.id,
            name: project.label,
            mode,
        })
        .collect())
}

/// Refuse a run in a project this bot is not granted. Admission calls this
/// before it writes any run state.
pub async fn ensure_granted(
    database: &Database,
    principal: &Principal,
    bot: &Bot,
    project_id: &str,
) -> Result<()> {
    let projects = Projects::new(database.clone());
    let project = projects
        .list(principal)
        .await?
        .into_iter()
        .find(|project| project.id == project_id);
    let granted = reachable(&projects, principal, bot)
        .await?
        .iter()
        .any(|(project, _)| project.id == project_id);
    match project {
        Some(_) if granted => Ok(()),
        Some(project) => bail!("This bot can't use {}.", project.label),
        None => bail!("This bot can't use that project."),
    }
}

/// The folder a run starts in for one granted project. A copy grant makes the
/// copy on first use and records its identity, so later calls can check it.
#[cfg(unix)]
pub async fn start_directory(
    database: &Database,
    data_dir: &Path,
    user_id: &str,
    bot: &Bot,
    project_id: &str,
) -> Result<crate::projects::Directory> {
    let principal = principal_of(database, user_id).await?;
    let projects = Projects::new(database.clone());
    let (project, mode) = find_grant(&projects, &principal, bot, project_id).await?;
    match mode {
        GrantMode::Live => projects.open_frozen(user_id, &project.id).await,
        GrantMode::Copy => {
            // Copies are made one at a time, so concurrent first runs cannot race.
            let _creating = copies::CREATION.lock().await;
            // A recorded copy is reopened only if it is still the folder recorded for it.
            if let Some((path, device, inode)) =
                queries::bots::copy_of(database, &bot.id, &project.id).await?
            {
                return crate::projects::Directory::open(&path, &device, &inode);
            }
            // The registered project itself must still be the folder it was registered as.
            projects.open_frozen(user_id, &project.id).await?;
            let path = copies::create(database, data_dir, bot, &project).await?;
            let path = path_text(&path)?;
            let (device, inode) = crate::projects::Directory::identity(path)?;
            queries::bots::save_copy(
                database,
                user_id,
                &bot.id,
                &project.id,
                (path, device.as_str(), inode.as_str()),
            )
            .await?;
            crate::projects::Directory::open(path, &device, &inode)
        }
    }
}

/// The folder a run starts in for one project: the project's own checked
/// directory, or for a bot run the folder its grant names (its copy is made on
/// first use).
#[cfg(unix)]
pub async fn frozen_directory(
    database: &Database,
    data_dir: &Path,
    user_id: &str,
    request: &crate::runs::context::AdmittedRunRequest,
    project_id: &str,
) -> Result<crate::projects::Directory> {
    let Some(bot_id) = request.bot_id.as_deref() else {
        return Projects::new(database.clone())
            .open_frozen(user_id, project_id)
            .await;
    };
    let bot = queries::bots::by_id(database, user_id, bot_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("This bot is not available."))?;
    // Making a copy runs git, which runs the checkout programs the repository names,
    // so only a run that may run commands can make one.
    let principal = principal_of(database, user_id).await?;
    let projects = Projects::new(database.clone());
    let (project, mode) = find_grant(&projects, &principal, &bot, project_id).await?;
    if mode == GrantMode::Copy
        && queries::bots::copy_of(database, &bot.id, &project.id)
            .await?
            .is_none()
    {
        let scope = crate::policy::access::captured(request)?;
        anyhow::ensure!(
            crate::policy::access::permits(scope, crate::policy::access::Effect::HostCommand),
            "This bot's copy of the project can't be made by a run without command access. Start a run that can run commands there."
        );
    }
    start_directory(database, data_dir, user_id, &bot, project_id).await
}

/// The folder a bot run uses right now for one project, from its current grant.
/// A live grant is the project folder; a copy grant reopens the recorded copy.
#[cfg(unix)]
pub async fn current_directory(
    database: &Database,
    user_id: &str,
    bot_id: &str,
    project_id: &str,
) -> Result<crate::projects::Directory> {
    let principal = principal_of(database, user_id).await?;
    let bot = queries::bots::by_id(database, user_id, bot_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("This bot is not available."))?;
    let projects = Projects::new(database.clone());
    let (project, mode) = find_grant(&projects, &principal, &bot, project_id).await?;
    match mode {
        GrantMode::Live => projects.open_frozen(user_id, &project.id).await,
        GrantMode::Copy => {
            let (path, device, inode) = queries::bots::copy_of(database, &bot.id, &project.id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("This bot's copy of the project is missing."))?;
            crate::projects::Directory::open(&path, &device, &inode)
        }
    }
}

/// The folder of one recorded copy, when it is still the folder recorded for it.
#[cfg(unix)]
pub async fn verified_copy(
    database: &Database,
    bot_id: &str,
    project_id: &str,
) -> Result<Option<PathBuf>> {
    let Some((path, device, inode)) = queries::bots::copy_of(database, bot_id, project_id).await?
    else {
        return Ok(None);
    };
    crate::projects::Directory::open(&path, &device, &inode)
        .context("This bot's copy is no longer the folder it was made as.")?;
    Ok(Some(PathBuf::from(path)))
}

#[cfg(not(unix))]
pub async fn verified_copy(
    _database: &Database,
    _bot_id: &str,
    _project_id: &str,
) -> Result<Option<PathBuf>> {
    bail!("Bot copies are unavailable on this platform.")
}

#[cfg(unix)]
fn path_text(path: &Path) -> Result<&str> {
    path.to_str().context("Bot copy paths must be UTF-8.")
}
