//! Executable-task schema: execution extension, steering and
//! terminal results.
use crate::storage::{db::Database, unix_timestamp};

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    macro_rules! migrate {
        ($pool:expr) => {{
            let mut tx = $pool.begin().await?;
            sqlx::query("drop table if exists task_admission_lock").execute(&mut *tx).await?;
            sqlx::query("create table if not exists task_executions(task_id bigint primary key references tasks(id) on delete restrict,chat_id bigint not null unique references chats(id) on delete restrict,principal_id text not null references users(id) on delete restrict,operation_id text not null,intent_hash text not null,objective text not null,criteria_json text not null,caller_chat_id bigint references chats(id) on delete restrict,bot_id text,run_id text not null unique references agent_runs(id) on delete restrict,limits_json text not null,model_limit bigint not null,tool_limit bigint not null,worker_limit bigint not null,model_used bigint not null default 0,tool_used bigint not null default 0,deadline bigint not null,limit_reason text,unique(principal_id,operation_id))").execute(&mut *tx).await?;
            sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values (17,'executable_tasks',$1) on conflict(version) do nothing")
                .bind(unix_timestamp()? as i64).execute(&mut *tx).await?;
            sqlx::query("create table if not exists task_results(task_id bigint not null references task_executions(task_id) on delete restrict,run_id text not null references agent_runs(id) on delete restrict,chat_id bigint not null references chats(id) on delete restrict,status text not null,through_message_id bigint not null,committed_at bigint not null,primary key(task_id,run_id))").execute(&mut *tx).await?;
            sqlx::query("create table if not exists task_steering(task_id bigint not null references task_executions(task_id) on delete restrict,sequence bigint not null,operation_id text not null,message text not null,principal_id text not null references users(id) on delete restrict,received_at bigint not null,applied_message_id bigint references messages(id) on delete restrict,primary key(task_id,sequence),unique(task_id,operation_id))").execute(&mut *tx).await?;
            // Keep installed task queues intact; workers have no task_id.
            sqlx::query("create table if not exists worker_steering(run_id text not null references agent_runs(id) on delete restrict,sequence bigint not null,operation_id text not null,message text not null,principal_id text not null references users(id) on delete restrict,received_at bigint not null,applied_message_id bigint references messages(id) on delete restrict,primary key(run_id,sequence),unique(run_id,operation_id))").execute(&mut *tx).await?;
            sqlx::query("insert into canonical_schema_migrations(version,name,applied_at) values (18,'task_controls_and_delivery',$1) on conflict(version) do nothing").bind(unix_timestamp()? as i64).execute(&mut *tx).await?;
            tx.commit().await?;
        }};
    }
    {
        let p = database.pool();
        migrate!(p)
    }
    let mut tx = database.write_transaction().await?;
    super::bookkeeping::drop_column(
        &mut tx,
        "task_results",
        "acknowledged_at",
        "alter table task_results drop column acknowledged_at",
    )
    .await?;
    tx.commit().await
}

pub(super) async fn migrate_chat_steering(database: &Database) -> anyhow::Result<()> {
    const VERSION: i64 = 71116901;
    if super::bookkeeping::applied(database, VERSION).await? {
        return Ok(());
    }
    let mut tx = database.write_transaction().await?;
    for sql in [
        "alter table messages add column steered integer not null default 0",
        "alter table task_steering add column attachments_json text",
        "alter table worker_steering add column attachments_json text",
        "update messages set steered=1 where id in (select applied_message_id from task_steering union all select applied_message_id from worker_steering)",
    ] {
        sqlx::query(sql).execute(&mut **tx.transaction_mut()).await?;
    }
    super::bookkeeping::record_in(&mut tx, VERSION, "chat_steering").await?;
    tx.commit().await
}
