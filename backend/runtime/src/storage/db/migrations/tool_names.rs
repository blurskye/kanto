//! Saved settings name tools by their current names. Tools were renamed to
//! `group_action` names, and `write_file` folded into `file_patch`.
use crate::storage::db::Database;
use serde_json::Value;

const VERSION: i64 = 71107201;
const NAME: &str = "tool_names";

const RENAMED: &[(&str, &str)] = &[
    ("read_file", "file_read"),
    ("edit_files", "file_patch"),
    ("write_file", "file_patch"),
    ("run_command", "command_run"),
    ("job_output", "command_output"),
    ("stop_job", "command_stop"),
    ("delegate_to_subagent", "subagent_start"),
    ("list_workers", "subagent_list"),
    ("message_worker", "subagent_message"),
    ("stop_worker", "subagent_stop"),
];

/// Runs after the tables it rewrites exist: tool rules, hooks, agent tool lists
/// and the tools a chat has loaded.
pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    if super::applied(database, VERSION).await? {
        return Ok(());
    }
    let mut tx = database.write_transaction().await?;
    for (select, update) in [
        (
            "select principal_id,policy from tool_policy_settings",
            "update tool_policy_settings set policy=$1 where principal_id=$2",
        ),
        (
            "select id,payload from hook_definitions",
            "update hook_definitions set payload=$1 where id=$2",
        ),
        (
            "select agent_id,tools_json from agent_tools",
            "update agent_tools set tools_json=$1 where agent_id=$2",
        ),
    ] {
        let rows: Vec<(String, String)> = sqlx::query_as(select)
            .fetch_all(&mut **tx.transaction_mut())
            .await?;
        for (id, text) in rows {
            let Ok(mut value) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if rename(&mut value) {
                sqlx::query(update)
                    .bind(serde_json::to_string(&value)?)
                    .bind(id)
                    .execute(&mut **tx.transaction_mut())
                    .await?;
            }
        }
    }
    // write_file was only ever loaded through tool_search; file_patch is always offered.
    sqlx::query("delete from chat_loaded_tools where tool_name='write_file'")
        .execute(&mut **tx.transaction_mut())
        .await?;
    super::record_in(&mut tx, VERSION, NAME).await?;
    tx.commit().await
}

/// Renames every string that names an old tool. A list keeps one entry per tool,
/// and a rule for `edit_files` wins over one for `write_file`.
fn rename(value: &mut Value) -> bool {
    match value {
        Value::String(text) => match RENAMED.iter().find(|(old, _)| old == text) {
            Some((_, new)) => {
                *text = (*new).to_owned();
                true
            }
            None => false,
        },
        Value::Array(items) => {
            let mut changed = false;
            let mut kept: Vec<(Value, bool)> = Vec::with_capacity(items.len());
            for mut item in std::mem::take(items) {
                let from_write = tool_named(&item) == Some("write_file");
                changed |= rename(&mut item);
                let tool = tool_named(&item)
                    .filter(|name| RENAMED.iter().any(|(_, new)| new == name))
                    .map(str::to_owned);
                let earlier = tool.as_deref().and_then(|tool| {
                    kept.iter()
                        .position(|(other, _)| tool_named(other) == Some(tool))
                });
                match earlier {
                    Some(index) => {
                        changed = true;
                        if kept[index].1 && !from_write {
                            kept[index] = (item, from_write);
                        }
                    }
                    None => kept.push((item, from_write)),
                }
            }
            *items = kept.into_iter().map(|(item, _)| item).collect();
            changed
        }
        Value::Object(fields) => fields
            .values_mut()
            .fold(false, |changed, field| rename(field) | changed),
        _ => false,
    }
}

/// The tool a list entry names: the entry itself, or a rule's `tool`.
fn tool_named(item: &Value) -> Option<&str> {
    match item {
        Value::String(text) => Some(text),
        Value::Object(fields) => fields.get("tool").and_then(Value::as_str),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn saved_lists_and_rules_name_the_new_tools_once() {
        let mut tools = json!(["read_file", "write_file", "edit_files", "glob", "browser"]);
        assert!(rename(&mut tools));
        assert_eq!(tools, json!(["file_read", "file_patch", "glob", "browser"]));
        let mut policy = json!({"rules": [
            {"tool": "write_file", "enabled": false},
            {"tool": "run_command", "enabled": true},
            {"tool": "edit_files", "enabled": true},
        ]});
        assert!(rename(&mut policy));
        assert_eq!(
            policy,
            json!({"rules": [
                {"tool": "file_patch", "enabled": true},
                {"tool": "command_run", "enabled": true},
            ]})
        );
        let mut only_write = json!({"rules": [{"tool": "write_file", "enabled": false}]});
        assert!(rename(&mut only_write));
        assert_eq!(
            only_write,
            json!({"rules": [{"tool": "file_patch", "enabled": false}]})
        );
        let mut untouched = json!({"command": ["echo", "echo"], "tool_kinds": ["glob"]});
        assert!(!rename(&mut untouched));
    }

    #[tokio::test]
    async fn an_installed_agent_list_is_upgraded_once() {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        super::super::canonical::migrate(&database).await.unwrap();
        sqlx::query("delete from canonical_schema_migrations where version=$1")
            .bind(VERSION)
            .execute(database.pool())
            .await
            .unwrap();
        sqlx::query("insert into agents(id,name,description,icon,provider,model,default_thinking_variant) values('a','A','','','p','m','')")
            .execute(database.pool())
            .await
            .unwrap();
        sqlx::query("insert into agent_tools(agent_id,tools_json) values('a','[\"run_command\",\"job_output\"]')")
            .execute(database.pool())
            .await
            .unwrap();
        migrate(&database).await.unwrap();
        migrate(&database).await.unwrap();
        let saved: String = sqlx::query_scalar("select tools_json from agent_tools")
            .fetch_one(database.pool())
            .await
            .unwrap();
        assert_eq!(saved, r#"["command_run","command_output"]"#);
    }
}
