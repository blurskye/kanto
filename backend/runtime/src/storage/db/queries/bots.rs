//! Durable bot identity and thread-binding storage. Bot naming/icon policy,
//! identity derivation and run resolution stay with the bots domain owner;
//! this module only performs explicit principal-scoped reads/writes.

use crate::storage::db::Database;
use anyhow::Context;
use kanto_contracts::{
    bots::{Bot, BotProjects, EngineConfig, UpdateBot},
    events::{AppEvent, ChangeDomain},
};

type BotRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    i64,
    String,
    String,
    Option<String>,
);

/// Saved secret names as a JSON array. Values never belong in this column.
fn encode_names(names: &[String]) -> String {
    serde_json::to_string(names).unwrap_or_else(|_| "[]".to_owned())
}

/// An unreadable stored list fails closed: no names means no saved secret is usable.
fn decode_names(raw: &str) -> Vec<String> {
    serde_json::from_str(raw).unwrap_or_default()
}

/// A stored row whose engine setting cannot be read is an error, never a Host run.
fn bot(row: BotRow) -> anyhow::Result<Bot> {
    Ok(Bot {
        id: row.0,
        name: row.1,
        icon: row.2,
        instructions: row.3,
        agent_id: row.4,
        provider: row.5,
        model: row.6,
        thinking_variant: row.7,
        engine: serde_json::from_str::<EngineConfig>(&row.8)
            .context("Bot engine setting is unreadable.")?,
        ask_first: serde_json::from_str(&row.9).context("Bot permissions are unreadable.")?,
        // Unreadable grants grant nothing, so a damaged row fails closed.
        projects: serde_json::from_str(&row.10).unwrap_or_default(),
        created_at: row.11,
        revision: row.12,
        secrets: decode_names(&row.13),
        avatar_seed: row.14,
        model_selection: row
            .15
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .context("Choose the bot’s model again.")?,
    })
}

const LIST_SQL: &str = "select id,name,icon,instructions,agent_id,provider,model,thinking_variant,engine,ask_first,projects_json,created_at,revision,secrets,avatar_seed,model_selection from bots where principal_id=$1 order by created_at desc, id desc";
const BY_ID_SQL: &str = "select id,name,icon,instructions,agent_id,provider,model,thinking_variant,engine,ask_first,projects_json,created_at,revision,secrets,avatar_seed,model_selection from bots where principal_id=$1 and id=$2";
const FOR_CHAT_SQL: &str = "select id,name,icon,instructions,agent_id,provider,model,thinking_variant,engine,ask_first,projects_json,created_at,revision,secrets,avatar_seed,model_selection from bots where id=(select bot_id from chat_bots where chat_id=$1 order by position,bot_id limit 1)";
const CHAT_BOTS_SQL: &str = "select b.id,b.name,b.icon,b.instructions,b.agent_id,b.provider,b.model,b.thinking_variant,b.engine,b.ask_first,b.projects_json,b.created_at,b.revision,b.secrets,b.avatar_seed,b.model_selection from chat_bots cb join bots b on b.id=cb.bot_id where cb.chat_id=$1 order by cb.position,cb.bot_id";

/// Most bots one chat can hold.
pub const MAX_CHAT_BOTS: i64 = 8;

/// The durable bots one principal owns, newest first.
pub async fn list(database: &Database, principal_id: &str) -> anyhow::Result<Vec<Bot>> {
    let rows: Vec<BotRow> = {
        let pool = database.pool();
        sqlx::query_as(LIST_SQL)
            .bind(principal_id)
            .fetch_all(pool)
            .await?
    };
    rows.into_iter().map(bot).collect()
}

pub async fn by_id(
    database: &Database,
    principal_id: &str,
    id: &str,
) -> anyhow::Result<Option<Bot>> {
    let found: Option<BotRow> = {
        let pool = database.pool();
        sqlx::query_as(BY_ID_SQL)
            .bind(principal_id)
            .bind(id)
            .fetch_optional(pool)
            .await?
    };
    found.map(bot).transpose()
}

pub async fn insert(database: &Database, principal_id: &str, bot: &Bot) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    let query = "insert into bots(id,principal_id,name,icon,instructions,agent_id,provider,model,thinking_variant,engine,ask_first,projects_json,created_at,revision,secrets,avatar_seed,model_selection) values($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17)";
    let engine = serde_json::to_string(&bot.engine)?;
    {
        let pool = &mut **tx.transaction_mut();
        sqlx::query(query)
            .bind(&bot.id)
            .bind(principal_id)
            .bind(&bot.name)
            .bind(&bot.icon)
            .bind(&bot.instructions)
            .bind(&bot.agent_id)
            .bind(&bot.provider)
            .bind(&bot.model)
            .bind(&bot.thinking_variant)
            .bind(engine)
            .bind(serde_json::to_string(&bot.ask_first)?)
            .bind(serde_json::to_string(&bot.projects)?)
            .bind(bot.created_at)
            .bind(bot.revision)
            .bind(encode_names(&bot.secrets))
            .bind(&bot.avatar_seed)
            .bind(
                bot.model_selection
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?,
            )
            .execute(pool)
            .await?;
    }
    tx.publish(
        principal_id,
        AppEvent::DataChanged {
            domain: ChangeDomain::Sidebar,
        },
    );
    tx.commit().await?;
    Ok(())
}

/// The revision predicate and increment are one atomic write. RETURNING gives
/// this edit's saved version, not a later competing editor's read-back.
pub async fn update(
    database: &Database,
    principal_id: &str,
    request: &UpdateBot,
) -> anyhow::Result<Option<Bot>> {
    let mut tx = database.write_transaction().await?;
    let query = "update bots set name=$3,icon=$4,instructions=$5,agent_id=$6,provider=$7,model=$8,thinking_variant=$9,engine=$10,ask_first=$11,projects_json=$12,secrets=$14,avatar_seed=$15,model_selection=$16,revision=revision+1 where principal_id=$1 and id=$2 and revision=$13 and revision>0 and revision<9223372036854775807 returning id,name,icon,instructions,agent_id,provider,model,thinking_variant,engine,ask_first,projects_json,created_at,revision,secrets,avatar_seed,model_selection";
    let draft = &request.draft;
    let engine = serde_json::to_string(&draft.engine)?;
    let saved: Option<BotRow> = sqlx::query_as(query)
        .bind(principal_id)
        .bind(&request.id)
        .bind(&draft.name)
        .bind(&draft.icon)
        .bind(&draft.instructions)
        .bind(&draft.agent_id)
        .bind(&draft.provider)
        .bind(&draft.model)
        .bind(&draft.thinking_variant)
        .bind(engine)
        .bind(serde_json::to_string(&draft.ask_first)?)
        .bind(serde_json::to_string(&draft.projects)?)
        .bind(request.expected_revision)
        .bind(encode_names(&draft.secrets))
        .bind(&draft.avatar_seed)
        .bind(
            draft
                .model_selection
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
        )
        .fetch_optional(&mut **tx.transaction_mut())
        .await?;
    if saved.is_some() {
        tx.publish(
            principal_id,
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar,
            },
        );
    }
    tx.commit().await?;
    saved.map(bot).transpose()
}

pub async fn delete(database: &Database, principal_id: &str, id: &str) -> anyhow::Result<bool> {
    let mut tx = database.write_transaction().await?;
    let query = "delete from bots where principal_id=$1 and id=$2";
    let changed = {
        let pool = &mut **tx.transaction_mut();
        sqlx::query(query)
            .bind(principal_id)
            .bind(id)
            .execute(pool)
            .await?
            .rows_affected()
    };
    if changed > 0 {
        tx.publish(
            principal_id,
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar,
            },
        );
    }
    tx.commit().await?;
    Ok(changed > 0)
}

/// Bind a newly admitted thread to its first bot, or reaffirm a bot it already has.
/// A run never adds a second bot; `add_to_chat` does that on purpose.
pub async fn set_chat_bot(
    database: &Database,
    principal_id: &str,
    chat_id: i64,
    bot_id: &str,
) -> anyhow::Result<bool> {
    let mut tx = database.write_transaction().await?;
    let bound = bind_in(&mut tx, principal_id, chat_id, bot_id).await?;
    tx.commit().await?;
    Ok(bound)
}

/// `set_chat_bot` inside the caller's transaction.
pub(crate) async fn bind_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    principal_id: &str,
    chat_id: i64,
    bot_id: &str,
) -> anyhow::Result<bool> {
    let conn = &mut **tx.transaction_mut();
    let changed = sqlx::query("insert into chat_bots(chat_id,bot_id,position) select $1,$2,0 where exists(select 1 from chats where id=$1) and exists(select 1 from bots where id=$2 and principal_id=$3) and not exists(select 1 from chat_bots where chat_id=$1)")
        .bind(chat_id)
        .bind(bot_id)
        .bind(principal_id)
        .execute(&mut *conn)
        .await?
        .rows_affected();
    let bound = sqlx::query_scalar(
        "select exists(select 1 from chat_bots cb join bots b on b.id=cb.bot_id where cb.chat_id=$1 and cb.bot_id=$2 and b.principal_id=$3)",
    )
    .bind(chat_id)
    .bind(bot_id)
    .bind(principal_id)
    .fetch_one(&mut *conn)
    .await?;
    if changed > 0 {
        tx.publish(
            principal_id,
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar,
            },
        );
    }
    Ok(bound)
}

/// The chat's lead bot. Internal lookup only; public run resolution must check the principal.
pub(crate) async fn for_chat(database: &Database, chat_id: i64) -> anyhow::Result<Option<Bot>> {
    let found: Option<BotRow> = {
        let pool = database.pool();
        sqlx::query_as(FOR_CHAT_SQL)
            .bind(chat_id)
            .fetch_optional(pool)
            .await?
    };
    found.map(bot).transpose()
}

/// Every bot in the chat, lead first. Internal lookup only; callers check the principal.
pub(crate) async fn chat_bots(database: &Database, chat_id: i64) -> anyhow::Result<Vec<Bot>> {
    let rows: Vec<BotRow> = {
        let pool = database.pool();
        sqlx::query_as(CHAT_BOTS_SQL)
            .bind(chat_id)
            .fetch_all(pool)
            .await?
    };
    rows.into_iter().map(bot).collect()
}

/// The bot ids of each listed chat, lead first. Chats without bots are absent.
pub async fn bot_ids_for(
    database: &Database,
    chat_ids: &[i64],
) -> anyhow::Result<std::collections::HashMap<i64, Vec<String>>> {
    let mut found = std::collections::HashMap::<i64, Vec<String>>::new();
    if chat_ids.is_empty() {
        return Ok(found);
    }
    let rows: Vec<(i64, String)> = sqlx::query_as("select chat_id,bot_id from chat_bots where chat_id in (select value from json_each($1)) order by chat_id,position,bot_id")
        .bind(serde_json::to_string(chat_ids)?)
        .fetch_all(database.pool())
        .await?;
    for (chat, bot) in rows {
        found.entry(chat).or_default().push(bot);
    }
    Ok(found)
}

/// Add an owned bot to a chat as its last bot. Adding one already there changes nothing.
/// Returns the chat's bot ids afterwards. The caller has checked the chat's own rules.
pub async fn add_to_chat(
    database: &Database,
    principal_id: &str,
    chat_id: i64,
    bot_id: &str,
) -> anyhow::Result<Vec<String>> {
    let mut tx = database.write_transaction().await?;
    let changed = {
        let conn = &mut **tx.transaction_mut();
        let owned: bool =
            sqlx::query_scalar("select exists(select 1 from bots where id=$1 and principal_id=$2)")
                .bind(bot_id)
                .bind(principal_id)
                .fetch_one(&mut *conn)
                .await?;
        anyhow::ensure!(owned, "That bot no longer exists.");
        let count: i64 =
            sqlx::query_scalar("select count(*) from chat_bots where chat_id=$1 and bot_id<>$2")
                .bind(chat_id)
                .bind(bot_id)
                .fetch_one(&mut *conn)
                .await?;
        anyhow::ensure!(
            count < MAX_CHAT_BOTS,
            "A chat holds at most {MAX_CHAT_BOTS} bots."
        );
        // Replies written before the chat had several bots belong to the one it had.
        sqlx::query("update messages set bot_id=(select bot_id from chat_bots where chat_id=$1) where chat_id=$1 and bot_id is null and role in ('assistant','tool','provider_context') and (select count(*) from chat_bots where chat_id=$1)=1 and not exists(select 1 from chat_bots where chat_id=$1 and bot_id=$2)")
            .bind(chat_id)
            .bind(bot_id)
            .execute(&mut *conn)
            .await?;
        sqlx::query("insert or ignore into chat_bots(chat_id,bot_id,position) select $1,$2,coalesce((select max(position)+1 from chat_bots where chat_id=$1),0) where exists(select 1 from chats where id=$1)")
            .bind(chat_id)
            .bind(bot_id)
            .execute(&mut *conn)
            .await?
            .rows_affected()
    };
    let ids = chat_bot_ids_in(&mut tx, chat_id).await?;
    anyhow::ensure!(ids.iter().any(|id| id == bot_id), "Chat was not found.");
    if changed > 0 {
        tx.publish(
            principal_id,
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar,
            },
        );
    }
    tx.commit().await?;
    Ok(ids)
}

/// Take a bot out of a chat. The last bot leaving makes it a plain chat.
/// Returns the chat's bot ids afterwards.
pub async fn remove_from_chat(
    database: &Database,
    principal_id: &str,
    chat_id: i64,
    bot_id: &str,
) -> anyhow::Result<Vec<String>> {
    let mut tx = database.write_transaction().await?;
    let changed = sqlx::query("delete from chat_bots where chat_id=$1 and bot_id=$2 and exists(select 1 from bots where id=$2 and principal_id=$3)")
        .bind(chat_id)
        .bind(bot_id)
        .bind(principal_id)
        .execute(&mut **tx.transaction_mut())
        .await?
        .rows_affected();
    sqlx::query("delete from chat_bot_turns where chat_id=$1 and bot_id=$2 and exists(select 1 from bots where id=$2 and principal_id=$3)")
        .bind(chat_id)
        .bind(bot_id)
        .bind(principal_id)
        .execute(&mut **tx.transaction_mut())
        .await?;
    let ids = chat_bot_ids_in(&mut tx, chat_id).await?;
    if changed > 0 {
        tx.publish(
            principal_id,
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar,
            },
        );
    }
    tx.commit().await?;
    Ok(ids)
}

/// Whether a connector delivers into this chat. Such a chat keeps its one bot.
pub(crate) async fn is_connector_chat(database: &Database, chat_id: i64) -> anyhow::Result<bool> {
    Ok(
        sqlx::query_scalar("select exists(select 1 from connector_conversations where chat_id=$1)")
            .bind(chat_id)
            .fetch_one(database.pool())
            .await?,
    )
}

/// Whether the chat exists.
pub(crate) async fn chat_exists(database: &Database, chat_id: i64) -> anyhow::Result<bool> {
    Ok(
        sqlx::query_scalar("select exists(select 1 from chats where id=$1)")
            .bind(chat_id)
            .fetch_one(database.pool())
            .await?,
    )
}

/// The name of each bot that wrote in the chat, for the transcript other bots read.
pub(crate) async fn authors_in_chat(
    database: &Database,
    chat_id: i64,
) -> anyhow::Result<std::collections::HashMap<String, String>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "select distinct b.id,b.name from messages m join bots b on b.id=m.bot_id where m.chat_id=$1",
    )
    .bind(chat_id)
    .fetch_all(database.pool())
    .await?;
    Ok(rows.into_iter().collect())
}

/// Queue the bots that still owe a reply to the message `run` answers first.
pub(crate) async fn queue_turns_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    chat_id: i64,
    run: &str,
    bots: &[String],
) -> anyhow::Result<()> {
    for bot in bots {
        sqlx::query("insert into chat_bot_turns(chat_id,bot_id,after_run_id) values($1,$2,$3)")
            .bind(chat_id)
            .bind(bot)
            .bind(run)
            .execute(&mut **tx.transaction_mut())
            .await?;
    }
    Ok(())
}

/// Turns that will never run because the run before them stopped, failed or was
/// interrupted. The person who stopped it does not want the next bot to start.
pub(crate) async fn drop_dead_turns(database: &Database) -> anyhow::Result<()> {
    sqlx::query("delete from chat_bot_turns where exists(select 1 from agent_runs r where r.id=after_run_id and r.lifecycle_status in ('failed','cancelled','interrupted'))")
        .execute(database.pool())
        .await?;
    Ok(())
}

/// The next bot turn of each chat whose previous run finished and which has no run going.
/// One row per chat: its oldest waiting turn. Returns (turn, chat, bot, after_run).
pub(crate) async fn ready_turns(
    database: &Database,
    limit: i64,
) -> anyhow::Result<Vec<(i64, i64, String, String)>> {
    Ok(sqlx::query_as("select t.id,t.chat_id,t.bot_id,t.after_run_id from chat_bot_turns t join agent_runs r on r.id=t.after_run_id where r.lifecycle_status='completed' and t.id=(select min(o.id) from chat_bot_turns o where o.chat_id=t.chat_id) and not exists(select 1 from agent_runs a where a.chat_id=t.chat_id and a.parent_run_id is null and a.lifecycle_status in ('queued','running','cancelling')) order by t.id limit $1")
        .bind(limit)
        .fetch_all(database.pool())
        .await?)
}

/// The waiting turn of `bot` behind `previous` has started as `run`: it leaves the queue
/// and the turns behind it wait for `run`. False when no such turn is waiting.
pub(crate) async fn start_turn_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    chat_id: i64,
    bot_id: &str,
    previous: &str,
    run: &str,
) -> anyhow::Result<bool> {
    let turn: Option<i64> = sqlx::query_scalar("select id from chat_bot_turns where chat_id=$1 and bot_id=$2 and after_run_id=$3 order by id limit 1")
        .bind(chat_id)
        .bind(bot_id)
        .bind(previous)
        .fetch_optional(&mut **tx.transaction_mut())
        .await?;
    let Some(turn) = turn else { return Ok(false) };
    sqlx::query("update chat_bot_turns set after_run_id=$3 where chat_id=$1 and id>$2")
        .bind(chat_id)
        .bind(turn)
        .bind(run)
        .execute(&mut **tx.transaction_mut())
        .await?;
    sqlx::query("delete from chat_bot_turns where id=$1")
        .bind(turn)
        .execute(&mut **tx.transaction_mut())
        .await?;
    Ok(true)
}

/// A new message from the person replaces the replies still owed to the last one.
pub(crate) async fn clear_turns_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    chat_id: i64,
) -> anyhow::Result<()> {
    sqlx::query("delete from chat_bot_turns where chat_id=$1")
        .bind(chat_id)
        .execute(&mut **tx.transaction_mut())
        .await?;
    Ok(())
}

/// Give up one turn, for example because its bot can no longer take part.
pub(crate) async fn discard_turn(database: &Database, turn: i64) -> anyhow::Result<()> {
    sqlx::query("delete from chat_bot_turns where id=$1")
        .bind(turn)
        .execute(database.pool())
        .await?;
    Ok(())
}

async fn chat_bot_ids_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    chat_id: i64,
) -> anyhow::Result<Vec<String>> {
    Ok(
        sqlx::query_scalar(
            "select bot_id from chat_bots where chat_id=$1 order by position,bot_id",
        )
        .bind(chat_id)
        .fetch_all(&mut **tx.transaction_mut())
        .await?,
    )
}

/// The folder a bot made for one project, with the identity recorded for it.
pub async fn copy_of(
    database: &Database,
    bot_id: &str,
    project_id: &str,
) -> anyhow::Result<Option<(String, String, String)>> {
    let query =
        "select path,device,inode from bot_project_copies where bot_id=$1 and project_id=$2";
    let pool = database.pool();
    Ok(sqlx::query_as(query)
        .bind(bot_id)
        .bind(project_id)
        .fetch_optional(pool)
        .await?)
}

/// Record or replace the folder a bot made for one project.
pub async fn save_copy(
    database: &Database,
    principal_id: &str,
    bot_id: &str,
    project_id: &str,
    (path, device, inode): (&str, &str, &str),
) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    let query = "insert into bot_project_copies(bot_id,project_id,principal_id,path,device,inode) values($1,$2,$3,$4,$5,$6) on conflict(bot_id,project_id) do update set path=excluded.path,device=excluded.device,inode=excluded.inode";
    {
        let pool = &mut **tx.transaction_mut();
        sqlx::query(query)
            .bind(bot_id)
            .bind(project_id)
            .bind(principal_id)
            .bind(path)
            .bind(device)
            .bind(inode)
            .execute(pool)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Reopen conversational history, not an independently executing task.
pub async fn newest_chat(
    database: &Database,
    principal_id: &str,
    bot_id: &str,
) -> anyhow::Result<Option<i64>> {
    // Only chats this bot has to itself: a group chat is not the bot's own thread.
    let query = "select chats.id from chats join chat_bots cb on cb.chat_id=chats.id join bots on bots.id=cb.bot_id where cb.bot_id=$1 and bots.principal_id=$2 and (select count(*) from chat_bots o where o.chat_id=chats.id)=1 and not exists(select 1 from task_executions t where t.chat_id=chats.id) and not exists(select 1 from connector_conversations c where c.chat_id=chats.id) order by chats.updated_at desc, chats.id desc limit 1";
    {
        let pool = database.pool();
        Ok(sqlx::query_scalar(query)
            .bind(bot_id)
            .bind(principal_id)
            .fetch_optional(pool)
            .await?)
    }
}

/// The bot's newest chat in one registered project folder.
pub async fn newest_project_chat(
    database: &Database,
    principal_id: &str,
    bot_id: &str,
    directory_id: &str,
) -> anyhow::Result<Option<i64>> {
    let query = "select chats.id from chats join chat_bots cb on cb.chat_id=chats.id join bots on bots.id=cb.bot_id join project_directories d on d.project_id=chats.project_id and d.principal_id=bots.principal_id where cb.bot_id=$1 and bots.principal_id=$2 and d.directory_id=$3 order by chats.updated_at desc, chats.id desc limit 1";
    let pool = database.pool();
    Ok(sqlx::query_scalar(query)
        .bind(bot_id)
        .bind(principal_id)
        .bind(directory_id)
        .fetch_optional(pool)
        .await?)
}

/// True while a run of this bot in this project folder has not settled.
pub async fn has_active_run(
    database: &Database,
    bot_id: &str,
    directory_id: &str,
) -> anyhow::Result<bool> {
    let query = "select exists(select 1 from agent_runs where lifecycle_status not in ('completed','failed','cancelled','interrupted') and json_extract(request_json,'$.bot_id')=$1 and json_extract(request_json,'$.workspace_id')=$2)";
    let pool = database.pool();
    Ok(sqlx::query_scalar(query)
        .bind(bot_id)
        .bind(directory_id)
        .fetch_one(pool)
        .await?)
}

/// The engine a bot has saved, read inside the caller's transaction so admission
/// can compare it with the engine a run was prepared with.
pub(crate) async fn engine_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    principal_id: &str,
    bot_id: &str,
) -> anyhow::Result<Option<EngineConfig>> {
    let stored: Option<String> =
        sqlx::query_scalar("select engine from bots where principal_id=$1 and id=$2")
            .bind(principal_id)
            .bind(bot_id)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    stored
        .map(|json| serde_json::from_str(&json).context("Bot engine setting is unreadable."))
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db::migrations::bots::migrate;
    use kanto_contracts::bots::{BotProjects, GrantMode, NewBot, ProjectGrant};

    async fn database() -> Database {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        let pool = database.sqlite_pool().expect("sqlite fixture");
        for sql in [
            "create table if not exists canonical_schema_migrations(version integer primary key,name text not null,applied_at integer not null)",
            "create table if not exists chats(id integer primary key)",
            "insert into chats(id) values(7)",
        ] {
            sqlx::query(sql).execute(pool).await.unwrap();
        }
        migrate(&database).await.unwrap();
        database
    }

    fn bot(id: &str) -> Bot {
        Bot {
            id: id.into(),
            name: "Fixture".into(),
            icon: "agent".into(),
            avatar_seed: String::new(),
            instructions: String::new(),
            agent_id: "agent".into(),
            model_selection: None,
            provider: String::new(),
            model: String::new(),
            thinking_variant: String::new(),
            engine: EngineConfig::Host,
            ask_first: vec![kanto_contracts::bots::BotScope::Commands],
            secrets: Vec::new(),
            projects: BotProjects::default(),
            revision: 1,
            created_at: 1,
        }
    }

    #[tokio::test]
    async fn sidebar_binding_signals_wait_for_commit_and_skip_unchanged_bindings() {
        let database = database().await;
        insert(&database, "owner", &bot("bot_a")).await.unwrap();
        let mut events = database.signals().subscribe();
        let mut tx = database.write_transaction().await.unwrap();
        assert!(bind_in(&mut tx, "owner", 7, "bot_a").await.unwrap());
        assert!(events.try_recv().is_err());
        tx.rollback().await.unwrap();
        assert!(events.try_recv().is_err());
        assert!(for_chat(&database, 7).await.unwrap().is_none());
        let mut tx = database.write_transaction().await.unwrap();
        assert!(bind_in(&mut tx, "owner", 7, "bot_a").await.unwrap());
        assert!(bind_in(&mut tx, "owner", 7, "bot_a").await.unwrap());
        tx.commit().await.unwrap();
        let event = events.try_recv().unwrap();
        assert_eq!(event.principal, "owner");
        assert_eq!(
            event.event,
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar
            }
        );
        assert!(set_chat_bot(&database, "owner", 7, "bot_a").await.unwrap());
        assert!(!set_chat_bot(&database, "other", 7, "bot_a").await.unwrap());
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn bot_reads_and_writes_are_principal_scoped() {
        let database = database().await;
        insert(&database, "owner", &bot("bot_a")).await.unwrap();
        insert(&database, "other", &bot("bot_b")).await.unwrap();
        assert!(by_id(&database, "owner", "bot_b").await.unwrap().is_none());
        assert_eq!(list(&database, "owner").await.unwrap().len(), 1);
        let mut request = UpdateBot {
            id: "bot_b".into(),
            expected_revision: 1,
            draft: NewBot {
                name: "Renamed".into(),
                icon: "agent".into(),
                agent_id: "agent".into(),
                ..Default::default()
            },
        };
        assert!(update(&database, "owner", &request)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            by_id(&database, "other", "bot_b").await.unwrap(),
            Some(bot("bot_b"))
        );
        request.id = "bot_a".into();
        let saved = update(&database, "owner", &request).await.unwrap().unwrap();
        assert_eq!(saved.revision, 2);
        assert_eq!(saved.name, "Renamed");
        assert!(update(&database, "owner", &request)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            by_id(&database, "owner", "bot_a").await.unwrap(),
            Some(saved)
        );
    }

    #[tokio::test]
    async fn project_grants_round_trip_through_the_bot_row() {
        let database = database().await;
        let grants = BotProjects::Some(vec![ProjectGrant {
            project_id: "proj".into(),
            mode: GrantMode::Copy,
        }]);
        let mut granted = bot("bot_a");
        granted.projects = grants.clone();
        insert(&database, "owner", &granted).await.unwrap();
        assert_eq!(
            by_id(&database, "owner", "bot_a")
                .await
                .unwrap()
                .unwrap()
                .projects,
            grants
        );
        let request = UpdateBot {
            id: "bot_a".into(),
            expected_revision: 1,
            draft: NewBot {
                name: "Fixture".into(),
                icon: "agent".into(),
                agent_id: "agent".into(),
                projects: BotProjects::All { copy: true },
                ..Default::default()
            },
        };
        let saved = update(&database, "owner", &request).await.unwrap().unwrap();
        assert_eq!(saved.projects, BotProjects::All { copy: true });
        assert_eq!(
            list(&database, "owner").await.unwrap()[0].projects,
            BotProjects::All { copy: true }
        );
    }

    #[tokio::test]
    async fn deleting_a_bot_unbinds_its_threads() {
        let database = database().await;
        insert(&database, "owner", &bot("bot_a")).await.unwrap();
        assert!(set_chat_bot(&database, "owner", 7, "bot_a").await.unwrap());
        assert!(delete(&database, "owner", "bot_a").await.unwrap());
        let pool = database.sqlite_pool().expect("sqlite fixture");
        let bound: i64 = sqlx::query_scalar("select count(*) from chat_bots where chat_id=7")
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(bound, 0);
    }

    #[tokio::test]
    async fn thread_binding_rejects_a_foreign_or_conflicting_bot() {
        let database = database().await;
        insert(&database, "owner", &bot("bot_a")).await.unwrap();
        insert(&database, "other", &bot("bot_b")).await.unwrap();
        assert!(!set_chat_bot(&database, "owner", 7, "bot_b").await.unwrap());
        assert!(set_chat_bot(&database, "owner", 7, "bot_a").await.unwrap());
        assert_eq!(for_chat(&database, 7).await.unwrap().unwrap().id, "bot_a");
        assert!(!set_chat_bot(&database, "other", 7, "bot_b").await.unwrap());
    }

    #[tokio::test]
    async fn secret_name_lists_round_trip_through_insert_and_update() {
        let database = database().await;
        let mut saved = bot("bot_s");
        saved.secrets = vec!["GITHUB_TOKEN".into()];
        insert(&database, "owner", &saved).await.unwrap();
        assert_eq!(
            by_id(&database, "owner", "bot_s")
                .await
                .unwrap()
                .unwrap()
                .secrets,
            ["GITHUB_TOKEN"]
        );
        let request = UpdateBot {
            id: "bot_s".into(),
            expected_revision: 1,
            draft: NewBot {
                name: "Renamed".into(),
                icon: "agent".into(),
                agent_id: "agent".into(),
                secrets: vec!["NPM_TOKEN".into()],
                ..Default::default()
            },
        };
        let updated = update(&database, "owner", &request).await.unwrap().unwrap();
        assert_eq!(updated.secrets, ["NPM_TOKEN"]);
    }
}
