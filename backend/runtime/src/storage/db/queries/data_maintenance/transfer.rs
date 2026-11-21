//! Safe, scoped canonical transfer queries.
use crate::storage::db::Transaction;
use crate::storage::maintenance::Failure;
use kanto_contracts::configuration::Configuration;
use kanto_contracts::data_maintenance::*;

pub(crate) async fn configuration(tx: &mut Transaction<'_>) -> anyhow::Result<(i64, String)> {
    Ok(
        sqlx::query_as("select revision,payload from machine_configuration where id=1")
            .fetch_one(&mut **tx.transaction_mut())
            .await?,
    )
}
pub(crate) async fn bot_binding(
    tx: &mut Transaction<'_>,
    principal: &str,
    bot_id: &str,
) -> anyhow::Result<String> {
    let revision: Option<i64> =
        sqlx::query_scalar("select revision from bots where id=$1 and principal_id=$2")
            .bind(bot_id)
            .bind(principal)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    Ok(serde_json::to_string(&(
        bot_id,
        revision.ok_or(Failure::Forbidden)?,
    ))?)
}
pub(crate) async fn export_profiles(
    tx: &mut Transaction<'_>,
) -> anyhow::Result<Vec<PortableAgent>> {
    let (_, payload) = configuration(tx).await?;
    let config: Configuration = serde_json::from_str(&payload)?;
    anyhow::ensure!(
        config.agents.iter().all(|a| a.model_selection.is_none()),
        "Agent profiles with saved model selections cannot be exported. Remove the selection or export a profile without a machine-specific model binding."
    );
    Ok(config
        .agents
        .into_iter()
        .map(|a| PortableAgent {
            id: a.id,
            name: a.name,
            description: a.description,
            instructions: a.prompt,
            provider: a.provider,
            model: a.model,
            thinking_variant: a.default_thinking_variant,
        })
        .collect())
}
pub(crate) async fn export_transcripts(
    tx: &mut Transaction<'_>,
    principal: &str,
    bot_id: &str,
) -> anyhow::Result<Vec<PortableChat>> {
    bot_binding(tx, principal, bot_id).await?;
    let bytes: i64 = sqlx::query_scalar("select coalesce(sum(length(cast(m.content as blob))+length(cast(m.created_at as blob))),0) from messages m join chats c on c.id=m.chat_id join chat_bots cb on cb.chat_id=c.id join bots b on b.id=cb.bot_id where b.principal_id=$1 and b.id=$2 and (select count(*) from chat_bots o where o.chat_id=c.id)=1 and m.role in('user','assistant') and m.tool_name is null")
        .bind(principal).bind(bot_id).fetch_one(&mut **tx.transaction_mut()).await?;
    let titles: i64 = sqlx::query_scalar("select coalesce(sum(length(cast(c.title as blob))),0) from chats c join chat_bots cb on cb.chat_id=c.id join bots b on b.id=cb.bot_id where b.principal_id=$1 and b.id=$2 and (select count(*) from chat_bots o where o.chat_id=c.id)=1")
        .bind(principal).bind(bot_id).fetch_one(&mut **tx.transaction_mut()).await?;
    anyhow::ensure!(
        bytes.saturating_add(titles) <= MAX_BACKUP_BYTES as i64,
        Failure::Bounds
    );
    let chats: Vec<(i64,String)> = sqlx::query_as("select c.id,c.title from chats c join chat_bots cb on cb.chat_id=c.id join bots b on b.id=cb.bot_id where b.principal_id=$1 and b.id=$2 and (select count(*) from chat_bots o where o.chat_id=c.id)=1 order by c.id limit 129")
        .bind(principal).bind(bot_id).fetch_all(&mut **tx.transaction_mut()).await?;
    anyhow::ensure!(chats.len() <= MAX_BACKUP_CHATS, Failure::Bounds);
    // One bounded batch, never prompts/request_json/replay/tool bodies/headers.
    let messages: Vec<(i64,String,String,String)> = sqlx::query_as("select m.chat_id,m.role,m.content,m.created_at from messages m join chats c on c.id=m.chat_id join chat_bots cb on cb.chat_id=c.id join bots b on b.id=cb.bot_id where b.principal_id=$1 and b.id=$2 and (select count(*) from chat_bots o where o.chat_id=c.id)=1 and m.role in('user','assistant') and m.tool_name is null order by c.id,m.id limit 4097")
        .bind(principal).bind(bot_id).fetch_all(&mut **tx.transaction_mut()).await?;
    anyhow::ensure!(messages.len() <= MAX_BACKUP_MESSAGES, Failure::Bounds);
    let mut result: Vec<PortableChat> = chats
        .into_iter()
        .map(|(source_id, title)| PortableChat {
            source_id,
            title,
            messages: Vec::new(),
        })
        .collect();
    for (chat_id, role, text, created_at) in messages {
        let chat = result
            .iter_mut()
            .find(|c| c.source_id == chat_id)
            .ok_or(Failure::Invalid)?;
        chat.messages.push(PortableMessage {
            role: if role == "user" {
                PortableRole::User
            } else {
                PortableRole::Assistant
            },
            text,
            created_at,
        });
    }
    Ok(result)
}
/// Conflicts are visible only within the caller's owned chats. Query exact
/// source IDs, incoming names and proposed copy names, not unbounded history.
pub(crate) async fn transcript_conflicts(
    tx: &mut Transaction<'_>,
    owner: &str,
    chats: &[PortableChat],
    copy_titles: &[String],
) -> anyhow::Result<(
    std::collections::BTreeSet<String>,
    std::collections::BTreeSet<String>,
)> {
    let mut ids = std::collections::BTreeSet::new();
    let mut names = std::collections::BTreeSet::new();
    for chat in chats {
        let exists: bool = sqlx::query_scalar("select exists(select 1 from chats c join chat_bots cb on cb.chat_id=c.id join bots b on b.id=cb.bot_id where c.id=$2 and b.principal_id=$1 and not exists(select 1 from chat_bots other join bots ob on ob.id=other.bot_id where other.chat_id=c.id and ob.principal_id<>$1) and not exists(select 1 from project_owners p where p.project_id=c.project_id and p.principal_id<>$1))")
            .bind(owner).bind(chat.source_id).fetch_one(&mut **tx.transaction_mut()).await?;
        if exists {
            ids.insert(chat.source_id.to_string());
        }
    }
    for name in chats.iter().map(|c| &c.title).chain(copy_titles) {
        let normalized = name.trim_matches(' ').to_ascii_lowercase();
        let exists: bool = sqlx::query_scalar("select exists(select 1 from chats c join chat_bots cb on cb.chat_id=c.id join bots b on b.id=cb.bot_id where lower(trim(c.title))=$2 and b.principal_id=$1 and not exists(select 1 from chat_bots other join bots ob on ob.id=other.bot_id where other.chat_id=c.id and ob.principal_id<>$1) and not exists(select 1 from project_owners p where p.project_id=c.project_id and p.principal_id<>$1))")
            .bind(owner).bind(&normalized).fetch_one(&mut **tx.transaction_mut()).await?;
        if exists {
            names.insert(normalized);
        }
    }
    Ok((ids, names))
}

pub(crate) async fn import_transcripts(
    tx: &mut Transaction<'_>,
    principal: &str,
    bot_id: &str,
    expected_binding: &str,
    chats: &[PortableChat],
) -> anyhow::Result<Vec<i64>> {
    anyhow::ensure!(
        bot_binding(tx, principal, bot_id).await? == expected_binding,
        Failure::Conflict
    );
    super::super::conversations::sidebar::touch_lock(tx).await?;
    let mut ids = Vec::new();
    for chat in chats {
        // New IDs only. No project grant, model pin, draft, live run or bot
        // identity is imported/rebound. Imported text is not provider replay.
        let id: i64 = sqlx::query_scalar("insert into chats(title) values($1) returning id")
            .bind(&chat.title)
            .fetch_one(&mut **tx.transaction_mut())
            .await?;
        sqlx::query("insert into chat_bots(chat_id,bot_id,position) values($1,$2,0)")
            .bind(id)
            .bind(bot_id)
            .execute(&mut **tx.transaction_mut())
            .await?;
        for message in &chat.messages {
            let role = match message.role {
                PortableRole::User => "user",
                PortableRole::Assistant => "assistant",
            };
            let stored: String=sqlx::query_scalar("insert into messages(chat_id,role,content,created_at) values($1,$2,$3,$4) returning content")
                .bind(id).bind(role).bind(&message.text).bind(&message.created_at).fetch_one(&mut **tx.transaction_mut()).await?;
            anyhow::ensure!(
                stored.as_bytes() == message.text.as_bytes(),
                Failure::Verification
            );
        }
        let count: i64 = sqlx::query_scalar("select count(*) from messages where chat_id=$1")
            .bind(id)
            .fetch_one(&mut **tx.transaction_mut())
            .await?;
        anyhow::ensure!(
            usize::try_from(count)? == chat.messages.len(),
            Failure::Verification
        );
        ids.push(id);
    }
    super::super::conversations::sidebar::bump_version(tx).await?;
    Ok(ids)
}
