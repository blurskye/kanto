//! Sidebar order storage: the persisted arrangement, its revision and the
//! conditional statements a domain owner runs inside its transaction.

use crate::storage::db::{with_transaction, Database, Transaction};
use kanto_contracts::{
    conversations::sessions::StoredChatSummary,
    events::{AppEvent, ChangeDomain},
};

pub(super) async fn chat_viewers(
    tx: &mut Transaction<'_>,
    chat_id: i64,
) -> anyhow::Result<Vec<String>> {
    Ok(sqlx::query_scalar("select u.id from users u where u.enabled=true and u.role='admin' and exists(select 1 from chats c where c.id=$1 and not exists(select 1 from project_owners p where p.project_id=c.project_id and p.principal_id<>u.id) and not exists(select 1 from chat_bots cb where cb.chat_id=c.id and not exists(select 1 from bots b where b.id=cb.bot_id and b.principal_id=u.id)) and not exists(with recursive attempts(id) as (select coalesce(r.root_run_id,r.id) from agent_runs r where r.chat_id=$1 union select r.previous_run_id from agent_runs r join attempts a on r.id=a.id where r.previous_run_id is not null union select r.id from agent_runs r join attempts a on r.previous_run_id=a.id) select 1 from task_executions t join attempts a on a.id=t.run_id where t.principal_id<>u.id))")
        .bind(chat_id)
        .fetch_all(&mut **tx.transaction_mut())
        .await?)
}

/// Use the same project, bot and task-attempt visibility as chat editing.
/// Resolve before deletion or rebinding too, so people losing the row reread it.
pub(crate) async fn publish_chat_change(
    tx: &mut Transaction<'_>,
    chat_id: i64,
) -> anyhow::Result<()> {
    for principal in chat_viewers(tx, chat_id).await? {
        tx.publish(
            &principal,
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar,
            },
        );
    }
    Ok(())
}

/// Chats a worker (a subagent or the memory agent) runs in belong to its parent's
/// run and are not listed. They stay readable by id.
macro_rules! not_a_worker_chat {
    () => {
        "not exists(select 1 from agent_runs r join agent_runs p on p.id=r.parent_run_id where r.chat_id=c.id and p.chat_id<>c.id)"
    };
}

/// Unranked/new conversations retain the old newest-first behavior. Once
/// arranged, message/title updates do not move a ranked chat behind the user's
/// back.
pub const LIST: &str = concat!(
    "select c.id,c.title,c.updated_at,c.project_id from chats c left join chat_sidebar_order o on o.chat_id=c.id where ",
    not_a_worker_chat!(),
    " order by case when o.position is not null then 1 when c.id > (select max_chat_id from chat_sidebar_lock where id=1) then 0 else 2 end,o.position,c.updated_at desc,c.id desc limit 100"
);

pub type SummaryRow = (i64, String, String, Option<i64>);

/// The newest-first sidebar listing used by legacy list callers.
pub async fn list_chats(database: &Database) -> anyhow::Result<Vec<StoredChatSummary>> {
    list_chats_for(database, None).await
}

pub(crate) async fn list_chats_for(
    database: &Database,
    owner: Option<&str>,
) -> anyhow::Result<Vec<StoredChatSummary>> {
    let rows: Vec<SummaryRow> = {
        let pool = database.pool();
        sqlx::query_as(LIST).fetch_all(pool).await?
    };
    let ids: Vec<i64> = rows.iter().map(|row| row.0).collect();
    let mut bots = crate::storage::db::queries::bots::bot_ids_for(database, &ids).await?;
    let mut stops = latest_stops(database, &ids).await?;
    let mut positions = super::chats::message_positions(database, owner, &ids).await?;
    Ok(rows
        .into_iter()
        .map(|(id, title, updated_at, project_id)| {
            let stop = stops.remove(&id);
            let (seen_through, last_message_id) = positions.remove(&id).unwrap_or_default();
            StoredChatSummary {
                seen_through,
                last_message_id,
                id,
                title,
                updated_at,
                project_id,
                bot_ids: bots.remove(&id).unwrap_or_default(),
                limited: stop.is_some(),
                resets_at: stop.as_ref().and_then(|stop| {
                    let kanto_contracts::runs::RunStop::UsageLimit { resets_at, .. } = stop;
                    *resets_at
                }),
                stop,
            }
        })
        .collect())
}

/// Read the committed terminal event for the newest run, not an earlier limit
/// that a newer run already superseded.
pub(crate) async fn latest_stops(
    database: &Database,
    chat_ids: &[i64],
) -> anyhow::Result<std::collections::HashMap<i64, kanto_contracts::runs::RunStop>> {
    use kanto_contracts::runs::AgentEvent;
    let rows: Vec<(i64, Option<String>)> = sqlx::query_as(
        "select ids.value, (select e.event_json from agent_run_events e
         where e.run_id=(select r.id from agent_runs r where r.chat_id=ids.value and r.parent_run_id is null order by r.rowid desc limit 1)
         and json_extract(e.event_json,'$.type')='run_failed'
         order by e.sequence desc limit 1) from json_each($1) ids",
    )
    .bind(serde_json::to_string(chat_ids)?)
    .fetch_all(database.pool())
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(
            |(chat, data)| match serde_json::from_str::<AgentEvent>(&data?).ok()? {
                AgentEvent::RunFailed {
                    stop: Some(stop),
                    user_started: true,
                    ..
                } => Some((chat, stop)),
                _ => None,
            },
        )
        .collect())
}

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    for query in [
        "create table if not exists chat_sidebar_order(chat_id bigint primary key references chats(id) on delete cascade,position bigint not null check(position>=0))",
        "create table if not exists chat_sidebar_lock(id bigint primary key check(id=1),max_chat_id bigint not null)",
        "insert into chat_sidebar_lock(id,max_chat_id) values(1,0) on conflict(id) do nothing",
        "create table if not exists chat_sidebar_version(id bigint primary key check(id=1),revision bigint not null)",
        "insert into chat_sidebar_version(id,revision) values(1,0) on conflict(id) do nothing",
    ] {
        {
            let pool = database.pool();
                sqlx::query(query).execute(pool).await?;
        }
    }
    Ok(())
}

/// Serializes order writers across processes and both backends.
const LOCK: &str = "update chat_sidebar_lock set max_chat_id=max_chat_id where id=1";
const MAX_POSITION: &str = "select coalesce(max(position),0) from chat_sidebar_order";
const SHIFT_POSITIONS: &str = "update chat_sidebar_order set position=position+100";
const REFRESH_MAX_CHAT_ID: &str =
    "update chat_sidebar_lock set max_chat_id=(select coalesce(max(id),0) from chats) where id=1";
const SET_MAX_CHAT_ID: &str = "update chat_sidebar_lock set max_chat_id=$1 where id=1";
const WRITE_POSITION: &str = "insert into chat_sidebar_order(chat_id,position) values($1,$2) on conflict(chat_id) do update set position=excluded.position";
const VERSION: &str = "select revision from chat_sidebar_version where id=1";
const BUMP: &str =
    "update chat_sidebar_version set revision=revision+1 where id=1 returning revision";
const TOUCH_LOCK: &str = "update chat_sidebar_lock set max_chat_id=max_chat_id where id=1";
macro_rules! ordered {
    () => {
        concat!(
            "select c.id,c.title,c.updated_at,c.project_id,cast(case when o.position is not null then 1 when c.id > (select max_chat_id from chat_sidebar_lock where id=1) then 0 else 2 end as bigint) as bucket,coalesce(o.position,0) as position from chats c left join chat_sidebar_order o on o.chat_id=c.id where ",
            not_a_worker_chat!()
        )
    };
}

const ORDERED_IDS: &str = concat!(
    "with ordered as (",
    ordered!(),
    ") select id from ordered order by bucket,position,updated_at desc,id desc"
);

const PAGE_SQL: &str = concat!("with ordered as (", ordered!(), ") select id,title,updated_at,project_id,bucket,position from ordered where (cast($1 as bigint)=-1 or ($1=0 and project_id is null) or project_id=$1) and ($2='%%' or unicode_lower(title) like $2 escape '!' or exists(select 1 from projects p where p.id=ordered.project_id and unicode_lower(p.title) like $2 escape '!') or exists(select 1 from messages m where m.chat_id=ordered.id and unicode_lower(m.content) like $2 escape '!')) and (cast($3 as bigint)=0 or bucket>$4 or (bucket=$4 and position>$5) or (bucket=$4 and position=$5 and updated_at<$6) or (bucket=$4 and position=$5 and updated_at=$6 and id<$3)) order by bucket,position,updated_at desc,id desc limit $7");

/// A sidebar page row plus its bucket and position.
pub type PageRow = (i64, String, String, Option<i64>, i64, i64);
// The chat's own owners must allow the principal too: its current project, its bot
// and any task that started it. This is the same rule as the chat-access predicate.
const MOVE_CHAT: &str = "update chats set project_id=$1 where id=$2 and (project_id=$3 or (project_id is null and $3 is null)) and ($1 is null or exists(select 1 from projects p left join project_owners o on o.project_id=p.id where p.id=$1 and (o.principal_id is null or o.principal_id=$4))) and not exists(select 1 from project_owners po where po.project_id=chats.project_id and po.principal_id<>$4) and not exists(select 1 from chat_bots cb where cb.chat_id=chats.id and not exists(select 1 from bots b where b.id=cb.bot_id and b.principal_id=$4)) and not exists(select 1 from task_executions t join agent_runs r on coalesce(r.root_run_id,r.id)=t.run_id where r.chat_id=chats.id and t.principal_id<>$4)";

pub async fn lock(tx: &mut Transaction<'_>) -> anyhow::Result<u64> {
    with_transaction!(tx, |conn| Ok(sqlx::query(LOCK)
        .execute(&mut **conn)
        .await?
        .rows_affected()))
}

/// Serialize order writers while tolerating an absent state row; the caller
/// decides whether ordering is available.
pub async fn touch_lock(tx: &mut Transaction<'_>) -> anyhow::Result<u64> {
    with_transaction!(tx, |conn| Ok(sqlx::query(TOUCH_LOCK)
        .execute(&mut **conn)
        .await?
        .rows_affected()))
}

pub async fn rows(tx: &mut Transaction<'_>) -> anyhow::Result<Vec<SummaryRow>> {
    with_transaction!(tx, |conn| Ok(sqlx::query_as(LIST)
        .fetch_all(&mut **conn)
        .await?))
}

pub async fn max_position(tx: &mut Transaction<'_>) -> anyhow::Result<i64> {
    with_transaction!(tx, |conn| Ok(sqlx::query_scalar(MAX_POSITION)
        .fetch_one(&mut **conn)
        .await?))
}

pub async fn shift_positions(tx: &mut Transaction<'_>) -> anyhow::Result<()> {
    with_transaction!(tx, |conn| {
        sqlx::query(SHIFT_POSITIONS).execute(&mut **conn).await?;
        Ok(())
    })
}

pub async fn refresh_max_chat_id(tx: &mut Transaction<'_>) -> anyhow::Result<()> {
    with_transaction!(tx, |conn| {
        sqlx::query(REFRESH_MAX_CHAT_ID)
            .execute(&mut **conn)
            .await?;
        Ok(())
    })
}

pub async fn set_max_chat_id(tx: &mut Transaction<'_>, max_chat_id: i64) -> anyhow::Result<()> {
    with_transaction!(tx, |conn| {
        sqlx::query(SET_MAX_CHAT_ID)
            .bind(max_chat_id)
            .execute(&mut **conn)
            .await?;
        Ok(())
    })
}

pub async fn write_position(
    tx: &mut Transaction<'_>,
    chat_id: i64,
    position: i64,
) -> anyhow::Result<()> {
    sqlx::query(WRITE_POSITION)
        .bind(chat_id)
        .bind(position)
        .execute(&mut **tx.transaction_mut())
        .await?;
    publish_chat_change(tx, chat_id).await
}

pub async fn revision(tx: &mut Transaction<'_>) -> anyhow::Result<i64> {
    with_transaction!(tx, |conn| Ok(sqlx::query_scalar(VERSION)
        .fetch_one(&mut **conn)
        .await?))
}

pub async fn bump_version(tx: &mut Transaction<'_>) -> anyhow::Result<i64> {
    with_transaction!(tx, |conn| Ok(sqlx::query_scalar(BUMP)
        .fetch_one(&mut **conn)
        .await?))
}

pub async fn ordered_ids(tx: &mut Transaction<'_>) -> anyhow::Result<Vec<i64>> {
    with_transaction!(tx, |conn| Ok(sqlx::query_scalar(ORDERED_IDS)
        .fetch_all(&mut **conn)
        .await?))
}

/// Read one sidebar page and confirm the cursor's revision still matches and
/// did not move across the read. `None` means the client's ordering snapshot is
/// stale.
pub async fn page_rows(
    database: &Database,
    group: i64,
    needle: &str,
    cursor_id: i64,
    cursor_bucket: i64,
    cursor_position: i64,
    cursor_updated_at: &str,
    cursor_revision: Option<i64>,
    limit: i64,
) -> anyhow::Result<Option<(Vec<PageRow>, i64)>> {
    macro_rules! fetch {
        ($pool:expr) => {{
            let before: i64 = sqlx::query_scalar(VERSION).fetch_one($pool).await?;
            if cursor_revision.is_some_and(|revision| revision != before) {
                None
            } else {
                let rows: Vec<PageRow> = sqlx::query_as(PAGE_SQL)
                    .bind(group)
                    .bind(needle)
                    .bind(cursor_id)
                    .bind(cursor_bucket)
                    .bind(cursor_position)
                    .bind(cursor_updated_at)
                    .bind(limit)
                    .fetch_all($pool)
                    .await?;
                let after: i64 = sqlx::query_scalar(VERSION).fetch_one($pool).await?;
                if before != after {
                    None
                } else {
                    Some((rows, before))
                }
            }
        }};
    }
    Ok({
        let pool = database.pool();
        fetch!(pool)
    })
}

/// Conditional folder move: succeeds only while the expected project still
/// matches and the target project is authorized for the principal.
pub async fn move_chat(
    database: &Database,
    chat_id: i64,
    project_id: Option<i64>,
    expected_project_id: Option<i64>,
    principal_id: &str,
) -> anyhow::Result<u64> {
    let mut tx = database.write_transaction().await?;
    if project_id != expected_project_id {
        anyhow::ensure!(
            !super::super::attachments::chat_has_attachments_in(&mut tx, chat_id).await?,
            "A chat with attachments cannot move to another project. Start a new chat in that project."
        );
    }
    publish_chat_change(&mut tx, chat_id).await?;
    let changed = sqlx::query(MOVE_CHAT)
        .bind(project_id)
        .bind(chat_id)
        .bind(expected_project_id)
        .bind(principal_id)
        .execute(&mut **tx.transaction_mut())
        .await?
        .rows_affected();
    if changed == 0 {
        tx.rollback().await?;
    } else {
        publish_chat_change(&mut tx, chat_id).await?;
        tx.commit().await?;
    }
    Ok(changed)
}
