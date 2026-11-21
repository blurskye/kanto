//! Chat-owned command rows, output cursors and atomic report publication.
use crate::storage::db::{with_transaction, Database, Transaction};
use kanto_contracts::tools::project::{BackgroundJob, JobNotify};
use sqlx::Row;

pub struct StoredJob {
    pub job: BackgroundJob,
    pub output_path: String,
    pub output_start: i64,
}
fn decode(row: sqlx::sqlite::SqliteRow) -> anyhow::Result<StoredJob> {
    Ok(StoredJob {
        job: BackgroundJob {
            id: row.try_get("id")?,
            chat_id: row.try_get("chat_id")?,
            started_by_run_id: row.try_get("started_by_run_id")?,
            command: row.try_get("command")?,
            cwd: row.try_get("cwd")?,
            notify: match row.try_get::<&str, _>("notify")? {
                "lines" => JobNotify::Lines,
                _ => JobNotify::Exit,
            },
            status: row.try_get("status")?,
            exit_code: row.try_get("exit_code")?,
            started_at: row.try_get("started_at")?,
            ended_at: row.try_get("ended_at")?,
        },
        output_path: row.try_get("output_path")?,
        output_start: row.try_get("output_start")?,
    })
}
/// `principal` is the user whose run started the command. Only that user can
/// list, read or stop it, even when other admins use the same chat.
pub async fn insert(
    database: &Database,
    job: &BackgroundJob,
    path: &str,
    principal: &str,
) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    let count: i64 = sqlx::query_scalar(
        "select count(*) from background_jobs where chat_id=$1 and status='running'",
    )
    .bind(job.chat_id)
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    anyhow::ensure!(
        count < 8,
        "This chat already has 8 running background commands. Stop one before starting another."
    );
    sqlx::query("insert into background_jobs(id,chat_id,started_by_run_id,principal,command,cwd,notify,status,started_at,output_path) values($1,$2,$3,$4,$5,$6,$7,'running',$8,$9)")
        .bind(&job.id).bind(job.chat_id).bind(&job.started_by_run_id).bind(principal).bind(&job.command).bind(&job.cwd)
        .bind(if job.notify == JobNotify::Lines { "lines" } else { "exit" })
        .bind(job.started_at).bind(path).execute(&mut **tx.transaction_mut()).await?;
    tx.commit().await
}
pub async fn get(database: &Database, chat: i64, id: &str) -> anyhow::Result<StoredJob> {
    let row = sqlx::query("select * from background_jobs where chat_id=$1 and id=$2")
        .bind(chat)
        .bind(id)
        .fetch_optional(database.pool())
        .await?
        .ok_or_else(|| anyhow::anyhow!("Background command not found in this chat."))?;
    decode(row)
}
/// Whether `principal` started the command `id` in `chat`. Another principal's
/// command reads as absent, so its id does not reveal that it exists.
pub async fn owned(
    database: &Database,
    chat: i64,
    principal: &str,
    id: &str,
) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        "select exists(select 1 from background_jobs where chat_id=$1 and principal=$2 and id=$3)",
    )
    .bind(chat)
    .bind(principal)
    .bind(id)
    .fetch_one(database.pool())
    .await?)
}
/// The run that started a background job, in whichever chat the job belongs to.
pub async fn starter_run(database: &Database, id: &str) -> anyhow::Result<String> {
    let run: Option<String> =
        sqlx::query_scalar("select started_by_run_id from background_jobs where id=$1")
            .bind(id)
            .fetch_optional(database.pool())
            .await?;
    run.ok_or_else(|| anyhow::anyhow!("Background job is unavailable."))
}

pub async fn exists(database: &Database, chat: i64, id: &str) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        "select exists(select 1 from background_jobs where chat_id=$1 and id=$2)",
    )
    .bind(chat)
    .bind(id)
    .fetch_one(database.pool())
    .await?)
}
pub async fn list(
    database: &Database,
    chat: i64,
    principal: &str,
) -> anyhow::Result<Vec<BackgroundJob>> {
    sqlx::query("select * from background_jobs where chat_id=$1 and principal=$2 order by started_at desc,id")
        .bind(chat)
        .bind(principal)
        .fetch_all(database.pool())
        .await?
        .into_iter()
        .map(|row| Ok(decode(row)?.job))
        .collect()
}
/// Whether this principal has a command in the chat, including retained output
/// from commands that have already ended.
pub async fn has_owned(database: &Database, chat: i64, principal: &str) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        "select exists(select 1 from background_jobs where chat_id=$1 and principal=$2)",
    )
    .bind(chat)
    .bind(principal)
    .fetch_one(database.pool())
    .await?)
}
pub async fn running(database: &Database) -> anyhow::Result<Vec<StoredJob>> {
    sqlx::query("select * from background_jobs where status='running'")
        .fetch_all(database.pool())
        .await?
        .into_iter()
        .map(decode)
        .collect()
}
pub async fn retained_output_paths(database: &Database) -> anyhow::Result<Vec<String>> {
    Ok(
        sqlx::query_scalar("select output_path from background_jobs")
            .fetch_all(database.pool())
            .await?,
    )
}

pub async fn completed_output_paths_in(
    tx: &mut Transaction<'_>,
    chat: i64,
) -> anyhow::Result<Vec<String>> {
    with_transaction!(tx, |conn| Ok(sqlx::query_scalar(
        "select output_path from background_jobs where chat_id=$1 and status<>'running'"
    )
    .bind(chat)
    .fetch_all(&mut **conn)
    .await?))
}

pub async fn set_output_start(database: &Database, id: &str, start: i64) -> anyhow::Result<()> {
    sqlx::query("update background_jobs set output_start=$2 where id=$1")
        .bind(id)
        .bind(start)
        .execute(database.pool())
        .await?;
    Ok(())
}
pub async fn publish(database: &Database, id: &str, content: &str) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    super::runs::root_reports::publish_job_in(&mut tx, id, content, "running").await?;
    tx.commit().await
}
pub async fn finish(
    database: &Database,
    id: &str,
    status: &str,
    code: Option<i32>,
    content: &str,
) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    if finish_in(&mut tx, id, status, code).await? {
        super::runs::root_reports::publish_job_in(
            &mut tx,
            id,
            content,
            match (status, code) {
                ("exited", Some(0)) => "completed",
                ("stopped", _) => "cancelled",
                ("interrupted", _) => "interrupted",
                _ => "failed",
            },
        )
        .await?;
    }
    tx.commit().await
}
async fn finish_in(
    tx: &mut Transaction<'_>,
    id: &str,
    status: &str,
    code: Option<i32>,
) -> anyhow::Result<bool> {
    let now = i64::try_from(crate::storage::unix_timestamp()?)?;
    with_transaction!(tx, |conn| {
        Ok(sqlx::query("update background_jobs set status=$2,exit_code=$3,ended_at=$4 where id=$1 and status='running'")
        .bind(id).bind(status).bind(code).bind(now).execute(&mut **conn).await?.rows_affected() == 1)
    })
}

/// Include terminal starting runs and terminal jobs: a completed worker may
/// still own a command, and its command owner may still be saving settlement.
pub(crate) async fn subtree_jobs(
    database: &Database,
    run: &str,
) -> anyhow::Result<Vec<(String, i64)>> {
    Ok(sqlx::query_as("with recursive attempts(id,previous_run_id) as (select id,previous_run_id from agent_runs where id=$1 union select r.id,r.previous_run_id from agent_runs r join attempts a on r.id=a.previous_run_id), subtree(id) as (select id from attempts where previous_run_id is null union select r.id from agent_runs r join subtree s on r.parent_run_id=s.id or r.previous_run_id=s.id) select j.id,j.chat_id from background_jobs j join subtree s on s.id=j.started_by_run_id order by j.started_at,j.id")
        .bind(run).fetch_all(database.pool()).await?)
}
