//! Machine configuration policy: the validated, revision-checked CAS document
//! and its legacy assembly. The SQL row and schema stay in
//! `storage::db::queries::configuration`; this owner decides what is valid, who
//! may publish it and how legacy sources become one document.

pub(crate) mod import_profiles;
pub mod original;

use crate::identity::caller::AuthenticatedCaller;
use crate::identity::Principal;
use crate::resources::RuntimeResources;
use crate::storage::db::{queries, Database};
use anyhow::{ensure, Context};
use kanto_contracts::configuration::Configuration;
#[cfg(test)]
use kanto_contracts::configuration::{AppPreferences, StoredAgent};
#[cfg(test)]
use kanto_contracts::conversations::sessions::DefaultRuntimeSelection;

#[derive(Debug)]
pub enum Failure {
    Conflict,
    Invalid,
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Conflict => "configuration conflict",
            Self::Invalid => "invalid configuration",
        })
    }
}
impl std::error::Error for Failure {}

fn ensure_admin(principal: &Principal) -> anyhow::Result<()> {
    ensure!(
        principal.is_admin(),
        "Machine configuration requires an enabled administrator."
    );
    Ok(())
}

fn validate(value: &Configuration) -> anyhow::Result<()> {
    let mut ids = std::collections::BTreeSet::new();
    if value.revision < 1
        || value.revision == i64::MAX
        || value
            .machine_name
            .as_deref()
            .is_some_and(|name| !kanto_contracts::configuration::valid_machine_name(name))
        || value.agents.len() > 128
        || value.preferences.display_name.len() > 512
        || value.preferences.custom_instructions.len() > 256 * 1024
        || !value.preferences.context.valid()
        || !value.preferences.editor.valid()
        || !value.preferences.search.valid()
        || value
            .preferences
            .chat_budget
            .is_some_and(|limits| !limits.valid())
        || !kanto_contracts::configuration::valid_instruction_selection(
            &value.preferences.instruction_bundles,
        )
        || value.agents.iter().any(|a| {
            a.id.is_empty()
                || a.id.len() > 256
                || a.id.chars().any(char::is_control)
                || !ids.insert(&a.id)
                || a.name.trim().is_empty()
                || a.name.len() > 512
                || a.prompt.len() > 256 * 1024
                || a.tail.as_ref().is_some_and(|tail| !tail.valid())
                || a.tools.as_ref().is_some_and(|tools| {
                    tools.len() > 512
                        || tools
                            .iter()
                            .any(|name| crate::providers::validate_tool_name(name).is_err())
                })
                || a.description.len() > 8192
                || a.provider.len() > 256
                || a.model.len() > 512
                || !crate::avatars::valid_profile_icon(&a.icon)
                || a.default_thinking_variant.len() > 64
        })
        || value.default_runtime.as_ref().is_some_and(|v| {
            v.agent_id.len() > 256 || v.provider_id.len() > 256 || v.model_id.len() > 512
        })
        || serde_json::to_vec(value)?.len() > 1024 * 1024
    {
        return Err(Failure::Invalid.into());
    }
    // Unavailable model/agent pins are preserved: saving an unrelated field cannot
    // silently replace them. Their execution eligibility is checked at admission.
    Ok(())
}

/// Read the canonical document for a verified administrator.
pub async fn load(database: &Database, principal: &Principal) -> anyhow::Result<Configuration> {
    ensure_admin(principal)?;
    queries::configuration::load_configuration(database).await
}

/// Read the canonical document for internal callers that already established
/// transport identity (pairing/bootstrap before any user session exists). No
/// admin check applies; the value is machine-display metadata only.
pub async fn current(database: &Database) -> anyhow::Result<Configuration> {
    queries::configuration::load_configuration(database).await
}

/// Publish using the ORIGINAL session/device proof from this installation.
/// A Principal snapshot is sufficient for display, never for this write.
pub async fn save_verified(
    resources: &RuntimeResources,
    caller: &AuthenticatedCaller,
    mut value: Configuration,
) -> anyhow::Result<Configuration> {
    ensure!(
        caller.runtime_matches(resources),
        "Configuration caller belongs to another runtime or credential custody."
    );
    // Includes current authentication and the original captured epochs BEFORE
    // waiting. Admission belongs to the existing lifecycle, not another task owner.
    let _admission = caller
        .admit_for(
            &resources.store.database,
            caller.principal().user_id(),
            &resources.credentials,
        )
        .await?;
    let mut tx = resources.store.database.write_transaction().await?;
    // BEGIN IMMEDIATE may wait behind a revocation/configuration writer. Read
    // original authority only after owning that SAME writer; no read upgrade.
    stage_verified(&mut tx, caller, &mut value).await?;
    // A failed check drops/rolls back even an already staged CAS. No provider
    // request, credentials mutation or notifications occur in this transaction.
    caller.verify_in_transaction(&mut tx).await?;
    tx.commit().await?;
    Ok(value)
}

/// The ONE configuration publication path used by both original journaled
/// submissions and the retained authorized internal/test save entry. Caller
/// owns the existing writer and commits any participating journal atomically.
async fn stage_verified(
    tx: &mut crate::storage::db::Transaction<'_>,
    caller: &AuthenticatedCaller,
    value: &mut Configuration,
) -> anyhow::Result<()> {
    caller.verify_in_transaction(tx).await?;
    if value.machine_name.is_none() {
        value.machine_name = queries::configuration::load_configuration_in(tx)
            .await?
            .machine_name;
    }
    let (expected, payload) = prepare_payload(value)?;
    caller.verify_in_transaction(tx).await?;
    if queries::configuration::save_in(tx, value.revision, &payload, expected).await? != 1 {
        return Err(Failure::Conflict.into());
    }
    tx.publish(
        caller.principal().user_id(),
        kanto_contracts::events::AppEvent::DataChanged {
            domain: kanto_contracts::events::ChangeDomain::Configuration,
        },
    );
    Ok(())
}

fn prepare_payload(value: &mut Configuration) -> anyhow::Result<(i64, String)> {
    validate(value)?;
    value.machine_name = value.machine_name.take().map(|name| name.trim().to_owned());
    let expected = value.revision;
    value.revision += 1;
    let payload = serde_json::to_string(value)?;
    // The increment can add a byte; bound the actual persisted payload too.
    if payload.len() > 1024 * 1024 {
        return Err(Failure::Invalid.into());
    }
    Ok((expected, payload))
}

/// Crate-local low-level fixture setup only; absent from production, including
/// test-support builds. Public/internal runtime composition uses save_verified.
#[cfg(test)]
pub(crate) async fn save_unchecked(
    database: &Database,
    mut value: Configuration,
) -> anyhow::Result<Configuration> {
    let mut tx = database.write_transaction().await?;
    if value.machine_name.is_none() {
        value.machine_name = queries::configuration::load_configuration_in(&mut tx)
            .await?
            .machine_name;
    }
    let (expected, payload) = prepare_payload(&mut value)?;
    if queries::configuration::save_in(&mut tx, value.revision, &payload, expected).await? != 1 {
        return Err(Failure::Conflict.into());
    }
    tx.commit().await?;
    Ok(value)
}

/// Create the CAS table and seed it from legacy normalized tables once.
/// Already saved agents keep their settings; add only the missing built-in reviewer.
pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    queries::configuration::create_table(database).await?;
    if queries::configuration::exists(database).await? {
        let mut tx = database.write_transaction().await?;
        let mut current = queries::configuration::load_configuration_in(&mut tx).await?;
        if !seed_reviewer(&mut current.agents) {
            // Finish before the next migration tries to write on another connection.
            return tx.rollback().await;
        }
        let expected = current.revision;
        current.revision = expected
            .checked_add(1)
            .context("Configuration revision exhausted")?;
        let payload = serde_json::to_string(&current)?;
        ensure!(
            payload.len() <= 1024 * 1024,
            "Existing configuration exceeds 1 MiB; no data was removed."
        );
        ensure!(
            queries::configuration::save_in(&mut tx, current.revision, &payload, expected).await?
                == 1,
            "Configuration changed during startup"
        );
        return tx.commit().await;
    }
    let mut value = Configuration {
        revision: 1,
        machine_name: Some(crate::configuration::default_machine_name()),
        preferences: queries::configuration::load_app_preferences(database).await?,
        agents: queries::registry::list_agents(database).await?,
        default_runtime: queries::conversations::legacy_load_default_runtime(database).await?,
    };
    seed_reviewer(&mut value.agents);
    // Migration preserves even historically unavailable values. New writes validate.
    let payload = serde_json::to_string(&value)?;
    ensure!(
        payload.len() <= 1024 * 1024,
        "Existing configuration exceeds 1 MiB; migration requires review, no data was removed."
    );
    queries::configuration::insert_if_absent(database, &payload).await
}

#[cfg(test)]
#[test]
fn reviewer_seed_only_adds_the_missing_agent() {
    let mut agents = Vec::new();
    assert!(seed_reviewer(&mut agents));
    assert!(!agents[0].is_main_agent && !agents[0].is_subagent && agents[0].model.is_empty());
    agents[0].model = "my-model".into();
    assert!(!seed_reviewer(&mut agents));
    assert_eq!(agents[0].model, "my-model");
}

fn seed_reviewer(agents: &mut Vec<kanto_contracts::configuration::StoredAgent>) -> bool {
    if agents
        .iter()
        .any(|agent| agent.id == kanto_contracts::configuration::REVIEWER_AGENT_ID)
    {
        return false;
    }
    agents.push(queries::registry::reviewer_agent());
    true
}

/// Crate-local fixture setup; not a production/bootstrap authority shortcut.
#[cfg(test)]
pub(crate) async fn save_agent(database: &Database, agent: &StoredAgent) -> anyhow::Result<()> {
    let mut value = queries::configuration::load_configuration(database).await?;
    if let Some(current) = value.agents.iter_mut().find(|a| a.id == agent.id) {
        *current = agent.clone();
    } else {
        value.agents.push(agent.clone());
    }
    save_unchecked(database, value).await?;
    Ok(())
}

/// Crate-local fixture setup; production saves require the original caller.
#[cfg(test)]
pub(crate) async fn save_app_preferences(
    database: &Database,
    preferences: &AppPreferences,
) -> anyhow::Result<()> {
    let mut value = queries::configuration::load_configuration(database).await?;
    value.preferences = AppPreferences {
        display_name: preferences.display_name.trim().to_owned(),
        custom_instructions: preferences.custom_instructions.clone(),
        ..preferences.clone()
    };
    save_unchecked(database, value).await?;
    Ok(())
}

/// Crate-local fixture setup; production saves require the original caller.
#[cfg(test)]
pub(crate) async fn save_default_runtime(
    database: &Database,
    selection: &DefaultRuntimeSelection,
) -> anyhow::Result<()> {
    let mut value = queries::configuration::load_configuration(database).await?;
    value.default_runtime = Some(selection.clone());
    save_unchecked(database, value).await?;
    Ok(())
}

pub async fn migrate_skill_preferences(database: &Database) -> anyhow::Result<()> {
    queries::configuration::migrate_skill_preferences(database).await
}

#[cfg(test)]
mod tests;
