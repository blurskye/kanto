//! Run schema: `agent_runs`, `agent_run_events` and `chat_context_usage`.
use crate::storage::db::Database;

/// Columns added to `chat_context_usage` after the table shipped, for legacy
/// backfill by the shared column migration.
pub const LEGACY_COLUMN_BACKFILL: &[(&str, &str, &str)] = &[
    ("chat_context_usage", "input_cost", "input_cost real"),
    ("chat_context_usage", "output_cost", "output_cost real"),
    (
        "chat_context_usage",
        "cache_read_cost",
        "cache_read_cost real",
    ),
    (
        "chat_context_usage",
        "cache_write_cost",
        "cache_write_cost real",
    ),
];

/// `chat_context_usage` is created with the application metadata tables; the
/// statement lives with the run schema owner.
pub async fn create_context_usage_table(database: &Database) -> anyhow::Result<()> {
    let statement = {
        let _ = database.pool();
        "create table if not exists chat_context_usage (chat_id integer primary key references chats(id) on delete cascade,provider_id text not null,model_id text not null,input_tokens integer not null,output_tokens integer not null,context_window integer,input_cost real,output_cost real,cache_read_cost real,cache_write_cost real,updated_at text not null default current_timestamp)"
    };
    {
        let pool = database.pool();
        sqlx::query(statement).execute(pool).await?;
    }
    Ok(())
}

pub async fn migrate_agent_runs(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    sqlx::query("create table if not exists canonical_schema_migrations(version integer primary key,name text not null,applied_at integer not null)").execute(&mut **tx.transaction_mut()).await?;
    // Retain the existing version records, including partially upgraded databases.
    const TYPED_RETRY_EVENTS: i64 = 71017070;
    const QUESTION_DISMISSAL: i64 = 71017079;
    const USAGE_LIMIT_RESUME: i64 = 71017082;
    const TERMINAL_MESSAGE_LINK: i64 = 71020100;
    let versions = [
        (4_i64, "agent_runs"),
        (14_i64, "agent_run_lifecycle"),
        (19_i64, "reasoning_protocol"),
        (710047_i64, "accepted_settings_chat_effect_budgets"),
        (71012101_i64, "run_original_authority_roots_v1"),
        (71012102_i64, "run_original_authority_bindings_v1"),
        (71012103_i64, "run_original_authority_worker_checkout_v1"),
        (71014601_i64, "engine_readable_publication_v1"),
        (71014901_i64, "engine_mcp_call_receipts_v1"),
        (71016801_i64, "protected_provider_sessions_v1"),
        (71015301_i64, "root_reports_v1"),
        (71016902_i64, "workflow_run_pause_v1"),
        (TYPED_RETRY_EVENTS, "typed_provider_retry_events"),
        (QUESTION_DISMISSAL, "question_dismissal"),
        (USAGE_LIMIT_RESUME, "usage_limit_resume"),
        (71017083, "usage_limit_resume_trigger_and_notice"),
        (71020070, "retired_provider_sessions_for_retry"),
        (71020071, "canonical_turn_retry_receipts"),
        (TERMINAL_MESSAGE_LINK, "agent_runs_terminal_message_link"),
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
        "create table if not exists chat_context_usage (chat_id integer primary key references chats(id) on delete cascade,provider_id text not null,model_id text not null,input_tokens integer not null,output_tokens integer not null,context_window integer,input_cost real,output_cost real,cache_read_cost real,cache_write_cost real,updated_at text not null default current_timestamp)",
        "create table if not exists agent_runs(id text primary key,chat_id integer not null references chats(id) on delete cascade,request_json text not null,status text not null check(status in ('queued','running','completed','failed')),error text,created_at text not null default current_timestamp,updated_at text not null default current_timestamp,lifecycle_status text not null default 'queued',phase text not null default 'queued',parent_run_id text references agent_runs(id) on delete cascade,root_run_id text,depth bigint not null default 0,cancel_requested_at bigint,attempt bigint not null default 0,reasoning_protocol integer not null default 0,previous_run_id text references agent_runs(id) on delete set null,workflow_paused integer not null default 0 check(workflow_paused in (0,1)))",
        "create table if not exists agent_run_events(run_id text not null references agent_runs(id) on delete cascade,sequence integer not null,event_json text not null,created_at text not null default current_timestamp,primary key(run_id,sequence))",
        "create table if not exists pending_questions(id text primary key,chat_id integer not null references chats(id) on delete cascade,run_id text not null references agent_runs(id) on delete cascade,tool_call_id text not null,questions_json text not null,created_at integer not null,answer_json text,answered_at integer,status text not null check(status in ('pending','answered','cancelled')),unique(run_id,tool_call_id))",
        "create table if not exists worker_results(run_id text primary key references agent_runs(id) on delete cascade,content text not null)",
        "create table if not exists accepted_settings_chat_effect_budgets (\n    run_id text primary key references agent_runs(id) on delete cascade,\n    principal_id text not null references users(id) on delete restrict,\n    model_limit integer not null check(model_limit > 0),\n    tool_limit integer not null check(tool_limit >= 0),\n    deadline integer not null,\n    model_used integer not null default 0 check(model_used >= 0),\n    tool_used integer not null default 0 check(tool_used >= 0)\n)",
        "create table if not exists run_original_authority_roots(run_id text primary key references agent_runs(id) on delete cascade,principal_id text not null,owner_epoch integer not null,origin text not null check(origin in ('session','device','schedule')),session_hash text,origin_epoch integer,device_id text,endpoint_id text,device_hash text,check((origin='session' and session_hash is not null and origin_epoch is not null and device_id is null and endpoint_id is null and device_hash is null) or (origin='device' and session_hash is null and origin_epoch is not null and device_id is not null and endpoint_id is not null and device_hash is not null) or (origin='schedule' and session_hash is null and origin_epoch is null and device_id is null and endpoint_id is null and device_hash is null)))",
        "create table if not exists run_original_authority_bindings(run_id text primary key references agent_runs(id) on delete cascade,source_run_id text not null references run_original_authority_roots(run_id) on delete cascade,parent_run_id text references run_original_authority_bindings(run_id) on delete cascade,depth integer not null check(depth>=0),principal_id text not null,project_id text,project_epoch integer,bot_id text,bot_epoch integer,check((project_id is null)=(project_epoch is null)),check((bot_id is null)=(bot_epoch is null)),check((parent_run_id is null and run_id=source_run_id and depth=0) or (parent_run_id is not null and run_id<>source_run_id and depth>0)))",
        "create table if not exists engine_observation_bindings(run_id text primary key references agent_runs(id) on delete cascade,engine text not null,session_id text not null,protocol_version integer not null check(protocol_version=1))",
        "drop table if exists engine_observation_cursors",
        "create table if not exists engine_readable_blocks(run_id text not null references agent_runs(id) on delete cascade,block_id text not null,role text not null check(role in ('assistant','thinking')),content text not null,closed integer not null check(closed in (0,1)),message_id integer references messages(id) on delete restrict,primary key(run_id,block_id),check((closed=0 and message_id is null) or closed=1))",
        "create table if not exists engine_mcp_calls(run_id text not null references engine_observation_bindings(run_id) on delete cascade,request_id text not null,call_id text not null unique,state text not null check(state in ('accepted','settled')),primary key(run_id,request_id))",
        "create table if not exists provider_sessions(chat_id integer primary key references chats(id) on delete cascade,principal_id text not null,provider_id text not null,account_id text not null,model_id text not null,compatibility text not null,session_id text not null unique,run_id text not null references agent_runs(id),state text not null check(state in ('active','ready','interrupted')),last_message integer not null default 0)",
        "create table if not exists run_retry_receipts(runtime_id text not null,principal_id text not null,operation_id text not null,source_run_id text not null,chat_id integer not null,run_id text not null unique,title text not null,primary key(runtime_id,principal_id,operation_id))",
        "create table if not exists retired_provider_sessions(session_id text primary key,chat_id integer not null references chats(id) on delete cascade)",
        "create index if not exists retired_provider_sessions_chat on retired_provider_sessions(chat_id)",
        "create table if not exists provider_session_observations(run_id text not null references agent_runs(id) on delete cascade,sequence integer not null,payload_json text not null,primary key(run_id,sequence))",
        "create table if not exists background_jobs(id text primary key,chat_id integer not null references chats(id) on delete cascade,started_by_run_id text not null references agent_runs(id) on delete cascade,principal text not null,command text not null,cwd text not null,notify text not null check(notify in ('exit','lines')),status text not null check(status in ('running','exited','stopped','timed_out','interrupted')),exit_code integer,started_at integer not null,ended_at integer,output_path text not null,output_start integer not null default 0,read_offset integer not null default 0)",
        "create table if not exists root_reports(id integer primary key,child_run_id text unique references agent_runs(id) on delete cascade,job_id text references background_jobs(id) on delete cascade,chat_id integer not null references chats(id) on delete cascade,ready_at integer,outcome text check(outcome in ('running','completed','failed','cancelled','interrupted')),content text,consumed_message_id integer,blocked text,check((child_run_id is null) <> (job_id is null)),check((ready_at is null and outcome is null and content is null) or (ready_at is not null and outcome is not null and content is not null)))",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx.transaction_mut())
            .await?;
    }
    let reports_schema: String = sqlx::query_scalar(
        "select sql from sqlite_master where type='table' and name='root_reports'",
    )
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    let terminal_outcomes = "outcome in ('completed','failed','cancelled','interrupted')";
    if reports_schema.contains(terminal_outcomes) {
        // SQLite cannot alter a CHECK constraint. Preserve report IDs and contents.
        sqlx::query("create table root_reports_upgraded(id integer primary key,child_run_id text unique references agent_runs(id) on delete cascade,job_id text references background_jobs(id) on delete cascade,chat_id integer not null references chats(id) on delete cascade,ready_at integer,outcome text check(outcome in ('running','completed','failed','cancelled','interrupted')),content text,consumed_message_id integer,blocked text,check((child_run_id is null) <> (job_id is null)),check((ready_at is null and outcome is null and content is null) or (ready_at is not null and outcome is not null and content is not null)))").execute(&mut **tx.transaction_mut()).await?;
        sqlx::query("insert into root_reports_upgraded(id,child_run_id,job_id,chat_id,ready_at,outcome,content,consumed_message_id,blocked) select id,child_run_id,job_id,chat_id,ready_at,outcome,content,consumed_message_id,blocked from root_reports").execute(&mut **tx.transaction_mut()).await?;
        sqlx::query("drop table root_reports")
            .execute(&mut **tx.transaction_mut())
            .await?;
        // Historical upgrades can temporarily have triggers referring to tables
        // recreated later. Avoid ALTER RENAME's validation of unrelated triggers.
        sqlx::query("create table root_reports(id integer primary key,child_run_id text unique references agent_runs(id) on delete cascade,job_id text references background_jobs(id) on delete cascade,chat_id integer not null references chats(id) on delete cascade,ready_at integer,outcome text check(outcome in ('running','completed','failed','cancelled','interrupted')),content text,consumed_message_id integer,blocked text,check((child_run_id is null) <> (job_id is null)),check((ready_at is null and outcome is null and content is null) or (ready_at is not null and outcome is not null and content is not null)))").execute(&mut **tx.transaction_mut()).await?;
        sqlx::query("insert into root_reports(id,child_run_id,job_id,chat_id,ready_at,outcome,content,consumed_message_id,blocked) select id,child_run_id,job_id,chat_id,ready_at,outcome,content,consumed_message_id,blocked from root_reports_upgraded").execute(&mut **tx.transaction_mut()).await?;
        sqlx::query("drop table root_reports_upgraded")
            .execute(&mut **tx.transaction_mut())
            .await?;
    }
    super::bookkeeping::add_column(
        &mut tx,
        "agent_runs",
        "lifecycle_status",
        "alter table agent_runs add column lifecycle_status text not null default 'queued'",
    )
    .await?;
    super::bookkeeping::add_column(
        &mut tx,
        "agent_runs",
        "phase",
        "alter table agent_runs add column phase text not null default 'queued'",
    )
    .await?;
    super::bookkeeping::add_column(&mut tx, "agent_runs", "parent_run_id", "alter table agent_runs add column parent_run_id text references agent_runs(id) on delete cascade").await?;
    super::bookkeeping::add_column(
        &mut tx,
        "agent_runs",
        "root_run_id",
        "alter table agent_runs add column root_run_id text",
    )
    .await?;
    super::bookkeeping::add_column(
        &mut tx,
        "agent_runs",
        "depth",
        "alter table agent_runs add column depth bigint not null default 0",
    )
    .await?;
    super::bookkeeping::add_column(
        &mut tx,
        "agent_runs",
        "cancel_requested_at",
        "alter table agent_runs add column cancel_requested_at bigint",
    )
    .await?;
    super::bookkeeping::add_column(
        &mut tx,
        "agent_runs",
        "attempt",
        "alter table agent_runs add column attempt bigint not null default 0",
    )
    .await?;
    super::bookkeeping::add_column(
        &mut tx,
        "agent_runs",
        "reasoning_protocol",
        "alter table agent_runs add column reasoning_protocol integer not null default 0",
    )
    .await?;
    super::bookkeeping::add_column(&mut tx, "agent_runs", "previous_run_id", "alter table agent_runs add column previous_run_id text references agent_runs(id) on delete set null").await?;
    super::bookkeeping::add_column(&mut tx, "agent_runs", "workflow_paused", "alter table agent_runs add column workflow_paused integer not null default 0 check(workflow_paused in (0,1))").await?;
    let terminal_message_link_applied: bool = sqlx::query_scalar(
        "select exists(select 1 from canonical_schema_migrations where version=$1)",
    )
    .bind(TERMINAL_MESSAGE_LINK)
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if !terminal_message_link_applied {
        let has_old_column: bool = sqlx::query_scalar(
            "select exists(select 1 from pragma_table_info('agent_runs')
                where name='usage_limit_message_id')",
        )
        .fetch_one(&mut **tx.transaction_mut())
        .await?;
        if has_old_column {
            sqlx::query("drop index if exists agent_runs_usage_limit_notice")
                .execute(&mut **tx.transaction_mut())
                .await?;
            sqlx::query("alter table agent_runs rename column usage_limit_message_id to terminal_message_id")
                .execute(&mut **tx.transaction_mut())
                .await?;
        }
    }
    for (column, statement) in [
        (
            "resume_at_reset",
            "alter table agent_runs add column resume_at_reset integer not null default 0 check(resume_at_reset in (0,1))",
        ),
        (
            "resumed_at",
            "alter table agent_runs add column resumed_at integer",
        ),
        (
            "resumed_account_label",
            "alter table agent_runs add column resumed_account_label text",
        ),
        (
            "resumed_trigger",
            "alter table agent_runs add column resumed_trigger text not null default 'unknown' check(resumed_trigger in ('unknown','at_reset','other_account'))",
        ),
        (
            "user_turn_message_id",
            "alter table agent_runs add column user_turn_message_id integer references messages(id) on delete set null",
        ),
        (
            "terminal_message_id",
            "alter table agent_runs add column terminal_message_id integer references messages(id) on delete set null",
        ),
    ] {
        super::bookkeeping::add_column(&mut tx, "agent_runs", column, statement).await?;
    }
    super::bookkeeping::drop_column(
        &mut tx,
        "run_original_authority_bindings",
        "snapshot_hash",
        "alter table run_original_authority_bindings drop column snapshot_hash",
    )
    .await?;
    let checkout_applied: bool = sqlx::query_scalar(
        "select exists(select 1 from canonical_schema_migrations where version=71012103)",
    )
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if !checkout_applied {
        sqlx::query("drop trigger if exists run_original_authority_bindings_immutable")
            .execute(&mut **tx.transaction_mut())
            .await?;
    }
    let dismissal_upgraded: bool = sqlx::query_scalar(
        "select exists(select 1 from canonical_schema_migrations where version=$1)",
    )
    .bind(QUESTION_DISMISSAL)
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if !dismissal_upgraded {
        // SQLite cannot change the existing status check in place.
        sqlx::raw_sql(
            "create table pending_questions_with_dismissal(id text primary key,chat_id integer not null references chats(id) on delete cascade,run_id text not null references agent_runs(id) on delete cascade,tool_call_id text not null,questions_json text not null,created_at integer not null,answer_json text,answered_at integer,status text not null check(status in ('pending','answered','dismissed','cancelled')),unique(run_id,tool_call_id));
             insert into pending_questions_with_dismissal(id,chat_id,run_id,tool_call_id,questions_json,created_at,answer_json,answered_at,status)
                 select id,chat_id,run_id,tool_call_id,questions_json,created_at,answer_json,answered_at,status from pending_questions;
             drop table pending_questions;
             alter table pending_questions_with_dismissal rename to pending_questions;",
        )
        .execute(&mut **tx.transaction_mut())
        .await?;
    }
    for statement in [
        "create unique index if not exists pending_questions_run on pending_questions(run_id) where status='pending'",
        "create index if not exists agent_runs_parent_idx on agent_runs(parent_run_id)",
        "create index if not exists agent_runs_chat_idx on agent_runs(chat_id)",
        "create index if not exists agent_runs_resume_at_reset on agent_runs(id) where resume_at_reset=1",
        "create unique index if not exists agent_runs_terminal_notice on agent_runs(terminal_message_id) where terminal_message_id is not null",
        "create trigger if not exists accepted_settings_chat_effect_budgets_immutable\nbefore update of run_id,principal_id,model_limit,tool_limit,deadline on accepted_settings_chat_effect_budgets\nbegin select raise(abort, 'Accepted work limits are immutable'); end",
        "create index if not exists run_original_authority_source on run_original_authority_bindings(source_run_id)",
        "create trigger if not exists run_original_authority_roots_immutable before update on run_original_authority_roots begin select raise(abort,'Original accepted authority is immutable'); end",
        "create trigger if not exists run_original_authority_bindings_immutable before update on run_original_authority_bindings when not (new.run_id=old.run_id and new.source_run_id=old.source_run_id and new.depth=old.depth and new.principal_id=old.principal_id and new.bot_id is old.bot_id and new.bot_epoch is old.bot_epoch and ((old.project_id is null and old.project_epoch is null and new.project_id is not null and new.project_epoch is not null and old.parent_run_id is null and new.parent_run_id is null) or (old.parent_run_id is not null and new.parent_run_id=old.parent_run_id and new.project_id is old.project_id and new.project_epoch is old.project_epoch and exists(select 1 from agent_runs r where r.id=old.run_id and r.lifecycle_status='queued' and r.cancel_requested_at is null and json_extract(r.request_json,'$.worktree.owner') is not r.id)))) begin select raise(abort,'Original accepted binding permits only once-only Auto narrowing or queued worker checkout attachment'); end",
        "create trigger if not exists engine_observation_bindings_immutable before update on engine_observation_bindings begin select raise(abort,'Engine observation binding is immutable'); end",
        "create unique index if not exists agent_runs_previous_run_unique on agent_runs(previous_run_id) where previous_run_id is not null",
        "create index if not exists background_jobs_chat on background_jobs(chat_id,status)",
        "create index if not exists root_reports_pending on root_reports(chat_id) where ready_at is not null and consumed_message_id is null",
        "create unique index if not exists agent_run_child_report_once on agent_run_events(run_id,json_extract(event_json,'$.run_id')) where json_extract(event_json,'$.type')='child_run_completed'",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx.transaction_mut())
            .await?;
    }
    let applied: bool = sqlx::query_scalar(
        "select exists(select 1 from canonical_schema_migrations where version=14)",
    )
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if !applied {
        sqlx::query("update agent_runs set lifecycle_status=status,phase=case when status in ('completed','failed') then 'terminal' else status end,root_run_id=id").execute(&mut **tx.transaction_mut()).await?;
    }
    let retries_upgraded: bool = sqlx::query_scalar(
        "select exists(select 1 from canonical_schema_migrations where version=$1)",
    )
    .bind(TYPED_RETRY_EVENTS)
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if !retries_upgraded {
        // The old reason was arbitrary text: retain the event without presenting it as a rate limit.
        sqlx::query("update agent_run_events set event_json=json_set(event_json,'$.reason','other','$.max',2,'$.user_started',json('false')) where json_extract(event_json,'$.type')='retry_scheduled' and json_type(event_json,'$.max') is null")
            .execute(&mut **tx.transaction_mut())
            .await?;
    }
    for (version, name) in versions {
        sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values($1,$2,$3) on conflict(version) do nothing").bind(version).bind(name).bind(crate::storage::unix_timestamp()? as i64).execute(&mut **tx.transaction_mut()).await?;
    }
    tx.commit().await?;
    super::bot_asks::migrate(database).await
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod accepted_settings_chat_effect_budgets_tests {
    use super::*;
    const VERSION: i64 = 710047;

    #[tokio::test]
    async fn foreign_owner_refuses_before_budget_schema_and_keeps_exact_bytes() {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        sqlx::query("create table canonical_schema_migrations(version integer primary key,name text not null,applied_at integer not null)")
            .execute(database.pool()).await.unwrap();
        sqlx::query("insert into canonical_schema_migrations values($1,'foreign_owner',0)")
            .bind(VERSION)
            .execute(database.pool())
            .await
            .unwrap();
        sqlx::query("create table retained(body blob,enabled boolean)")
            .execute(database.pool())
            .await
            .unwrap();
        let bytes = " 日本🙂\r\ne\u{301}\n".as_bytes();
        sqlx::query("insert into retained values($1,false)")
            .bind(bytes)
            .execute(database.pool())
            .await
            .unwrap();
        assert!(migrate_agent_runs(&database).await.is_err());
        assert_eq!(sqlx::query_scalar::<_,i64>("select count(*) from sqlite_schema where name='accepted_settings_chat_effect_budgets'")
            .fetch_one(database.pool()).await.unwrap(), 0);
        let retained: (Vec<u8>, bool) = sqlx::query_as("select body,enabled from retained")
            .fetch_one(database.pool())
            .await
            .unwrap();
        assert_eq!(retained, (bytes.to_vec(), false));
    }
    #[tokio::test]
    async fn canonical_rerun_never_assigns_historical_limits() {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        crate::storage::db::migrations::canonical::migrate(&database)
            .await
            .unwrap();
        migrate_agent_runs(&database).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "select count(*) from accepted_settings_chat_effect_budgets"
            )
            .fetch_one(database.pool())
            .await
            .unwrap(),
            0
        );
    }
}
