//! Auto selects an already registered grant once, then persists it with chat membership.
use crate::identity::Principal;
use crate::projects::lease::{bind_selected, selected_id};
use crate::projects::Projects;
use crate::runs::context::AdmittedRunRequest;
use crate::storage::db::Database;
use anyhow::Context;
use kanto_contracts::conversations::sessions::StoredProject;
use kanto_contracts::projects::{ProjectDirectory, ProjectSelection, ProjectTarget};

#[derive(Debug)]
pub struct InvalidProjectInput(pub String);
impl std::fmt::Display for InvalidProjectInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for InvalidProjectInput {}

fn validate_directory(path: &str) -> anyhow::Result<()> {
    if !std::path::Path::new(path).is_absolute() {
        return Err(
            InvalidProjectInput("Project directory must be an absolute path.".into()).into(),
        );
    }
    if !std::path::Path::new(path).is_dir() {
        return Err(InvalidProjectInput(format!("Folder {path} doesn't exist or isn't a directory on this machine. Choose an existing folder.")).into());
    }
    Ok(())
}

pub async fn choices(
    database: &Database,
    principal: &str,
    id: Option<i64>,
) -> anyhow::Result<Vec<ProjectSelection>> {
    anyhow::ensure!(
        crate::identity::IdentityService::new(database.clone())
            .user_role(principal)
            .await?
            .as_deref()
            == Some("admin"),
        "Project access is not authorized."
    );
    Ok(crate::storage::db::queries::projects::choices(database, principal, id).await?)
}

/// Authorized project records for a verified principal.
pub async fn list(
    database: &Database,
    principal: &Principal,
) -> anyhow::Result<Vec<StoredProject>> {
    anyhow::ensure!(principal.is_admin(), "Project access is not authorized.");
    list_for_run(database, principal.user_id()).await
}

pub async fn list_for_run(
    database: &Database,
    principal: &str,
) -> anyhow::Result<Vec<StoredProject>> {
    anyhow::ensure!(
        crate::identity::IdentityService::new(database.clone())
            .user_role(principal)
            .await?
            .as_deref()
            == Some("admin"),
        "Project access is not authorized."
    );
    Ok(crate::storage::db::queries::projects::list_authorized(database, principal).await?)
}

/// Authorized directories with their owning project record. Admission uses this
/// to freeze a directory binding and its project membership atomically.
pub async fn directories(
    database: &Database,
    principal: &Principal,
) -> anyhow::Result<Vec<ProjectDirectory>> {
    let mut rows = Projects::new(database.clone()).list(principal).await?;
    let links =
        crate::storage::db::queries::projects::directory_links(database, principal.user_id())
            .await?;
    for row in &mut rows {
        row.record_id = links
            .iter()
            .find(|(id, _)| id == &row.id)
            .map(|(_, project)| *project);
    }
    Ok(rows)
}

pub async fn for_chat(
    database: &Database,
    principal: &str,
    chat: i64,
) -> anyhow::Result<ProjectSelection> {
    let id = crate::storage::db::queries::conversations::chat_project_id(database, chat).await?;
    match id {
        Some(id) => choices(database, principal, Some(id))
            .await?
            .pop()
            .context("Chat project is unavailable or not authorized."),
        None => Ok(ProjectSelection {
            record: None,
            directory: None,
        }),
    }
}

/// Interactive project selection: one verified administrator binds a chat
/// membership and an authorized directory in one transaction. Paths arrive
/// already resolved by the ingress input boundary; project locations stored by
/// `Projects::register` are canonical absolute paths at rest.
pub async fn select(
    database: &Database,
    principal: &Principal,
    target: ProjectTarget,
    chat_id: Option<i64>,
) -> anyhow::Result<ProjectSelection> {
    anyhow::ensure!(principal.is_admin(), "Project selection is not authorized.");
    anyhow::ensure!(chat_id.is_none_or(|id| id > 0), "Invalid chat.");
    let service = Projects::new(database.clone());
    let projects = list(database, principal).await?;
    let rows = directories(database, principal).await?;
    let (requested, mut project_directory, title) = match target {
        ProjectTarget::Default => (None, None, None),
        ProjectTarget::Saved(id) => {
            let project = projects
                .iter()
                .find(|p| p.id == id)
                .context("Project is unavailable or not authorized.")?;
            let project_directory = if let Some(row) = rows.iter().find(|w| w.record_id == Some(id))
            {
                #[cfg(unix)]
                {
                    service.open_frozen(principal.user_id(), &row.id).await?;
                }
                row.clone()
            } else {
                let path = project.location.as_deref().context(
                    "This project has no directory. Set its directory before opening it.",
                )?;
                service.register(principal, path).await.with_context(|| {
                    format!("Cannot open project directory {path} on this machine")
                })?
            };
            (Some(id), Some(project_directory), None)
        }
        ProjectTarget::Registered(id) => {
            let row = rows
                .iter()
                .find(|w| w.id == id)
                .context("Project directory is not authorized.")?
                .clone();
            #[cfg(unix)]
            {
                service.open_frozen(principal.user_id(), &row.id).await?;
            }
            (row.record_id, Some(row), None)
        }
        ProjectTarget::Directory(path) => {
            validate_directory(&path)?;
            (None, Some(service.register(principal, &path).await?), None)
        }
        ProjectTarget::Create { title, path } => {
            let title = project_name(&title)?;
            validate_directory(&path)?;
            (
                None,
                Some(service.register(principal, &path).await?),
                Some(title),
            )
        }
    };
    // Directory registration can leave a prepared grant if a later operation fails.
    // Selection and membership themselves commit together; do not retry on failure.
    let mut tx = database.write_transaction().await?;
    let project = if let Some(ref mut project_directory) = project_directory {
        let project = link(
            &mut tx,
            principal,
            project_directory,
            requested,
            title.as_deref(),
        )
        .await?;
        crate::storage::db::queries::projects::set_selected_workspace(
            &mut tx,
            principal.user_id(),
            &project_directory.id,
        )
        .await?;
        Some(project)
    } else {
        crate::storage::db::queries::projects::clear_selected_workspace(
            &mut tx,
            principal.user_id(),
        )
        .await?;
        None
    };
    if let Some(chat) = chat_id {
        // The chat's bot, task and project owners decide who may move it. The check
        // runs in this transaction so the membership write cannot race past it.
        crate::storage::db::queries::settings_context_memory::authorize(
            &mut tx,
            principal.user_id(),
            Some(chat),
        )
        .await
        .context("Chat is unavailable or not authorized.")?;
        let changed = crate::storage::db::queries::conversations::set_chat_project(
            &mut tx,
            project.as_ref().map(|p| p.id),
            chat,
        )
        .await?;
        anyhow::ensure!(changed == 1, "Chat no longer exists.");
    }
    tx.commit().await?;
    Ok(ProjectSelection {
        record: project,
        directory: project_directory,
    })
}

/// Agent-facing project creation. It makes the same directory grant and owned project record as
/// the Create project form, but leaves the user's selected project and every chat unchanged.
pub async fn create(
    database: &Database,
    principal: &Principal,
    title: &str,
    path: &str,
) -> anyhow::Result<ProjectSelection> {
    anyhow::ensure!(principal.is_admin(), "Project creation is not authorized.");
    let title = project_name(title)?;
    let path = resolve_directory(path)?;
    anyhow::ensure!(
        std::path::Path::new(&path).is_dir(),
        "Folder {path} doesn't exist on this machine. Create it first, then try again."
    );
    list_for_run(database, principal.user_id()).await?;
    let mut directory = Projects::new(database.clone())
        .register(principal, &path)
        .await?;
    let mut tx = database.write_transaction().await?;
    let project = link(&mut tx, principal, &mut directory, None, Some(&title)).await?;
    tx.commit().await?;
    Ok(ProjectSelection {
        record: Some(project),
        directory: Some(directory),
    })
}

/// Expands `~` and `~/…` to this machine's home directory. Other paths are returned trimmed; the
/// directory grant itself requires an absolute path.
pub fn resolve_directory(path: &str) -> anyhow::Result<String> {
    let path = path.trim();
    if path.len() > 4096 {
        return Err(InvalidProjectInput("Project directory exceeds 4096 bytes.".into()).into());
    }
    if path == "~" || path.starts_with("~/") {
        let home = dirs::home_dir()
            .context("This machine's home directory is unavailable; use an absolute path.")?;
        let path = if path == "~" {
            home
        } else {
            home.join(&path[2..])
        };
        return Ok(path
            .to_str()
            .context("Project directory must be UTF-8.")?
            .to_owned());
    }
    Ok(path.to_owned())
}

fn project_name(title: &str) -> anyhow::Result<String> {
    let title = title.trim();
    if title.is_empty() || title.len() > 256 {
        return Err(InvalidProjectInput("Project name must be 1–256 bytes.".into()).into());
    }
    Ok(title.to_owned())
}

/// Links an authorized directory to its project, creating an owned project record when the
/// directory has none. A directory already linked to a differently named project is refused.
pub(crate) async fn link(
    tx: &mut crate::storage::db::Transaction<'_>,
    principal: &Principal,
    directory: &mut ProjectDirectory,
    requested: Option<i64>,
    title: Option<&str>,
) -> anyhow::Result<StoredProject> {
    use crate::storage::db::queries::projects as project_queries;
    crate::storage::db::queries::settings_context_memory::authorize(tx, principal.user_id(), None)
        .await
        .context("Project access is no longer authorized.")?;
    let linked = project_queries::linked_project(tx, principal.user_id(), &directory.id).await?;
    if let (Some(requested), Some(linked)) = (requested, linked) {
        anyhow::ensure!(
            requested == linked,
            "This directory already belongs to another project."
        );
    }
    let id = if let Some(id) = requested.or(linked) {
        id
    } else {
        project_queries::create_owned_project(
            tx,
            title.unwrap_or(&directory.label),
            &directory.path,
            principal.user_id(),
        )
        .await?
    };
    let row = project_queries::authorized_project(tx, id, principal.user_id())
        .await?
        .context("You no longer have access to this project.")?;
    anyhow::ensure!(
        title.is_none_or(|title| title == row.0),
        "This directory already belongs to project {}. Open that project instead.",
        row.0
    );
    project_queries::bind_directory(tx, principal.user_id(), id, &directory.id).await?;
    directory.record_id = Some(id);
    Ok(StoredProject {
        id,
        title: row.0,
        location: row.1,
    })
}

#[cfg(unix)]
pub async fn choose(
    database: &Database,
    request: &AdmittedRunRequest,
    run: &str,
    id: i64,
) -> anyhow::Result<ProjectSelection> {
    let principal = request
        .execution_principal
        .as_deref()
        .context("Run has no project authority.")?;
    let selection = choices(database, principal, Some(id))
        .await?
        .pop()
        .context("Project is unavailable or not authorized.")?;
    let directory = selection.directory.as_ref().context(
        "This project has no registered directory. Open it once in Project to authorize its directory.",
    )?;
    anyhow::ensure!(
        selected_id()?
            .as_ref()
            .is_none_or(|current| current == &directory.id),
        "This run already chose a project. It cannot switch directories."
    );
    let (_, original, _, _, _) =
        crate::storage::db::queries::runs::agent_run_execution(database, run)
            .await?
            .context("Run is unavailable.")?;
    let frozen = AdmittedRunRequest::decode_stored_snapshot(&original)?;
    anyhow::ensure!(
        frozen.execution_principal == request.execution_principal
            && frozen.chat_id == request.chat_id,
        "Run authority does not match."
    );
    anyhow::ensure!(
        frozen
            .project_directory_id
            .as_ref()
            .is_none_or(|current| current == &directory.id),
        "This run already chose a project. It cannot switch directories."
    );
    anyhow::ensure!(
        frozen.project_directory_id.is_some(),
        "Select this project before starting a new run so its hooks, instructions and Skills are captured."
    );
    let opened = Projects::new(database.clone())
        .open_frozen(principal, &directory.id)
        .await?;
    bind_selected(directory.id.clone(), opened)?;
    Ok(selection)
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;

#[cfg(test)]
mod input_tests {
    use super::*;
    #[test]
    fn invalid_names_and_folders_have_distinct_safe_input_errors() {
        let name = project_name(&"é".repeat(129)).unwrap_err();
        assert!(name.is::<InvalidProjectInput>());
        assert_eq!(name.to_string(), "Project name must be 1–256 bytes.");
        let missing = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let folder = validate_directory(missing.to_str().unwrap()).unwrap_err();
        assert!(folder.is::<InvalidProjectInput>());
        assert!(folder.to_string().contains("Choose an existing folder"));
    }
}
