//! Chat access, next-send pool and worktree preferences. Existing choices stay unchanged.
use crate::storage::{db::Database, unix_timestamp};

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    // Versions through 23 belong to retained installation history, even though
    // this worktree's base predates those handoffs. Never reuse their slots.
    let recorded: Option<String> =
        sqlx::query_scalar("select name from canonical_schema_migrations where version=25")
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    if let Some(name) = recorded {
        anyhow::ensure!(name == "chat_access_scope", "Schema version 25 belongs to another migration; access migration refused without changing data.");
    } else {
        super::bookkeeping::add_column(&mut tx, "chat_runtime_selections", "access_scope", "alter table chat_runtime_selections add column access_scope text check(access_scope in ('read_only','project_only','full_access'))").await?;
        sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values(25,'chat_access_scope',$1)")
            .bind(unix_timestamp()? as i64).execute(&mut **tx.transaction_mut()).await?;
    }
    let pool_owner: Option<String> =
        sqlx::query_scalar("select name from canonical_schema_migrations where version=710044")
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    anyhow::ensure!(
        pool_owner
            .as_deref()
            .is_none_or(|name| name == "settings_chat_pool_selection"),
        "Pool selection migration belongs to another owner."
    );
    super::bookkeeping::add_column(
        &mut tx,
        "chat_runtime_selections",
        "model_selection_json",
        "alter table chat_runtime_selections add column model_selection_json text",
    )
    .await?;
    sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values(710044,'settings_chat_pool_selection',$1) on conflict(version) do nothing").bind(unix_timestamp()? as i64).execute(&mut **tx.transaction_mut()).await?;
    // The chat's worktree: a path inside its project. Null is the project folder.
    super::bookkeeping::add_column(
        &mut tx,
        "chat_runtime_selections",
        "worktree_path",
        "alter table chat_runtime_selections add column worktree_path text",
    )
    .await?;
    sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values(710052,'chat_worktree',$1) on conflict(version) do nothing").bind(unix_timestamp()? as i64).execute(&mut **tx.transaction_mut()).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn additive_migration_preserves_legacy_choices_and_snapshots() {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        crate::storage::db::migrations::canonical::migrate(&database)
            .await
            .unwrap();
        // Model an installed database immediately before this appended migration.
        sqlx::query("delete from canonical_schema_migrations where version=25")
            .execute(database.pool())
            .await
            .unwrap();
        sqlx::query("alter table chat_runtime_selections drop column access_scope")
            .execute(database.pool())
            .await
            .unwrap();
        sqlx::query("insert into chats(id,title) values(1,'retained')")
            .execute(database.pool())
            .await
            .unwrap();
        sqlx::query("insert into chat_runtime_selections(chat_id,agent_id,provider_id,model_id,thinking_variant) values(1,'a','p','m','High')").execute(database.pool()).await.unwrap();
        sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values(20,'retained_20',0),(21,'retained_21',0),(22,'retained_22',0),(23,'retained_23',0)").execute(database.pool()).await.unwrap();
        let snapshot = r#"{"prompt":"legacy","execution_principal":"owner"}"#;
        crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
            &database, "legacy", 1, snapshot,
        )
        .await
        .unwrap();
        // A different version owner is an error, not an ignored migration.
        // Failed DDL+record work must also roll back instead of leaving an
        // unrecorded partial schema.
        sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values(25,'other_owner',0)").execute(database.pool()).await.unwrap();
        assert!(migrate(&database).await.is_err());
        let columns: i64 = sqlx::query_scalar("select count(*) from pragma_table_info('chat_runtime_selections') where name='access_scope'").fetch_one(database.pool()).await.unwrap();
        assert_eq!(columns, 0);
        sqlx::query(
            "delete from canonical_schema_migrations where version=25 and name='other_owner'",
        )
        .execute(database.pool())
        .await
        .unwrap();
        sqlx::query("create trigger refuse_access_record before insert on canonical_schema_migrations when new.version=25 begin select raise(abort,'access record fault'); end").execute(database.pool()).await.unwrap();
        assert!(migrate(&database).await.is_err());
        let columns: i64 = sqlx::query_scalar("select count(*) from pragma_table_info('chat_runtime_selections') where name='access_scope'").fetch_one(database.pool()).await.unwrap();
        assert_eq!(columns, 0);
        sqlx::query("drop trigger refuse_access_record")
            .execute(database.pool())
            .await
            .unwrap();
        migrate(&database).await.unwrap();
        migrate(&database).await.unwrap();
        let selection = crate::storage::db::queries::conversations::load_chat_runtime(&database, 1)
            .await
            .unwrap()
            .unwrap();
        let retained: i64 = sqlx::query_scalar("select count(*) from canonical_schema_migrations where version between 20 and 23 and name like 'retained_%'").fetch_one(database.pool()).await.unwrap();
        assert_eq!(retained, 4);
        assert_eq!(selection.access_scope, None);
        assert_eq!(selection.model_id, "m");
        assert_eq!(
            selection.thinking_variant,
            kanto_contracts::providers::ThinkingVariant::High
        );
        assert_eq!(
            crate::storage::db::queries::runs::agent_run_execution(&database, "legacy")
                .await
                .unwrap()
                .unwrap()
                .1,
            snapshot
        );
        assert!(sqlx::query(
            "update chat_runtime_selections set access_scope='sandboxed' where chat_id=1"
        )
        .execute(database.pool())
        .await
        .is_err());
    }
}
