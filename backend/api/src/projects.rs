//! Exposes project registration, selection and project editor, Git, listing and language requests.
//! `list_projects`, `register_project` and `open_project` are
//! the main entry points for choosing an authorized project on this runtime.
//! It does not implement directory access rules or file revision checks;
//! `kanto_runtime::projects` owns those rules.
// Existing directory RPC paths remain wire-compatible; domain code uses projects.
pub mod editor;
pub mod git;
pub mod language;
pub mod listing;

use dioxus::prelude::*;
#[cfg(feature = "server")]
use dioxus::server::axum::Extension;
use kanto_contracts::projects::{
    ForgetProject, ForgottenProject, OpenedProject, ProjectBotCopyMethod, ProjectDirectory,
    ProjectSelection, RenameProject, SaveProjectBotCopyMethod, SavedProjectIdentity,
};
#[cfg(feature = "server")]
use kanto_runtime::identity::Principal;

#[cfg(feature = "server")]
pub(crate) async fn service() -> Result<kanto_runtime::projects::Projects, ServerFnError> {
    let store = crate::resources::store().await.map_err(error)?;
    Ok(kanto_runtime::projects::Projects::new(
        store.database.clone(),
    ))
}
#[post("/api/workspaces/list", principal: Extension<Principal>)]
pub async fn list_projects() -> Result<Vec<ProjectDirectory>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        kanto_runtime::projects::selection::directories(&store.database, &principal)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the client invokes the authenticated backend")
}
#[post("/api/workspaces/register", principal: Extension<Principal>)]
pub async fn register_project(path: String) -> Result<ProjectDirectory, ServerFnError> {
    #[cfg(feature = "server")]
    {
        service()
            .await?
            .register(&principal, &path)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the client invokes the authenticated backend")
}
#[post("/api/workspaces/selected", principal: Extension<Principal>)]
pub async fn selected_project() -> Result<Option<String>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        service().await?.selected(&principal).await.map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the client invokes the authenticated backend")
}
#[post("/api/projects/open", principal: Extension<Principal>)]
pub async fn open_project(
    target: kanto_contracts::projects::ProjectTarget,
    chat_id: Option<i64>,
) -> Result<OpenedProject, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        // Selecting a project rebinds the chat's membership, so the chat's own
        // owners decide first: an administrator cannot unbind another's chat.
        if let Some(chat) = chat_id {
            crate::conversations::access::authorize_chat(&store.database, &principal, chat).await?;
        }
        let resolved = resolve_target(target.clone()).map_err(error)?;
        let selection = kanto_runtime::projects::selection::select(
            &store.database,
            &principal,
            resolved,
            chat_id,
        )
        .await
        .map_err(error)?;
        Ok(OpenedProject {
            target,
            chat_id,
            selection,
        })
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the client invokes the authenticated backend")
}

#[post("/api/projects/rename", principal: Extension<Principal>)]
pub async fn rename_project(request: RenameProject) -> Result<ProjectSelection, ServerFnError> {
    #[cfg(feature = "server")]
    {
        service()
            .await?
            .rename(&principal, request)
            .await
            .map_err(project_settings_error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the client invokes the authenticated backend")
}

#[post("/api/projects/forget", caller: Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn forget_project(request: ForgetProject) -> Result<ForgottenProject, ServerFnError> {
    #[cfg(feature = "server")]
    {
        kanto_runtime::projects::Projects::forget_for_caller(&caller, request)
            .await
            .map_err(project_settings_error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the client invokes the authenticated backend")
}

#[post("/api/projects/bot-copy-method/read", principal: Extension<Principal>)]
pub async fn project_bot_copy_method(
    request: SavedProjectIdentity,
) -> Result<ProjectBotCopyMethod, ServerFnError> {
    #[cfg(feature = "server")]
    {
        service()
            .await?
            .bot_copy_method(&principal, request)
            .await
            .map_err(project_settings_error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the client invokes the authenticated backend")
}

#[post("/api/projects/bot-copy-method/save", principal: Extension<Principal>)]
pub async fn save_project_bot_copy_method(
    request: SaveProjectBotCopyMethod,
) -> Result<ProjectBotCopyMethod, ServerFnError> {
    #[cfg(feature = "server")]
    {
        service()
            .await?
            .set_bot_copy_method(&principal, request)
            .await
            .map_err(project_settings_error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the client invokes the authenticated backend")
}

#[cfg(feature = "server")]
fn project_settings_error(err: anyhow::Error) -> ServerFnError {
    if err.is::<kanto_runtime::projects::selection::InvalidProjectInput>() {
        error(err)
    } else {
        ServerFnError::new("Open the project again.")
    }
}

/// User-supplied directory input is expanded and bounded at the ingress that
/// understands the machine's home directory. Database-stored locations are
/// already canonical absolute paths from `Projects::register`.
#[cfg(feature = "server")]
fn resolve_target(
    target: kanto_contracts::projects::ProjectTarget,
) -> anyhow::Result<kanto_contracts::projects::ProjectTarget> {
    use kanto_contracts::projects::ProjectTarget;
    use kanto_runtime::projects::selection::resolve_directory;
    Ok(match target {
        ProjectTarget::Directory(path) => ProjectTarget::Directory(resolve_directory(&path)?),
        ProjectTarget::Create { title, path } => ProjectTarget::Create {
            title,
            path: resolve_directory(&path)?,
        },
        other => other,
    })
}

#[cfg(feature = "server")]
fn error(error: anyhow::Error) -> ServerFnError {
    if let Some(input) =
        error.downcast_ref::<kanto_runtime::projects::selection::InvalidProjectInput>()
    {
        return ServerFnError::ServerError {
            code: 400,
            message: input.to_string(),
            details: None,
        };
    }
    ServerFnError::new(format!("{error:#}"))
}

#[post("/api/workspaces/chat/read", caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn chat_workspace(
    chat_id: i64,
) -> Result<Option<kanto_contracts::projects::ChatWorkspace>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let resources = crate::resources::current().map_err(error)?;
        kanto_runtime::projects::scratch::read(&resources, &caller, chat_id)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated client transport")
}

#[post("/api/workspaces/chat/prepare", caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn prepare_chat_workspace(
    request: kanto_contracts::projects::PrepareChatWorkspace,
) -> Result<kanto_contracts::projects::ChatWorkspace, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let resources = crate::resources::current().map_err(error)?;
        kanto_runtime::projects::scratch::prepare(&resources, &caller, request)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated client transport")
}
