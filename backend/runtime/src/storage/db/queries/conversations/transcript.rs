//! Transcript read models: paged message projections, content slices and the
//! stored presentation payloads. Authorization and display decisions stay with
//! `crate::conversations::transcript`.

use crate::storage::db::Database;

/// A transcript row without any native provider payload.
pub type PageRow = (
    i64,
    i64,
    String,
    String,
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<String>,
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
    bool,
);

pub async fn page_rows(
    database: &Database,
    chat_id: i64,
    before: i64,
    through: i64,
    limit: i64,
) -> anyhow::Result<Vec<PageRow>> {
    // Normal text is sliced in SQLite. Its TEXT functions stop at NUL, so
    // those messages are counted and sliced with Rust's Unicode scalar rules.
    // Provider payloads never leave this query.
    macro_rules! projection {
        ($id:literal) => {
            concat!(
                "select id, chat_id, case when role='runtime_injection' then 'compaction' else role end, case when role='runtime_injection' then '' when instr(content,char(0))>0 then content else substr(content,1,4096) end, case when role='runtime_injection' then 0 when instr(content,char(0))>0 then -1 else cast(length(content) as bigint) end, substr(tool_name,1,256), substr(tool_title,1,512), substr(tool_target,1,1024), tool_success, case when role!='runtime_injection' and length(tool_presentation_json)<=16384 then tool_presentation_json else null end, case when role='runtime_injection' then 0 else cast(coalesce(length(tool_presentation_json),0) as bigint) end, ",
                $id,
                ", case when role='user' then attachments_json else null end, bot_id, steered from messages where chat_id=$1 and id<$2 and id<=$3 and (role in ('user','assistant','thinking','tool','error') or (role='runtime_injection' and tool_title in ('Compaction · Harness','Compaction · Native','Compaction summary'))) and not exists(select 1 from run_retry_receipts retry
                    join agent_runs next on next.id=retry.run_id
                    join agent_runs source on source.id=retry.source_run_id
                    where retry.chat_id=messages.chat_id
                    and messages.id in (next.user_turn_message_id, source.terminal_message_id))
                order by id desc limit $4"
            )
        };
    }
    macro_rules! read {
        ($pool:expr, $sql:expr) => {
            sqlx::query_as::<_, PageRow>($sql)
                .bind(chat_id)
                .bind(before)
                .bind(through)
                .bind(limit)
                .fetch_all($pool)
                .await?
        };
    }
    Ok({
        let pool = database.pool();
        let mut rows = read!(pool, projection!("case when role='tool' then substr(json_extract(provider_payload_json,'$.tool_call_id'),1,256) else null end"));
        for row in &mut rows {
            slice_nul_text(&mut row.3, &mut row.4, 0);
        }
        rows
    })
}

pub async fn content_slice(
    database: &Database,
    chat_id: i64,
    message_id: i64,
    offset: i32,
) -> anyhow::Result<Option<(String, i64)>> {
    let sql = "select case when instr(content,char(0))>0 then content else substr(content,$3,4096) end,case when instr(content,char(0))>0 then -1 else cast(length(content) as bigint) end from messages where chat_id=$1 and id=$2 and role in ('user','assistant','thinking','tool','error')";
    macro_rules! read {
        ($pool:expr) => {
            sqlx::query_as::<_, (String, i64)>(sql)
                .bind(chat_id)
                .bind(message_id)
                .bind(offset)
                .fetch_optional($pool)
                .await?
        };
    }
    Ok({
        let pool = database.pool();
        let mut row = read!(pool);
        if let Some((text, total)) = &mut row {
            slice_nul_text(text, total, offset.saturating_sub(1) as usize);
        }
        row
    })
}

// A negative SQL count marks a full NUL-bearing value, not an already sliced page.
fn slice_nul_text(text: &mut String, total: &mut i64, offset: usize) {
    if *total < 0 {
        *total = text.chars().count() as i64;
        *text = text.chars().skip(offset).take(4096).collect();
    }
}

/// Stored presentation payload; callers restore sources and written content.
pub async fn presentation_json(
    database: &Database,
    chat: i64,
    message: i64,
) -> anyhow::Result<Option<String>> {
    // Tool execution already bounds previews to 256 KiB. Escaped JSON has a
    // separate cap; larger records remain available as paginated textual output.
    let sql = "select tool_presentation_json from messages where chat_id=$1 and id=$2 and role='tool' and length(tool_presentation_json)<=524288";
    macro_rules! read {
        ($pool:expr) => {
            sqlx::query_scalar::<_, Option<String>>(sql)
                .bind(chat)
                .bind(message)
                .fetch_optional($pool)
                .await?
                .flatten()
        };
    }
    Ok({
        let pool = database.pool();
        read!(pool)
    })
}

/// Search-tool result text for restoring a stored presentation source list.
pub async fn search_source(
    database: &Database,
    chat: i64,
    message: i64,
) -> anyhow::Result<Option<(String, String, i64)>> {
    let sql = "select tool_name,substr(content,1,65536),cast(length(content) as bigint) from messages where chat_id=$1 and id=$2 and role='tool' and tool_success=1 and tool_name in ('openai__web_search','kimi__web_search')";
    macro_rules! read {
        ($pool:expr) => {
            sqlx::query_as::<_, (String, String, i64)>(sql)
                .bind(chat)
                .bind(message)
                .fetch_optional($pool)
                .await?
        };
    }
    Ok({
        let pool = database.pool();
        read!(pool)
    })
}

/// Written content recovered from the exact persisted tool call. Only the
/// written string leaves SQL; the provider history never does.
pub async fn written_content(
    database: &Database,
    chat: i64,
    message: i64,
) -> anyhow::Result<Option<String>> {
    let query = "select json_extract(c.value,'$.arguments.content') from (select provider_payload_json from messages where chat_id=$1 and id<$2 and role='assistant' order by id desc limit 1) a, json_each(a.provider_payload_json,'$.tool_calls') c, messages m where m.chat_id=$1 and m.id=$2 and m.role='tool' and m.tool_name='write_file' and m.tool_success=1 and json_extract(c.value,'$.name')='write_file' and json_extract(c.value,'$.id')=json_extract(m.provider_payload_json,'$.tool_call_id') and trim(json_extract(c.value,'$.arguments.path'))=m.tool_target and (select count(*) from json_each(a.provider_payload_json,'$.tool_calls') duplicate where json_extract(duplicate.value,'$.id')=json_extract(c.value,'$.id'))=1 and json_type(c.value,'$.arguments.content')='text' and length(json_extract(c.value,'$.arguments.content'))<=262144 limit 1";
    Ok({
        let pool = database.pool();
        sqlx::query_scalar(query)
            .bind(chat)
            .bind(message)
            .fetch_optional(pool)
            .await?
    })
}
