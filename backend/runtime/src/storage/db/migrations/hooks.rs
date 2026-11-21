//! Additive hook schema. Semantic migration identity avoids sibling version collisions.
use crate::storage::db::Database;

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.transaction().await?;
    for statement in [
        "create table if not exists hook_schema_migrations(name text primary key,applied_at integer not null)",
        "create table if not exists hook_definitions(id text primary key,principal_id text not null,revision integer not null check(revision>0),activation integer not null check(activation>0),enabled integer not null check(enabled in (0,1)),retired integer not null default 0 check(retired in (0,1)),scope_kind text not null,scope_id text,event_kind text not null,sort_order integer not null,payload text not null)",
        "create index if not exists hook_definitions_scope on hook_definitions(principal_id,retired,enabled,scope_kind,scope_id,sort_order,id)",
        "create table if not exists hook_mutations(principal_id text not null,id text not null,request_hash text not null,result text not null,primary key(principal_id,id))",
        "create table if not exists hook_captures(id text primary key,principal_id text not null,run_id text,is_test integer not null check(is_test in (0,1)),payload text not null)",
        "create table if not exists hook_invocations(sequence integer primary key autoincrement,id text not null unique,principal_id text not null,capture_id text not null references hook_captures(id),event_id text not null,hook_id text not null references hook_definitions(id),definition_revision integer not null,event_fingerprint text not null,state text not null check(state in ('pending','running','passed','warned','blocked','failed','cancelled','unknown')),payload text not null,unique(capture_id,event_id,hook_id))",
        "create index if not exists hook_invocations_activity on hook_invocations(principal_id,hook_id,sequence desc)",
    ] { sqlx::query(statement).execute(&mut **tx.transaction_mut()).await?; }
    sqlx::query("insert into hook_schema_migrations(name,applied_at) values('hook_definitions_invocations_v1',$1) on conflict(name) do nothing")
        .bind(crate::storage::unix_timestamp()? as i64).execute(&mut **tx.transaction_mut()).await?;
    tx.commit().await?;
    Ok(())
}
