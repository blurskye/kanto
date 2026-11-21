use super::{validation, HookInstallation};
use crate::{
    identity::Principal,
    storage::db::{queries::hooks as q, Database, Transaction},
};
use anyhow::{ensure, Result};
use kanto_contracts::hooks::*;
use sha2::{Digest, Sha256};

pub(crate) async fn authority(
    tx: &mut Transaction<'_>,
    principal: &Principal,
    draft: &HookDraft,
) -> Result<()> {
    ensure!(
        principal.is_admin() && q::scope_authorized(tx, principal.user_id(), &draft.scope).await?,
        "Hook scope is no longer authorized."
    );
    let directory = match &draft.action {
        HookAction::Command { command }
        | HookAction::ManagedFormatter { command }
        | HookAction::Check {
            check: HookCheck::Command { command },
        } => Some(&command.directory_id),
        HookAction::Check {
            check: HookCheck::FileExists { directory_id, .. },
        } => Some(directory_id),
        _ => None,
    };
    if let Some(directory) = directory {
        ensure!(
            q::scope_authorized(
                tx,
                principal.user_id(),
                &HookScope::Project {
                    directory_id: directory.clone()
                }
            )
            .await?,
            "Hook action project is no longer authorized."
        );
    }
    if let HookAction::ConnectorNotification { bot_id, .. } = &draft.action {
        ensure!(
            q::scope_authorized(
                tx,
                principal.user_id(),
                &HookScope::Bot {
                    bot_id: bot_id.clone()
                }
            )
            .await?,
            "Notification Bot is no longer authorized."
        );
    }
    Ok(())
}
fn revision(value: i64) -> Result<()> {
    ensure!(
        (0..i64::MAX - 1).contains(&value),
        "Invalid expected hook revision."
    );
    Ok(())
}
fn hash<T: serde::Serialize>(value: &T) -> Result<String> {
    Ok(data_encoding::HEXLOWER.encode(&Sha256::digest(serde_json::to_vec(value)?)))
}
async fn admin(database: &Database, principal: &Principal) -> Result<()> {
    ensure!(
        principal.is_admin() && q::authorized(database, principal.user_id()).await?,
        "Hooks require current administrator authority."
    );
    Ok(())
}
pub async fn list(database: &Database, principal: &Principal) -> Result<Vec<HookDefinition>> {
    admin(database, principal).await?;
    let definitions = q::list(database, principal.user_id()).await?;
    // Keep definitions visible even after their project/Bot is unavailable; they
    // remain disabled/unusable, never rebound to another identically named scope.
    Ok(definitions)
}
async fn save_in(
    tx: &mut Transaction<'_>,
    principal: &Principal,
    request: &HookSaveRequest,
) -> Result<HookDefinition> {
    validation::id(&request.id)?;
    validation::id(&request.mutation_id)?;
    revision(request.expected_revision)?;
    validation::validate(&request.draft)?;
    authority(tx, principal, &request.draft).await?;
    let fingerprint = hash(&("save", request))?;
    if let Some(result) =
        q::mutation(tx, principal.user_id(), &request.mutation_id, &fingerprint).await?
    {
        return result
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("Invalid mutation result."));
    }
    let existing = q::load(tx, principal.user_id(), &request.id).await?;
    ensure!(
        existing.as_ref().map_or(0, |v| v.definition.revision) == request.expected_revision,
        "Hook changed; retained edits were not saved."
    );
    if let Some(existing) = &existing {
        authority(tx, principal, &existing.definition.draft).await?;
    }
    let definition = HookDefinition {
        id: request.id.clone(),
        revision: request.expected_revision + 1,
        enabled: existing.is_some_and(|v| v.definition.enabled),
        draft: request.draft.clone(),
    };
    ensure!(
        q::save(
            tx,
            principal.user_id(),
            &definition,
            request.expected_revision
        )
        .await?,
        "Hook save conflict or hook limit reached; no changes saved."
    );
    q::record_mutation(
        tx,
        principal.user_id(),
        &request.mutation_id,
        &fingerprint,
        std::slice::from_ref(&definition),
    )
    .await?;
    Ok(definition)
}
pub async fn save(
    database: &Database,
    principal: &Principal,
    request: HookSaveRequest,
) -> Result<HookDefinition> {
    admin(database, principal).await?;
    let mut tx = database.write_transaction().await?;
    let result = save_in(&mut tx, principal, &request).await?;
    tx.commit().await?;
    Ok(result)
}
pub async fn import(
    database: &Database,
    principal: &Principal,
    request: HookImportRequest,
) -> Result<Vec<HookDefinition>> {
    admin(database, principal).await?;
    ensure!(
        !request.definitions.is_empty() && request.definitions.len() <= 32,
        "Import 1–32 reviewed hook definitions."
    );
    let mut ids = std::collections::HashSet::new();
    let mut mutations = std::collections::HashSet::new();
    ensure!(request.definitions.iter().all(|d| d.expected_revision == 0 && ids.insert(&d.id) && mutations.insert(&d.mutation_id)), "Import needs fresh unique definitions and mutation identities; no existing hook is overwritten.");
    let mut tx = database.write_transaction().await?;
    let mut definitions = Vec::new();
    for request in request.definitions {
        definitions.push(save_in(&mut tx, principal, &request).await?);
    }
    tx.commit().await?;
    Ok(definitions)
}
pub async fn enable(
    database: &Database,
    principal: &Principal,
    request: HookEnableRequest,
    installation: &HookInstallation,
) -> Result<HookDefinition> {
    admin(database, principal).await?;
    validation::id(&request.id)?;
    validation::id(&request.mutation_id)?;
    revision(request.expected_revision)?;
    let mut tx = database.write_transaction().await?;
    let fingerprint = hash(&("enable", &request))?;
    if let Some(result) = q::mutation(
        &mut tx,
        principal.user_id(),
        &request.mutation_id,
        &fingerprint,
    )
    .await?
    {
        return result
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("Invalid mutation result."));
    }
    let mut stored = q::load(&mut tx, principal.user_id(), &request.id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Hook unavailable."))?;
    ensure!(
        stored.definition.revision == request.expected_revision,
        "Hook changed; enable state was not saved."
    );
    // A lost scope may still be disabled; it cannot be enabled under lost grants.
    if request.enabled {
        authority(&mut tx, principal, &stored.definition.draft).await?;
        validation::validate(&stored.definition.draft)?;
        let support = validation::support(&stored.definition.draft, installation);
        ensure!(support.available, "{}", support.reason);
    }
    ensure!(
        q::enable(
            &mut tx,
            principal.user_id(),
            &request.id,
            request.expected_revision,
            request.enabled
        )
        .await?,
        "Hook changed; enable state was not saved."
    );
    stored.definition.revision += 1;
    stored.definition.enabled = request.enabled;
    q::record_mutation(
        &mut tx,
        principal.user_id(),
        &request.mutation_id,
        &fingerprint,
        std::slice::from_ref(&stored.definition),
    )
    .await?;
    tx.commit().await?;
    Ok(stored.definition)
}
pub async fn delete(
    database: &Database,
    principal: &Principal,
    request: HookDeleteRequest,
) -> Result<()> {
    admin(database, principal).await?;
    validation::id(&request.id)?;
    validation::id(&request.mutation_id)?;
    revision(request.expected_revision)?;
    ensure!(
        request.confirmed,
        "Confirm removal on this machine; existing invocation history is retained."
    );
    let mut tx = database.write_transaction().await?;
    let fingerprint = hash(&("delete", &request))?;
    if q::mutation(
        &mut tx,
        principal.user_id(),
        &request.mutation_id,
        &fingerprint,
    )
    .await?
    .is_some()
    {
        return Ok(());
    }
    ensure!(
        q::retire(
            &mut tx,
            principal.user_id(),
            &request.id,
            request.expected_revision
        )
        .await?,
        "Hook changed or unavailable; removal was not applied."
    );
    q::record_mutation(
        &mut tx,
        principal.user_id(),
        &request.mutation_id,
        &fingerprint,
        &[],
    )
    .await?;
    tx.commit().await
}
pub async fn duplicate(
    database: &Database,
    principal: &Principal,
    request: HookDuplicateRequest,
) -> Result<HookDefinition> {
    admin(database, principal).await?;
    validation::id(&request.source_id)?;
    validation::id(&request.new_id)?;
    validation::id(&request.mutation_id)?;
    let mut tx = database.write_transaction().await?;
    let fingerprint = hash(&("duplicate", &request))?;
    if let Some(result) = q::mutation(
        &mut tx,
        principal.user_id(),
        &request.mutation_id,
        &fingerprint,
    )
    .await?
    {
        return result
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("Invalid mutation result."));
    }
    let stored = q::load(&mut tx, principal.user_id(), &request.source_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Hook unavailable."))?;
    ensure!(
        stored.definition.revision == request.expected_revision,
        "Source hook changed; duplication was not applied."
    );
    let mut draft = stored.definition.draft;
    match &mut draft.action {
        HookAction::Command { command }
        | HookAction::ManagedFormatter { command }
        | HookAction::Check {
            check: HookCheck::Command { command },
        } => command.secrets.clear(),
        _ => {}
    }
    authority(&mut tx, principal, &draft).await?;
    let definition = HookDefinition {
        id: request.new_id,
        revision: 1,
        enabled: false,
        draft,
    };
    ensure!(
        q::save(&mut tx, principal.user_id(), &definition, 0).await?,
        "Duplicate identity already exists or hook limit reached."
    );
    q::record_mutation(
        &mut tx,
        principal.user_id(),
        &request.mutation_id,
        &fingerprint,
        std::slice::from_ref(&definition),
    )
    .await?;
    tx.commit().await?;
    Ok(definition)
}
pub async fn activity(
    database: &Database,
    principal: &Principal,
    request: HookActivityRequest,
) -> Result<HookActivityPage> {
    admin(database, principal).await?;
    ensure!(
        (1..=100).contains(&request.limit) && request.before_sequence.is_none_or(|n| n > 0),
        "Invalid hook activity page."
    );
    if let Some(id) = &request.hook_id {
        validation::id(id)?;
    }
    q::activity(database, principal.user_id(), &request).await
}
pub async fn preview_test(
    database: &Database,
    principal: &Principal,
    id: String,
    expected_revision: i64,
    installation: &HookInstallation,
) -> Result<HookTestPreview> {
    admin(database, principal).await?;
    validation::id(&id)?;
    let mut tx = database.transaction().await?;
    let stored = q::load(&mut tx, principal.user_id(), &id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Hook unavailable."))?;
    ensure!(
        stored.definition.revision == expected_revision,
        "Hook changed; inspect the latest test preview."
    );
    authority(&mut tx, principal, &stored.definition.draft).await?;
    let mut support = validation::support(&stored.definition.draft, installation);
    if matches!(
        stored.definition.draft.action,
        HookAction::ManagedFormatter { .. }
            | HookAction::ConnectorNotification { .. }
            | HookAction::Check {
                check: HookCheck::FileRevisionUnchanged
            }
    ) {
        if support.available {
            support = HookSupport {
                available: false,
                reason: "This hook can't be tested from Settings.".into(),
            };
        }
    }
    Ok(HookTestPreview { definition: stored.definition, support, consequence: "Test is an explicit authorized action, not a safety guarantee. Commands may change files or use network; notifications send externally. No inference, new grant or automatic retry. File-event tests require captured targets and are unavailable from this generic Settings test.".into() })
}
