//! Read-only accepted execution facts for disposable owner/boundary fixtures.
//! No admission, authorization or effect is manufactured by this query.
use crate::storage::db::Database;

pub async fn insert_agent_run(
    database: &Database,
    id: &str,
    chat_id: i64,
    request_json: &str,
) -> anyhow::Result<()> {
    insert_agent_run_with_parent(database, id, chat_id, request_json, None, id, 0).await
}

pub async fn insert_agent_run_with_parent(
    database: &Database,
    id: &str,
    chat_id: i64,
    request_json: &str,
    parent_run_id: Option<&str>,
    root_run_id: &str,
    depth: i64,
) -> anyhow::Result<()> {
    let q = "insert into agent_runs(id,chat_id,request_json,status,lifecycle_status,phase,parent_run_id,root_run_id,depth,reasoning_protocol) values($1,$2,$3,'queued','queued','queued',$4,$5,$6,1)";
    {
        let p = database.pool();
        sqlx::query(q)
            .bind(id)
            .bind(chat_id)
            .bind(request_json)
            .bind(parent_run_id)
            .bind(root_run_id)
            .bind(depth)
            .execute(p)
            .await?;
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
pub struct ExecutionFacts {
    pub snapshot: String,
    pub lifecycle: String,
    pub model_used: i64,
    pub tool_used: i64,
    pub model_limit: i64,
    pub tool_limit: i64,
    pub deadline: i64,
}
impl std::fmt::Debug for ExecutionFacts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExecutionFacts")
            .field("snapshot_bytes", &self.snapshot.len())
            .field("lifecycle", &self.lifecycle)
            .field("model_used", &self.model_used)
            .field("tool_used", &self.tool_used)
            .field("model_limit", &self.model_limit)
            .field("tool_limit", &self.tool_limit)
            .field("deadline", &self.deadline)
            .finish()
    }
}
pub async fn execution_facts(database: &Database, run: &str) -> ExecutionFacts {
    let row: (String, String, i64, i64, i64, i64, i64) = sqlx::query_as(
        "select r.request_json,r.lifecycle_status,b.model_used,b.tool_used,b.model_limit,b.tool_limit,b.deadline from agent_runs r join accepted_settings_chat_effect_budgets b on b.run_id=r.id where r.id=$1",
    )
    .bind(run)
    .fetch_one(database.pool())
    .await
    .expect("disposable accepted run has its original budget");
    ExecutionFacts {
        snapshot: row.0,
        lifecycle: row.1,
        model_used: row.2,
        tool_used: row.3,
        model_limit: row.4,
        tool_limit: row.5,
        deadline: row.6,
    }
}
