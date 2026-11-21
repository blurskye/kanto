//! Additive advanced-settings storage; existing migrations and data are untouched.
use crate::storage::db::Database;

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    // Versions through 23 are reserved by retained installation/handoff history.
    // Never reuse them merely because this source checkpoint predates that work.
    let mut tx = database.transaction().await?;
    let existing: Option<String> =
        sqlx::query_scalar("select name from canonical_schema_migrations where version=24")
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    anyhow::ensure!(existing.as_deref().is_none_or(|name| name == "model_settings"),
        "Migration version 24 is already assigned; model-settings migration requires integration review.");
    sqlx::query("create table if not exists model_settings (principal_id text not null, provider_id text not null, account_id text not null, model_id text not null, revision integer not null check(revision>0), payload text not null, primary key(principal_id,provider_id,account_id,model_id))")
        .execute(&mut **tx.transaction_mut()).await?;
    // Chat IDs may be reused by SQLite after deletion. Never apply a deleted
    // conversation's override to a later conversation with that integer ID.
    sqlx::query(r#"create trigger if not exists model_settings_chat_deleted after delete on chats begin update model_settings set payload=json_remove(payload,'$.chats."'||old.id||'"'),revision=revision+1 where json_type(payload,'$.chats."'||old.id||'"') is not null; end"#)
        .execute(&mut **tx.transaction_mut()).await?;
    sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values(24,'model_settings',$1) on conflict(version) do nothing")
        .bind(crate::storage::unix_timestamp()? as i64).execute(&mut **tx.transaction_mut()).await?;
    let name: String =
        sqlx::query_scalar("select name from canonical_schema_migrations where version=24")
            .fetch_one(&mut **tx.transaction_mut())
            .await?;
    anyhow::ensure!(
        name == "model_settings",
        "Migration version 24 changed while applying model settings."
    );
    sqlx::query(
        "create table if not exists provider_model_defaults (
        principal_id text not null, provider_id text not null, account_id text not null,
        revision integer not null check(revision>0), payload text not null,
        primary key(principal_id,provider_id,account_id)
    )",
    )
    .execute(&mut **tx.transaction_mut())
    .await?;
    // A missing inherit_empty on a retained document remains an explicit reset.
    // New documents that were only written for a chat serialize inherit_empty=true.
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn prior_schema() -> Database {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        sqlx::query("create table canonical_schema_migrations(version integer primary key,name text not null,applied_at integer not null)").execute(db.pool()).await.unwrap();
        sqlx::query("create table chats(id integer primary key)")
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("insert into canonical_schema_migrations values(20,'retained_20',0),(21,'retained_21',0),(22,'retained_22',0),(23,'retained_23',0)").execute(db.pool()).await.unwrap();
        db
    }

    #[tokio::test]
    async fn preserves_reserved_history_and_removes_only_deleted_chat_override() {
        let db = prior_schema().await;
        migrate(&db).await.unwrap();
        migrate(&db).await.unwrap();
        let retained: i64 = sqlx::query_scalar("select count(*) from canonical_schema_migrations where version between 20 and 23 and name='retained_'||version").fetch_one(db.pool()).await.unwrap();
        assert_eq!(retained, 4);
        sqlx::query("insert into chats values(1),(2)")
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("insert into model_settings values('owner','provider','account','model',1,$1)")
            .bind(r#"{"defaults":{"max_output_tokens":100},"chats":{"1":{},"2":{"max_output_tokens":50}}}"#)
            .execute(db.pool()).await.unwrap();
        sqlx::query("delete from chats where id=1")
            .execute(db.pool())
            .await
            .unwrap();
        let payload: String = sqlx::query_scalar("select payload from model_settings")
            .fetch_one(db.pool())
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert!(payload["chats"].get("1").is_none());
        assert_eq!(payload["chats"]["2"]["max_output_tokens"], 50);
        assert_eq!(payload["defaults"]["max_output_tokens"], 100);
    }

    #[tokio::test]
    async fn conflicting_migration_owner_creates_no_settings_table() {
        let db = prior_schema().await;
        sqlx::query("insert into canonical_schema_migrations values(24,'another_owner',0)")
            .execute(db.pool())
            .await
            .unwrap();
        assert!(migrate(&db)
            .await
            .unwrap_err()
            .to_string()
            .contains("already assigned"));
        let tables: i64 = sqlx::query_scalar(
            "select count(*) from sqlite_master where type='table' and name='model_settings'",
        )
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert_eq!(tables, 0);
        let name: String =
            sqlx::query_scalar("select name from canonical_schema_migrations where version=24")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(name, "another_owner");
    }
}
