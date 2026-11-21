//! Recover missing historical write previews from the exact persisted tool call.
//! Only the written string leaves SQL; never expose or load the provider history.
use crate::storage::db::Database;
use kanto_contracts::tools::{ToolPresentation, ToolPresentationKind};

pub async fn restore(
    db: &Database,
    chat: i64,
    message: i64,
    raw: String,
) -> anyhow::Result<String> {
    let Ok(mut preview) = serde_json::from_str::<ToolPresentation>(&raw) else {
        return Ok(raw);
    };
    if preview.version != 1
        || preview.kind != ToolPresentationKind::Write
        || preview.after.is_some()
        || preview.before.is_some()
    {
        return Ok(raw);
    }
    let content =
        crate::storage::db::queries::conversations::transcript::written_content(db, chat, message)
            .await?;
    if let Some(content) = content.filter(|c| c.len() <= 256 * 1024) {
        preview.after = Some(content);
        // Never infer an empty before state, or read today's potentially changed file.
        preview.preview_omitted = Some(
            "Original before state was not captured; showing the submitted file content.".into(),
        );
        return Ok(serde_json::to_string(&preview)?);
    }
    Ok(raw)
}
