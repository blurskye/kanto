//! Additive semantic migration; runs after the identity and workspaces migrations.
//! No reserved numeric migration version is reused, and no seeded table changes.
use crate::storage::db::Database;

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    let applied_at = i64::try_from(crate::storage::unix_timestamp()?)?;
    let mut tx = database.write_transaction().await?;
    for statement in [
        "create table if not exists settings_semantic_migrations(name text primary key, applied_at integer not null)",
        "create table if not exists credential_values(key text primary key, value text not null)",
        "create table if not exists named_secrets(id text primary key, principal_id text not null references users(id), project_id text references workspaces(id), revision integer not null check(revision>0), definition text not null, value_key text, revoked boolean not null default false, deleted boolean not null default false, updated_at integer not null)",
        "create index if not exists named_secrets_owner_page on named_secrets(principal_id,id)",
        "create table if not exists named_secret_value_intents(value_key text primary key, secret_id text not null, principal_id text not null references users(id), created_at integer not null)",
        "create table if not exists named_secret_audit(sequence integer primary key autoincrement, secret_id text not null, principal_id text not null, revision integer not null, action text not null, consumer text, at integer not null)",
        "create index if not exists named_secret_audit_page on named_secret_audit(principal_id,secret_id,sequence)",
        "create table if not exists network_settings(id integer primary key check(id=1), revision integer not null check(revision>0), configuration text not null, updated_at integer not null)",
        "create table if not exists network_settings_audit(sequence integer primary key autoincrement, principal_id text not null, revision integer not null, at integer not null)",
    ] {
        sqlx::query(statement).execute(&mut **tx.transaction_mut()).await?;
    }
    sqlx::query("insert into settings_semantic_migrations(name,applied_at) values('named_secrets_and_network_egress',$1) on conflict(name) do nothing")
        .bind(applied_at).execute(&mut **tx.transaction_mut()).await?;
    sqlx::query("insert into settings_semantic_migrations(name,applied_at) values('sqlite_credential_values',$1) on conflict(name) do nothing")
        .bind(applied_at).execute(&mut **tx.transaction_mut()).await?;
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn additive_repeat_keeps_unrelated_bytes_and_disabled_identity() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        crate::storage::db::queries::identity::migrate(&db)
            .await
            .unwrap();
        crate::storage::db::queries::projects::migrate_workspaces(&db)
            .await
            .unwrap();
        sqlx::query("insert into users values('disabled','disabled','admin',false,1,1)")
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("create table preserved(bytes blob)")
            .execute(db.pool())
            .await
            .unwrap();
        let bytes = "留める🦀\r\nline\n\0".as_bytes();
        sqlx::query("insert into preserved values($1)")
            .bind(bytes)
            .execute(db.pool())
            .await
            .unwrap();
        migrate(&db).await.unwrap();
        migrate(&db).await.unwrap();
        let actual: Vec<u8> = sqlx::query_scalar("select bytes from preserved")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(actual, bytes);
        let enabled: bool = sqlx::query_scalar("select enabled from users where id='disabled'")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert!(!enabled);
        let count: i64 = sqlx::query_scalar("select count(*) from network_settings")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(count, 0, "migration must not change ambient networking");
    }
}
