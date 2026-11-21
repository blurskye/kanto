//! Read-side row decoding for run inspection and active-run discovery.
use crate::storage::db::Database;

pub async fn latest_active_agent_run(
    database: &Database,
    chat_id: i64,
) -> anyhow::Result<Option<(String, i64, String, i64, i64, i64, String)>> {
    let q = "select r.id,r.chat_id,r.lifecycle_status,coalesce((select max(e.sequence) from agent_run_events e where e.run_id=r.id),0),coalesce((select max(m.id) from messages m where m.chat_id=r.chat_id),0),coalesce((select max(e.sequence) from agent_run_events e where e.run_id=r.id and e.event_json='{\"type\":\"assistant_message_completed\"}'),0),coalesce(json_extract(r.request_json,'$.mode'),'build') from agent_runs r where r.chat_id=$1 and (r.parent_run_id is null or not exists(select 1 from agent_runs p where p.id=r.parent_run_id and p.chat_id=r.chat_id)) and r.lifecycle_status in ('queued','running','cancelling') order by r.created_at desc limit 1";
    Ok({
        let p = database.pool();
        sqlx::query_as(q).bind(chat_id).fetch_optional(p).await?
    })
}

#[derive(sqlx::FromRow)]
pub struct RunInspectionRow {
    pub run_id: String,
    pub chat_id: i64,
    pub status: String,
    pub phase: String,
    pub parent_run_id: Option<String>,
    pub root_run_id: String,
    pub depth: i64,
    pub attempt: i64,
    pub last_sequence: i64,
    pub latest_continuation_run_id: Option<String>,
    pub bot_id: Option<String>,
    pub stop: Option<String>,
    pub resume_at_reset: bool,
    pub resumed_at: Option<i64>,
    pub resumed_account_label: Option<String>,
    pub resumed_trigger: String,
    pub elapsed_seconds: Option<i64>,
}

pub async fn inspect_agent_run(
    database: &Database,
    run_id: &str,
) -> anyhow::Result<Option<RunInspectionRow>> {
    let mut query = sqlx::QueryBuilder::new(format!(
        "with recursive successors(id,chat_id,principal) as (
            select id,chat_id,json_extract(request_json,'$.execution_principal')
            from agent_runs where id=$1
            union all
            select s.id,s.chat_id,json_extract(s.request_json,'$.execution_principal')
            from agent_runs s join successors p on s.previous_run_id=p.id
            where s.parent_run_id is null and s.chat_id=p.chat_id
            and json_extract(s.request_json,'$.execution_principal') is p.principal
        )
        select
            r.id as run_id,
            r.chat_id as chat_id,
            r.lifecycle_status as status,
            r.phase as phase,
            r.parent_run_id as parent_run_id,
            r.root_run_id as root_run_id,
            r.depth as depth,
            r.attempt as attempt,
            coalesce((select max(e.sequence) from agent_run_events e where e.run_id=r.id),0) as last_sequence,
            (select s.id from agent_runs s join successors c on c.id=s.id where s.id<>r.id order by s.rowid desc limit 1) as latest_continuation_run_id,
            json_extract(r.request_json,'$.bot_id') as bot_id,
            {stop} as stop,
            r.resume_at_reset as resume_at_reset,
            r.resumed_at as resumed_at,
            r.resumed_account_label as resumed_account_label,
            r.resumed_trigger as resumed_trigger,
            unixepoch() - case when r.created_at glob '*[^0-9]*' then unixepoch(r.created_at) else cast(r.created_at as integer) end as elapsed_seconds
        from agent_runs r where r.id=$1",
        stop = super::resume::STOP,
    ));
    Ok(query
        .build_query_as()
        .bind(run_id)
        .fetch_optional(database.pool())
        .await?)
}
