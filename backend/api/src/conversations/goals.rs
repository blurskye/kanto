//! Read/set/clear user goals. Agents read a frozen goal but do not mutate it.

#[cfg(feature = "server")]
use dioxus::prelude::dioxus_server;
use dioxus::prelude::{dioxus_fullstack, post, ServerFnError};
use kanto_contracts::conversations::ChatGoal;

#[post("/api/conversations/goal", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn load_goal(chat_id: i64) -> Result<ChatGoal, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        crate::conversations::access::authorize_chat(&store.database, &principal, chat_id).await?;
        kanto_runtime::conversations::goals::load_chat_goal(&store.database, chat_id)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the generated client invokes the backend")
}

#[post("/api/conversations/goal/save", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn save_goal(
    chat_id: i64,
    expected_revision: u64,
    value: Option<String>,
) -> Result<ChatGoal, ServerFnError> {
    #[cfg(feature = "server")]
    {
        kanto_runtime::conversations::normalize_goal(value.as_deref()).map_err(|_| {
            ServerFnError::ServerError {
                code: 400,
                message: "A goal must contain 1–8192 bytes of text.".into(),
                details: None,
            }
        })?;
        let store = crate::resources::store().await.map_err(error)?;
        crate::conversations::access::authorize_chat(&store.database, &principal, chat_id).await?;
        kanto_runtime::conversations::goals::save_chat_goal(
            &store.database,
            chat_id,
            expected_revision,
            value.as_deref(),
        )
        .await
        .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the generated client invokes the backend")
}

#[post("/api/conversations/goal/create")]
pub async fn create_goal(value: String) -> Result<ChatGoal, ServerFnError> {
    #[cfg(feature = "server")]
    {
        kanto_runtime::conversations::normalize_goal(Some(&value)).map_err(|_| {
            ServerFnError::ServerError {
                code: 400,
                message: "A goal must contain 1–8192 bytes of text.".into(),
                details: None,
            }
        })?;
        let store = crate::resources::store().await.map_err(error)?;
        kanto_runtime::conversations::goals::create_chat_goal(&store.database, &value)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the generated client invokes the backend")
}

#[cfg(feature = "server")]
fn error(error: anyhow::Error) -> ServerFnError {
    if error.is::<kanto_runtime::conversations::GoalConflict>() {
        ServerFnError::ServerError {
            code: 409,
            message: error.to_string(),
            details: None,
        }
    } else {
        ServerFnError::ServerError {
            code: 503,
            message: "Goal storage is unavailable; no change was acknowledged.".into(),
            details: None,
        }
    }
}
