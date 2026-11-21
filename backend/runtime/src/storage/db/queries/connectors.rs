//! Connector persistence. Domain owns permissions/effects; these queries enforce
//! ownership, revisions, cardinality, durable dedupe and conditional claims.
use crate::storage::db::{Database, Transaction};
use kanto_contracts::connectors::*;
use serde::{Deserialize, Serialize};
pub(crate) mod delegation;
pub(crate) mod transport;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct CredentialRefs {
    pub bot: String,
    pub app: Option<String>,
}
#[derive(Clone)]
pub(crate) struct ConnectionRecord {
    pub definition: ConnectorDefinition,
    pub principal_id: String,
    pub credentials: CredentialRefs,
    pub identity: Option<String>,
    pub check_revision: Option<i64>,
    pub scopes: Vec<String>,
    pub active: bool,
    pub status: ConnectorStatus,
    pub explanation: String,
    pub last_activity_at: Option<i64>,
    pub cursor: String,
}
type Row = (
    String,
    String,
    i64,
    String,
    String,
    Option<String>,
    Option<i64>,
    String,
    bool,
    String,
    String,
    Option<i64>,
    String,
);
fn decode(row: Row) -> anyhow::Result<ConnectionRecord> {
    Ok(ConnectionRecord {
        definition: ConnectorDefinition {
            id: row.0,
            revision: row.2,
            draft: serde_json::from_str(&row.3)?,
        },
        principal_id: row.1,
        credentials: serde_json::from_str(&row.4)?,
        identity: row.5,
        check_revision: row.6,
        scopes: serde_json::from_str(&row.7)?,
        active: row.8,
        status: serde_json::from_value(serde_json::Value::String(row.9))?,
        explanation: row.10,
        last_activity_at: row.11,
        cursor: row.12,
    })
}
fn status_key(status: ConnectorStatus) -> &'static str {
    match status {
        ConnectorStatus::Saved => "saved",
        ConnectorStatus::Starting => "starting",
        ConnectorStatus::Connected => "connected",
        ConnectorStatus::Paused => "paused",
        ConnectorStatus::Disconnected => "disconnected",
        ConnectorStatus::ReconnectRequired => "reconnect_required",
        ConnectorStatus::Retired => "retired",
    }
}
fn delivery_key(status: DeliveryState) -> &'static str {
    match status {
        DeliveryState::Pending => "pending",
        DeliveryState::Claimed => "claimed",
        DeliveryState::Sent => "sent",
        DeliveryState::Rejected => "rejected",
        DeliveryState::Unknown => "unknown",
        DeliveryState::Blocked => "blocked",
    }
}

pub(crate) async fn authority(
    tx: &mut Transaction<'_>,
    principal: &str,
    bot: Option<&str>,
) -> anyhow::Result<()> {
    let ok: bool = sqlx::query_scalar("select exists(select 1 from users where id=$1 and enabled=true) and ($2 is null or exists(select 1 from bots where id=$2 and principal_id=$1))")
        .bind(principal).bind(bot).fetch_one(&mut **tx.transaction_mut()).await?;
    anyhow::ensure!(ok, "Connector authority is unavailable.");
    Ok(())
}
pub(crate) async fn list(
    tx: &mut Transaction<'_>,
    principal: &str,
) -> anyhow::Result<Vec<ConnectionRecord>> {
    sqlx::query_as::<_, Row>("select id,principal_id,revision,definition,credential_refs,identity,check_revision,scopes,active,status,explanation,last_activity_at,cursor from connector_connections where principal_id=$1 and status!='retired' and exists(select 1 from users where id=$1 and enabled=true) order by id limit 128")
        .bind(principal).fetch_all(&mut **tx.transaction_mut()).await?.into_iter().map(decode).collect()
}
pub(crate) async fn get(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
) -> anyhow::Result<Option<ConnectionRecord>> {
    sqlx::query_as::<_, Row>("select id,principal_id,revision,definition,credential_refs,identity,check_revision,scopes,active,status,explanation,last_activity_at,cursor from connector_connections where principal_id=$1 and id=$2")
        .bind(principal).bind(id).fetch_optional(&mut **tx.transaction_mut()).await?.map(decode).transpose()
}
pub(crate) async fn credential_references(db: &Database) -> anyhow::Result<Vec<String>> {
    let rows: Vec<(String,)> = sqlx::query_as("select credential_refs from connector_connections")
        .fetch_all(db.pool())
        .await?;
    let mut references = Vec::new();
    for (json,) in rows {
        let refs: CredentialRefs = serde_json::from_str(&json)?;
        references.push(refs.bot);
        references.extend(refs.app);
    }
    Ok(references)
}

pub(crate) async fn active(db: &Database) -> anyhow::Result<Vec<ConnectionRecord>> {
    sqlx::query_as::<_, Row>("select id,principal_id,revision,definition,credential_refs,identity,check_revision,scopes,active,status,explanation,last_activity_at,cursor from connector_connections c where active=1 and exists(select 1 from users u where u.id=c.principal_id and u.enabled=true and u.role='admin') and exists(select 1 from bots b where b.id=c.bot_id and b.principal_id=c.principal_id) order by id limit 128")
        .fetch_all(db.pool()).await?.into_iter().map(decode).collect()
}
pub(crate) async fn binding(
    tx: &mut Transaction<'_>,
    principal: &str,
    bot: &str,
) -> anyhow::Result<BotConnectorBinding> {
    let row: Option<(i64, Option<String>)> = sqlx::query_as("select revision,connection_id from connector_bot_bindings where bot_id=$1 and principal_id=$2")
        .bind(bot).bind(principal).fetch_optional(&mut **tx.transaction_mut()).await?;
    let (revision, connection_id) = row.unwrap_or((0, None));
    Ok(BotConnectorBinding {
        bot_id: bot.into(),
        revision,
        connection_id,
    })
}
async fn detach(tx: &mut Transaction<'_>, principal: &str, id: &str) -> anyhow::Result<()> {
    sqlx::query("update connector_bot_bindings set connection_id=null,revision=revision+1 where principal_id=$1 and connection_id=$2")
        .bind(principal).bind(id).execute(&mut **tx.transaction_mut()).await?;
    sqlx::query("update connector_connections set active=0 where principal_id=$1 and id=$2")
        .bind(principal)
        .bind(id)
        .execute(&mut **tx.transaction_mut())
        .await?;
    Ok(())
}
pub(crate) async fn mutation(
    tx: &mut Transaction<'_>,
    principal: &str,
    operation: &str,
    hash: &str,
) -> anyhow::Result<Option<ConnectorView>> {
    let row: Option<(String,String)> = sqlx::query_as("select intent_hash,result from connector_mutations where principal_id=$1 and operation_id=$2")
        .bind(principal).bind(operation).fetch_optional(&mut **tx.transaction_mut()).await?;
    row.map(|r| {
        anyhow::ensure!(
            r.0 == hash,
            "Operation ID belongs to different connector save intent."
        );
        Ok(serde_json::from_str(&r.1)?)
    })
    .transpose()
}
pub(crate) async fn record_mutation(
    tx: &mut Transaction<'_>,
    principal: &str,
    operation: &str,
    hash: &str,
    view: &ConnectorView,
) -> anyhow::Result<()> {
    sqlx::query("insert into connector_mutations(principal_id,operation_id,intent_hash,result) values($1,$2,$3,$4)")
        .bind(principal).bind(operation).bind(hash).bind(serde_json::to_string(view)?).execute(&mut **tx.transaction_mut()).await?;
    Ok(())
}
pub(crate) async fn save(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    expected: Option<i64>,
    draft: &ConnectorDraft,
    refs: &CredentialRefs,
    now: i64,
) -> anyhow::Result<()> {
    authority(tx, principal, Some(&draft.bot_id)).await?;
    let payload = serde_json::to_string(draft)?;
    let refs = serde_json::to_string(refs)?;
    if let Some(expected) = expected {
        detach(tx, principal, id).await?;
        let changed = sqlx::query("update connector_connections set revision=revision+1,bot_id=$4,definition=$5,credential_refs=$6,check_revision=null,identity=null,scopes='[]',status='saved',explanation='Configuration changed; check credentials and explicitly bind before receiving.',cursor='{}' where id=$1 and principal_id=$2 and revision=$3 and status!='retired' and service=$7")
            .bind(id).bind(principal).bind(expected).bind(&draft.bot_id).bind(payload).bind(refs).bind(draft.service.key()).execute(&mut **tx.transaction_mut()).await?.rows_affected();
        anyhow::ensure!(
            changed == 1,
            "Connector revision conflict; retained edits were not applied."
        );
    } else {
        let count: i64 =
            sqlx::query_scalar("select count(*) from connector_connections where principal_id=$1 and status!='retired'")
                .bind(principal)
                .fetch_one(&mut **tx.transaction_mut())
                .await?;
        anyhow::ensure!(count < 128, "At most 128 saved connectors are supported.");
        sqlx::query("insert into connector_connections(id,principal_id,revision,bot_id,service,definition,credential_refs) values($1,$2,1,$3,$4,$5,$6)")
            .bind(id).bind(principal).bind(&draft.bot_id).bind(draft.service.key()).bind(payload).bind(refs).execute(&mut **tx.transaction_mut()).await?;
    }
    audit(
        tx,
        id,
        "configuration_saved",
        now,
        "Saved; no external message or work was started.",
        None,
    )
    .await
}
pub(crate) async fn switch(
    tx: &mut Transaction<'_>,
    principal: &str,
    intent: &SwitchConnector,
    now: i64,
) -> anyhow::Result<BotConnectorBinding> {
    authority(tx, principal, Some(&intent.bot_id)).await?;
    let enabled_admin: bool = sqlx::query_scalar(
        "select exists(select 1 from users where id=$1 and role='admin' and enabled=true)",
    )
    .bind(principal)
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    anyhow::ensure!(enabled_admin,"Connector activation requires current Kanto administrator effect authority; external senders never receive it.");
    let old = binding(tx, principal, &intent.bot_id).await?;
    anyhow::ensure!(
        old.revision == intent.expected_binding_revision
            && old.connection_id == intent.expected_connection_id,
        "Bot binding changed; inspect it before switching."
    );
    if let Some(id) = &intent.connection_id {
        let next = get(tx, principal, id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Connector is unavailable."))?;
        anyhow::ensure!(
            next.definition.draft.bot_id == intent.bot_id
                && Some(next.definition.revision) == intent.expected_connection_revision
                && next.check_revision == Some(next.definition.revision)
                && next.identity.is_some()
                && next.status != ConnectorStatus::Retired,
            "Check the current connector credentials and assigned bot before binding."
        );
    }
    if let Some(id) = &old.connection_id {
        sqlx::query("update connector_connections set active=0,status='disconnected',explanation='External binding switched; accepted Kanto work was not cancelled.' where id=$1 and principal_id=$2")
            .bind(id).bind(principal).execute(&mut **tx.transaction_mut()).await?;
    }
    // The row is retained when disconnected: disconnect/rebind A-B-A can never
    // reuse an epoch. Both unique constraints and the CAS run under one writer.
    sqlx::query("insert into connector_bot_bindings(bot_id,principal_id,revision,connection_id) values($1,$2,1,$3) on conflict(bot_id) do update set revision=connector_bot_bindings.revision+1,connection_id=excluded.connection_id where connector_bot_bindings.principal_id=excluded.principal_id")
        .bind(&intent.bot_id).bind(principal).bind(&intent.connection_id).execute(&mut **tx.transaction_mut()).await?;
    if let Some(id) = &intent.connection_id {
        sqlx::query("update connector_connections set active=1,status='starting',explanation='Binding saved; waiting for the daemon transport owner.' where id=$1 and principal_id=$2")
            .bind(id).bind(principal).execute(&mut **tx.transaction_mut()).await?;
        audit(
            tx,
            id,
            "binding_switched",
            now,
            "Exclusive bot binding committed.",
            None,
        )
        .await?;
    }
    tx.touch(principal);
    binding(tx, principal, &intent.bot_id).await
}
pub(crate) async fn lifecycle(
    tx: &mut Transaction<'_>,
    principal: &str,
    intent: &ConnectorLifecycle,
    now: i64,
) -> anyhow::Result<()> {
    let record = get(tx, principal, &intent.id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Connector is unavailable."))?;
    // Stopping/removing an owned connector must remain possible after its Bot
    // was retired. It cannot grant new work or external effects.
    authority(tx, principal, None).await?;
    anyhow::ensure!(
        record.definition.revision == intent.expected_revision
            && record.status != ConnectorStatus::Retired,
        "Connector revision conflict."
    );
    anyhow::ensure!(
        intent.action != LifecycleAction::Reconnect,
        "Reconnect uses the explicit exclusive binding switch after credential check."
    );
    detach(tx, principal, &intent.id).await?;
    tx.touch(principal);
    let status = match intent.action {
        LifecycleAction::Pause => ConnectorStatus::Paused,
        LifecycleAction::Remove => ConnectorStatus::Retired,
        _ => ConnectorStatus::Disconnected,
    };
    sqlx::query("update connector_connections set revision=revision+1,status=$3,check_revision=null,credential_refs=case when $3='retired' then '{\"bot\":\"\",\"app\":null}' else credential_refs end,explanation='External reception stopped. Accepted work is not cancelled; pending replies require their original binding.' where id=$1 and principal_id=$2")
        .bind(&intent.id).bind(principal).bind(status_key(status)).execute(&mut **tx.transaction_mut()).await?;
    audit(
        tx,
        &intent.id,
        "lifecycle_changed",
        now,
        "External reception stopped; accepted work was not cancelled.",
        None,
    )
    .await
}
pub(crate) async fn checked(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    revision: i64,
    check: &CredentialCheck,
) -> anyhow::Result<()> {
    let changed = sqlx::query("update connector_connections set identity=$4,scopes=$5,check_revision=revision,explanation=$6 where principal_id=$1 and id=$2 and revision=$3 and status!='retired'")
        .bind(principal).bind(id).bind(revision).bind(&check.identity).bind(serde_json::to_string(&check.scopes)?).bind(&check.explanation).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    anyhow::ensure!(changed == 1, "Connector changed during credential check.");
    audit(
        tx,
        id,
        "credentials_checked",
        check.checked_at,
        "Platform metadata checked; no message posted.",
        None,
    )
    .await
}
pub(crate) async fn audit(
    tx: &mut Transaction<'_>,
    id: &str,
    kind: &str,
    now: i64,
    explanation: &str,
    work: Option<&str>,
) -> anyhow::Result<()> {
    sqlx::query("insert into connector_activity(connection_id,kind,at,explanation,work_id) values($1,$2,$3,$4,$5)")
        .bind(id).bind(kind).bind(now).bind(explanation).bind(work).execute(&mut **tx.transaction_mut()).await?;
    sqlx::query("update connector_connections set last_activity_at=$2 where id=$1")
        .bind(id)
        .bind(now)
        .execute(&mut **tx.transaction_mut())
        .await?;
    // Keep bounded redacted activity, never bodies/tokens. Inbound dedupe is NOT
    // pruned here: deleting it would authorize replay of old platform events.
    sqlx::query("delete from connector_activity where connection_id=$1 and sequence < coalesce((select sequence from connector_activity where connection_id=$1 order by sequence desc limit 1 offset 999),0)")
        .bind(id).execute(&mut **tx.transaction_mut()).await?;
    Ok(())
}
pub(crate) async fn activity(
    db: &Database,
    principal: &str,
    request: &ConnectorActivityRequest,
) -> anyhow::Result<ConnectorActivityPage> {
    let rows: Vec<(i64, String, String, i64, String, Option<String>)> = sqlx::query_as("select a.sequence,a.connection_id,a.kind,a.at,a.explanation,a.work_id from connector_activity a join connector_connections c on c.id=a.connection_id join users u on u.id=c.principal_id where c.id=$1 and c.principal_id=$2 and u.enabled=true and a.sequence>$3 order by a.sequence limit $4")
        .bind(&request.id).bind(principal).bind(request.after).bind(i64::from(request.limit) + 1).fetch_all(db.pool()).await?;
    let has_more = rows.len() > usize::from(request.limit);
    let items: Vec<_> = rows
        .into_iter()
        .take(request.limit.into())
        .map(|r| ConnectorActivity {
            sequence: r.0,
            connection_id: r.1,
            kind: r.2,
            at: r.3,
            explanation: r.4,
            work_id: r.5,
        })
        .collect();
    let next = items.last().map_or(request.after, |item| item.sequence);
    Ok(ConnectorActivityPage {
        items,
        next,
        has_more,
    })
}

pub(crate) async fn listener_status(
    db: &Database,
    id: &str,
    revision: i64,
    binding: i64,
    status: ConnectorStatus,
    reason: &'static str,
) -> anyhow::Result<()> {
    sqlx::query("update connector_connections set status=$3,explanation=$4 where id=$1 and revision=$2 and active=1 and exists(select 1 from connector_bot_bindings b where b.connection_id=connector_connections.id and b.bot_id=connector_connections.bot_id and b.revision=$5)")
        .bind(id).bind(revision).bind(status_key(status)).bind(reason).bind(binding).execute(db.pool()).await?;
    // A listener that went down or came back changes its owner's "connector down" row.
    super::live::touch_connection(db, id).await?;
    Ok(())
}
/// Current effect authorization including exact captured binding. No lookup of
/// a replacement destination/bot/credential can happen after this predicate.
pub(crate) async fn capture_current(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    revision: i64,
    binding_revision: i64,
) -> anyhow::Result<ConnectionRecord> {
    let c = get(tx, principal, id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Connector is unavailable."))?;
    authority(tx, principal, Some(&c.definition.draft.bot_id)).await?;
    let enabled_admin: bool = sqlx::query_scalar(
        "select exists(select 1 from users where id=$1 and role='admin' and enabled=true)",
    )
    .bind(principal)
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    anyhow::ensure!(enabled_admin,"Connector effect authority is no longer available. External senders cannot grant Kanto authority.");
    let b = binding(tx, principal, &c.definition.draft.bot_id).await?;
    anyhow::ensure!(
        c.active
            && c.definition.revision == revision
            && c.check_revision == Some(revision)
            && b.revision == binding_revision
            && b.connection_id.as_deref() == Some(id),
        "Original connector binding is no longer active."
    );
    Ok(c)
}
pub(crate) async fn cursor(
    tx: &mut Transaction<'_>,
    id: &str,
    revision: i64,
    value: &str,
) -> anyhow::Result<()> {
    sqlx::query(
        "update connector_connections set cursor=$3 where id=$1 and revision=$2 and active=1",
    )
    .bind(id)
    .bind(revision)
    .bind(value)
    .execute(&mut **tx.transaction_mut())
    .await?;
    Ok(())
}
pub(crate) async fn receive(
    tx: &mut Transaction<'_>,
    id: &str,
    connection: &str,
    revision: i64,
    binding: i64,
    event: &str,
    conversation: &str,
    sender: &str,
    payload: &str,
    accepted: bool,
    now: i64,
) -> anyhow::Result<bool> {
    // Keep deduplication identities even after terminal payloads are cleared.
    // Historical traffic must not consume the connection's capacity for new work.
    let changed = sqlx::query("insert into connector_inbound(id,connection_id,connection_revision,binding_revision,event_id,conversation_key,sender_id,payload,state,explanation,created_at) values($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) on conflict(connection_id,event_id) do nothing")
        .bind(id).bind(connection).bind(revision).bind(binding).bind(event).bind(conversation).bind(sender).bind(payload)
        .bind(if accepted { "received" } else { "denied" }).bind(if accepted { "Verified delivery saved before normal admission." } else { "Sender, destination, action or response policy denied this event." }).bind(now)
        .execute(&mut **tx.transaction_mut()).await?.rows_affected();
    Ok(changed == 1)
}
#[derive(Clone)]
pub(crate) struct InboundRecord {
    pub id: String,
    pub principal_id: String,
    pub payload: String,
    pub conversation_key: String,
    pub chat_id: Option<i64>,
    pub state: String,
}
pub(crate) async fn pending_inbound(
    db: &Database,
    after: &str,
) -> anyhow::Result<Vec<InboundRecord>> {
    let rows: Vec<(String,String,String,String,Option<i64>,String)> = sqlx::query_as("select p.id,p.principal_id,p.payload,p.conversation_key,p.chat_id,p.state from (select i.id,c.principal_id,i.payload,i.conversation_key,t.chat_id,i.state,i.created_at,i.rowid as seq,row_number() over (partition by i.conversation_key order by i.created_at,i.rowid) as position from connector_inbound i join connector_connections c on c.id=i.connection_id left join connector_conversations t on t.conversation_key=i.conversation_key where i.state in ('received','admitting','reconciling')) p where p.state in ('admitting','reconciling') or (p.position=1 and not exists(select 1 from connector_inbound o where o.conversation_key=p.conversation_key and o.state in ('admitting','reconciling'))) order by (p.id<=$1),p.id limit 32")
        .bind(after).fetch_all(db.pool()).await?;
    Ok(rows
        .into_iter()
        .map(|r| InboundRecord {
            id: r.0,
            principal_id: r.1,
            payload: r.2,
            conversation_key: r.3,
            chat_id: r.4,
            state: r.5,
        })
        .collect())
}
pub(crate) async fn claim_inbound(tx: &mut Transaction<'_>, id: &str) -> anyhow::Result<bool> {
    Ok(sqlx::query("update connector_inbound set state='admitting' where id=$1 and state='received' and not exists(select 1 from connector_inbound other where other.id!=$1 and other.conversation_key=(select conversation_key from connector_inbound where id=$1) and other.state in ('admitting','reconciling'))").bind(id).execute(&mut **tx.transaction_mut()).await?.rows_affected() == 1)
}
pub(crate) async fn settle_inbound(
    tx: &mut Transaction<'_>,
    id: &str,
    state: &str,
    work: Option<&str>,
    chat: Option<i64>,
    reason: &str,
    now: i64,
) -> anyhow::Result<()> {
    let row: (String, String, i64) = sqlx::query_as(
        "select connection_id,conversation_key,binding_revision from connector_inbound where id=$1",
    )
    .bind(id)
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if let Some(chat) = chat {
        sqlx::query("insert into connector_conversations(conversation_key,connection_id,binding_revision,chat_id) values($1,$2,$3,$4) on conflict(conversation_key) do nothing")
            .bind(&row.1).bind(&row.0).bind(row.2).bind(chat).execute(&mut **tx.transaction_mut()).await?;
        let existing: i64 = sqlx::query_scalar(
            "select chat_id from connector_conversations where conversation_key=$1",
        )
        .bind(&row.1)
        .fetch_one(&mut **tx.transaction_mut())
        .await?;
        anyhow::ensure!(
            existing == chat,
            "Admission bridge returned a different conversation for this external thread."
        );
    }
    let changed = sqlx::query("update connector_inbound set state=$2,work_id=$3,explanation=$4,payload=case when $2 in ('admitted','blocked','denied') then '{}' else payload end where id=$1 and state in ('admitting','reconciling','received')")
        .bind(id).bind(state).bind(work).bind(reason).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    if changed == 1 {
        audit(tx, &row.0, state, now, reason, work).await?;
    }
    Ok(())
}
#[derive(Clone)]
pub(crate) struct DeliveryRecord {
    pub id: String,
    pub principal_id: String,
    pub payload: String,
    pub state: DeliveryState,
    pub explanation: String,
}
#[derive(Debug)]
pub(crate) struct DeliveryQueueFull;
impl std::fmt::Display for DeliveryQueueFull {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Connector delivery queue is full; reconcile unknown deliveries first.")
    }
}
impl std::error::Error for DeliveryQueueFull {}

pub(crate) async fn enqueue(
    tx: &mut Transaction<'_>,
    id: &str,
    principal: &str,
    connection: &str,
    revision: i64,
    binding: i64,
    bot: &str,
    payload: &str,
    hash: &str,
    now: i64,
) -> anyhow::Result<DeliveryView> {
    let existing: Option<(String,String,String)> = sqlx::query_as("select intent_hash,state,explanation from connector_deliveries where id=$1 and principal_id=$2").bind(id).bind(principal).fetch_optional(&mut **tx.transaction_mut()).await?;
    if let Some((old, state, explanation)) = existing {
        anyhow::ensure!(
            old == hash,
            "Operation ID belongs to different outbound intent."
        );
        return Ok(DeliveryView {
            id: id.into(),
            state: serde_json::from_value(serde_json::Value::String(state))?,
            explanation,
        });
    }
    // Only outstanding deliveries consume queue capacity. Terminal identities
    // remain for idempotency; deleting them would permit an old send to replay.
    let pending: i64 = sqlx::query_scalar("select count(*) from connector_deliveries where connection_id=$1 and state in ('pending','claimed','unknown')")
        .bind(connection).fetch_one(&mut **tx.transaction_mut()).await?;
    if pending >= 256 {
        return Err(DeliveryQueueFull.into());
    }
    sqlx::query("insert into connector_deliveries(id,principal_id,connection_id,connection_revision,binding_revision,bot_id,payload,intent_hash,state,explanation,created_at,updated_at) values($1,$2,$3,$4,$5,$6,$7,$8,'pending','External send accepted; not yet sent.',$9,$9)")
        .bind(id).bind(principal).bind(connection).bind(revision).bind(binding).bind(bot).bind(payload).bind(hash).bind(now).execute(&mut **tx.transaction_mut()).await?;
    audit(
        tx,
        connection,
        "send_pending",
        now,
        "Explicit external send accepted; not yet sent.",
        None,
    )
    .await?;
    Ok(DeliveryView {
        id: id.into(),
        state: DeliveryState::Pending,
        explanation: "External send accepted; not yet sent.".into(),
    })
}
pub(crate) async fn delivery(
    db: &Database,
    principal: &str,
    id: &str,
) -> anyhow::Result<Option<DeliveryView>> {
    let row: Option<(String,String)> = sqlx::query_as("select d.state,d.explanation from connector_deliveries d join users u on u.id=d.principal_id where d.id=$1 and d.principal_id=$2 and u.enabled=true")
        .bind(id).bind(principal).fetch_optional(db.pool()).await?;
    row.map(|r| {
        Ok(DeliveryView {
            id: id.into(),
            state: serde_json::from_value(serde_json::Value::String(r.0))?,
            explanation: r.1,
        })
    })
    .transpose()
}
/// One page of pending deliveries, oldest first, after the `(created_at, id)`
/// position. Callers walk the pages, so a stuck delivery cannot hide the rest.
pub(crate) async fn pending_deliveries(
    db: &Database,
    after: Option<&(i64, String)>,
) -> anyhow::Result<Vec<(i64, DeliveryRecord)>> {
    let rows: Vec<(i64, String, String, String)> = match after {
        None => sqlx::query_as("select created_at,id,principal_id,payload from connector_deliveries where state='pending' and updated_at<=unixepoch() order by created_at,id limit 32").fetch_all(db.pool()).await?,
        Some((created_at, id)) => sqlx::query_as("select created_at,id,principal_id,payload from connector_deliveries where state='pending' and updated_at<=unixepoch() and (created_at,id)>($1,$2) order by created_at,id limit 32").bind(created_at).bind(id).fetch_all(db.pool()).await?,
    };
    Ok(rows
        .into_iter()
        .map(|(created_at, id, principal_id, payload)| {
            (
                created_at,
                DeliveryRecord {
                    id,
                    principal_id,
                    payload,
                    state: DeliveryState::Pending,
                    explanation: String::new(),
                },
            )
        })
        .collect())
}
pub(crate) async fn uncertain_deliveries(
    db: &Database,
    connection: &str,
) -> anyhow::Result<Vec<DeliveryRecord>> {
    let rows: Vec<(String,String,String,String,String)> = sqlx::query_as("select id,principal_id,payload,state,explanation from connector_deliveries where connection_id=$1 and state in ('claimed','unknown') order by created_at,id limit 256")
        .bind(connection).fetch_all(db.pool()).await?;
    rows.into_iter()
        .map(|r| {
            Ok(DeliveryRecord {
                id: r.0,
                principal_id: r.1,
                payload: r.2,
                state: serde_json::from_value(serde_json::Value::String(r.3))?,
                explanation: r.4,
            })
        })
        .collect()
}
pub(crate) async fn confirm_observed_delivery(
    tx: &mut Transaction<'_>,
    id: &str,
    external: &str,
    now: i64,
) -> anyhow::Result<()> {
    let changed = sqlx::query("update connector_deliveries set state='sent',external_id=$2,payload='{}',explanation='Authenticated platform echo reconciled the original claimed send.',updated_at=$3 where id=$1 and state in ('claimed','unknown')")
        .bind(id).bind(external).bind(now).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    if changed == 1 {
        let connection: String =
            sqlx::query_scalar("select connection_id from connector_deliveries where id=$1")
                .bind(id)
                .fetch_one(&mut **tx.transaction_mut())
                .await?;
        audit(
            tx,
            &connection,
            "sent_reconciled",
            now,
            "Authenticated platform echo reconciled the original send; no replay.",
            None,
        )
        .await?;
    }
    Ok(())
}
pub(crate) async fn claim_delivery(
    tx: &mut Transaction<'_>,
    id: &str,
    now: i64,
) -> anyhow::Result<bool> {
    Ok(sqlx::query("update connector_deliveries set state='claimed',updated_at=$2,explanation='Send claimed; interrupted or lost acknowledgement requires reconciliation.' where id=$1 and state='pending'")
        .bind(id).bind(now).execute(&mut **tx.transaction_mut()).await?.rows_affected() == 1)
}
/// HTTP 429 confirms no acceptance. Keep the original payload and operation.
/// Delay all queued rows for this connection after a failed metadata check.
/// updated_at already holds the earliest retry time for pending deliveries.
pub(crate) async fn defer_delivery_checks(
    tx: &mut Transaction<'_>,
    connection: &str,
    delay: u64,
    reason: &str,
    now: i64,
) -> anyhow::Result<()> {
    let retry_at = now.saturating_add(i64::try_from(delay.clamp(1, 86400))?);
    sqlx::query("update connector_deliveries set updated_at=max(updated_at,$2),explanation=$3 where connection_id=$1 and state='pending'")
        .bind(connection).bind(retry_at).bind(reason).execute(&mut **tx.transaction_mut()).await?;
    Ok(())
}

pub(crate) async fn retry_rate_limited_delivery(
    tx: &mut Transaction<'_>,
    id: &str,
    delay: u64,
    now: i64,
) -> anyhow::Result<()> {
    sqlx::query("update connector_deliveries set state='pending',updated_at=$2,explanation='Platform rate limited the message; queued for retry with current authorization.' where id=$1 and state='claimed'")
        .bind(id).bind(now + delay.clamp(1, 300) as i64).execute(&mut **tx.transaction_mut()).await?;
    Ok(())
}

pub(crate) async fn settle_delivery(
    tx: &mut Transaction<'_>,
    id: &str,
    state: DeliveryState,
    external_id: Option<&str>,
    reason: &'static str,
    now: i64,
) -> anyhow::Result<()> {
    let changed = sqlx::query("update connector_deliveries set state=$2,external_id=$3,explanation=$4,updated_at=$5,payload=case when $2 in ('sent','rejected','blocked') then '{}' else payload end where id=$1 and state in ('pending','claimed')")
        .bind(id).bind(delivery_key(state)).bind(external_id).bind(reason).bind(now).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    if changed == 1 {
        let connection: String =
            sqlx::query_scalar("select connection_id from connector_deliveries where id=$1")
                .bind(id)
                .fetch_one(&mut **tx.transaction_mut())
                .await?;
        audit(tx, &connection, delivery_key(state), now, reason, None).await?;
    }
    Ok(())
}
pub(crate) async fn recover(db: &Database) -> anyhow::Result<()> {
    let mut tx = db.write_transaction().await?;
    sqlx::query("update connector_deliveries set state='unknown',explanation='Runtime restarted after a send claim. External outcome is unknown; not replayed.' where state='claimed'").execute(&mut **tx.transaction_mut()).await?;
    sqlx::query("update connector_inbound set state='reconciling' where state='admitting'")
        .execute(&mut **tx.transaction_mut())
        .await?;
    sqlx::query("update connector_connections set status='starting',explanation='Runtime restarted; awaiting a verified transport connection.' where active=1").execute(&mut **tx.transaction_mut()).await?;
    tx.commit().await
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod capacity_tests {
    use super::*;

    #[tokio::test]
    async fn retired_definitions_do_not_exhaust_configuration() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        transport::seed_runtime_test_records(&db).await;
        let draft = ConnectorDraft {
            service: ConnectorService::Telegram,
            label: "Fixture".into(),
            bot_id: "bot_a".into(),
            access: ConnectorAccess {
                destinations: vec![],
                sender_ids: vec![],
                actions: vec![],
                response_mode: ResponseMode::MentionOrDirect,
            },
        };
        let refs = CredentialRefs {
            bot: "fixture".into(),
            app: None,
        };
        let mut tx = db.write_transaction().await.unwrap();
        for index in 0..128 {
            let id = format!("retired-{index}");
            save(&mut tx, "owner", &id, None, &draft, &refs, 0)
                .await
                .unwrap();
            lifecycle(
                &mut tx,
                "owner",
                &ConnectorLifecycle {
                    id,
                    expected_revision: 1,
                    action: LifecycleAction::Remove,
                },
                0,
            )
            .await
            .unwrap();
        }
        save(&mut tx, "owner", "current", None, &draft, &refs, 0)
            .await
            .unwrap();
        assert_eq!(list(&mut tx, "owner").await.unwrap().len(), 1);
        tx.commit().await.unwrap();
    }
}
