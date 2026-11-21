//! One runtime owner for advanced-settings authorization, validation and CAS.
use crate::storage::db::{queries::configuration::model_settings as queries, Database};
use crate::{identity::caller::AuthenticatedCaller, providers::accounts::scoped};
use kanto_contracts::providers::model_settings::*;

#[derive(Debug)]
pub enum Failure {
    Conflict,
    Invalid(String),
    Unavailable,
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict => {
                f.write_str("Model settings or catalog changed. Reopen and review your edits.")
            }
            Self::Invalid(message) => f.write_str(message),
            Self::Unavailable => f.write_str("Model settings target is unavailable."),
        }
    }
}
impl std::error::Error for Failure {}

async fn authorized(
    database: &Database,
    principal: &str,
    target: &ModelSettingsTarget,
    admitted: bool,
    check_catalog: bool,
) -> anyhow::Result<(ModelSettingsCapabilities, crate::providers::Model, String)> {
    if target.provider_id.len() > 256
        || target.account_id.len() > 256
        || target.model_id.len() > 512
        || target.chat_id.is_some_and(|id| id <= 0)
    {
        return Err(Failure::Unavailable.into());
    }
    let (revision, observation) =
        scoped::account_observation(database, principal, &target.provider_id, &target.account_id)
            .await?;
    if check_catalog
        && (if admitted {
            observation.model_revision
        } else {
            revision
        }) != target.catalog_revision
    {
        return Err(Failure::Conflict.into());
    }
    if let Some(chat) = target.chat_id {
        if !queries::chat_authorized(database, principal, chat).await? {
            return Err(Failure::Unavailable.into());
        }
    }
    let model = observation
        .models
        .iter()
        .find(|m| m.id == target.model_id && m.is_selectable())
        .ok_or(Failure::Unavailable)?;
    // Limits differ per connection method, so the account's method decides them.
    let method = crate::storage::db::queries::providers::account(
        database,
        &target.provider_id,
        &target.account_id,
    )
    .await?
    .ok_or(Failure::Unavailable)?
    .method;
    Ok((
        crate::providers::model_settings::capabilities(&target.provider_id, &method, model),
        model.clone(),
        method,
    ))
}
fn catalog_target(target: &ModelSettingsTarget) -> AccountModelSettingsTarget {
    AccountModelSettingsTarget {
        provider_id: target.provider_id.clone(),
        account_id: target.account_id.clone(),
        catalog_revision: target.catalog_revision,
    }
}

fn joined_revision(model: i64, account: i64) -> anyhow::Result<i64> {
    // Both revisions only increase for this exact target. The sum changes on
    // every write to either half, without changing the existing editor CAS shape.
    model
        .checked_add(account)
        .ok_or_else(|| Failure::Conflict.into())
}

async fn snapshot(
    database: &Database,
    principal: &str,
    target: &ModelSettingsTarget,
    admitted: bool,
) -> anyhow::Result<((i64, queries::Document), (i64, ModelSettings))> {
    let mut tx = database.transaction().await?;
    if !queries::catalog_is_current(&mut tx, principal, &catalog_target(target), admitted).await? {
        return Err(Failure::Conflict.into());
    }
    let model = queries::load_in(&mut tx, principal, target).await?;
    let account =
        queries::account_in(&mut tx, principal, &target.provider_id, &target.account_id).await?;
    tx.commit().await?;
    Ok((model, account))
}

fn view(
    target: ModelSettingsTarget,
    revision: i64,
    caps: ModelSettingsCapabilities,
    doc: queries::Document,
    account: (i64, ModelSettings),
) -> ModelSettingsView {
    let effective = doc.effective_with(target.chat_id, &account.1);
    let inheritance = ModelSettingsInheritance {
        account_revision: account.0,
        effective_model_default: doc.effective_model(&account.1),
        account_defaults: account.1,
        model_has_override: doc.has_override(),
    };
    ModelSettingsView {
        chat_override: target.chat_id.and_then(|id| doc.chats.get(&id).cloned()),
        model_default: doc.model_default,
        effective,
        target,
        revision,
        capabilities: caps,
        inheritance,
    }
}

pub async fn load(
    database: &Database,
    principal: &str,
    target: ModelSettingsTarget,
) -> anyhow::Result<ModelSettingsView> {
    let (caps, _, _) = authorized(database, principal, &target, false, true).await?;
    let ((revision, doc), account) = snapshot(database, principal, &target, false).await?;
    Ok(view(
        target,
        joined_revision(revision, account.0)?,
        caps,
        doc,
        account,
    ))
}

pub async fn save(
    database: &Database,
    principal: &str,
    request: SaveModelSettings,
) -> anyhow::Result<ModelSettingsView> {
    let (caps, _, _) = authorized(database, principal, &request.target, false, true).await?;
    if let Some(value) = &request.settings {
        caps.validate(value).map_err(Failure::Invalid)?;
    }
    let ((revision, mut doc), account) =
        snapshot(database, principal, &request.target, false).await?;
    let joined = joined_revision(revision, account.0)?;
    if joined != request.expected_revision || joined == i64::MAX {
        return Err(Failure::Conflict.into());
    }
    match request.scope {
        SettingsScope::ModelDefault => {
            doc.inherit_empty = request.settings.is_none();
            doc.model_default = request.settings.unwrap_or_default();
        }
        SettingsScope::Chat => {
            let chat = request.target.chat_id.ok_or_else(|| {
                Failure::Invalid(
                    "Save model defaults before the first submission; no chat exists yet.".into(),
                )
            })?;
            match request.settings {
                Some(value) => {
                    doc.chats.insert(chat, value);
                }
                None => {
                    doc.chats.remove(&chat);
                }
            }
        }
    }
    let changed = match request.scope {
        SettingsScope::ModelDefault => doc.effective_model(&account.1),
        SettingsScope::Chat => doc.effective_with(request.target.chat_id, &account.1),
    };
    caps.validate(&changed).map_err(Failure::Invalid)?;
    if !queries::save_against_account(
        database,
        principal,
        &request.target,
        revision,
        account.0,
        &doc,
    )
    .await?
    {
        return Err(Failure::Conflict.into());
    }
    Ok(view(request.target, joined + 1, caps, doc, account))
}

fn check_account_target(target: &AccountModelSettingsTarget) -> anyhow::Result<()> {
    if target.provider_id.is_empty()
        || target.provider_id.len() > 256
        || target.account_id.is_empty()
        || target.account_id.len() > 256
        || target.catalog_revision < 0
    {
        return Err(Failure::Unavailable.into());
    }
    Ok(())
}

pub async fn load_account(
    caller: &AuthenticatedCaller,
    target: AccountModelSettingsTarget,
) -> anyhow::Result<AccountModelSettingsView> {
    check_account_target(&target)?;
    let principal = caller.principal().user_id();
    let database = &caller.resources().store.database;
    let mut tx = database.transaction().await?;
    caller.verify_in_transaction(&mut tx).await?;
    if !queries::catalog_is_current(&mut tx, principal, &target, false).await? {
        return Err(Failure::Conflict.into());
    }
    let (revision, settings) =
        queries::account_in(&mut tx, principal, &target.provider_id, &target.account_id).await?;
    tx.commit().await?;
    Ok(AccountModelSettingsView {
        target,
        revision,
        settings,
    })
}

pub async fn save_account(
    caller: &AuthenticatedCaller,
    request: SaveAccountModelSettings,
) -> anyhow::Result<AccountModelSettingsView> {
    let target = request.target;
    check_account_target(&target)?;
    if request.expected_revision < 0 || request.expected_revision == i64::MAX {
        return Err(Failure::Conflict.into());
    }
    // Bound and validate the document even if all current models override it.
    validate_account_document(&request.settings)?;
    caller.verify().await?;
    let principal = caller.principal().user_id();
    let database = &caller.resources().store.database;
    let (catalog, observation) =
        scoped::account_observation(database, principal, &target.provider_id, &target.account_id)
            .await?;
    if catalog != target.catalog_revision {
        return Err(Failure::Conflict.into());
    }
    let method = crate::storage::db::queries::providers::account(
        database,
        &target.provider_id,
        &target.account_id,
    )
    .await?
    .ok_or(Failure::Unavailable)?
    .method;
    let mut tx = database.write_transaction().await?;
    caller.verify_in_transaction(&mut tx).await?;
    if !queries::catalog_is_current(&mut tx, principal, &target, false).await? {
        return Err(Failure::Conflict.into());
    }
    let (revision, _) =
        queries::account_in(&mut tx, principal, &target.provider_id, &target.account_id).await?;
    if revision != request.expected_revision {
        return Err(Failure::Conflict.into());
    }
    for model in observation
        .models
        .iter()
        .filter(|model| model.is_selectable())
    {
        let model_target = ModelSettingsTarget {
            provider_id: target.provider_id.clone(),
            account_id: target.account_id.clone(),
            model_id: model.id.clone(),
            catalog_revision: catalog,
            chat_id: None,
        };
        let (_, model_doc) = queries::load_in(&mut tx, principal, &model_target).await?;
        let effective = model_doc.effective_model(&request.settings);
        if effective != model_doc.model_default {
            crate::providers::model_settings::capabilities(&target.provider_id, &method, model)
                .validate(&effective)
                .map_err(Failure::Invalid)?;
        }
    }
    if !queries::save_account_in(&mut tx, principal, &target, revision, &request.settings).await? {
        return Err(Failure::Conflict.into());
    }
    tx.commit().await?;
    Ok(AccountModelSettingsView {
        target,
        revision: revision + 1,
        settings: request.settings,
    })
}

fn validate_account_document(settings: &ModelSettings) -> anyhow::Result<()> {
    if serde_json::to_vec(settings)?.len() > 64 * 1024 {
        return Err(Failure::Invalid("Use fewer settings and try again.".into()).into());
    }
    // This is only a structural bound. The selected model's actual capabilities
    // still decide which of these values it can inherit.
    let numeric = Some(NumericControl {
        min: serde_json::Number::from_f64(-f64::MAX).unwrap(),
        max: serde_json::Number::from_f64(f64::MAX).unwrap(),
        default_hint: None,
    });
    ModelSettingsCapabilities {
        thinking_enabled: true,
        thinking_budget_tokens: Some(NumericControl {
            min: 0.into(),
            max: u64::MAX.into(),
            default_hint: None,
        }),
        max_output_tokens: Some(u64::MAX),
        temperature: numeric.clone(),
        top_p: numeric.clone(),
        presence_penalty: numeric.clone(),
        frequency_penalty: numeric,
        stop_limit: Some(64),
        verbosity: vec![Verbosity::Low, Verbosity::Medium, Verbosity::High],
        text: true,
        json: true,
        json_schema: true,
    }
    .validate(settings)
    .map_err(|message| Failure::Invalid(message).into())
}

/// Admission takes one owned snapshot. Tasks/workers use their own model
/// defaults rather than the source conversation's overrides.
pub(crate) async fn freeze(
    database: &Database,
    principal: &str,
    target: ModelSettingsTarget,
    thinking: Option<crate::providers::ThinkingVariant>,
) -> anyhow::Result<(Option<i64>, ModelSettings)> {
    let (_, model, method) = authorized(database, principal, &target, true, true).await?;
    let ((revision, document), (account_revision, defaults)) =
        snapshot(database, principal, &target, true).await?;
    let effective = document.effective_with(target.chat_id, &defaults);
    crate::providers::model_settings::validate_selection(
        &target.provider_id,
        &method,
        &model,
        &effective,
        thinking,
    )?;
    Ok((
        Some(joined_revision(revision, account_revision)?),
        effective,
    ))
}

/// Each answer request reads only its durable admitted snapshot, never today's
/// settings. Legacy snapshots have no overrides. Compaction is a different purpose.
pub(crate) async fn frozen_for_run(database: &Database, id: &str) -> anyhow::Result<ModelSettings> {
    let (_, raw) = crate::storage::db::queries::runs::load_agent_run(database, id)
        .await?
        .ok_or(Failure::Unavailable)?;
    Ok(crate::runs::context::AdmittedRunRequest::decode_stored_snapshot(&raw)?.model_settings)
}
