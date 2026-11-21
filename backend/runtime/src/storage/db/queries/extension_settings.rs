//! Immutable bundle custody and revisioned enablement are one SQLite transition.
use crate::storage::db::Transaction;
use kanto_contracts::{
    events::{AppEvent, ChangeDomain},
    extension_settings::*,
};
pub struct Record {
    pub view: ExtensionView,
    pub bundle: ExtensionBundle,
}
type Row = (String, i64, Vec<u8>, String, bool, String, bool);
fn decode(row: Row, versions: Vec<i64>) -> anyhow::Result<Record> {
    let bundle: ExtensionBundle = serde_json::from_slice(&row.2)?;
    let (name, version, kind, available_tools) = match &bundle {
        ExtensionBundle::Wasm { manifest, .. } => (
            manifest.name.clone(),
            manifest.version.clone(),
            ExtensionKind::Wasm,
            manifest
                .contributes
                .tools
                .iter()
                .map(|t| t.id.clone())
                .collect(),
        ),
        ExtensionBundle::Instructions { name, version, .. } => (
            name.clone(),
            version.clone(),
            ExtensionKind::Instructions,
            vec![],
        ),
    };
    Ok(Record {
        view: ExtensionView {
            reference: ExtensionRef {
                id: row.0,
                revision: row.1,
            },
            name,
            version,
            kind,
            enabled: row.4,
            granted_tools: serde_json::from_str(&row.5)?,
            instructions_granted: row.6,
            available_tools,
            digest: row.3,
            versions,
        },
        bundle,
    })
}
pub async fn load(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
) -> anyhow::Result<Option<Record>> {
    let row:Option<Row>=sqlx::query_as("select id,revision,bundle,digest,enabled,granted_tools,instructions_granted from installed_extension_settings where principal_id=$1 and id=$2 and deleted=false")
        .bind(principal).bind(id).fetch_optional(&mut **tx.transaction_mut()).await?;
    match row {
        Some(row) => {
            let versions=sqlx::query_scalar("select revision from installed_extension_versions where id=$1 order by revision desc limit 32").bind(&row.0).fetch_all(&mut **tx.transaction_mut()).await?;
            Ok(Some(decode(row, versions)?))
        }
        None => Ok(None),
    }
}
// Check the aggregate projection size inside SQLite before fetching any rows.
async fn metadata_bound(tx: &mut Transaction<'_>, principal: &str) -> anyhow::Result<()> {
    let bytes: i64 = sqlx::query_scalar("select coalesce(sum(length(case when json_extract(cast(bundle as text),'$.kind')='wasm' then json_set(cast(bundle as text),'$.modules',json('[]')) else cast(bundle as text) end)),0) from installed_extension_settings where principal_id=$1 and deleted=false")
        .bind(principal).fetch_one(&mut **tx.transaction_mut()).await?;
    anyhow::ensure!(
        bytes <= 16 * 1024 * 1024,
        "Extension metadata exceeds 16 MiB; remove unused extensions."
    );
    Ok(())
}

pub async fn enabled_bundles(
    tx: &mut Transaction<'_>,
    principal: &str,
) -> anyhow::Result<Vec<(ExtensionRef, ExtensionBundle, Vec<String>)>> {
    metadata_bound(tx, principal).await?;
    let rows:Vec<(String,i64,Vec<u8>,String)>=sqlx::query_as("select id,revision,cast(case when json_extract(cast(bundle as text),'$.kind')='wasm' then json_set(cast(bundle as text),'$.modules',json('[]')) else cast(bundle as text) end as blob),granted_tools from installed_extension_settings where principal_id=$1 and enabled=true and deleted=false order by id limit 257")
        .bind(principal).fetch_all(&mut **tx.transaction_mut()).await?;
    anyhow::ensure!(
        rows.len() <= 256,
        "Enabled extension inventory exceeds admission bound."
    );
    rows.into_iter()
        .map(|(id, revision, bytes, grants)| {
            Ok((
                ExtensionRef { id, revision },
                serde_json::from_slice(&bytes)?,
                serde_json::from_str(&grants)?,
            ))
        })
        .collect()
}
pub async fn manifests(
    tx: &mut Transaction<'_>,
    principal: &str,
) -> anyhow::Result<Vec<kanto_contracts::extensions::InstalledExtensionSummary>> {
    metadata_bound(tx, principal).await?;
    // SQLite projects metadata without transferring module bytes or instruction text.
    let manifests: Vec<String> = sqlx::query_scalar("select case json_extract(cast(bundle as text),'$.kind') when 'wasm' then json_extract(cast(bundle as text),'$.manifest') else json_object('id',id,'name',json_extract(cast(bundle as text),'$.name'),'version',json_extract(cast(bundle as text),'$.version')) end from installed_extension_settings where principal_id=$1 and deleted=false order by id limit 1001")
        .bind(principal).fetch_all(&mut **tx.transaction_mut()).await?;
    anyhow::ensure!(
        manifests.len() <= 1000,
        "Bootstrap manifest inventory exceeds bound; use paged Settings."
    );
    let result = manifests
        .into_iter()
        .map(|manifest| {
            Ok(
                serde_json::from_str::<kanto_contracts::extensions::ExtensionManifest>(&manifest)?
                    .into(),
            )
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(result)
}
pub async fn list(
    tx: &mut Transaction<'_>,
    principal: &str,
    after: &str,
) -> anyhow::Result<ExtensionPage> {
    metadata_bound(tx, principal).await?;
    let mut rows:Vec<Row>=sqlx::query_as("select id,revision,cast(case json_extract(cast(bundle as text),'$.kind') when 'wasm' then json_set(cast(bundle as text),'$.modules',json('[]')) else json_set(cast(bundle as text),'$.text','') end as blob),digest,enabled,granted_tools,instructions_granted from installed_extension_settings where principal_id=$1 and deleted=false and id>$2 order by id limit 101")
        .bind(principal).bind(after).fetch_all(&mut **tx.transaction_mut()).await?;
    let more = rows.len() > 100;
    rows.truncate(100);
    let ids = rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>();
    let version_rows:Vec<(String,i64)>=sqlx::query_as("select id,revision from (select v.id as id,v.revision as revision,row_number() over(partition by v.id order by v.revision desc) as rn from installed_extension_versions v join installed_extension_settings e on e.id=v.id where e.principal_id=$1 and e.deleted=false and e.id in (select value from json_each($2))) where rn<=32 order by id,revision desc")
        .bind(principal).bind(serde_json::to_string(&ids)?).fetch_all(&mut **tx.transaction_mut()).await?;
    let mut versions = std::collections::BTreeMap::<String, Vec<i64>>::new();
    for (id, revision) in version_rows {
        versions.entry(id).or_default().push(revision);
    }
    let mut items = Vec::new();
    for row in rows {
        let history = versions.remove(&row.0).unwrap_or_default();
        items.push(decode(row, history)?.view);
    }
    let next_after = if more {
        items.last().map(|r| r.reference.id.clone())
    } else {
        None
    };
    Ok(ExtensionPage { items, next_after })
}
pub async fn install(
    tx: &mut Transaction<'_>,
    principal: &str,
    request: &InstallExtension,
    digest: &str,
) -> anyhow::Result<ExtensionView> {
    let current = load(tx, principal, request.bundle.id()).await?;
    anyhow::ensure!(
        current.as_ref().map(|r| r.view.reference.revision) == request.expected_revision,
        crate::extensions::settings::Failure::Conflict
    );
    let rev = request
        .expected_revision
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("Extension revision exhausted."))?;
    let bytes = serde_json::to_vec(&request.bundle)?;
    let changed=sqlx::query("insert into installed_extension_settings(id,principal_id,revision,bundle,digest) values($1,$2,$3,$4,$5) on conflict(id) do update set revision=installed_extension_settings.revision+1,bundle=excluded.bundle,digest=excluded.digest,enabled=false,granted_tools='[]',instructions_granted=false,deleted=false where installed_extension_settings.principal_id=$2 and ((installed_extension_settings.revision=$6 and installed_extension_settings.deleted=false) or ($6=0 and installed_extension_settings.deleted=true))")
        .bind(request.bundle.id()).bind(principal).bind(rev).bind(&bytes).bind(digest).bind(request.expected_revision.unwrap_or(0)).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    anyhow::ensure!(changed == 1, crate::extensions::settings::Failure::Conflict);
    let actual_revision = load(tx, principal, request.bundle.id())
        .await?
        .ok_or_else(|| anyhow::anyhow!("Extension missing."))?
        .view
        .reference
        .revision;
    sqlx::query(
        "insert into installed_extension_versions(id,revision,bundle,digest) values($1,$2,$3,$4)",
    )
    .bind(request.bundle.id())
    .bind(actual_revision)
    .bind(bytes)
    .bind(digest)
    .execute(&mut **tx.transaction_mut())
    .await?;
    let view = load(tx, principal, request.bundle.id())
        .await?
        .ok_or_else(|| anyhow::anyhow!("Extension missing."))?
        .view;
    tx.publish(
        principal,
        AppEvent::DataChanged {
            domain: ChangeDomain::Extensions,
        },
    );
    Ok(view)
}
pub async fn configure(
    tx: &mut Transaction<'_>,
    principal: &str,
    r: &ConfigureExtension,
) -> anyhow::Result<ExtensionView> {
    let changed=sqlx::query("update installed_extension_settings set revision=revision+1,enabled=$1,granted_tools=$2,instructions_granted=$3 where principal_id=$4 and id=$5 and revision=$6 and deleted=false")
        .bind(r.enabled).bind(serde_json::to_string(&r.granted_tools)?).bind(r.instructions_granted).bind(principal).bind(&r.reference.id).bind(r.reference.revision).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    anyhow::ensure!(changed == 1, crate::extensions::settings::Failure::Conflict);
    let view = load(tx, principal, &r.reference.id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Extension missing."))?
        .view;
    tx.publish(
        principal,
        AppEvent::DataChanged {
            domain: ChangeDomain::Extensions,
        },
    );
    Ok(view)
}
pub async fn version_page(
    tx: &mut Transaction<'_>,
    principal: &str,
    r: &ExtensionRef,
    before: i64,
) -> anyhow::Result<ExtensionVersionPage> {
    let revisions:Vec<i64>=sqlx::query_scalar("select v.revision from installed_extension_versions v join installed_extension_settings e on e.id=v.id where e.principal_id=$1 and e.id=$2 and e.revision=$3 and e.deleted=false and v.revision<$4 order by v.revision desc limit 101")
        .bind(principal).bind(&r.id).bind(r.revision).bind(before).fetch_all(&mut **tx.transaction_mut()).await?;
    let more = revisions.len() > 100;
    let revisions = revisions.into_iter().take(100).collect::<Vec<_>>();
    let next_before = if more {
        revisions.last().copied()
    } else {
        None
    };
    Ok(ExtensionVersionPage {
        reference: r.clone(),
        revisions,
        next_before,
    })
}
pub async fn version(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    revision: i64,
) -> anyhow::Result<(ExtensionBundle, String)> {
    let (bytes,digest):(Vec<u8>,String)=sqlx::query_as("select v.bundle,v.digest from installed_extension_versions v join installed_extension_settings e on e.id=v.id where e.principal_id=$1 and e.deleted=false and v.id=$2 and v.revision=$3")
        .bind(principal).bind(id).bind(revision).fetch_one(&mut **tx.transaction_mut()).await?;
    Ok((serde_json::from_slice(&bytes)?, digest))
}
pub async fn uninstall(
    tx: &mut Transaction<'_>,
    principal: &str,
    r: &ExtensionRef,
) -> anyhow::Result<()> {
    let changed=sqlx::query("update installed_extension_settings set revision=revision+1,deleted=true,enabled=false,granted_tools='[]',instructions_granted=false,bundle=x'' where principal_id=$1 and id=$2 and revision=$3 and deleted=false")
        .bind(principal).bind(&r.id).bind(r.revision).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    anyhow::ensure!(changed == 1, crate::extensions::settings::Failure::Conflict);
    sqlx::query("delete from installed_extension_versions where id=$1")
        .bind(&r.id)
        .execute(&mut **tx.transaction_mut())
        .await?;
    tx.publish(
        principal,
        AppEvent::DataChanged {
            domain: ChangeDomain::Extensions,
        },
    );
    Ok(())
}
#[cfg(test)]
pub(crate) async fn fixture() -> DatabaseFixture {
    let db = crate::storage::db::Database::connect("sqlite::memory:")
        .await
        .unwrap();
    crate::storage::db::queries::identity::migrate(&db)
        .await
        .unwrap();
    crate::storage::db::migrations::installed_tool_settings::migrate(&db)
        .await
        .unwrap();
    for (id, name) in [("owner", "owner"), ("other", "other")] {
        sqlx::query("insert into users values($1,$2,'admin',true,1,1)")
            .bind(id)
            .bind(name)
            .execute(db.pool())
            .await
            .unwrap();
    }
    DatabaseFixture(db)
}
#[cfg(test)]
pub(crate) struct DatabaseFixture(pub crate::storage::db::Database);
#[cfg(test)]
impl DatabaseFixture {
    pub async fn revoke(&self, id: &str) {
        sqlx::query("update users set enabled=false where id=$1")
            .bind(id)
            .execute(self.0.pool())
            .await
            .unwrap();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn extension_changes_wait_for_commit_and_coalesce() {
        let f = fixture().await;
        let mut events = f.0.signals().subscribe();
        for commit in [false, true] {
            let mut tx = f.0.write_transaction().await.unwrap();
            for revision in [None, Some(1)] {
                install(
                    &mut tx,
                    "owner",
                    &InstallExtension {
                        expected_revision: revision,
                        bundle: ExtensionBundle::Instructions {
                            id: "rules".into(),
                            name: "Rules".into(),
                            version: "1".into(),
                            text: "Private instructions".into(),
                        },
                    },
                    "digest",
                )
                .await
                .unwrap();
            }
            assert!(events.try_recv().is_err());
            if commit {
                tx.commit().await.unwrap();
                let event = events.try_recv().unwrap();
                assert_eq!(event.principal, "owner");
                assert_eq!(
                    event.event,
                    AppEvent::DataChanged {
                        domain: ChangeDomain::Extensions
                    }
                );
            } else {
                tx.rollback().await.unwrap();
            }
            assert!(events.try_recv().is_err());
        }
    }

    #[tokio::test]
    async fn version_pages_are_bounded_complete_and_do_not_change_grants() {
        let fixture = fixture().await;
        let mut tx = fixture.0.write_transaction().await.unwrap();
        let mut expected = None;
        let mut reference = ExtensionRef {
            id: "versions".into(),
            revision: 0,
        };
        for number in 1..=134 {
            let request = InstallExtension {
                expected_revision: expected,
                bundle: ExtensionBundle::Instructions {
                    id: "versions".into(),
                    name: "Versions".into(),
                    version: number.to_string(),
                    text: "字\r\n".into(),
                },
            };
            let view = install(&mut tx, "owner", &request, "fixture-digest")
                .await
                .unwrap();
            expected = Some(view.reference.revision);
            reference = view.reference;
        }
        let first = version_page(&mut tx, "owner", &reference, i64::MAX)
            .await
            .unwrap();
        assert_eq!(first.revisions.len(), 100);
        let second = version_page(&mut tx, "owner", &reference, first.next_before.unwrap())
            .await
            .unwrap();
        assert_eq!(second.revisions.len(), 34);
        assert!(second.next_before.is_none());
        let all = first
            .revisions
            .into_iter()
            .chain(second.revisions)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(all.len(), 134);
        let row = load(&mut tx, "owner", &reference.id)
            .await
            .unwrap()
            .unwrap();
        assert!(!row.view.enabled);
        assert!(!row.view.instructions_granted);
        tx.commit().await.unwrap();
    }
    #[tokio::test]
    async fn installation_custody_rollback_update_revoke_and_cross_owner_isolation() {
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
        let bundle = ExtensionBundle::Instructions {
            id: "rules".into(),
            name: "Rules".into(),
            version: "1".into(),
            text: "文\r\n🦀\n".into(),
        };
        let request = InstallExtension {
            expected_revision: None,
            bundle: bundle.clone(),
        };
        let mut tx = db.write_transaction().await.unwrap();
        install(&mut tx, "owner", &request, "digest").await.unwrap();
        tx.rollback().await.unwrap();
        let mut tx = db.write_transaction().await.unwrap();
        assert!(load(&mut tx, "owner", "rules").await.unwrap().is_none());
        let view = install(&mut tx, "owner", &request, "digest").await.unwrap();
        assert!(!view.enabled);
        assert!(!view.instructions_granted);
        assert!(load(&mut tx, "other", "rules").await.unwrap().is_none());
        let enabled = configure(
            &mut tx,
            "owner",
            &ConfigureExtension {
                reference: view.reference,
                enabled: true,
                granted_tools: vec![],
                instructions_granted: true,
            },
        )
        .await
        .unwrap();
        let updated = install(
            &mut tx,
            "owner",
            &InstallExtension {
                expected_revision: Some(enabled.reference.revision),
                bundle: bundle.clone(),
            },
            "digest",
        )
        .await
        .unwrap();
        assert!(!updated.enabled);
        assert!(!updated.instructions_granted);
        assert_eq!(
            version(&mut tx, "owner", "rules", 1).await.unwrap().0,
            bundle
        );
        assert!(configure(
            &mut tx,
            "owner",
            &ConfigureExtension {
                reference: enabled.reference,
                enabled: true,
                granted_tools: vec![],
                instructions_granted: true
            }
        )
        .await
        .is_err());
        uninstall(&mut tx, "owner", &updated.reference)
            .await
            .unwrap();
        assert!(load(&mut tx, "owner", "rules").await.unwrap().is_none());
        let reinstalled = install(&mut tx, "owner", &request, "digest").await.unwrap();
        assert!(reinstalled.reference.revision > updated.reference.revision);
        assert!(!reinstalled.enabled);
        tx.commit().await.unwrap();
    }
}
