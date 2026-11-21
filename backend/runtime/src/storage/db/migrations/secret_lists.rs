//! Saved secret name list on projects. Installed rows gain an empty list; bots gain
//! theirs in the bots migration, which owns that table.
use crate::storage::db::Database;

const VERSION: i64 = 71114101;
const NAME: &str = "secret_name_lists";

/// Stores each list as a JSON array of names. Values never enter these columns.
pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    let recorded: Option<String> =
        sqlx::query_scalar("select name from canonical_schema_migrations where version=$1")
            .bind(VERSION)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    anyhow::ensure!(
        recorded.as_deref().is_none_or(|name| name == NAME),
        "Secret list migration version belongs to another owner."
    );
    super::bookkeeping::add_column(
        &mut tx,
        "projects",
        "secrets",
        "alter table projects add column secrets text not null default '[]'",
    )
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
    async fn migration_is_idempotent_on_a_fresh_database() {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        crate::storage::db::migrations::canonical::migrate(&database)
            .await
            .unwrap();
        migrate(&database).await.unwrap();
        let columns: i64 = sqlx::query_scalar(
            "select count(*) from pragma_table_info('bots') where name='secrets'",
        )
        .fetch_one(database.pool())
        .await
        .unwrap();
        assert_eq!(columns, 1);
    }
}
