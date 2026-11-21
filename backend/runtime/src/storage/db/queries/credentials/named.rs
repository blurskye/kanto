//! Named-secret conditional persistence; never returns values or raw SQL rows.
use crate::storage::db::{Database, Transaction};
use kanto_contracts::{
    events::{AppEvent, ChangeDomain},
    network_settings::NetworkConfiguration,
    secrets::*,
};

pub(crate) mod http_identity;

#[derive(Debug)]
pub enum Denied {
    Authority,
    Conflict,
}
impl std::fmt::Display for Denied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Authority => "Secrets aren't available right now.",
            Self::Conflict => "Secret revision changed.",
        })
    }
}
impl std::error::Error for Denied {}

// Backend-only custody reference; deliberately no Debug/Serialize.
pub struct Record {
    pub view: SecretView,
    pub value_key: Option<String>,
    pub revoked: bool,
    pub deleted: bool,
}
type Row = (String, i64, String, Option<String>, bool, bool, i64);
fn decode(row: Row, now: i64) -> anyhow::Result<Record> {
    let definition: SecretDefinition = serde_json::from_str(&row.2)?;
    let state = if row.4 || row.5 {
        SecretState::Revoked
    } else if definition.expires_at.is_some_and(|expiry| expiry <= now) {
        SecretState::Expired
    } else if row.3.is_some() {
        SecretState::Configured
    } else {
        SecretState::Unavailable
    };
    Ok(Record {
        view: SecretView {
            reference: SecretRef {
                id: row.0,
                revision: row.1,
            },
            definition,
            source: SecretSource::Stored,
            state,
            updated_at: row.6,
        },
        value_key: row.3,
        revoked: row.4,
        deleted: row.5,
    })
}

/// Revalidate current enabled role and project ownership in the write boundary.
pub async fn authorize(
    tx: &mut Transaction<'_>,
    principal: &str,
    project: Option<&str>,
    admin: bool,
) -> anyhow::Result<()> {
    let role: Option<String> =
        sqlx::query_scalar("select role from users where id=$1 and enabled=true")
            .bind(principal)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    if role.is_none() || (admin && role.as_deref() != Some("admin")) {
        return Err(Denied::Authority.into());
    }
    if let Some(project) = project {
        let exists: bool = sqlx::query_scalar(
            "select exists(select 1 from workspaces where id=$1 and principal_id=$2)",
        )
        .bind(project)
        .bind(principal)
        .fetch_one(&mut **tx.transaction_mut())
        .await?;
        if !exists {
            return Err(Denied::Authority.into());
        }
    }
    Ok(())
}
pub async fn record(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    now: i64,
) -> anyhow::Result<Option<Record>> {
    let row: Option<Row> = sqlx::query_as("select id,revision,definition,value_key,revoked,deleted,updated_at from named_secrets where principal_id=$1 and id=$2")
        .bind(principal).bind(id).fetch_optional(&mut **tx.transaction_mut()).await?;
    row.map(|r| decode(r, now)).transpose()
}
pub async fn list(
    tx: &mut Transaction<'_>,
    principal: &str,
    project: Option<&str>,
    after: &str,
    now: i64,
) -> anyhow::Result<(Vec<Record>, Option<String>)> {
    let rows: Vec<Row> = sqlx::query_as("select id,revision,definition,value_key,revoked,deleted,updated_at from named_secrets where principal_id=$1 and deleted=false and project_id is $2 and id>$3 order by id limit 101")
        .bind(principal).bind(project).bind(after).fetch_all(&mut **tx.transaction_mut()).await?;
    let more = rows.len() > 100;
    let items = rows
        .into_iter()
        .take(100)
        .map(|r| decode(r, now))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let next_after = if more {
        items.last().map(|r| r.view.reference.id.clone())
    } else {
        None
    };
    Ok((items, next_after))
}

/// Every saved secret of the principal, in any project, for the attention feed.
/// Metadata only; the value key never leaves this owner.
pub async fn list_all(
    tx: &mut Transaction<'_>,
    principal: &str,
    now: i64,
) -> anyhow::Result<Vec<Record>> {
    let rows: Vec<Row> = sqlx::query_as("select id,revision,definition,value_key,revoked,deleted,updated_at from named_secrets where principal_id=$1 and deleted=false order by id limit 500")
        .bind(principal).fetch_all(&mut **tx.transaction_mut()).await?;
    rows.into_iter().map(|r| decode(r, now)).collect()
}

/// Durable intent precedes the credential-store write. No plaintext enters SQLite.
pub async fn stage_value(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    key: &str,
    now: i64,
) -> anyhow::Result<()> {
    sqlx::query("insert into named_secret_value_intents(value_key,secret_id,principal_id,created_at) values($1,$2,$3,$4)")
        .bind(key).bind(id).bind(principal).bind(now).execute(&mut **tx.transaction_mut()).await?;
    Ok(())
}
pub async fn save(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    expected: Option<i64>,
    definition: &SecretDefinition,
    key: &str,
    action: SecretAuditAction,
    now: i64,
) -> anyhow::Result<SecretView> {
    let revision = expected
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(Denied::Conflict)?;
    let definition_json = serde_json::to_string(definition)?;
    let changed = match expected {
        None => sqlx::query("insert into named_secrets(id,principal_id,project_id,revision,definition,value_key,updated_at) values($1,$2,$3,1,$4,$5,$6) on conflict(id) do nothing")
            .bind(id).bind(principal).bind(&definition.project_id).bind(&definition_json).bind(key).bind(now)
            .execute(&mut **tx.transaction_mut()).await?.rows_affected(),
        Some(expected) => sqlx::query("update named_secrets set project_id=$1,revision=revision+1,definition=$2,value_key=$3,revoked=false,updated_at=$4 where principal_id=$5 and id=$6 and revision=$7 and deleted=false")
            .bind(&definition.project_id).bind(&definition_json).bind(key).bind(now).bind(principal).bind(id).bind(expected)
            .execute(&mut **tx.transaction_mut()).await?.rows_affected(),
    };
    if changed != 1 {
        return Err(Denied::Conflict.into());
    }
    let reference = SecretRef {
        id: id.into(),
        revision,
    };
    audit(tx, principal, &reference, action, None, now).await?;
    tx.touch(principal);
    Ok(SecretView {
        reference,
        definition: definition.clone(),
        source: SecretSource::Stored,
        state: SecretState::Configured,
        updated_at: now,
    })
}
pub async fn retire(
    tx: &mut Transaction<'_>,
    principal: &str,
    reference: &SecretRef,
    deleted: bool,
    now: i64,
) -> anyhow::Result<SecretView> {
    let changed = sqlx::query("update named_secrets set revision=revision+1,value_key=null,revoked=true,deleted=$1,updated_at=$2 where principal_id=$3 and id=$4 and revision=$5 and deleted=false")
        .bind(deleted).bind(now).bind(principal).bind(&reference.id).bind(reference.revision)
        .execute(&mut **tx.transaction_mut()).await?.rows_affected();
    if changed != 1 {
        return Err(Denied::Conflict.into());
    }
    let view = record(tx, principal, &reference.id, now)
        .await?
        .ok_or(Denied::Conflict)?
        .view;
    tx.touch(principal);
    audit(
        tx,
        principal,
        &view.reference,
        if deleted {
            SecretAuditAction::Deleted
        } else {
            SecretAuditAction::Revoked
        },
        None,
        now,
    )
    .await?;
    Ok(view)
}
pub async fn audit(
    tx: &mut Transaction<'_>,
    principal: &str,
    reference: &SecretRef,
    action: SecretAuditAction,
    consumer: Option<&SecretConsumer>,
    now: i64,
) -> anyhow::Result<()> {
    sqlx::query("insert into named_secret_audit(secret_id,principal_id,revision,action,consumer,at) values($1,$2,$3,$4,$5,$6)")
        .bind(&reference.id).bind(principal).bind(reference.revision).bind(serde_json::to_string(&action)?)
        .bind(consumer.map(serde_json::to_string).transpose()?).bind(now)
        .execute(&mut **tx.transaction_mut()).await?;
    // Saves and retirements audit in this same boundary; resolutions audit too.
    // Announce only the domain, once the entire outcome commits.
    tx.publish(
        principal,
        AppEvent::DataChanged {
            domain: ChangeDomain::Secrets,
        },
    );
    Ok(())
}
pub async fn audit_page(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    before: i64,
) -> anyhow::Result<SecretAuditPage> {
    let rows: Vec<(i64,i64,String,Option<String>,i64)> = sqlx::query_as("select sequence,revision,action,consumer,at from named_secret_audit where principal_id=$1 and secret_id=$2 and sequence<$3 order by sequence desc limit 101")
        .bind(principal).bind(id).bind(before).fetch_all(&mut **tx.transaction_mut()).await?;
    let more = rows.len() > 100;
    let entries = rows
        .into_iter()
        .take(100)
        .map(|r| {
            Ok(SecretAuditView {
                sequence: r.0,
                reference: SecretRef {
                    id: id.into(),
                    revision: r.1,
                },
                action: serde_json::from_str(&r.2)?,
                consumer: r.3.as_deref().map(serde_json::from_str).transpose()?,
                at: r.4,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let next_before = if more {
        entries.last().map(|r| r.sequence)
    } else {
        None
    };
    Ok(SecretAuditPage {
        entries,
        next_before,
    })
}

/// Run only under the shared custody operation mutex, at startup or after a
/// settled write. Unknown writes are inspected, never replayed. Current keys
/// cannot be collected; a crashed staged value is never a consumable reference.
pub async fn unused_value_keys(database: &Database) -> anyhow::Result<Vec<String>> {
    Ok(sqlx::query_scalar("select i.value_key from named_secret_value_intents i where not exists(select 1 from named_secrets s where s.value_key=i.value_key) order by i.created_at limit 100")
        .fetch_all(database.pool()).await?)
}
pub async fn forget_unused_value(database: &Database, key: &str) -> anyhow::Result<()> {
    sqlx::query("delete from named_secret_value_intents where value_key=$1 and not exists(select 1 from named_secrets where value_key=$1)")
        .bind(key).execute(database.pool()).await?;
    Ok(())
}
pub async fn load_network(tx: &mut Transaction<'_>) -> anyhow::Result<(i64, NetworkConfiguration)> {
    let row: Option<(i64, String)> =
        sqlx::query_as("select revision,configuration from network_settings where id=1")
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    match row {
        Some((rev, json)) => Ok((rev, serde_json::from_str(&json)?)),
        None => Ok((0, NetworkConfiguration::default())),
    }
}
pub async fn save_network(
    tx: &mut Transaction<'_>,
    principal: &str,
    expected: i64,
    configuration: &NetworkConfiguration,
    now: i64,
) -> anyhow::Result<i64> {
    let revision = expected.checked_add(1).ok_or(Denied::Conflict)?;
    let json = serde_json::to_string(configuration)?;
    let changed = sqlx::query("insert into network_settings(id,revision,configuration,updated_at) values(1,1,$1,$2) on conflict(id) do update set revision=network_settings.revision+1,configuration=excluded.configuration,updated_at=excluded.updated_at where network_settings.revision=$3")
        .bind(json).bind(now).bind(expected).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    if changed != 1 {
        return Err(Denied::Conflict.into());
    }
    let actual: i64 = sqlx::query_scalar("select revision from network_settings where id=1")
        .fetch_one(&mut **tx.transaction_mut())
        .await?;
    if actual != revision {
        return Err(Denied::Conflict.into());
    }
    sqlx::query("insert into network_settings_audit(principal_id,revision,at) values($1,$2,$3)")
        .bind(principal)
        .bind(revision)
        .bind(now)
        .execute(&mut **tx.transaction_mut())
        .await?;
    Ok(revision)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn network_wrong_initial_revision_rolls_back_no_partial_audit() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        crate::storage::db::queries::identity::migrate(&db)
            .await
            .unwrap();
        crate::storage::db::queries::projects::migrate_workspaces(&db)
            .await
            .unwrap();
        crate::storage::db::migrations::named_secrets::migrate(&db)
            .await
            .unwrap();
        let mut tx = db.write_transaction().await.unwrap();
        assert!(
            save_network(&mut tx, "owner", 5, &NetworkConfiguration::default(), 1)
                .await
                .is_err()
        );
        tx.rollback().await.unwrap();
        let mut tx = db.transaction().await.unwrap();
        assert_eq!(load_network(&mut tx).await.unwrap().0, 0);
    }
}
