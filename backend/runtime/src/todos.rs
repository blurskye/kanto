//! The `todo_write` tool: the agent sends its whole todo list and Kanto saves it for the chat.
//! The goal loop in `runs::coordinator::goal` reads the saved list.

use crate::storage::db::{queries, Database};
use kanto_contracts::todos::{Todo, TodoStatus};
use serde_json::{json, Value};

pub const DESCRIPTION: &str = "Keep a todo list for larger work with three or more distinct steps. Send the whole list every time. Each item has `content`, a `status` (pending, in_progress, completed or blocked) and optionally `activeForm`, the present-tense wording shown while you work on it. Keep one item in_progress at a time and mark it completed as soon as it is done. Mark an item blocked only when you cannot continue without the user, and give a one-sentence `reason`. Skip it for small tasks, quick fixes and questions.";

pub fn schema() -> Value {
    let text = json!({"type":"string","minLength":1});
    json!({"type":"object","additionalProperties":false,"required":["todos"],"properties":{
        "todos":{"type":"array","maxItems":kanto_contracts::todos::MAX_TODOS,"items":{
            "type":"object","additionalProperties":false,"required":["content","status"],"properties":{
                "content":text,
                "status":{"type":"string","enum":["pending","in_progress","completed","blocked"]},
                "activeForm":text,
                "reason":{"type":"string","minLength":1,"description":"Required when status is blocked."}
            }
        }}
    }})
}

/// Save the list and return it as JSON for the chat to show.
pub async fn write(database: &Database, chat_id: i64, arguments: &Value) -> anyhow::Result<String> {
    let todos = kanto_contracts::todos::parse(arguments).map_err(anyhow::Error::msg)?;
    queries::todos::save_todos(database, chat_id, &todos).await?;
    Ok(serde_json::to_string(&todos)?)
}

/// What the model reads back instead of the whole list it just sent.
pub fn acknowledgment(todos: &[Todo]) -> String {
    let done = todos
        .iter()
        .filter(|todo| todo.status == TodoStatus::Completed)
        .count();
    format!("Todo list saved: {done} of {} done.", todos.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn database() -> Database {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        let pool = database.sqlite_pool().expect("sqlite fixture");
        sqlx::query("create table chats (id integer primary key, title text not null)")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("insert into chats(id,title) values(1,'Chat')")
            .execute(pool)
            .await
            .unwrap();
        queries::todos::migrate_chat_todos(&database).await.unwrap();
        database
    }

    #[tokio::test]
    async fn the_tool_saves_the_whole_list_and_rejects_bad_lists_without_changing_it() {
        let database = database().await;
        let first = json!({"todos":[
            {"content":"Read the code","status":"completed"},
            {"content":"Fix it","status":"in_progress","activeForm":"Fixing it"}
        ]});
        let output = write(&database, 1, &first).await.unwrap();
        let saved = queries::todos::load_todos(&database, 1).await.unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(serde_json::from_str::<Vec<Todo>>(&output).unwrap(), saved);
        assert_eq!(acknowledgment(&saved), "Todo list saved: 1 of 2 done.");

        let blocked_without_reason = json!({"todos":[{"content":"Deploy","status":"blocked"}]});
        assert!(write(&database, 1, &blocked_without_reason).await.is_err());
        assert_eq!(
            queries::todos::load_todos(&database, 1).await.unwrap(),
            saved
        );

        write(&database, 1, &json!({"todos":[]})).await.unwrap();
        assert!(queries::todos::load_todos(&database, 1)
            .await
            .unwrap()
            .is_empty());
    }
}
