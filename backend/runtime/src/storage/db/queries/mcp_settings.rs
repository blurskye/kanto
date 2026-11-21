use crate::storage::db::Transaction;
use kanto_contracts::{mcp::McpToolSummary, mcp_settings::*};
type Row = (String, i64, String, bool, String, String, String);

#[derive(Debug)]
pub struct RevisionConflict;
impl std::fmt::Display for RevisionConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MCP revision changed; reload before retrying.")
    }
}
impl std::error::Error for RevisionConflict {}
fn decode(r: Row) -> anyhow::Result<McpServerView> {
    let definition: McpDefinition = serde_json::from_str(&r.2)?;
    Ok(McpServerView {
        reference: McpRef {
            id: r.0,
            revision: r.1,
        },
        definition,
        enabled: r.3,
        granted_tools: serde_json::from_str(&r.4)?,
        tools: serde_json::from_str(&r.5)?,
        discovery: serde_json::from_str(&r.6)?,
    })
}
pub async fn load(
    tx: &mut Transaction<'_>,
    p: &str,
    id: &str,
) -> anyhow::Result<Option<McpServerView>> {
    let row:Option<Row>=sqlx::query_as("select id,revision,definition,enabled,granted_tools,tools,discovery from mcp_server_settings where principal_id=$1 and id=$2 and deleted=false")
        .bind(p).bind(id).fetch_optional(&mut **tx.transaction_mut()).await?;
    row.map(decode).transpose()
}
pub async fn enabled_servers(
    tx: &mut Transaction<'_>,
    p: &str,
) -> anyhow::Result<Vec<McpServerView>> {
    let rows:Vec<Row>=sqlx::query_as("select id,revision,definition,enabled,granted_tools,tools,discovery from mcp_server_settings where principal_id=$1 and enabled=true and deleted=false and discovery='\"confirmed\"' order by id limit 257")
        .bind(p).fetch_all(&mut **tx.transaction_mut()).await?;
    anyhow::ensure!(
        rows.len() <= 256,
        "Enabled MCP inventory exceeds admission bound."
    );
    rows.into_iter().map(decode).collect()
}
pub async fn list(tx: &mut Transaction<'_>, p: &str, after: &str) -> anyhow::Result<McpPage> {
    let rows:Vec<Row>=sqlx::query_as("select id,revision,definition,enabled,granted_tools,tools,discovery from mcp_server_settings where principal_id=$1 and deleted=false and id>$2 order by id limit 101")
        .bind(p).bind(after).fetch_all(&mut **tx.transaction_mut()).await?;
    let more = rows.len() > 100;
    let items = rows
        .into_iter()
        .take(100)
        .map(decode)
        .collect::<anyhow::Result<Vec<_>>>()?;
    let next_after = if more {
        items.last().map(|r| r.reference.id.clone())
    } else {
        None
    };
    Ok(McpPage { items, next_after })
}
pub async fn save(
    tx: &mut Transaction<'_>,
    p: &str,
    r: &SaveMcpServer,
) -> anyhow::Result<McpServerView> {
    let current = load(tx, p, &r.definition.id).await?;
    anyhow::ensure!(
        current.as_ref().map(|v| v.reference.revision) == r.expected_revision,
        RevisionConflict
    );
    let rev = r
        .expected_revision
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("MCP revision exhausted."))?;
    let changed=sqlx::query("insert into mcp_server_settings(id,principal_id,revision,definition) values($1,$2,$3,$4) on conflict(id) do update set revision=mcp_server_settings.revision+1,definition=excluded.definition,enabled=false,granted_tools='[]',tools='[]',discovery='\"never\"',deleted=false where mcp_server_settings.principal_id=$2 and ((mcp_server_settings.revision=$5 and mcp_server_settings.deleted=false) or ($5=0 and mcp_server_settings.deleted=true))")
        .bind(&r.definition.id).bind(p).bind(rev).bind(serde_json::to_string(&r.definition)?).bind(r.expected_revision.unwrap_or(0)).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    anyhow::ensure!(changed == 1, RevisionConflict);
    invalidate_discovery(tx, p, &r.definition.id).await?;
    Ok(load(tx, p, &r.definition.id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("MCP missing."))?)
}
pub async fn configure(
    tx: &mut Transaction<'_>,
    p: &str,
    r: &ConfigureMcpServer,
) -> anyhow::Result<McpServerView> {
    let changed=sqlx::query("update mcp_server_settings set revision=revision+1,enabled=$1,granted_tools=$2,discovery=case when discovery='\"pending\"' then '\"unknown\"' else discovery end where principal_id=$3 and id=$4 and revision=$5 and deleted=false")
        .bind(r.enabled).bind(serde_json::to_string(&r.granted_tools)?).bind(p).bind(&r.reference.id).bind(r.reference.revision).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    anyhow::ensure!(changed == 1, RevisionConflict);
    invalidate_discovery(tx, p, &r.reference.id).await?;
    Ok(load(tx, p, &r.reference.id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("MCP missing."))?)
}
pub async fn discovery(
    tx: &mut Transaction<'_>,
    p: &str,
    id: &str,
) -> anyhow::Result<McpDiscoveryView> {
    let (server,revision,state):(String,i64,String)=sqlx::query_as("select server_id,revision,state from mcp_discovery_intents where principal_id=$1 and operation_id=$2")
        .bind(p).bind(id).fetch_one(&mut **tx.transaction_mut()).await?;
    let state = match state.as_str() {
        "pending" => DiscoveryState::Pending,
        "confirmed" => DiscoveryState::Confirmed,
        "unknown" => DiscoveryState::Unknown,
        _ => anyhow::bail!("Invalid discovery state."),
    };
    Ok(McpDiscoveryView {
        operation_id: id.into(),
        reference: McpRef {
            id: server,
            revision,
        },
        state,
    })
}
/// Unique operation identity is never reused for a network request, even after unknown outcome.
pub async fn claim_discovery(
    tx: &mut Transaction<'_>,
    p: &str,
    r: &DiscoverMcpTools,
) -> anyhow::Result<()> {
    let changed=sqlx::query("insert into mcp_discovery_intents(operation_id,server_id,principal_id,revision,state) select $1,$2,$3,$4,'pending' where not exists(select 1 from mcp_discovery_intents where principal_id=$3 and server_id=$2 and state='pending') on conflict(operation_id) do nothing")
        .bind(&r.operation_id).bind(&r.reference.id).bind(p).bind(r.reference.revision).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    anyhow::ensure!(
        changed == 1,
        "Discovery already accepted or this server has a discovery in progress; inspect state rather than replay."
    );
    let changed = sqlx::query("update mcp_server_settings set discovery='\"pending\"' where principal_id=$1 and id=$2 and revision=$3 and deleted=false")
        .bind(p).bind(&r.reference.id).bind(r.reference.revision).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    anyhow::ensure!(changed == 1, RevisionConflict);
    Ok(())
}
pub async fn settle_discovery(
    tx: &mut Transaction<'_>,
    p: &str,
    r: &DiscoverMcpTools,
    tools: Option<&[McpToolSummary]>,
) -> anyhow::Result<()> {
    let settled = sqlx::query("update mcp_discovery_intents set state=$1 where operation_id=$2 and principal_id=$3 and server_id=$4 and revision=$5 and state='pending'")
        .bind(if tools.is_some(){"confirmed"}else{"unknown"}).bind(&r.operation_id).bind(p).bind(&r.reference.id).bind(r.reference.revision).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    if settled == 0 {
        return Ok(());
    }
    if let Some(tools) = tools {
        let previous = load(tx, p, &r.reference.id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("MCP missing."))?;
        // Changed discovery invalidates admitted schemas and grants. Never grants new tools.
        let changed = previous.tools != tools;
        let published = sqlx::query("update mcp_server_settings set tools=$1,discovery='\"confirmed\"',revision=revision+$2,granted_tools=case when $2=1 then '[]' else granted_tools end where principal_id=$3 and id=$4 and revision=$5 and deleted=false")
            .bind(serde_json::to_string(tools)?).bind(if changed{1i64}else{0}).bind(p).bind(&r.reference.id).bind(r.reference.revision).execute(&mut **tx.transaction_mut()).await?.rows_affected();
        anyhow::ensure!(published == 1, RevisionConflict);
    } else {
        sqlx::query("update mcp_server_settings set discovery='\"unknown\"' where principal_id=$1 and id=$2 and revision=$3 and deleted=false")
            .bind(p).bind(&r.reference.id).bind(r.reference.revision).execute(&mut **tx.transaction_mut()).await?;
    }
    Ok(())
}
pub async fn remove(tx: &mut Transaction<'_>, p: &str, r: &McpRef) -> anyhow::Result<()> {
    let changed=sqlx::query("update mcp_server_settings set revision=revision+1,deleted=true,enabled=false,granted_tools='[]',definition='{}',tools='[]' where principal_id=$1 and id=$2 and revision=$3 and deleted=false")
        .bind(p).bind(&r.id).bind(r.revision).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    anyhow::ensure!(changed == 1, RevisionConflict);
    invalidate_discovery(tx, p, &r.id).await?;
    Ok(())
}
async fn invalidate_discovery(tx: &mut Transaction<'_>, p: &str, id: &str) -> anyhow::Result<()> {
    sqlx::query("update mcp_discovery_intents set state='unknown' where principal_id=$1 and server_id=$2 and state='pending'")
        .bind(p).bind(id).execute(&mut **tx.transaction_mut()).await?;
    Ok(())
}
/// Daemon startup: interrupted discovery is unknown, never relaunched.
pub async fn reconcile(database: &crate::storage::db::Database) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    sqlx::query("update mcp_discovery_intents set state='unknown' where state='pending'")
        .execute(&mut **tx.transaction_mut())
        .await?;
    sqlx::query(
        "update mcp_server_settings set discovery='\"unknown\"' where discovery='\"pending\"'",
    )
    .execute(&mut **tx.transaction_mut())
    .await?;
    tx.commit().await
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn discovery_never_grants_and_same_id_cannot_replay_after_crash() {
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
        let view = save(
            &mut tx,
            "owner",
            &SaveMcpServer {
                expected_revision: None,
                definition: McpDefinition {
                    id: "m".into(),
                    label: "MCP".into(),
                    transport: McpTransport::StreamableHttp {
                        endpoint: "https://example.test/mcp".into(),
                        bearer: None,
                    },
                },
            },
        )
        .await
        .unwrap();
        assert!(!view.enabled);
        assert!(view.granted_tools.is_empty());
        let r = DiscoverMcpTools {
            reference: view.reference,
            operation_id: "op".into(),
        };
        claim_discovery(&mut tx, "owner", &r).await.unwrap();
        tx.commit().await.unwrap();
        reconcile(&db).await.unwrap();
        let mut tx = db.write_transaction().await.unwrap();
        assert!(claim_discovery(&mut tx, "owner", &r).await.is_err());
        let r = DiscoverMcpTools {
            operation_id: "op2".into(),
            ..r
        };
        claim_discovery(&mut tx, "owner", &r).await.unwrap();
        let tool = McpToolSummary {
            server_id: "m".into(),
            name: "echo".into(),
            description: "Echo".into(),
            input_schema: serde_json::json!({"type":"object"}),
        };
        settle_discovery(&mut tx, "owner", &r, Some(&[tool]))
            .await
            .unwrap();
        let view = load(&mut tx, "owner", "m").await.unwrap().unwrap();
        assert!(view.granted_tools.is_empty());
        assert_eq!(view.reference.revision, 2);
        assert!(!view.enabled);
        let old = DiscoverMcpTools {
            reference: view.reference.clone(),
            operation_id: "old".into(),
        };
        claim_discovery(&mut tx, "owner", &old).await.unwrap();
        let overlap = DiscoverMcpTools {
            operation_id: "overlap".into(),
            ..old.clone()
        };
        assert!(claim_discovery(&mut tx, "owner", &overlap).await.is_err());
        let disabled = configure(
            &mut tx,
            "owner",
            &ConfigureMcpServer {
                reference: view.reference.clone(),
                enabled: false,
                granted_tools: vec![],
            },
        )
        .await
        .unwrap();
        assert_eq!(disabled.discovery, DiscoveryState::Unknown);
        assert_eq!(
            discovery(&mut tx, "owner", "old").await.unwrap().state,
            DiscoveryState::Unknown
        );
        let enabled = configure(
            &mut tx,
            "owner",
            &ConfigureMcpServer {
                reference: disabled.reference,
                enabled: true,
                granted_tools: vec![],
            },
        )
        .await
        .unwrap();
        let new = DiscoverMcpTools {
            reference: enabled.reference,
            operation_id: "new".into(),
        };
        claim_discovery(&mut tx, "owner", &new).await.unwrap();
        settle_discovery(&mut tx, "owner", &new, Some(&view.tools))
            .await
            .unwrap();
        settle_discovery(&mut tx, "owner", &old, None)
            .await
            .unwrap();
        assert_eq!(
            load(&mut tx, "owner", "m")
                .await
                .unwrap()
                .unwrap()
                .discovery,
            DiscoveryState::Confirmed
        );
        tx.commit().await.unwrap();
        let mut tx = db.write_transaction().await.unwrap();
        let current = load(&mut tx, "owner", "m").await.unwrap().unwrap();
        let r = DiscoverMcpTools {
            reference: current.reference,
            operation_id: "superseded".into(),
        };
        claim_discovery(&mut tx, "owner", &r).await.unwrap();
        configure(
            &mut tx,
            "owner",
            &ConfigureMcpServer {
                reference: r.reference.clone(),
                enabled: false,
                granted_tools: vec![],
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        // Reconfiguring retired the pending discovery, so its late result
        // publishes nothing.
        let mut tx = db.write_transaction().await.unwrap();
        settle_discovery(&mut tx, "owner", &r, Some(&[]))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let mut tx = db.transaction().await.unwrap();
        let view = load(&mut tx, "owner", "m").await.unwrap().unwrap();
        assert_eq!(view.discovery, DiscoveryState::Unknown);
        assert_eq!(view.reference.revision, r.reference.revision + 1);
        assert_ne!(
            discovery(&mut tx, "owner", "superseded")
                .await
                .unwrap()
                .state,
            DiscoveryState::Confirmed
        );
        tx.commit().await.unwrap();
    }
}
