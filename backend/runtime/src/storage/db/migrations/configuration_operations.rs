//! Additive ORIGINAL configuration receipts; never modifies canonical settings.
use crate::storage::db::Database;
const SCHEMA: i64 = 71012001;
const INDEX: i64 = 71012002;

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.pool().begin_with("BEGIN IMMEDIATE").await?;
    // Check BOTH owners before any schema effect, including partial migration.
    for (version, expected) in [
        (SCHEMA, "configuration_original_operations"),
        (INDEX, "configuration_original_operations_owner_index"),
    ] {
        let applied: Option<String> =
            sqlx::query_scalar("select name from canonical_schema_migrations where version=$1")
                .bind(version)
                .fetch_optional(&mut *tx)
                .await?;
        anyhow::ensure!(
            applied.as_deref().is_none_or(|name| name == expected),
            "Configuration operation migration version belongs to another owner."
        );
    }
    for (version, name, sql) in [
        (SCHEMA, "configuration_original_operations", "create table configuration_original_operations(runtime_id text not null check(length(runtime_id)=32),principal_id text not null references users(id),nonce text not null check(length(nonce)=64),fingerprint text not null check(length(fingerprint)=64),expected_revision bigint not null,original_intent text not null check(length(cast(original_intent as blob))<=1048576),outcome text not null check(length(cast(outcome as blob))<=2097152),recorded_at bigint not null,primary key(runtime_id,principal_id,nonce))"),
        (INDEX, "configuration_original_operations_owner_index", "create index configuration_original_operations_owner_time on configuration_original_operations(principal_id,runtime_id,recorded_at)"),
    ] {
        let applied: bool = sqlx::query_scalar("select exists(select 1 from canonical_schema_migrations where version=$1)")
            .bind(version).fetch_one(&mut *tx).await?;
        if applied { continue; }
        sqlx::query(sql).execute(&mut *tx).await?;
        sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values($1,$2,$3)")
            .bind(version).bind(name).bind(i64::try_from(crate::storage::unix_timestamp()?)?).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests;
