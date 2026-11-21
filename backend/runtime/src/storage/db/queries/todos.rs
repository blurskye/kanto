//! A chat's todo list: one row per chat holding the whole list the agent last sent.

use crate::storage::db::{with_transaction, Database, Transaction};
use crate::storage::unix_timestamp;
use kanto_contracts::todos::Todo;

#[cfg(test)]
mod tests;

pub async fn migrate_chat_todos(database: &Database) -> anyhow::Result<()> {
    let query = "create table if not exists chat_todos(chat_id integer primary key references chats(id) on delete cascade,todos_json text not null,updated_at text not null)";
    sqlx::query(query).execute(database.pool()).await?;
    Ok(())
}

pub async fn load_todos(database: &Database, chat_id: i64) -> anyhow::Result<Vec<Todo>> {
    let raw: Option<String> =
        sqlx::query_scalar("select todos_json from chat_todos where chat_id=$1")
            .bind(chat_id)
            .fetch_optional(database.pool())
            .await?;
    raw.map_or(Ok(Vec::new()), |raw| {
        serde_json::from_str(&raw).map_err(Into::into)
    })
}

/// Replace the chat's list. An empty list removes the row.
pub async fn save_todos(database: &Database, chat_id: i64, todos: &[Todo]) -> anyhow::Result<()> {
    if todos.is_empty() {
        sqlx::query("delete from chat_todos where chat_id=$1")
            .bind(chat_id)
            .execute(database.pool())
            .await?;
        return Ok(());
    }
    sqlx::query("insert into chat_todos(chat_id,todos_json,updated_at) values($1,$2,$3) on conflict(chat_id) do update set todos_json=excluded.todos_json,updated_at=excluded.updated_at")
        .bind(chat_id)
        .bind(serde_json::to_string(todos)?)
        .bind(unix_timestamp()?.to_string())
        .execute(database.pool())
        .await?;
    Ok(())
}

/// Give a fork the list its copied transcript ends with, replayed the way the clients do,
/// so a fork made earlier in a chat does not take the source's later list.
pub async fn rebuild_todos(tx: &mut Transaction<'_>, chat_id: i64) -> anyhow::Result<()> {
    with_transaction!(tx, |conn| {
        use futures_util::TryStreamExt;
        let mut todos = Vec::new();
        {
            let mut calls = sqlx::query_as::<_, (String, String)>("select tool_name, json_extract(tool_presentation_json,'$.arguments') from messages where chat_id=$1 and tool_success=1 and tool_name in ('todo_write','propose_plan') and tool_presentation_json is not null order by id")
                .bind(chat_id).fetch(&mut **conn);
            while let Some((name, arguments)) = calls.try_next().await? {
                kanto_contracts::todos::apply(&mut todos, &name, &arguments);
            }
        }
        if !todos.is_empty() {
            sqlx::query("insert into chat_todos(chat_id,todos_json,updated_at) values($1,$2,$3)")
                .bind(chat_id)
                .bind(serde_json::to_string(&todos)?)
                .bind(unix_timestamp()?.to_string())
                .execute(&mut **conn)
                .await?;
        }
        Ok(())
    })
}
