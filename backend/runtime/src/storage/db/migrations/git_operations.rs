//! Append-only Git admission history; never delete records with their project/chat.
use crate::storage::{db::Database, unix_timestamp};

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.pool().begin().await?;
    let recorded: Option<String> =
        sqlx::query_scalar("select name from canonical_schema_migrations where version=26")
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(name) = recorded {
        anyhow::ensure!(
            name == "git_operation_journal",
            "Schema version 26 belongs to another migration; Git journal migration refused."
        );
    } else {
        sqlx::query(
            "create table git_operation_journal (
            sequence integer primary key autoincrement,
            runtime_id text not null, principal_id text not null,
            request_id text not null, project_directory_id text not null,
            chat_id integer, intent_json text not null, preview_summary text not null,
            owner_token text not null, state_json text not null, message text not null,
            admitted_at integer not null, updated_at integer not null,
            unique(runtime_id, principal_id, request_id)
        )",
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "create index git_operation_scope_history on git_operation_journal
            (runtime_id, principal_id, project_directory_id, chat_id, sequence desc)",
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values(26,'git_operation_journal',$1)")
            .bind(unix_timestamp()? as i64).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    // Installed composition holds the physical database lease before migration.
    // A new database-owner generation cannot prove what an old effect did.
    super::super::git_operations::recover_interrupted(database).await?;
    Ok(())
}
