//! Which attention events a person has seen, kept per principal so a dismissal on
//! one device reaches every device. Rows name events; they carry no run content.
use crate::storage::db::Database;

pub(super) const VERSION: i64 = 71115101;
const NAME: &str = "attention_seen";

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    let recorded: Option<String> =
        sqlx::query_scalar("select name from canonical_schema_migrations where version=$1")
            .bind(VERSION)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    anyhow::ensure!(
        recorded.as_deref().is_none_or(|name| name == NAME),
        "Attention migration version belongs to another owner."
    );
    sqlx::query("create table if not exists attention_seen(principal_id text not null,event_id text not null,seen_at integer not null,primary key(principal_id,event_id))")
        .execute(&mut **tx.transaction_mut())
        .await?;
    if recorded.is_none() {
        super::bookkeeping::record_in(&mut tx, VERSION, NAME).await?;
    }
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn migration_is_idempotent_and_refuses_a_foreign_owner() {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        crate::storage::db::migrations::canonical::migrate(&database)
            .await
            .unwrap();
        migrate(&database).await.unwrap();
        sqlx::query("delete from canonical_schema_migrations where version=$1")
            .bind(VERSION)
            .execute(database.pool())
            .await
            .unwrap();
        sqlx::query("insert into canonical_schema_migrations values($1,'foreign',0)")
            .bind(VERSION)
            .execute(database.pool())
            .await
            .unwrap();
        assert!(migrate(&database).await.is_err());
    }
}
