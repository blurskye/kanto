//! Shared HTTP/Iroh ingress for explicitly confirmed chat actions.
use dioxus::prelude::*;
use kanto_contracts::conversations::edit::ChatEdit;

#[post("/api/conversations/edit", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn edit_chat(request: ChatEdit) -> Result<(), ServerFnError> {
    #[cfg(feature = "server")]
    {
        let reject = |code, message: &str| ServerFnError::ServerError {
            code,
            message: message.into(),
            details: None,
        };
        if !principal.is_admin() {
            return Err(reject(403, "Chat editing is not authorized."));
        }
        if !request.valid() {
            return Err(reject(400, "Use a chat name of 1–80 characters."));
        }
        let store = crate::resources::store()
            .await
            .map_err(|_| reject(503, "Chat storage is unavailable."))?;
        crate::conversations::access::authorize_chat(&store.database, &principal, request.chat_id)
            .await?;
        if !kanto_runtime::conversations::edit::apply(&store, &principal, &request)
            .await
            .map_err(|_| {
                reject(
                    503,
                    "Chat change was not confirmed. Reload before retrying.",
                )
            })?
        {
            return Err(reject(409, "The chat changed, or active/linked work prevents deletion. Reload before retrying."));
        }
        Ok(())
    }
    #[cfg(not(feature = "server"))]
    unreachable!("generated transport")
}
