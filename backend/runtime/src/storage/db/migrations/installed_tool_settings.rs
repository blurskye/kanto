//! Append-only installed tool custody. No defaults, grants or seeded records
//! are rewritten; a foreign canonical version owner refuses before schema work.
use crate::storage::db::Database;
const VERSION: i64 = 710045;
const NAME: &str = "installed_wasm_instructions_mcp_and_tool_policy";

pub async fn migrate(db: &Database) -> anyhow::Result<()> {
    let mut tx = db.write_transaction().await?;
    sqlx::query("create table if not exists canonical_schema_migrations(version integer primary key,name text not null,applied_at integer not null)")
        .execute(&mut **tx.transaction_mut()).await?;
    let applied: Option<String> =
        sqlx::query_scalar("select name from canonical_schema_migrations where version=$1")
            .bind(VERSION)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    if let Some(name) = applied {
        anyhow::ensure!(
            name == NAME,
            "Installed tool migration version belongs to another owner."
        );
        tx.rollback().await?;
        return Ok(());
    }
    for sql in [
        "create table if not exists installed_extension_settings(id text primary key, principal_id text not null references users(id), revision integer not null check(revision>0), bundle blob not null, digest text not null, enabled boolean not null default false, granted_tools text not null default '[]', instructions_granted boolean not null default false, deleted boolean not null default false)",
        "create table if not exists installed_extension_versions(id text not null references installed_extension_settings(id), revision integer not null, bundle blob not null, digest text not null, primary key(id,revision))",
        "create table if not exists tool_policy_settings(principal_id text primary key references users(id), revision integer not null check(revision>0), policy text not null)",
        "create table if not exists mcp_server_settings(id text primary key, principal_id text not null references users(id), revision integer not null check(revision>0), definition text not null, enabled boolean not null default false, granted_tools text not null default '[]', tools text not null default '[]', discovery text not null default '\"never\"', deleted boolean not null default false)",
        "create table if not exists mcp_discovery_intents(operation_id text primary key, server_id text not null references mcp_server_settings(id), principal_id text not null references users(id), revision integer not null, state text not null check(state in ('pending','confirmed','unknown')))",
    ] { sqlx::query(sql).execute(&mut **tx.transaction_mut()).await?; }
    sqlx::query(
        "insert into canonical_schema_migrations(version,name,applied_at) values($1,$2,$3)",
    )
    .bind(VERSION)
    .bind(NAME)
    .bind(i64::try_from(crate::storage::unix_timestamp()?)?)
    .execute(&mut **tx.transaction_mut())
    .await?;
    tx.commit().await
}

pub(super) async fn upgrade_rule_choices(database: &Database) -> anyhow::Result<()> {
    const VERSION: i64 = 71107202;
    const NAME: &str = "tool_rule_choices";
    if super::applied(database, VERSION).await? {
        return Ok(());
    }
    let mut tx = database.write_transaction().await?;
    let rows: Vec<(String, String)> =
        sqlx::query_as("select principal_id,policy from tool_policy_settings")
            .fetch_all(&mut **tx.transaction_mut())
            .await?;
    for (principal, json) in rows {
        let Ok(mut value) = serde_json::from_str(&json) else {
            continue;
        };
        if crate::storage::db::queries::tool_policy_settings::upgrade_rules(&mut value) {
            sqlx::query("update tool_policy_settings set policy=$1 where principal_id=$2")
                .bind(serde_json::to_string(&value)?)
                .bind(principal)
                .execute(&mut **tx.transaction_mut())
                .await?;
        }
    }
    super::record_in(&mut tx, VERSION, NAME).await?;
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn repeat_migration_preserves_disabled_users_and_unrelated_exact_bytes() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        crate::storage::db::queries::identity::migrate(&db)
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
        let bytes = "👩‍💻\r\n留める\0\n".as_bytes();
        sqlx::query("insert into preserved values($1)")
            .bind(bytes)
            .execute(db.pool())
            .await
            .unwrap();
        migrate(&db).await.unwrap();
        migrate(&db).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, Vec<u8>>("select bytes from preserved")
                .fetch_one(db.pool())
                .await
                .unwrap(),
            bytes
        );
        assert!(!sqlx::query_scalar::<_, bool>("select enabled from users")
            .fetch_one(db.pool())
            .await
            .unwrap());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("select count(*) from tool_policy_settings")
                .fetch_one(db.pool())
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "select name from canonical_schema_migrations where version=$1"
            )
            .bind(VERSION)
            .fetch_one(db.pool())
            .await
            .unwrap(),
            NAME
        );
    }
    #[tokio::test]
    async fn foreign_version_owner_refuses_without_installing_tool_tables() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        sqlx::query("create table canonical_schema_migrations(version integer primary key,name text not null,applied_at integer not null)")
            .execute(db.pool()).await.unwrap();
        sqlx::query("insert into canonical_schema_migrations values($1,'another_owner',0)")
            .bind(VERSION)
            .execute(db.pool())
            .await
            .unwrap();
        assert!(migrate(&db).await.is_err());
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "select name from canonical_schema_migrations where version=$1"
            )
            .bind(VERSION)
            .fetch_one(db.pool())
            .await
            .unwrap(),
            "another_owner"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "select count(*) from sqlite_schema where name='installed_extension_settings'"
            )
            .fetch_one(db.pool())
            .await
            .unwrap(),
            0
        );
    }
}
