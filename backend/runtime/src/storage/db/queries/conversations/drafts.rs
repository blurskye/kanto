//! Scoped draft statements. The conversation domain owns admission, comparison,
//! quota policy and the single commit (including losing conflict branches).
use crate::storage::db::Transaction;
use kanto_contracts::conversations::drafts::ComposerDraft;

// Match existing legacy chat policy, but deny foreign project/bot/task chats.
// The principal comes from live backend authority, never request JSON.
const AUTHORIZED: &str = "select exists(select 1 from users where id=$1 and enabled=true and role='admin') and ($2=0 or exists(select 1 from chats c where c.id=$2 and not exists(select 1 from project_owners p where p.project_id=c.project_id and p.principal_id<>$1) and not exists(select 1 from chat_bots cb where cb.chat_id=c.id and not exists(select 1 from bots b where b.id=cb.bot_id and b.principal_id=$1)) and not exists(select 1 from task_executions t join agent_runs r on coalesce(r.root_run_id,r.id)=t.run_id where r.chat_id=c.id and t.principal_id<>$1)))";

/// None means denied/missing, not an empty draft. Revision0 is only absence in
/// an authorized scope. Poll revisions without materializing unchanged text.
pub(crate) async fn authorized_revision(
    tx: &mut Transaction<'_>,
    principal: &str,
    chat: i64,
) -> anyhow::Result<Option<u64>> {
    let conn = tx.transaction_mut();
    let authorized: bool = sqlx::query_scalar(AUTHORIZED)
        .bind(principal)
        .bind(chat)
        .fetch_one(&mut **conn)
        .await?;
    if !authorized {
        return Ok(None);
    }
    let revision: Option<i64> = sqlx::query_scalar(
        "select revision from composer_drafts where principal_id=$1 and chat_id=$2",
    )
    .bind(principal)
    .bind(chat)
    .fetch_optional(&mut **conn)
    .await?;
    if let Some(revision) = revision {
        anyhow::ensure!(revision > 0, "Invalid stored composer revision.");
    }
    Ok(Some(revision.unwrap_or(0).try_into()?))
}

/// Read within the caller's transaction for one authorized snapshot.
pub(crate) async fn authorized_snapshot(
    tx: &mut Transaction<'_>,
    principal: &str,
    chat: i64,
) -> anyhow::Result<Option<ComposerDraft>> {
    let conn = tx.transaction_mut();
    let authorized: bool = sqlx::query_scalar(AUTHORIZED)
        .bind(principal)
        .bind(chat)
        .fetch_one(&mut **conn)
        .await?;
    if !authorized {
        return Ok(None);
    }
    // Bound even corrupted storage reads; never silently clip oversize text.
    let row: Option<(i64, Option<String>)> = sqlx::query_as(
        "select revision,case when length(cast(text as blob))<=262144 then text else null end from composer_drafts where principal_id=$1 and chat_id=$2",
    ).bind(principal).bind(chat).fetch_optional(&mut **conn).await?;
    Ok(Some(match row {
        None => ComposerDraft {
            chat_id: chat,
            revision: 0,
            text: String::new(),
        },
        Some((revision, text)) => {
            anyhow::ensure!(revision > 0, "Invalid stored composer revision.");
            ComposerDraft {
                chat_id: chat,
                revision: revision.try_into()?,
                text: text
                    .ok_or_else(|| anyhow::anyhow!("Stored composer text exceeds bounds."))?,
            }
        }
    }))
}

/// Active draft usage excluding the replaced slot and empty revision tombstones.
pub(crate) async fn other_draft_usage(
    tx: &mut Transaction<'_>,
    principal: &str,
    chat: i64,
) -> anyhow::Result<(i64, i64)> {
    let conn = tx.transaction_mut();
    Ok(sqlx::query_as("select count(*),coalesce(sum(length(cast(text as blob))),0) from composer_drafts where principal_id=$1 and chat_id<>$2 and text<>''")
        .bind(principal).bind(chat).fetch_one(&mut **conn).await?)
}

/// Caller holds BEGIN IMMEDIATE, established resource authority and compared
/// exact expected revision. Retain a conditional CAS as a storage invariant.
pub(crate) async fn replace(
    tx: &mut Transaction<'_>,
    principal: &str,
    current: &ComposerDraft,
    text: &str,
) -> anyhow::Result<()> {
    let conn = tx.transaction_mut();
    let expected = i64::try_from(current.revision)?;
    let next = expected
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("Composer revision exhausted."))?;
    let changed = sqlx::query("insert into composer_drafts(principal_id,chat_id,saved_chat_id,revision,text) select $1,$2,$3,$4,$5 where ($6=0 or exists(select 1 from composer_drafts where principal_id=$1 and chat_id=$2 and revision=$6)) on conflict(principal_id,chat_id) do update set revision=excluded.revision,text=excluded.text where composer_drafts.revision=$6")
        .bind(principal).bind(current.chat_id).bind((current.chat_id > 0).then_some(current.chat_id))
        .bind(next).bind(text).bind(expected).execute(&mut **conn).await?.rows_affected();
    anyhow::ensure!(
        changed == 1,
        "Composer comparison changed inside write admission."
    );
    Ok(())
}

/// Consume only the exact snapshot the composer submitted. This joins the
/// caller's run-admission transaction; newer remote edits are never erased.
pub(crate) async fn consume_submitted(
    tx: &mut Transaction<'_>,
    principal: &str,
    submitted: &ComposerDraft,
) -> anyhow::Result<bool> {
    let Some(current) = authorized_snapshot(tx, principal, submitted.chat_id).await? else {
        anyhow::bail!("Submitted composer scope is unavailable.");
    };
    if current.revision != submitted.revision
        || current.text != submitted.text
        || current.text.is_empty()
    {
        return Ok(false);
    }
    replace(tx, principal, &current, "").await?;
    Ok(true)
}

#[cfg(test)]
pub(crate) mod tests;
