//! Upgrade former workspace-write choices without accepting the old word at ingress.

use crate::storage::db::Database;

pub(super) async fn migrate(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    const VERSION: i64 = 710053;
    const NAME: &str = "four_access_levels";
    let applied: Option<String> =
        sqlx::query_scalar("select name from canonical_schema_migrations where version=$1")
            .bind(VERSION)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    if let Some(name) = applied {
        anyhow::ensure!(
            name == NAME,
            "Access level migration version already in use."
        );
        return Ok(());
    }
    // SQLite cannot change a column's CHECK in place. Leave the other columns,
    // foreign keys and settings untouched.
    for statement in [
        "alter table chat_runtime_selections add column new_access_scope text check(new_access_scope in ('read_only','workspace_write','auto_review','full_access'))",
        "update chat_runtime_selections set new_access_scope=case access_scope when 'project_only' then 'workspace_write' else access_scope end",
        "alter table chat_runtime_selections drop column access_scope",
        "alter table chat_runtime_selections rename column new_access_scope to access_scope",
        "update agent_runs set request_json=json_set(request_json,'$.access_scope','workspace_write') where case when json_valid(request_json) then json_extract(request_json,'$.access_scope') end='project_only'",
        "update prompt_schedules set definition_json=json_set(definition_json,'$.access_scope','workspace_write') where case when json_valid(definition_json) then json_extract(definition_json,'$.access_scope') end='project_only'",
        "update prompt_schedule_occurrences set definition_json=json_set(definition_json,'$.access_scope','workspace_write') where case when json_valid(definition_json) then json_extract(definition_json,'$.access_scope') end='project_only'",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx.transaction_mut())
            .await?;
    }
    sqlx::query(
        "insert into canonical_schema_migrations(version,name,applied_at) values($1,$2,$3)",
    )
    .bind(VERSION)
    .bind(NAME)
    .bind(crate::storage::unix_timestamp()? as i64)
    .execute(&mut **tx.transaction_mut())
    .await?;
    tx.commit().await
}
