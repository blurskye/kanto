//! Exposes chat history, sidebar records, saved agent profiles and app preferences.
//! `list_chats`, `create_chat`, `load_chat`, `list_projects` and `list_agents`
//! are the main read and creation entry points.
//! It does not own database queries or execute sidebar task notes; runtime domain
//! modules own persistence, and revisioned settings changes use `configuration`.
#[cfg(feature = "server")]
use dioxus::prelude::dioxus_server;
use dioxus::prelude::{dioxus_fullstack, post, ServerFnError};
pub use kanto_contracts::configuration::{AppPreferences, StoredAgent};

pub use kanto_contracts::conversations::sessions::{
    ChatContextUsage, ChatRuntimeSelection, DefaultRuntimeSelection, StoredChatSummary,
    StoredMessage, StoredProject,
};

#[cfg(feature = "server")]
async fn store() -> Result<kanto_runtime::storage::installed::DurableStore, ServerFnError> {
    crate::resources::store().await.map_err(server_error)
}

#[cfg(feature = "server")]
fn server_error(error: impl std::fmt::Display) -> ServerFnError {
    ServerFnError::new(error.to_string())
}

#[post("/api/app/chats", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn list_chats() -> Result<Vec<StoredChatSummary>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = store().await?;
        return kanto_runtime::conversations::service::list_chats_for(&store.database, &principal)
            .await
            .map_err(server_error);
    }

    #[cfg(not(feature = "server"))]
    Ok(Vec::new())
}

#[post("/api/app/chat/create")]
pub async fn create_chat(title: String) -> Result<i64, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = store().await?;
        return store.create_chat(&title).await.map_err(server_error);
    }

    #[cfg(not(feature = "server"))]
    {
        let _ = title;
        Err(ServerFnError::new("Backend unavailable."))
    }
}

#[post("/api/app/chat/fork", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn fork_chat(
    chat_id: i64,
    through_message_id: i64,
) -> Result<StoredChatSummary, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = store().await?;
        crate::conversations::access::authorize_chat(&store.database, &principal, chat_id).await?;
        return kanto_runtime::conversations::forks::fork_chat(
            &store.database,
            chat_id,
            through_message_id,
        )
        .await
        .map_err(server_error);
    }

    #[cfg(not(feature = "server"))]
    {
        let _ = (chat_id, through_message_id);
        Err(ServerFnError::new("Backend unavailable."))
    }
}

#[post("/api/app/chat/runtime/save", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn save_chat_runtime(selection: ChatRuntimeSelection) -> Result<(), ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = store().await?;
        crate::conversations::access::authorize_chat(
            &store.database,
            &principal,
            selection.chat_id,
        )
        .await?;
        return store
            .save_chat_runtime(&selection)
            .await
            .map_err(server_error);
    }

    #[cfg(not(feature = "server"))]
    {
        let _ = selection;
        Err(ServerFnError::new("Backend unavailable."))
    }
}

#[post("/api/app/runtime/default/load")]
pub async fn load_default_runtime() -> Result<Option<DefaultRuntimeSelection>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = store().await?;
        let _ = store;
        return Ok(crate::configuration::load_configuration()
            .await?
            .default_runtime);
    }

    #[cfg(not(feature = "server"))]
    Ok(None)
}

#[post("/api/app/preferences/load")]
pub async fn load_app_preferences() -> Result<AppPreferences, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = store().await?;
        let _ = store;
        return Ok(crate::configuration::load_configuration()
            .await?
            .preferences);
    }

    #[cfg(not(feature = "server"))]
    Ok(AppPreferences::default())
}

#[post("/api/app/chat/context-usage", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn load_chat_context_usage(
    chat_id: i64,
) -> Result<Option<ChatContextUsage>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        if chat_id <= 0 {
            return Ok(None);
        }
        let store = store().await?;
        crate::conversations::access::authorize_chat(&store.database, &principal, chat_id).await?;
        return kanto_runtime::runs::usage::load_chat_context_usage(&store.database, chat_id)
            .await
            .map_err(server_error);
    }

    #[cfg(not(feature = "server"))]
    {
        let _ = chat_id;
        Ok(None)
    }
}

#[post("/api/app/chat/runtime/load", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn load_chat_runtime(
    chat_id: i64,
) -> Result<Option<ChatRuntimeSelection>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        if chat_id <= 0 {
            return Ok(None);
        }
        let store = store().await?;
        crate::conversations::access::authorize_chat(&store.database, &principal, chat_id).await?;
        return store.load_chat_runtime(chat_id).await.map_err(server_error);
    }

    #[cfg(not(feature = "server"))]
    {
        let _ = chat_id;
        Ok(None)
    }
}

#[post("/api/app/chat/load", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn load_chat(chat_id: i64) -> Result<Vec<StoredMessage>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        if chat_id <= 0 {
            return Ok(Vec::new());
        }
        let store = store().await?;
        crate::conversations::access::authorize_chat(&store.database, &principal, chat_id).await?;
        let messages = store.load_chat(chat_id).await.map_err(server_error)?;
        return Ok(messages
            .into_iter()
            .filter(|message| {
                matches!(
                    message.role.as_str(),
                    "user" | "assistant" | "thinking" | "tool" | "error"
                )
            })
            .map(|mut message| {
                message.provider_payload_json = None;
                message
            })
            .collect());
    }

    #[cfg(not(feature = "server"))]
    {
        let _ = chat_id;
        Ok(Vec::new())
    }
}

#[post("/api/app/message/save")]
pub async fn save_message(message: StoredMessage) -> Result<i64, ServerFnError> {
    // All actual callers submit through run admission. A separate append path
    // could race a run's compaction checkpoint or forge provider-private history.
    let _ = message;
    Err(ServerFnError::new(
        "Messages cannot be supplied by clients. Submit an authorized chat run instead.",
    ))
}

#[post("/api/app/projects", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn list_projects() -> Result<Vec<StoredProject>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = store().await?;
        return kanto_runtime::projects::selection::list(&store.database, &principal)
            .await
            .map_err(server_error);
    }

    #[cfg(not(feature = "server"))]
    Ok(Vec::new())
}

#[post("/api/app/agents")]
pub async fn list_agents() -> Result<Vec<StoredAgent>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = store().await?;
        let _ = store;
        return Ok(crate::configuration::load_configuration().await?.agents);
    }

    #[cfg(not(feature = "server"))]
    Ok(Vec::new())
}

#[post("/api/app/project/create")]
pub async fn create_project(title: String, location: Option<String>) -> Result<i64, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = store().await?;
        return kanto_runtime::registry::service::create_sidebar_item(
            &store.database,
            "projects",
            &title,
            location.as_deref(),
        )
        .await
        .map_err(server_error);
    }

    #[cfg(not(feature = "server"))]
    {
        let _ = (title, location);
        Err(ServerFnError::new("Backend unavailable."))
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    /// Client-supplied runtime context and provider-private payloads are rejected
    /// at the ingress handler; only run admission may append those rows.
    #[tokio::test]
    async fn public_message_ingress_cannot_forge_runtime_context_or_native_payloads() {
        for (role, payload) in [
            ("provider_context", Some("{}")),
            ("provider_compaction", Some("{}")),
            ("assistant", Some("{}")),
            ("user", Some("{}")),
            ("user", None),
        ] {
            let result = save_message(StoredMessage {
                steered: false,
                bot_id: None,
                attachments: Vec::new(),
                id: 0,
                chat_id: 1,
                role: role.into(),
                content: String::new(),
                tool_name: None,
                tool_title: None,
                tool_target: None,
                tool_success: None,
                provider_payload_json: payload.map(str::to_owned),
                tool_presentation_json: None,
            })
            .await;
            assert!(result
                .unwrap_err()
                .to_string()
                .contains("cannot be supplied by clients"));
        }
    }
}
