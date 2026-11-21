//! Current schedules schema and upgrades for existing databases.
use crate::storage::db::Database;

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    sqlx::query("create table if not exists canonical_schema_migrations(version integer primary key,name text not null,applied_at integer not null)").execute(&mut **tx.transaction_mut()).await?;
    // Retain the existing version records, including partially upgraded databases.
    let versions = [
        (71009703_i64, "schedule_effect_authority_captures_v1"),
        (71019202_i64, "schedule_event_occurrences_v1"),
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
        "create table if not exists prompt_schedules(id text primary key,principal_id text not null references users(id) on delete restrict,revision integer not null check(revision>0),definition_json text not null,paused integer not null check(paused in (0,1)),retired integer not null default 0 check(retired in (0,1)),next_at integer,created_at integer not null,updated_at integer not null)",
        "create table if not exists prompt_schedule_occurrences(sequence integer primary key autoincrement,id text not null unique,schedule_id text not null references prompt_schedules(id) on delete restrict,principal_id text not null references users(id) on delete restrict,schedule_revision integer not null,due_at integer not null,observed_at integer not null,manual integer not null check(manual in (0,1)),omitted integer not null default 0,state text not null check(state in ('pending_confirmation','queued','admitting','checking_admission','submitted','skipped','blocked')),reason text,definition_json text not null,operation_id text not null,intent_hash text not null,manual_key text,confirmed integer not null default 0 check(confirmed in (0,1)),task_id integer,chat_id integer,run_id text,source_run_id text,unique(principal_id,operation_id),unique(principal_id,manual_key))",
        "create table if not exists schedule_effect_authority_captures(occurrence_id text primary key references prompt_schedule_occurrences(id) on delete restrict,run_id text not null unique references agent_runs(id) on delete cascade,principal_id text not null,owner_epoch integer not null,bot_id text,bot_epoch integer,destructive integer not null check(destructive in (0,1)))",
    ] {
        sqlx::query(statement).execute(&mut **tx.transaction_mut()).await?;
    }
    super::bookkeeping::add_column(
        &mut tx,
        "prompt_schedule_occurrences",
        "source_run_id",
        "alter table prompt_schedule_occurrences add column source_run_id text",
    )
    .await?;
    for statement in [
        "create index if not exists prompt_schedules_due on prompt_schedules(paused,retired,next_at,id)",
        "create index if not exists prompt_schedules_owner on prompt_schedules(principal_id,id)",
        "create index if not exists prompt_schedule_occurrences_activity on prompt_schedule_occurrences(schedule_id,sequence desc)",
        "create index if not exists prompt_schedule_occurrences_dispatch on prompt_schedule_occurrences(state,sequence)",
        "create unique index if not exists prompt_schedule_occurrences_event_source on prompt_schedule_occurrences(schedule_id,schedule_revision,source_run_id) where source_run_id is not null",
    ] {
        sqlx::query(statement).execute(&mut **tx.transaction_mut()).await?;
    }
    for (version, name) in versions {
        sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values($1,$2,$3) on conflict(version) do nothing").bind(version).bind(name).bind(crate::storage::unix_timestamp()? as i64).execute(&mut **tx.transaction_mut()).await?;
    }
    tx.commit().await
}
