use crate::storage::db::Transaction;
use kanto_contracts::events::{AppEvent, ChangeDomain};
use kanto_contracts::tools::policy::*;
pub async fn load(tx: &mut Transaction<'_>, principal: &str) -> anyhow::Result<ToolPolicyView> {
    let row: Option<(i64, String)> =
        sqlx::query_as("select revision,policy from tool_policy_settings where principal_id=$1")
            .bind(principal)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    match row {
        Some((revision, json)) => Ok(ToolPolicyView {
            tools: Vec::new(),
            revision,
            policy: {
                let mut policy = serde_json::from_str(&json)?;
                upgrade_rules(&mut policy);
                serde_json::from_value(policy)?
            },
        }),
        None => Ok(ToolPolicyView {
            tools: Vec::new(),
            revision: 0,
            policy: ToolPolicy::default(),
        }),
    }
}
/// Only persisted rules may use the old field. Unknown or mixed rules
/// are left for the strict contract parser to reject.
pub(crate) fn upgrade_rules(policy: &mut serde_json::Value) -> bool {
    let Some(rules) = policy
        .get_mut("rules")
        .and_then(|rules| rules.as_array_mut())
    else {
        return false;
    };
    let mut changed = false;
    for fields in rules.iter_mut().filter_map(|rule| rule.as_object_mut()) {
        if fields.contains_key("rule") {
            continue;
        }
        let choice = match fields.get("approval").and_then(|value| value.as_str()) {
            Some("inherit") => "allow",
            Some("deny" | "always_ask") => "block",
            _ => continue,
        };
        fields.remove("approval");
        fields.insert("rule".into(), choice.into());
        changed = true;
    }
    changed
}
pub async fn save(
    tx: &mut Transaction<'_>,
    principal: &str,
    request: &SaveToolPolicy,
) -> anyhow::Result<ToolPolicyView> {
    let current = load(tx, principal).await?;
    anyhow::ensure!(
        current.revision == request.expected_revision,
        "Tool policy revision changed."
    );
    let revision = request
        .expected_revision
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("Tool policy revision exhausted."))?;
    sqlx::query("insert into tool_policy_settings(principal_id,revision,policy) values($1,$2,$3) on conflict(principal_id) do update set revision=excluded.revision,policy=excluded.policy where tool_policy_settings.revision=$4")
        .bind(principal).bind(revision).bind(serde_json::to_string(&request.policy)?).bind(request.expected_revision)
        .execute(&mut **tx.transaction_mut()).await?;
    tx.publish(
        principal,
        AppEvent::DataChanged {
            domain: ChangeDomain::ToolPolicy,
        },
    );
    Ok(ToolPolicyView {
        tools: Vec::new(),
        revision,
        policy: request.policy.clone(),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn internet_defaults_on_for_old_rows_and_saves_under_the_policy_revision() {
        let db = crate::storage::db::Database::connect("sqlite::memory:")
            .await
            .unwrap();
        crate::storage::db::queries::identity::migrate(&db)
            .await
            .unwrap();
        crate::storage::db::migrations::installed_tool_settings::migrate(&db)
            .await
            .unwrap();
        sqlx::query("insert into users values('owner','owner','admin',true,1,1)")
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("insert into tool_policy_settings values ('owner',7,$1)")
            .bind(r#"{"rules":[]}"#)
            .execute(db.pool())
            .await
            .unwrap();

        let mut events = db.signals().subscribe();
        let mut tx = db.write_transaction().await.unwrap();
        let mut current = load(&mut tx, "owner").await.unwrap();
        assert!(current.policy.internet);
        current.policy.internet = false;
        let saved = save(
            &mut tx,
            "owner",
            &SaveToolPolicy {
                expected_revision: current.revision,
                policy: current.policy,
            },
        )
        .await
        .unwrap();
        assert!(events.is_empty());
        tx.commit().await.unwrap();
        let event = events.try_recv().unwrap();
        assert_eq!(event.principal, "owner");
        assert_eq!(
            event.event,
            AppEvent::DataChanged {
                domain: ChangeDomain::ToolPolicy
            }
        );
        let mut tx = db.transaction().await.unwrap();
        assert_eq!(saved.revision, 8);
        assert!(!saved.policy.internet);
        assert_eq!(load(&mut tx, "owner").await.unwrap(), saved);
    }

    #[tokio::test]
    async fn rollback_and_aba_revision_do_not_restore_old_authority() {
        let db = crate::storage::db::Database::connect("sqlite::memory:")
            .await
            .unwrap();
        crate::storage::db::queries::identity::migrate(&db)
            .await
            .unwrap();
        crate::storage::db::migrations::installed_tool_settings::migrate(&db)
            .await
            .unwrap();
        sqlx::query("insert into users values('owner','owner','admin',true,1,1)")
            .execute(db.pool())
            .await
            .unwrap();
        let mut tx = db.write_transaction().await.unwrap();
        save(
            &mut tx,
            "owner",
            &SaveToolPolicy {
                expected_revision: 0,
                policy: ToolPolicy::default(),
            },
        )
        .await
        .unwrap();
        tx.rollback().await.unwrap();
        let mut tx = db.write_transaction().await.unwrap();
        assert_eq!(load(&mut tx, "owner").await.unwrap().revision, 0);
        for revision in 0..3 {
            save(
                &mut tx,
                "owner",
                &SaveToolPolicy {
                    expected_revision: revision,
                    policy: ToolPolicy::default(),
                },
            )
            .await
            .unwrap();
        }
        assert!(save(
            &mut tx,
            "owner",
            &SaveToolPolicy {
                expected_revision: 1,
                policy: ToolPolicy::default()
            }
        )
        .await
        .is_err());
        tx.commit().await.unwrap();
    }
}
