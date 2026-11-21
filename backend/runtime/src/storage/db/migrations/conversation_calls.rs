//! Calls retain metadata and idempotent turn identity, never PCM or credentials.
use crate::storage::db::Database;
pub(crate) async fn migrate(database: &Database) -> anyhow::Result<()> {
    const VERSION: i64 = 71015609;
    const NAME: &str = "conversation_calls";
    let mut tx = database.pool().begin_with("BEGIN IMMEDIATE").await?;
    let applied: Option<String> =
        sqlx::query_scalar("select name from canonical_schema_migrations where version=$1")
            .bind(VERSION)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(name) = applied {
        anyhow::ensure!(
            name == NAME,
            "Call migration version belongs to another owner."
        );
        tx.rollback().await?;
        return Ok(());
    }
    for query in [
        "create table conversation_calls(id text primary key, chat_id integer not null references chats(id),principal_id text not null references users(id),view_json text not null,intent_json text not null,intent_hash text not null,origin_hash text not null,state text not null,ends_at integer not null)",
        "create table conversation_call_refusals(id text primary key,principal_id text not null references users(id),origin_hash text not null,intent_hash text,message text not null)",
        "create unique index conversation_call_chat on conversation_calls(chat_id) where state='active'",
        "create unique index conversation_call_principal on conversation_calls(principal_id) where state='active'",
        "create table conversation_voice_turns(call_id text not null references conversation_calls(id),turn integer not null,sha256 text not null,duration_ms integer not null,run_id text not null references agent_runs(id),steering integer not null,message_id integer references messages(id),steering_sequence integer,transcript text,transcription_state text not null default 'not_started',transcription_usage_json text,primary key(call_id,turn))",
    ] {sqlx::query(query).execute(&mut *tx).await?;}
    sqlx::query(
        "insert into canonical_schema_migrations(version,name,applied_at) values($1,$2,$3)",
    )
    .bind(VERSION)
    .bind(NAME)
    .bind(crate::storage::unix_timestamp()? as i64)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
