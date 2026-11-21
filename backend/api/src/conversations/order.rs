//! Persistent order for the existing administrator-shared chat sidebar.
use dioxus::prelude::*;
use kanto_contracts::conversations::sessions::ChatProjectChange;
#[cfg(feature = "server")]
use kanto_runtime::conversations::order as repository;
#[cfg(feature = "server")]
pub(crate) use repository::migrate;

#[post("/api/conversations/project", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn move_chat(request: ChatProjectChange) -> Result<(), ServerFnError> {
    #[cfg(feature = "server")]
    {
        if !principal.is_admin() {
            return Err(rejected(403, "Chat organization is not authorized."));
        }
        if !request.valid() {
            return Err(rejected(400, "Invalid chat project."));
        }
        let store = crate::resources::store()
            .await
            .map_err(|_| rejected(503, "Chat storage is unavailable."))?;
        // Moving a chat rebinds its membership, so the chat's own owners decide first.
        crate::conversations::access::authorize_chat(&store.database, &principal, request.chat_id)
            .await?;
        if !repository::move_chat(&store.database, &principal, &request)
            .await
            .map_err(|_| {
                rejected(
                    503,
                    "Chat project was not confirmed. Reload before retrying.",
                )
            })?
        {
            return Err(rejected(
                409,
                "The chat or authorized project changed. Reload before moving it.",
            ));
        }
        Ok(())
    }
    #[cfg(not(feature = "server"))]
    unreachable!("generated transport")
}
#[post("/api/conversations/page", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn chat_page(
    request: kanto_contracts::conversations::browse::ChatPageRequest,
) -> Result<kanto_contracts::conversations::browse::ChatPage, ServerFnError> {
    #[cfg(feature = "server")]
    {
        if !principal.is_admin() {
            return Err(rejected(403, "Chat browsing is not authorized."));
        }
        if !request.valid() {
            return Err(rejected(400, "Invalid chat page."));
        }
        let store = crate::resources::store()
            .await
            .map_err(|_| rejected(503, "Chat storage is unavailable."))?;
        repository::page(&store.database, &principal, &request)
            .await
            .map_err(|_| rejected(503, "Could not load chats."))?
            .ok_or_else(|| rejected(409, "Chat order changed. Refresh the list."))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("generated transport")
}

#[post("/api/conversations/place", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn place_chat(
    request: kanto_contracts::conversations::browse::ChatPlacement,
) -> Result<i64, ServerFnError> {
    #[cfg(feature = "server")]
    {
        if !principal.is_admin() {
            return Err(rejected(403, "Chat organization is not authorized."));
        }
        if !request.valid() {
            return Err(rejected(400, "Invalid chat placement."));
        }
        let store = crate::resources::store()
            .await
            .map_err(|_| rejected(503, "Chat storage is unavailable."))?;
        repository::place(&store.database, &principal, &request)
            .await
            .map_err(|_| rejected(503, "Chat order was not confirmed."))?
            .ok_or_else(|| rejected(409, "Chat order changed. Refresh before reordering."))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("generated transport")
}

#[cfg(feature = "server")]
fn rejected(code: u16, message: &str) -> ServerFnError {
    ServerFnError::ServerError {
        code,
        message: message.into(),
        details: None,
    }
}
