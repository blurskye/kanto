//! Scoped memory preferences and inspection; production SQL stays in this corner.
use super::memory as records;
use crate::storage::db::{Database, Transaction};
use kanto_contracts::{
    memory::{MemoryIndexState, MemoryPage, MemorySettingsSnapshot},
    memory::{MemoryMode, MemoryScope, MemorySettings, StoredMemory},
};

pub(crate) async fn authorize(
    tx: &mut Transaction<'_>,
    principal: &str,
    chat: Option<i64>,
) -> anyhow::Result<()> {
    let conn = tx.transaction_mut();
    let admin: bool = sqlx::query_scalar(
        "select exists(select 1 from users where id=$1 and enabled=true and role='admin')",
    )
    .bind(principal)
    .fetch_one(&mut **conn)
    .await?;
    anyhow::ensure!(admin, "Memory principal is no longer authorized.");
    // Chat 0 means no chat: only the user's own memories are visible, so there is no
    // chat or project ownership to check.
    if let Some(chat) = chat.filter(|chat| *chat != 0) {
        anyhow::ensure!(chat > 0, "Choose a saved chat.");
        let allowed: bool = sqlx::query_scalar("select exists(select 1 from chats c where c.id=$1 and not exists(select 1 from project_owners p where p.project_id=c.project_id and p.principal_id<>$2) and not exists(select 1 from chat_bots cb where cb.chat_id=c.id and not exists(select 1 from bots b where b.id=cb.bot_id and b.principal_id=$2)) and not exists(with recursive attempts(id) as (select coalesce(r.root_run_id,r.id) from agent_runs r where r.chat_id=$1 union select r.previous_run_id from agent_runs r join attempts a on r.id=a.id where r.previous_run_id is not null union select r.id from agent_runs r join attempts a on r.previous_run_id=a.id) select 1 from task_executions t join attempts a on a.id=t.run_id where t.principal_id<>$2))").bind(chat).bind(principal).fetch_one(&mut **conn).await?;
        anyhow::ensure!(allowed, "Memory chat/project ownership is not authorized.");
    }
    Ok(())
}

pub(crate) async fn settings(
    database: &Database,
    principal: &str,
) -> anyhow::Result<MemorySettingsSnapshot> {
    let mut tx = database.transaction().await?;
    authorize(&mut tx, principal, None).await?;
    let result = captured_settings(&mut tx).await?;
    super::memory::provider_embeddings::require_settings_owner(&mut tx, principal, &result).await?;
    tx.commit().await?;
    Ok(result)
}
/// The singleton settings row: revision, mode, agent model JSON, budget and embedding descriptor.
type SettingsRow = (
    i64,
    String,
    Option<String>,
    i64,
    Option<String>,
    Option<String>,
);

pub(crate) async fn captured_settings(
    tx: &mut Transaction<'_>,
) -> anyhow::Result<MemorySettingsSnapshot> {
    let conn = tx.transaction_mut();
    let row: Option<SettingsRow> = sqlx::query_as("select revision,mode,agent_model,context_budget_tokens,embedding_descriptor,provider_embedding from memory_settings where id=1").fetch_optional(&mut **conn).await?;
    row.map(decode_settings).transpose().map(|v| {
        v.unwrap_or(MemorySettingsSnapshot {
            revision: 0,
            settings: MemorySettings::default(),
        })
    })
}
fn decode_settings(
    (revision, mode, agent_model, budget, embedding_descriptor, provider_embedding): SettingsRow,
) -> anyhow::Result<MemorySettingsSnapshot> {
    Ok(MemorySettingsSnapshot {
        revision,
        settings: MemorySettings {
            mode: parse_mode(&mode)?,
            agent_model: agent_model
                .map(|value| serde_json::from_str(&value))
                .transpose()?,
            context_budget_tokens: budget.try_into()?,
            embedding_descriptor,
            provider_embedding: provider_embedding
                .map(|v| serde_json::from_str(&v))
                .transpose()?,
        },
    })
}
fn parse_mode(value: &str) -> anyhow::Result<MemoryMode> {
    Ok(match value {
        "off" => MemoryMode::Off,
        "file" => MemoryMode::File,
        "direct" => MemoryMode::Direct,
        "agent" => MemoryMode::Agent,
        _ => anyhow::bail!("unknown memory mode"),
    })
}
/// Unauthorized read for the background embedding worker. It never exposes
/// records; it only reports the selected settings revision.
pub(crate) async fn current(database: &Database) -> anyhow::Result<MemorySettingsSnapshot> {
    let mut tx = database.transaction().await?;
    let result = captured_settings(&mut tx).await?;
    tx.commit().await?;
    Ok(result)
}
pub(crate) async fn require_captured_settings(
    tx: &mut Transaction<'_>,
    expected: &MemorySettingsSnapshot,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        captured_settings(tx).await? == *expected,
        "Captured memory policy changed; no replacement policy."
    );
    Ok(())
}
/// SAME run acceptance writer; caller supplies verified admitted human identity.
/// No supported non-admin/sealed connector memory grant is invented.
pub(crate) async fn capture_for_admission(
    tx: &mut Transaction<'_>,
    principal: &str,
    chat: i64,
) -> anyhow::Result<Option<MemorySettingsSnapshot>> {
    let admin: bool = sqlx::query_scalar(
        "select exists(select 1 from users where id=$1 and enabled=true and role='admin')",
    )
    .bind(principal)
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if !admin {
        return Ok(None);
    }
    authorize(tx, principal, Some(chat)).await?;
    let value = captured_settings(tx).await?;
    if super::memory::provider_embeddings::require_settings_owner(tx, principal, &value)
        .await
        .is_err()
    {
        return Ok(None);
    }
    Ok(Some(value))
}

pub(crate) async fn save_settings(
    database: &Database,
    principal: &str,
    value: &MemorySettingsSnapshot,
) -> anyhow::Result<MemorySettingsSnapshot> {
    anyhow::ensure!(
        value.revision >= 0 && value.revision < i64::MAX,
        "Invalid memory revision."
    );
    let mut tx = database.write_transaction().await?;
    authorize(&mut tx, principal, None).await?;
    anyhow::ensure!(
        value.settings.provider_embedding.is_none(),
        "Provider embeddings require explicit consent through the original Settings operation."
    );
    let current = captured_settings(&mut tx).await?;
    super::memory::provider_embeddings::require_settings_owner(&mut tx, principal, &current)
        .await?;
    let result = save_settings_in(&mut tx, value).await?;
    tx.commit().await?;
    Ok(result)
}

/// Participates in the original caller's writer; never commits independently.
pub(crate) async fn save_settings_in(
    tx: &mut Transaction<'_>,
    value: &MemorySettingsSnapshot,
) -> anyhow::Result<MemorySettingsSnapshot> {
    anyhow::ensure!(
        value.revision >= 0 && value.revision < i64::MAX,
        "Invalid memory revision."
    );
    let conn = tx.transaction_mut();
    let s = &value.settings;
    let agent_model = s
        .agent_model
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let changed = sqlx::query("insert into memory_settings(id,revision,mode,agent_model,context_budget_tokens,embedding_descriptor,provider_embedding) select 1,$1,$2,$3,$4,$5,$7 where $6=0 or exists(select 1 from memory_settings where id=1 and revision=$6) on conflict(id) do update set revision=$1,mode=$2,agent_model=$3,context_budget_tokens=$4,embedding_descriptor=$5,provider_embedding=$7,updated_at=current_timestamp where memory_settings.revision=$6")
        .bind(value.revision + 1).bind(s.mode.as_str()).bind(agent_model).bind(i64::from(s.context_budget_tokens)).bind(&s.embedding_descriptor).bind(value.revision).bind(s.provider_embedding.as_ref().map(serde_json::to_string).transpose()?).execute(&mut **conn).await?.rows_affected();
    anyhow::ensure!(
        changed == 1,
        "Memory settings changed; retained edits were not saved."
    );
    if s.mode.uses_records() {
        if let Some(space) = &s.embedding_descriptor {
            if s.provider_embedding.is_none() {
                sqlx::query("insert or ignore into embedding_jobs(id,memory_id,memory_version,embedding_space,action,state) select 'reembed_'||m.id||'_'||m.version||'_'||$1,m.id,m.version,$1,'upsert','pending' from memory_versions m join(select id,max(version) version from memory_versions group by id)latest on latest.id=m.id and latest.version=m.version where m.lifecycle='active' and not exists(select 1 from embedding_jobs j where j.memory_id=m.id and j.memory_version=m.version and j.embedding_space=$1 and j.action='upsert')").bind(space).execute(&mut **conn).await?;
            }
        }
    }
    Ok(MemorySettingsSnapshot {
        revision: value.revision + 1,
        settings: s.clone(),
    })
}

pub(crate) async fn inspect(
    database: &Database,
    principal: &str,
    chat: i64,
    query: &str,
    after: Option<&str>,
    limit: usize,
) -> anyhow::Result<MemoryPage> {
    anyhow::ensure!(
        (1..=100).contains(&limit) && query.len() <= 1024 && after.is_none_or(|v| v.len() <= 200),
        "Memory inspection exceeds bounds."
    );
    let mut tx = database.transaction().await?;
    authorize(&mut tx, principal, Some(chat)).await?;
    let mut records =
        records::page_visible_in(&mut tx, principal, chat, query, after, limit + 1).await?;
    let more = records.len() > limit;
    records.truncate(limit);
    tx.commit().await?;
    Ok(MemoryPage { records, more })
}

pub(crate) async fn index_state(
    database: &Database,
    principal: &str,
    chat: i64,
) -> anyhow::Result<MemoryIndexState> {
    let mut tx = database.transaction().await?;
    authorize(&mut tx, principal, Some(chat)).await?;
    let rows = records::index_counts_visible_in(&mut tx, principal, chat).await?;
    let mut result = MemoryIndexState {
        unknown: 0,
        pending: 0,
        leased: 0,
        failed: 0,
        committed: 0,
    };
    for (state, count) in rows {
        let count = count.try_into()?;
        match state.as_str() {
            "pending" => result.pending = count,
            "unknown" => result.unknown = count,
            "leased" => result.leased = count,
            "failed" => result.failed = count,
            "committed" => result.committed = count,
            _ => anyhow::bail!("Unknown memory index state."),
        }
    }
    tx.commit().await?;
    Ok(result)
}

pub(crate) async fn persist_scoped(
    database: &Database,
    principal: &str,
    chat: i64,
    memory: &StoredMemory,
    mutation: &str,
    hash: &str,
    expected: Option<&MemorySettingsSnapshot>,
) -> anyhow::Result<StoredMemory> {
    let mut tx = database.write_transaction().await?;
    let saved =
        persist_scoped_in(&mut tx, principal, chat, memory, mutation, hash, expected).await?;
    tx.commit().await?;
    Ok(saved)
}
async fn persist_scoped_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    chat: i64,
    memory: &StoredMemory,
    mutation: &str,
    hash: &str,
    expected: Option<&MemorySettingsSnapshot>,
) -> anyhow::Result<StoredMemory> {
    authorize(tx, principal, Some(chat)).await?;
    let current = captured_settings(tx).await?;
    super::memory::provider_embeddings::require_settings_owner(tx, principal, &current).await?;
    if let Some(expected) = expected {
        require_captured_settings(tx, expected).await?;
    }
    let scope_matches = match memory.scope {
        MemoryScope::User => memory.owner_id == principal,
        MemoryScope::Session | MemoryScope::Project => {
            sqlx::query_scalar("select exists(select 1 from chats where id=$1 and (($2='session' and $3=id) or ($2='workspace' and $3=project_id)))")
                .bind(chat).bind(memory.scope.as_str()).bind(memory.scope_id).fetch_one(&mut **tx.transaction_mut()).await?
        }
    };
    anyhow::ensure!(
        scope_matches,
        "Memory source scope changed before the writer boundary."
    );
    let saved = super::memory::persist_memory_in(tx, memory, mutation, hash).await?;
    super::memory::provider_embeddings::record_source_in(tx, principal, &saved).await?;
    Ok(saved)
}

/// Actual native tool consumer supplies the accepted run/lifecycle. Frozen
/// policy/current original session/device and cancellation share THIS writer.
pub(crate) async fn persist_scoped_for_run(
    database: &Database,
    principal: &str,
    chat: i64,
    memory: &StoredMemory,
    mutation: &str,
    hash: &str,
    expected: &MemorySettingsSnapshot,
    run: &str,
    lifecycle: &std::sync::Arc<crate::resources::RuntimeLifecycle>,
) -> anyhow::Result<StoredMemory> {
    anyhow::ensure!(!lifecycle.is_stopping(), "Accepted memory runtime stopped.");
    let mut tx = database.write_transaction().await?;
    require_native_run_in(&mut tx, principal, chat, expected, run).await?;
    let (revision, project): (Option<i64>, Option<String>) = sqlx::query_as("select json_extract(request_json,'$.tool_policy_revision'), json_extract(request_json,'$.project_directory_id') from agent_runs where id=$1")
        .bind(run).fetch_one(&mut **tx.transaction_mut()).await?;
    let policy = super::tool_policy_settings::load(&mut tx, principal).await?;
    anyhow::ensure!(
        policy.revision == revision.unwrap_or(0),
        "Tool permissions changed before memory write."
    );
    crate::policy::settings::intersect(
        &policy.policy,
        "memory",
        &crate::policy::settings::MeasuredEffect {
            project: project.as_deref(),
            path: None,
            program: None,
            host: None,
            path_confined: false,
            program_confined: false,
            network_confined: false,
        },
    )?;
    let saved = persist_scoped_in(
        &mut tx,
        principal,
        chat,
        memory,
        mutation,
        hash,
        Some(expected),
    )
    .await?;
    anyhow::ensure!(
        !lifecycle.is_stopping(),
        "Accepted memory runtime stopped before commit."
    );
    super::runs::original_authority::require_current_run_in(&mut tx, run).await?;
    tx.commit().await?;
    Ok(saved)
}

/// Profile provenance may finish gathering AFTER writer contention. It cannot
/// persist with an old preflight Principal or today's replacement policy.
pub(crate) async fn record_profile_for_run(
    database: &Database,
    principal: &str,
    captured: &kanto_contracts::conversations::sessions::StoredMessage,
    expected: &MemorySettingsSnapshot,
    run: &str,
    lifecycle: &std::sync::Arc<crate::resources::RuntimeLifecycle>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !lifecycle.is_stopping()
            && captured.role == "runtime_injection"
            && captured.provider_payload_json.is_none(),
        "Original memory capture owner is unavailable."
    );
    let mut tx = database.write_transaction().await?;
    require_native_run_in(&mut tx, principal, captured.chat_id, expected, run).await?;
    super::conversations::save_message_in(&mut tx, captured).await?;
    anyhow::ensure!(
        !lifecycle.is_stopping(),
        "Original memory runtime stopped before provenance commit."
    );
    require_native_run_in(&mut tx, principal, captured.chat_id, expected, run).await?;
    tx.commit().await
}
async fn require_native_run_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    chat: i64,
    expected: &MemorySettingsSnapshot,
    run: &str,
) -> anyhow::Result<()> {
    super::runs::original_authority::require_current_run_in(tx, run).await?;
    let policy: Option<String> = sqlx::query_scalar("select json_extract(r.request_json,'$.memory_settings') from agent_runs r join agent_runs root on root.id=coalesce(r.root_run_id,r.id) where r.id=$1 and (r.chat_id=$2 or json_extract(r.request_json,'$.memory_chat')=$2) and r.lifecycle_status=$3 and (root.lifecycle_status=$3 or (r.id<>root.id and root.lifecycle_status='completed')) and r.cancel_requested_at is null and root.cancel_requested_at is null and json_extract(r.request_json,'$.execution_principal')=$4")
        .bind(run).bind(chat).bind(kanto_contracts::runs::RunLifecycleState::Running.as_str()).bind(principal)
        .fetch_optional(&mut **tx.transaction_mut()).await?.flatten();
    let policy: MemorySettingsSnapshot =
        serde_json::from_str(policy.as_deref().ok_or_else(|| {
            anyhow::anyhow!("Original running memory policy is missing or cancelled.")
        })?)?;
    anyhow::ensure!(
        policy == *expected && policy.settings.mode.enabled(),
        "Original memory policy is disabled or changed."
    );
    authorize(tx, principal, Some(chat)).await?;
    require_captured_settings(tx, expected).await
}

pub(crate) async fn initialization(
    database: &Database,
    principal: &str,
    operation: &str,
) -> anyhow::Result<kanto_contracts::memory::EmbeddingInitialization> {
    let mut tx = database.transaction().await?;
    authorize(&mut tx, principal, None).await?;
    let row: (String, String) = sqlx::query_as("select descriptor_id,state from memory_embedding_initializations where operation_id=$1 and principal_id=$2").bind(operation).bind(principal).fetch_one(&mut **tx.transaction_mut()).await?;
    tx.commit().await?;
    Ok(kanto_contracts::memory::EmbeddingInitialization {
        operation_id: operation.into(),
        descriptor_id: row.0,
        state: kanto_contracts::memory::EmbeddingInitializationState::from_stored(&row.1)
            .ok_or_else(|| anyhow::anyhow!("Unknown embedding initialization state."))?,
    })
}
#[derive(Debug)]
pub struct EmbeddingRevisionConflict;
impl std::fmt::Display for EmbeddingRevisionConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Save and observe the selected embedding revision before initialization.")
    }
}
impl std::error::Error for EmbeddingRevisionConflict {}

pub(crate) async fn claim_initialization(
    database: &Database,
    principal: &str,
    operation: &str,
    revision: i64,
    descriptor: &str,
) -> anyhow::Result<bool> {
    anyhow::ensure!(
        !operation.is_empty() && operation.len() <= 200,
        "Invalid embedding operation identity."
    );
    let mut tx = database.write_transaction().await?;
    authorize(&mut tx, principal, None).await?;
    let conn = tx.transaction_mut();
    let old: Option<(String, String, i64)> = sqlx::query_as("select principal_id,descriptor_id,settings_revision from memory_embedding_initializations where operation_id=$1").bind(operation).fetch_optional(&mut **conn).await?;
    if let Some(old) = old {
        anyhow::ensure!(
            old == (principal.into(), descriptor.into(), revision),
            "Embedding operation identity was already used for different intent."
        );
        tx.commit().await?;
        return Ok(false);
    }
    let selected: bool = sqlx::query_scalar("select exists(select 1 from memory_settings where id=1 and revision=$1 and embedding_descriptor=$2)").bind(revision).bind(descriptor).fetch_one(&mut **conn).await?;
    if !selected {
        return Err(EmbeddingRevisionConflict.into());
    }
    sqlx::query("insert into memory_embedding_initializations(operation_id,principal_id,descriptor_id,settings_revision,state) values($1,$2,$3,$4,'accepted')").bind(operation).bind(principal).bind(descriptor).bind(revision).execute(&mut **conn).await?;
    tx.commit().await?;
    Ok(true)
}
pub(crate) async fn start_initialization(
    database: &Database,
    principal: &str,
    operation: &str,
) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    authorize(&mut tx, principal, None).await?;
    let changed = sqlx::query("update memory_embedding_initializations set state='running' where operation_id=$1 and principal_id=$2 and state='accepted' and exists(select 1 from memory_settings s where s.id=1 and s.revision=memory_embedding_initializations.settings_revision and s.embedding_descriptor=memory_embedding_initializations.descriptor_id)").bind(operation).bind(principal).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    anyhow::ensure!(changed == 1, "Embedding settings changed before effect.");
    tx.commit().await?;
    Ok(())
}
/// Runs at startup, when nothing of the previous process is still running. An
/// initialization cut off by a restart failed: its downloads are idempotent GETs,
/// and a retry reuses an installed model if the install had finished. Outcomes an
/// earlier restart left `unknown` are settled the same way, or they would hold the
/// descriptor's single initialization slot forever.
pub(crate) async fn recover_initializations(database: &Database) -> anyhow::Result<u64> {
    Ok(sqlx::query("update memory_embedding_initializations set state='failed' where state in ('accepted','running','unknown')").execute(database.pool()).await?.rows_affected())
}
pub(crate) async fn settle_initialization(
    database: &Database,
    operation: &str,
    state: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        matches!(state, "completed" | "failed" | "unknown"),
        "Invalid initialization outcome."
    );
    sqlx::query("update memory_embedding_initializations set state=$2 where operation_id=$1 and state in ('accepted','running','unknown')").bind(operation).bind(state).execute(database.pool()).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
