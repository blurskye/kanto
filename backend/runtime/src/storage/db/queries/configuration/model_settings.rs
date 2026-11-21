//! Principal/account/model-scoped settings documents. Revision CAS serializes
//! default and chat edits; run snapshots never refer back to mutable rows.
use crate::storage::db::{Database, Transaction};
use kanto_contracts::events::{AppEvent, ChangeDomain};
use kanto_contracts::providers::model_settings::{
    AccountModelSettingsTarget, ModelSettings, ModelSettingsTarget,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Document {
    pub model_default: ModelSettings,
    pub chats: BTreeMap<i64, ModelSettings>,
    // A retained JSON document with an empty model_default is an explicit reset.
    #[serde(default)]
    pub inherit_empty: bool,
}
impl Default for Document {
    fn default() -> Self {
        Self {
            model_default: ModelSettings::default(),
            chats: BTreeMap::new(),
            inherit_empty: true,
        }
    }
}
impl Document {
    pub fn has_override(&self) -> bool {
        !self.inherit_empty || self.model_default != ModelSettings::default()
    }

    pub fn effective_model(&self, defaults: &ModelSettings) -> ModelSettings {
        if self.model_default == ModelSettings::default() && !self.inherit_empty {
            return ModelSettings::default();
        }
        self.model_default.with_inheritance(defaults)
    }

    pub fn effective_with(&self, chat: Option<i64>, defaults: &ModelSettings) -> ModelSettings {
        chat.and_then(|id| self.chats.get(&id))
            .cloned()
            .unwrap_or_else(|| self.effective_model(defaults))
    }

    #[cfg(test)]
    fn effective(&self, chat: Option<i64>) -> ModelSettings {
        self.effective_with(chat, &ModelSettings::default())
    }
}

pub(crate) async fn chat_authorized(
    database: &Database,
    principal: &str,
    chat: i64,
) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar("select exists(select 1 from chats c left join project_owners p on p.project_id=c.project_id where c.id=$1 and (p.principal_id is null or p.principal_id=$2))")
        .bind(chat).bind(principal).fetch_one(database.pool()).await?)
}

pub(crate) async fn load(
    database: &Database,
    principal: &str,
    target: &ModelSettingsTarget,
) -> anyhow::Result<(i64, Document)> {
    let mut tx = database.transaction().await?;
    let row = load_in(&mut tx, principal, target).await?;
    tx.commit().await?;
    Ok(row)
}

pub(crate) async fn load_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    target: &ModelSettingsTarget,
) -> anyhow::Result<(i64, Document)> {
    let row: Option<(i64, String)> = sqlx::query_as("select revision,payload from model_settings where principal_id=$1 and provider_id=$2 and account_id=$3 and model_id=$4")
        .bind(principal).bind(&target.provider_id).bind(&target.account_id).bind(&target.model_id)
        .fetch_optional(&mut **tx.transaction_mut()).await?;
    match row {
        Some((revision, payload)) => {
            anyhow::ensure!(
                payload.len() <= 1024 * 1024,
                "Model settings exceed storage bounds."
            );
            Ok((revision, serde_json::from_str(&payload)?))
        }
        None => Ok((0, Document::default())),
    }
}

pub(crate) async fn account_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    provider: &str,
    account: &str,
) -> anyhow::Result<(i64, ModelSettings)> {
    let row: Option<(i64, String)> = sqlx::query_as(
        "select revision,payload from provider_model_defaults where principal_id=$1 and provider_id=$2 and account_id=$3",
    ).bind(principal).bind(provider).bind(account).fetch_optional(&mut **tx.transaction_mut()).await?;
    match row {
        Some((revision, payload)) => {
            anyhow::ensure!(
                payload.len() <= 64 * 1024,
                "Account settings exceed storage bounds."
            );
            Ok((revision, serde_json::from_str(&payload)?))
        }
        None => Ok((0, ModelSettings::default())),
    }
}

pub(crate) async fn catalog_is_current(
    tx: &mut Transaction<'_>,
    principal: &str,
    target: &AccountModelSettingsTarget,
    admitted: bool,
) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        "select exists(select 1 from provider_accounts a
          join provider_account_scopes o on o.account_id=a.id and o.principal_id=$1 and o.valid=true
          join users u on u.id=o.principal_id and u.enabled=true and u.role='admin'
          where a.provider_id=$2 and a.id=$3 and a.enabled=true and
            (case when $4 then o.model_revision else o.revision end)=$5)",
    )
    .bind(principal)
    .bind(&target.provider_id)
    .bind(&target.account_id)
    .bind(admitted)
    .bind(target.catalog_revision)
    .fetch_one(&mut **tx.transaction_mut())
    .await?)
}

pub(crate) async fn save_account_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    target: &AccountModelSettingsTarget,
    expected: i64,
    settings: &ModelSettings,
) -> anyhow::Result<bool> {
    let payload = serde_json::to_string(settings)?;
    anyhow::ensure!(
        payload.len() <= 64 * 1024,
        "Account settings exceed storage bounds."
    );
    let changed = sqlx::query(
        "insert into provider_model_defaults(principal_id,provider_id,account_id,revision,payload)
         select $1,$2,$3,$4,$5 where $6=0 or exists(select 1 from provider_model_defaults
             where principal_id=$1 and provider_id=$2 and account_id=$3 and revision=$6)
         on conflict(principal_id,provider_id,account_id) do update set revision=excluded.revision,payload=excluded.payload
         where provider_model_defaults.revision=$6",
    ).bind(principal).bind(&target.provider_id).bind(&target.account_id)
        .bind(expected.checked_add(1).ok_or_else(|| anyhow::anyhow!("Revision exhausted."))?).bind(payload).bind(expected)
        .execute(&mut **tx.transaction_mut()).await?.rows_affected() == 1;
    if changed {
        tx.publish(
            principal,
            AppEvent::DataChanged {
                domain: ChangeDomain::All,
            },
        );
    }
    Ok(changed)
}

#[cfg(test)]
pub(crate) async fn save(
    database: &Database,
    principal: &str,
    target: &ModelSettingsTarget,
    expected: i64,
    document: &Document,
) -> anyhow::Result<bool> {
    save_against_account(database, principal, target, expected, 0, document).await
}

pub(crate) async fn save_against_account(
    database: &Database,
    principal: &str,
    target: &ModelSettingsTarget,
    expected: i64,
    account_revision: i64,
    document: &Document,
) -> anyhow::Result<bool> {
    let payload = serde_json::to_string(document)?;
    anyhow::ensure!(
        expected >= 0
            && expected < i64::MAX
            && payload.len() <= 1024 * 1024
            && document.chats.len() <= 1024,
        "Model settings exceed storage bounds."
    );
    // Current enabled admin, owned/enabled account, catalog revision and chat
    // project authority are rechecked in the conditional effect itself.
    let mut tx = database.write_transaction().await?;
    let changed = sqlx::query("insert into model_settings(principal_id,provider_id,account_id,model_id,revision,payload) select $1,$2,$3,$4,$5,$6 where exists(select 1 from users where id=$1 and enabled=true and role='admin') and exists(select 1 from provider_accounts a join provider_account_scopes o on o.account_id=a.id where a.id=$3 and a.provider_id=$2 and a.enabled=true and o.principal_id=$1 and o.valid=true and o.revision=$8) and ($9 is null or exists(select 1 from chats c left join project_owners p on p.project_id=c.project_id where c.id=$9 and (p.principal_id is null or p.principal_id=$1))) and coalesce((select revision from provider_model_defaults where principal_id=$1 and provider_id=$2 and account_id=$3),0)=$10 and ($7=0 or exists(select 1 from model_settings where principal_id=$1 and provider_id=$2 and account_id=$3 and model_id=$4 and revision=$7)) on conflict(principal_id,provider_id,account_id,model_id) do update set revision=excluded.revision,payload=excluded.payload where model_settings.revision=$7")
        .bind(principal).bind(&target.provider_id).bind(&target.account_id).bind(&target.model_id)
        .bind(expected + 1).bind(payload).bind(expected).bind(target.catalog_revision).bind(target.chat_id).bind(account_revision)
        .execute(&mut **tx.transaction_mut()).await?.rows_affected();
    if changed == 1 {
        tx.publish(
            principal,
            kanto_contracts::events::AppEvent::DataChanged {
                domain: ChangeDomain::All,
            },
        );
    }
    tx.commit().await?;
    Ok(changed == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_empty_beats_defaults_null_removes_and_snapshot_is_owned() {
        let mut document = Document {
            model_default: ModelSettings {
                max_output_tokens: Some(20),
                ..Default::default()
            },
            chats: BTreeMap::new(),
            inherit_empty: false,
        };
        let frozen = document.effective(Some(7));
        document.chats.insert(7, ModelSettings::default());
        assert_eq!(document.effective(Some(7)), ModelSettings::default());
        document.model_default.max_output_tokens = Some(30);
        document.chats.remove(&7);
        assert_eq!(document.effective(Some(7)).max_output_tokens, Some(30));
        assert_eq!(frozen.max_output_tokens, Some(20));
        let reloaded: Document =
            serde_json::from_str(&serde_json::to_string(&document).unwrap()).unwrap();
        assert_eq!(reloaded.effective(Some(7)), document.effective(Some(7)));
    }
    #[test]
    fn retained_empty_is_a_reset_but_new_chat_only_documents_inherit() {
        let retained: Document =
            serde_json::from_str(r#"{"model_default":{},"chats":{"7":{}}}"#).unwrap();
        let defaults = ModelSettings {
            temperature: Some(1.into()),
            ..Default::default()
        };
        assert!(retained.has_override());
        assert_eq!(
            retained.effective_with(None, &defaults),
            ModelSettings::default()
        );
        assert_eq!(
            retained.effective_with(Some(7), &defaults),
            ModelSettings::default()
        );
        let new = Document::default();
        assert!(!new.has_override());
        assert_eq!(new.effective_with(None, &defaults), defaults);
    }

    #[tokio::test]
    async fn account_values_reach_new_models_but_own_values_win_per_field() {
        let (database, mut target) = fixture().await;
        let account = AccountModelSettingsTarget {
            provider_id: target.provider_id.clone(),
            account_id: target.account_id.clone(),
            catalog_revision: target.catalog_revision,
        };
        let defaults = ModelSettings {
            temperature: Some(1.into()),
            max_output_tokens: Some(100),
            ..Default::default()
        };
        let mut tx = database.write_transaction().await.unwrap();
        assert!(save_account_in(&mut tx, "owner", &account, 0, &defaults)
            .await
            .unwrap());
        assert!(
            !save_account_in(&mut tx, "owner", &account, 0, &ModelSettings::default())
                .await
                .unwrap()
        );
        tx.commit().await.unwrap();
        let own = Document {
            model_default: ModelSettings {
                temperature: Some(0.into()),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(
            save_against_account(&database, "owner", &target, 0, 1, &own)
                .await
                .unwrap()
        );
        let mut tx = database.transaction().await.unwrap();
        let (revision, values) =
            account_in(&mut tx, "owner", &target.provider_id, &target.account_id)
                .await
                .unwrap();
        assert_eq!(revision, 1);
        let (_, own) = load_in(&mut tx, "owner", &target).await.unwrap();
        assert_eq!(own.effective_model(&values).temperature, Some(0.into()));
        assert_eq!(own.effective_model(&values).max_output_tokens, Some(100));
        target.model_id = "discovered-later".into();
        let (_, new) = load_in(&mut tx, "owner", &target).await.unwrap();
        assert_eq!(new.effective_model(&values), defaults);
        assert_eq!(
            account_in(&mut tx, "owner", &target.provider_id, "other-account")
                .await
                .unwrap()
                .0,
            0
        );
    }

    async fn fixture() -> (Database, ModelSettingsTarget) {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        for sql in [
            "create table canonical_schema_migrations(version integer primary key,name text,applied_at integer)",
            "create table users(id text primary key,enabled boolean,role text)",
            "create table provider_accounts(id text primary key,provider_id text,enabled boolean,label text,method text not null default '',region text not null default '')",
            "create table provider_credentials(account_id text primary key,protected_blob text not null default 'fixture-secret')",
            "create table provider_account_scopes(account_id text primary key,principal_id text,valid boolean,revision integer,model_revision integer,observation text)",
            "create table chats(id integer primary key,project_id integer)",
            "create table project_owners(project_id integer primary key,principal_id text)",
            "insert into users values('owner',true,'admin')",
            "insert into provider_accounts(id,provider_id,enabled,label) values('account','openai',true,'Fixture')",
            "insert into provider_account_scopes values('account','owner',true,7,3,null)",
            "insert into chats values(1,null)",
        ] { sqlx::query(sql).execute(database.pool()).await.unwrap(); }
        crate::storage::db::migrations::model_settings::migrate(&database)
            .await
            .unwrap();
        (
            database,
            ModelSettingsTarget {
                provider_id: "openai".into(),
                account_id: "account".into(),
                model_id: "discovered".into(),
                chat_id: Some(1),
                catalog_revision: 7,
            },
        )
    }
    #[tokio::test]
    async fn additive_migration_reload_conflict_and_revocation() {
        let (database, target) = fixture().await;
        let document = Document {
            model_default: ModelSettings {
                max_output_tokens: Some(20),
                ..Default::default()
            },
            chats: BTreeMap::new(),
            inherit_empty: false,
        };
        assert!(save(&database, "owner", &target, 0, &document)
            .await
            .unwrap());
        crate::storage::db::migrations::model_settings::migrate(&database)
            .await
            .unwrap();
        let (revision, loaded) = load(&database, "owner", &target).await.unwrap();
        assert_eq!(revision, 1);
        assert_eq!(loaded.effective(Some(1)).max_output_tokens, Some(20));
        assert!(!save(&database, "owner", &target, 0, &Document::default())
            .await
            .unwrap());
        assert!(
            !save(&database, "intruder", &target, 0, &Document::default())
                .await
                .unwrap()
        );
        let mut stale = target.clone();
        stale.catalog_revision = 6;
        assert!(!save(&database, "owner", &stale, 1, &Document::default())
            .await
            .unwrap());
        sqlx::query("update users set enabled=false where id='owner'")
            .execute(database.pool())
            .await
            .unwrap();
        assert!(!save(&database, "owner", &target, 1, &Document::default())
            .await
            .unwrap());
        assert_eq!(
            load(&database, "owner", &target)
                .await
                .unwrap()
                .1
                .model_default
                .max_output_tokens,
            Some(20)
        );
    }
    #[tokio::test]
    async fn independent_accounts_projects_and_models_do_not_alias() {
        let (database, mut target) = fixture().await;
        sqlx::query("insert into project_owners values(2,'other')")
            .execute(database.pool())
            .await
            .unwrap();
        sqlx::query("insert into chats values(2,2)")
            .execute(database.pool())
            .await
            .unwrap();
        target.chat_id = Some(2);
        assert!(!save(&database, "owner", &target, 0, &Document::default())
            .await
            .unwrap());
        target.chat_id = Some(1);
        assert!(save(&database, "owner", &target, 0, &Document::default())
            .await
            .unwrap());
        target.model_id = "another".into();
        assert_eq!(load(&database, "owner", &target).await.unwrap().0, 0);
        target.account_id = "another".into();
        assert!(!save(&database, "owner", &target, 0, &Document::default())
            .await
            .unwrap());
    }
    #[tokio::test]
    async fn concurrent_cas_has_one_winner() {
        let (database, target) = fixture().await;
        assert!(save(&database, "owner", &target, 0, &Document::default())
            .await
            .unwrap());
        let one = Document {
            model_default: ModelSettings {
                max_output_tokens: Some(20),
                ..Default::default()
            },
            chats: BTreeMap::new(),
            inherit_empty: false,
        };
        let two = Document {
            model_default: ModelSettings {
                max_output_tokens: Some(30),
                ..Default::default()
            },
            chats: BTreeMap::new(),
            inherit_empty: false,
        };
        let (a, b) = tokio::join!(
            save(&database, "owner", &target, 1, &one),
            save(&database, "owner", &target, 1, &two)
        );
        assert_ne!(a.unwrap(), b.unwrap());
        assert_eq!(load(&database, "owner", &target).await.unwrap().0, 2);
    }
    #[tokio::test]
    async fn deleted_chat_override_never_rebinds_to_reused_id() {
        let (database, target) = fixture().await;
        let mut document = Document::default();
        document.chats.insert(
            1,
            ModelSettings {
                max_output_tokens: Some(20),
                ..Default::default()
            },
        );
        assert!(save(&database, "owner", &target, 0, &document)
            .await
            .unwrap());
        sqlx::query("delete from chats where id=1")
            .execute(database.pool())
            .await
            .unwrap();
        sqlx::query("insert into chats values(1,null)")
            .execute(database.pool())
            .await
            .unwrap();
        let (revision, document) = load(&database, "owner", &target).await.unwrap();
        assert_eq!(revision, 2);
        assert!(document.chats.is_empty());
    }
    #[tokio::test]
    async fn runtime_save_inherit_reset_and_durable_run_freeze() {
        use crate::configuration::model_settings as service;
        use kanto_contracts::providers::model_settings::{SaveModelSettings, SettingsScope};
        let (database, target) = fixture().await;
        let mut observation = crate::providers::accounts::observation::Observation {
            model_revision: 3,
            cached_at: 1,
            account_label: None,
            usage: kanto_contracts::providers::usage::ProviderUsage {
                subscription_quota: kanto_contracts::providers::quota::Status::Unavailable,
                payg: kanto_contracts::providers::payg::Status::Unavailable,
            },
            models: vec![crate::providers::Model {
                id: target.model_id.clone(),
                name: "Fixture".into(),
                endpoint: "https://provider.invalid/v1/responses".into(),
                protocol: crate::providers::ModelProtocol::OpenAiResponses,
                thinking_variants: vec![],
                supports_forced_tool_choice: false,
                operations: vec![
                    kanto_contracts::providers::operations::ProviderOperation::Conversation,
                ],
                metadata: serde_json::json!({}),
                capabilities: crate::providers::ModelCapabilities {
                    max_output_tokens: crate::providers::CapabilityStatus::available(100),
                    ..Default::default()
                },
            }],
        };
        sqlx::query("update provider_account_scopes set observation=$1")
            .bind(serde_json::to_string(&observation).unwrap())
            .execute(database.pool())
            .await
            .unwrap();
        let save_request = |revision, scope, settings| SaveModelSettings {
            target: target.clone(),
            expected_revision: revision,
            scope,
            settings,
        };
        let settings = |n| ModelSettings {
            max_output_tokens: Some(n),
            ..Default::default()
        };
        let first = service::save(
            &database,
            "owner",
            save_request(0, SettingsScope::ModelDefault, Some(settings(20))),
        )
        .await
        .unwrap();
        assert_eq!(first.effective.max_output_tokens, Some(20));
        let mut admitted_target = target.clone();
        admitted_target.catalog_revision = 3;
        let frozen = service::freeze(&database, "owner", admitted_target, None)
            .await
            .unwrap();
        let mut admitted = crate::runs::context::AdmittedRunRequest::from_intent(
            serde_json::from_value(
                serde_json::json!({"prompt":"fixture","access_scope":"read_only"}),
            )
            .unwrap(),
        );
        admitted.execution_principal = Some("owner".into());
        admitted.model_settings_revision = frozen.0;
        admitted.model_settings = frozen.1;
        sqlx::query(
            "create table agent_runs(id text primary key,lifecycle_status text,request_json text)",
        )
        .execute(database.pool())
        .await
        .unwrap();
        sqlx::query("insert into agent_runs values('frozen','running',$1)")
            .bind(admitted.encode_snapshot().unwrap())
            .execute(database.pool())
            .await
            .unwrap();
        service::save(
            &database,
            "owner",
            save_request(1, SettingsScope::ModelDefault, Some(settings(30))),
        )
        .await
        .unwrap();
        assert_eq!(
            service::frozen_for_run(&database, "frozen")
                .await
                .unwrap()
                .max_output_tokens,
            Some(20)
        );
        let reset = service::save(
            &database,
            "owner",
            save_request(2, SettingsScope::Chat, Some(ModelSettings::default())),
        )
        .await
        .unwrap();
        assert_eq!(reset.effective, ModelSettings::default());
        assert!(reset.chat_override.is_some());
        let inherit = service::save(
            &database,
            "owner",
            save_request(3, SettingsScope::Chat, None),
        )
        .await
        .unwrap();
        assert!(inherit.chat_override.is_none());
        assert_eq!(inherit.effective.max_output_tokens, Some(30));
        let stale = service::save(
            &database,
            "owner",
            save_request(4, SettingsScope::Chat, Some(settings(80))),
        )
        .await
        .unwrap();
        observation.models[0].capabilities.max_output_tokens =
            crate::providers::CapabilityStatus::available(50);
        sqlx::query("update provider_account_scopes set observation=$1")
            .bind(serde_json::to_string(&observation).unwrap())
            .execute(database.pool())
            .await
            .unwrap();
        let repaired = service::save(
            &database,
            "owner",
            save_request(
                stale.revision,
                SettingsScope::ModelDefault,
                Some(settings(40)),
            ),
        )
        .await
        .unwrap();
        assert_eq!(repaired.model_default.max_output_tokens, Some(40));
        assert_eq!(repaired.chat_override.unwrap().max_output_tokens, Some(80));
        let mut admitted_target = target.clone();
        admitted_target.catalog_revision = 3;
        assert!(service::freeze(&database, "owner", admitted_target, None)
            .await
            .is_err());
        assert!(service::save(
            &database,
            "owner",
            save_request(
                4,
                SettingsScope::Chat,
                Some(ModelSettings {
                    temperature: Some(1.into()),
                    ..Default::default()
                })
            )
        )
        .await
        .is_err());
        assert!(service::load(&database, "intruder", target.clone())
            .await
            .is_err());
        let mut unknown = target;
        unknown.model_id = "unknown".into();
        assert!(service::load(&database, "owner", unknown).await.is_err());
    }
}
