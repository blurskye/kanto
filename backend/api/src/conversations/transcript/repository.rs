//! Transcript projections live in `kanto_runtime::conversations::transcript`.
//! The API resolves the chat's project selection, which is project-domain
//! authorization rather than transcript storage.
pub(crate) use kanto_runtime::conversations::transcript::{content, presentation};

pub(crate) async fn page(
    db: &kanto_runtime::storage::db::Database,
    principal: &kanto_runtime::identity::Principal,
    request: &kanto_contracts::conversations::transcript::TranscriptRequest,
) -> anyhow::Result<kanto_contracts::conversations::transcript::TranscriptPage> {
    let project = if request.before.is_none() {
        Some(
            kanto_runtime::projects::selection::for_chat(db, principal.user_id(), request.chat_id)
                .await?,
        )
    } else {
        None
    };
    kanto_runtime::conversations::transcript::page(db, principal, request, project).await
}
