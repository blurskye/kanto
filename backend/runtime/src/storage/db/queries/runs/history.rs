//! The run list across chats, cut to a time window. Visibility comes from the same
//! fragments as single-run observation, so the two cannot disagree on who may see a run.
//!
//! `agent_runs.created_at` is a `current_timestamp` text, and `updated_at` is that
//! text until the first update and unix seconds as text after it. Both are turned
//! into unix seconds here; the columns stay as they are.
use super::observation::{VISIBLE_RUN_FROM, VISIBLE_RUN_WHERE};
use kanto_contracts::runs::history::{RunKind, RunOrigin, RunRecord};
use kanto_contracts::runs::RunLifecycleState;

use crate::storage::db::Database;

// Use the accepted source for both history and live retry visibility, including descendants.
const SOURCE: &str = "coalesce((select b.source_run_id from run_original_authority_bindings b where b.run_id=r.id),coalesce(r.root_run_id,r.id))";
const OCCURRENCE: &str =
    "(select s.occurrence_id from schedule_effect_authority_captures s where s.run_id=j.source)";
const CONNECTION: &str = "(select i.connection_id from connector_work_admissions a join connector_inbound i on i.id=a.event_id where a.run_id=j.source)";

pub(crate) async fn user_started(database: &Database, run_id: &str) -> anyhow::Result<bool> {
    let mut query = sqlx::QueryBuilder::new(format!(
        "select {OCCURRENCE} is null and {CONNECTION} is null \
         from (select {SOURCE} as source from agent_runs r where r.id=$1) j"
    ));
    Ok(query
        .build_query_scalar()
        .bind(run_id)
        .fetch_one(database.pool())
        .await?)
}

/// Unix seconds from a timestamp column that holds either spelling.
fn seconds(column: &str) -> String {
    format!(
        "case when {column} glob '*[^0-9]*' then cast(strftime('%s',{column}) as integer) else cast({column} as integer) end"
    )
}

/// Runs the principal may see that overlap `[$2, $3)` and began before `$4` (when set).
/// Binds: `$1` principal, `$2` from, `$3` to, `$4` before. Every piece is a constant.
fn windowed() -> String {
    let created = seconds("r.created_at");
    let updated = seconds("r.updated_at");
    format!(
        "visible as (select r.id as run_id,{created} as created_at,case when r.lifecycle_status in ('completed','failed','cancelled','interrupted') then {updated} end as settled_at from {VISIBLE_RUN_FROM} where {VISIBLE_RUN_WHERE}),\
         windowed as (select * from visible where created_at<$3 and (settled_at is null or settled_at>=$2) and ($4 is null or created_at<$4))"
    )
}

/// Seconds that start the page: the `$5`th newest run's, so runs created in the
/// same second never split across two pages.
const EDGE: &str =
    "(select created_at from windowed order by created_at desc,run_id desc limit 1 offset $5-1)";

#[derive(sqlx::FromRow)]
struct Row {
    run_id: String,
    chat_id: i64,
    parent_run_id: Option<String>,
    depth: i64,
    status: String,
    created_at: i64,
    settled_at: Option<i64>,
    title: String,
    project_id: Option<String>,
    agent_id: Option<String>,
    model: Option<String>,
    workflow: bool,
    bot_id: Option<String>,
    occurrence_id: Option<String>,
    connection_id: Option<String>,
    worker_count: i64,
    step: Option<String>,
    report: Option<String>,
}

/// One page, newest first, and whether older runs remain in the window. A page holds
/// at least `limit` runs when that many exist, plus any made in the same second as its
/// last one.
pub(crate) async fn page(
    database: &Database,
    principal: &str,
    from: i64,
    to: i64,
    before: Option<i64>,
    limit: i64,
) -> anyhow::Result<(Vec<RunRecord>, bool)> {
    let windowed = windowed();
    let mut sql = sqlx::QueryBuilder::new(format!(
        "with {windowed},\
         page as (select * from windowed where {EDGE} is null or created_at>={EDGE}),\
         joined as (select p.run_id,p.created_at,p.settled_at,r.chat_id,r.parent_run_id,r.depth,r.lifecycle_status,r.request_json,r.error,c.title,c.project_id,(select cb.bot_id from chat_bots cb where cb.chat_id=c.id order by cb.position,cb.bot_id limit 1) as chat_bot,{SOURCE} as source from page p join agent_runs r on r.id=p.run_id join chats c on c.id=r.chat_id) \
         select run_id,chat_id,parent_run_id,depth,lifecycle_status as status,created_at,settled_at,title,cast(project_id as text) as project_id,\
         json_extract(request_json,'$.agent_id') as agent_id,\
         coalesce((select json_extract(e.event_json,'$.model_id') from agent_run_events e where e.run_id=j.run_id and json_extract(e.event_json,'$.type')='runtime_selected' order by e.sequence desc limit 1),json_extract(request_json,'$.preferred_model_id')) as model,\
         json_extract(request_json,'$.workflow') is not null as workflow,\
         coalesce(chat_bot,json_extract(request_json,'$.bot_id'),(select t.bot_id from task_executions t where t.run_id=j.source),(select s.bot_id from schedule_effect_authority_captures s where s.run_id=j.source)) as bot_id,\
         {OCCURRENCE} as occurrence_id,\
         {CONNECTION} as connection_id,\
         (select count(*) from agent_runs w where w.parent_run_id=j.run_id) as worker_count,\
         case when lifecycle_status in ('queued','running','cancelling') then (select coalesce(json_extract(e.event_json,'$.target'),json_extract(e.event_json,'$.name')) from agent_run_events e where e.run_id=j.run_id and json_extract(e.event_json,'$.type')='tool_started' order by e.sequence desc limit 1) end as step,\
         case when lifecycle_status='failed' then substr(ltrim(coalesce(error,(select m.content from messages m where m.chat_id=j.chat_id and m.role='assistant' order by m.id desc limit 1)),' '||char(9)||char(10)||char(13)),1,600) \
              when lifecycle_status='completed' then substr(ltrim(coalesce((select w.content from worker_results w where w.run_id=j.run_id),(select m.content from messages m where m.chat_id=j.chat_id and m.role='assistant' and m.id<=coalesce((select d.through_message_id from task_results d where d.run_id=j.run_id order by d.committed_at desc limit 1),9223372036854775807) order by m.id desc limit 1)),' '||char(9)||char(10)||char(13)),1,600) end as report \
         from joined j order by created_at desc,run_id desc"
    ));
    let rows: Vec<Row> = sql
        .build_query_as()
        .bind(principal)
        .bind(from)
        .bind(to)
        .bind(before)
        .bind(limit)
        .fetch_all(database.pool())
        .await?;
    let more = match rows.last() {
        Some(last) if rows.len() as i64 >= limit => {
            // Here `$5` is the page's last created time, not the limit.
            sqlx::QueryBuilder::new(format!(
                "with {windowed} select exists(select 1 from windowed where created_at<$5)"
            ))
            .build_query_scalar()
            .bind(principal)
            .bind(from)
            .bind(to)
            .bind(before)
            .bind(last.created_at)
            .fetch_one(database.pool())
            .await?
        }
        _ => false,
    };
    Ok((
        rows.into_iter()
            .map(record)
            .collect::<anyhow::Result<_>>()?,
        more,
    ))
}

/// A line of at most this many characters.
const LINE: usize = 240;

fn first_line(text: Option<String>) -> Option<String> {
    let text = text?;
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(line.chars().take(LINE).collect())
}

fn record(row: Row) -> anyhow::Result<RunRecord> {
    let status: RunLifecycleState = row
        .status
        .parse()
        .map_err(|_| anyhow::anyhow!("A stored run has an unknown lifecycle state."))?;
    let kind = if row.workflow {
        RunKind::Workflow
    } else if row.depth > 0 {
        RunKind::Subagent
    } else if row.bot_id.is_some() {
        RunKind::Bot
    } else {
        RunKind::Chat
    };
    let origin = match (row.occurrence_id, row.connection_id) {
        (Some(occurrence_id), _) => RunOrigin::Schedule { occurrence_id },
        (None, Some(connection_id)) => RunOrigin::Connector { connection_id },
        (None, None) => RunOrigin::Session,
    };
    Ok(RunRecord {
        run_id: row.run_id,
        chat_id: row.chat_id,
        parent_run_id: row.parent_run_id,
        kind,
        title: row.title,
        agent_id: row.agent_id,
        model: row.model,
        project_id: row.project_id,
        bot_id: row.bot_id,
        origin,
        created_at: row.created_at,
        settled_at: row.settled_at,
        status,
        worker_count: u32::try_from(row.worker_count).unwrap_or(u32::MAX),
        step: row
            .step
            .map(|step| step.chars().take(LINE).collect::<String>()),
        report: first_line(row.report),
    })
}

#[cfg(test)]
mod tests;
