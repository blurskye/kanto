//! Current media schema and upgrades for existing databases.
use crate::storage::db::Database;
pub(crate) const VIEW_VERSION: i64 = 71019401;

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    sqlx::query("create table if not exists canonical_schema_migrations(version integer primary key,name text not null,applied_at integer not null)").execute(&mut **tx.transaction_mut()).await?;
    // Retain the existing version records, including partially upgraded databases.
    let versions = [
        (710043_i64, "settings_media_operation_custody"),
        (71015421_i64, "media_operation_cancellation"),
        (71019101_i64, "media_pending_cancellations"),
        (71019301_i64, "media_remote_jobs_and_original_proof_v1"),
        (71019401_i64, "media_operation_view_projection"),
    ];
    for (version, expected) in versions {
        let old: Option<String> =
            sqlx::query_scalar("select name from canonical_schema_migrations where version=$1")
                .bind(version)
                .fetch_optional(&mut **tx.transaction_mut())
                .await?;
        anyhow::ensure!(
            old.as_deref().is_none_or(|name| name == expected),
            "Migration version belongs to another owner."
        );
    }
    for statement in [
        "create table if not exists media_settings (principal_id text primary key references users(id), revision integer not null check(revision>0), payload text not null)",
        "create table if not exists media_operations (operation_id text primary key, principal_id text not null references users(id), project_id text not null, revision integer not null check(revision>0), view_json text not null, state text not null, transcript text, updated_at integer not null,cancel_requested_at integer,remote_operation text)",
        "create table if not exists media_cancellations(principal_id text not null references users(id) on delete cascade,operation_id text not null,requested_at integer not null,primary key(principal_id,operation_id))",
        "create table if not exists media_operation_authority(operation_id text primary key references media_operations(operation_id) on delete cascade,principal_id text not null,origin text not null check(origin in ('session','device','run')),owner_epoch integer,session_hash text,device_id text,endpoint_id text,device_hash text,origin_epoch integer,run_id text,chat_id integer,check((origin='session' and owner_epoch is not null and session_hash is not null and origin_epoch is not null and device_id is null and endpoint_id is null and device_hash is null and run_id is null) or (origin='device' and owner_epoch is not null and session_hash is null and origin_epoch is not null and device_id is not null and endpoint_id is not null and device_hash is not null and run_id is null) or (origin='run' and owner_epoch is null and session_hash is null and origin_epoch is null and device_id is null and endpoint_id is null and device_hash is null and run_id is not null)))",
    ] {
        sqlx::query(statement).execute(&mut **tx.transaction_mut()).await?;
    }
    super::bookkeeping::drop_column(
        &mut tx,
        "media_operations",
        "fingerprint",
        "alter table media_operations drop column fingerprint",
    )
    .await?;
    super::bookkeeping::add_column(
        &mut tx,
        "media_operations",
        "cancel_requested_at",
        "alter table media_operations add column cancel_requested_at integer",
    )
    .await?;
    super::bookkeeping::add_column(
        &mut tx,
        "media_operations",
        "remote_operation",
        "alter table media_operations add column remote_operation text",
    )
    .await?;
    for statement in [
        "create index if not exists media_operations_owner on media_operations(principal_id,project_id,updated_at)",
        "create trigger if not exists media_operation_authority_immutable before update on media_operation_authority begin select raise(abort,'Media original proof is immutable'); end",
    ] {
        sqlx::query(statement).execute(&mut **tx.transaction_mut()).await?;
    }
    let applied: bool = sqlx::query_scalar(
        "select exists(select 1 from canonical_schema_migrations where version=71019401)",
    )
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if !applied {
        sqlx::query("update media_operations set view_json=json_set(view_json,'$.project_id',project_id) where json_type(view_json,'$.project_id') is null").execute(&mut **tx.transaction_mut()).await?;
    }
    let applied: bool = sqlx::query_scalar(
        "select exists(select 1 from canonical_schema_migrations where version=71019401)",
    )
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if !applied {
        sqlx::query("update media_operations set view_json=json_set(view_json,'$.chat_id',(select a.chat_id from media_operation_authority a where a.operation_id=media_operations.operation_id)) where json_type(view_json,'$.chat_id') is null").execute(&mut **tx.transaction_mut()).await?;
    }
    for (version, name) in versions {
        sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values($1,$2,$3) on conflict(version) do nothing").bind(version).bind(name).bind(crate::storage::unix_timestamp()? as i64).execute(&mut **tx.transaction_mut()).await?;
    }
    tx.commit().await
}
