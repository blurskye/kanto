//! Exported-tool credential concurrency and rotation through the real runtime.
use crate::storage::db::test_support::Fixture;
use kanto_contracts::providers::wire::ToolCall;
use kanto_contracts::runs::access::AccessScope;
use serde_json::json;
#[path = "../project/effect_tests/accepted_fixture.rs"]
mod accepted_fixture;
mod in_flight_export;
#[path = "../project/effect_tests/original_fixture.rs"]
mod original_fixture;
fn call(name: &str, arguments: serde_json::Value) -> ToolCall {
    ToolCall {
        id: "call".into(),
        name: name.into(),
        arguments,
    }
}

static DIFFERENT_ACCOUNTS: in_flight_export::InFlightExport =
    in_flight_export::InFlightExport::new();
static SAME_ACCOUNT: in_flight_export::InFlightExport = in_flight_export::InFlightExport::new();
static ROTATING: in_flight_export::InFlightExport =
    in_flight_export::InFlightExport::rotating("rotated-");

// Two accounts, each bound to one provider-exported tool, and a running
// full-access run that pinned both bindings at admission.
async fn exported_tools_fixture() -> (Fixture, original_fixture::Original) {
    let fixture = Fixture::sqlite().await;
    let original = original_fixture::Original::new(&fixture).await;
    accepted_fixture::connect_file_account_as(
        &original.resources,
        &original.caller,
        "other",
        "other-account-connect",
    )
    .await;
    for (tool, account) in [
        ("custom__probe_one", "fixture"),
        ("custom__probe_two", "other"),
    ] {
        crate::storage::db::queries::providers::upsert_tool_binding(
            &fixture.database,
            &crate::providers::accounts::ProviderToolBinding {
                tool_name: tool.into(),
                provider_id: "custom".into(),
                account_id: account.into(),
                enabled: true,
                authorization_policy: "account_enabled".into(),
            },
            1,
        )
        .await
        .unwrap();
    }
    original
        .running(AccessScope::FullAccess, "run-exported")
        .await;
    (fixture, original)
}

#[tokio::test]
async fn registry_offers_only_default_provider_web_tools_in_workspace_write() {
    use crate::providers::accounts::{ProviderAccount, ProviderToolBinding};
    use crate::storage::db::queries::providers;
    let fixture = Fixture::sqlite().await;
    let original = original_fixture::Original::new(&fixture).await;
    let database = &fixture.database;
    let resources = &original.resources;
    let account = ProviderAccount {
        region: String::new(),
        method: "coding_plan".into(),
        id: "web-fixture".into(),
        provider_id: "zai".into(),
        label: "Web fixture".into(),
        enabled: true,
        credential_present: true,
    };
    crate::credentials::service::upsert_account(
        database,
        &resources.credentials,
        &account,
        Some("fixture-only"),
        1,
    )
    .await
    .unwrap();
    providers::claim_account_scope(database, "owner", &account.id)
        .await
        .unwrap();
    let observation = crate::providers::accounts::observation::Observation {
        model_revision: 0,
        models: Vec::new(),
        usage: kanto_contracts::providers::usage::ProviderUsage {
            subscription_quota: kanto_contracts::providers::quota::Status::Unavailable,
            payg: kanto_contracts::providers::payg::Status::Unavailable,
        },
        cached_at: 1,
        account_label: None,
    };
    // Only discovery eligibility is needed; the cached definitions avoid remote calls.
    providers::publish_account_observation(
        database,
        "owner",
        &account.id,
        &serde_json::to_string(&observation).unwrap(),
        0,
        true,
    )
    .await
    .unwrap();
    let mut tools = crate::providers::adapters::find_adapter("google", "gemini_signin")
        .unwrap()
        .exported_tools();
    assert_eq!(tools.len(), 2);
    for tool in &mut tools {
        tool.definition.name = match tool.presentation {
            kanto_contracts::tools::ToolPresentationKind::Search => "zai__web_search",
            _ => "zai__web_reader",
        }
        .into();
    }
    let mut other = tools[0].clone();
    other.definition.name = "zai__inspect".into();
    tools.push(other);
    for tool in &tools {
        providers::upsert_tool_binding(
            database,
            &ProviderToolBinding {
                tool_name: tool.definition.name.clone(),
                provider_id: account.provider_id.clone(),
                account_id: account.id.clone(),
                enabled: true,
                authorization_policy: "account_enabled".into(),
            },
            1,
        )
        .await
        .unwrap();
    }
    let pins = super::capture_accounts(database, "owner").await.unwrap();
    let revision = pins["zai__web_search"].2;
    let key = serde_json::to_string(&(
        super::catalog_namespace(),
        "owner",
        "zai",
        &account.id,
        revision,
    ))
    .unwrap();
    super::DYNAMIC_CATALOGS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .insert(key.clone(), (std::time::Instant::now(), tools));
    for scope in [
        AccessScope::ReadOnly,
        AccessScope::WorkspaceWrite,
        AccessScope::FullAccess,
    ] {
        let run = format!("web-{}", scope.as_str());
        let mut request = original.running(scope, &run).await;
        assert_eq!(request.tool_accounts, pins);
        for name in ["zai__web_search", "zai__web_reader", "zai__inspect"] {
            let guard = super::ExportedDispatch {
                database: database.clone(),
                run: run.clone(),
                chat: 1,
                tool: name.into(),
                pin: pins[name].clone(),
                authority: None,
            };
            let authorized =
                crate::configuration::network::HttpDispatchGuard::authorize(&guard).await;
            assert_eq!(
                authorized.is_ok(),
                scope == AccessScope::FullAccess
                    || (scope == AccessScope::WorkspaceWrite && name != "zai__inspect"),
                "{scope:?}: {name}: {authorized:?}"
            );
        }
        request.preferred_provider_id = Some("zai".into());
        let tools = crate::tools::registry::declared_tools(
            database,
            &resources.credentials,
            &resources.handles.provider_operations,
            &request,
        )
        .await
        .unwrap();
        assert!(!tools
            .direct
            .iter()
            .chain(&tools.deferred)
            .any(|tool| crate::tools::registry::is_provider_search(&tool.name)));
        for name in ["web_search", "zai__web_reader"] {
            assert_eq!(
                tools.direct.iter().any(|tool| tool.name == name),
                scope != AccessScope::ReadOnly,
                "{scope:?}: {name}"
            );
        }
        assert!(!tools.direct.iter().any(|tool| tool.name == "web_fetch"));
        assert_eq!(
            tools
                .deferred
                .iter()
                .any(|tool| tool.name == "zai__inspect"),
            scope == AccessScope::FullAccess
        );
        // A disallowed reader must leave the native fetch available.
        request.allowed_tools = Some(vec!["web_fetch".into(), "web_search".into()]);
        let tools = crate::tools::registry::declared_tools(
            database,
            &resources.credentials,
            &resources.handles.provider_operations,
            &request,
        )
        .await
        .unwrap()
        .all();
        assert_eq!(
            tools.iter().any(|tool| tool.name == "web_fetch"),
            scope != AccessScope::ReadOnly
        );
        crate::runs::lifecycle::settle(
            database,
            &run,
            crate::runs::lifecycle::TerminalStatus::Interrupted,
            Some("Declaration fixture finished."),
        )
        .await
        .unwrap();
    }
    super::DYNAMIC_CATALOGS
        .get()
        .unwrap()
        .lock()
        .unwrap()
        .remove(&key);
    finish_exported_tools_fixture(fixture, original).await;
}

// One exported tool call on its own task, so a test can watch it from outside.
fn spawn_exported(
    fixture: &Fixture,
    original: &original_fixture::Original,
    adapter: &'static dyn crate::providers::adapter::ProviderAdapter,
    tool: &'static str,
) -> tokio::task::JoinHandle<anyhow::Result<kanto_contracts::tools::ProjectToolResult>> {
    let database = fixture.database.clone();
    let credentials = original.resources.credentials.clone();
    let operation = original.resources.handles.provider_operations.clone();
    tokio::spawn(async move {
        crate::tools::exported::execute_inner(
            &database,
            &credentials,
            &operation,
            adapter,
            "run-exported",
            1,
            &call(tool, json!({})),
        )
        .await
    })
}

async fn finish_exported_tools_fixture(fixture: Fixture, original: original_fixture::Original) {
    assert_eq!(original.resources.handles.lifecycle.outstanding(), 0);
    assert!(original
        .resources
        .shutdown_owned_work(std::time::Duration::from_secs(5))
        .await
        .clean());
    std::fs::remove_dir_all(&fixture.root).unwrap();
}

#[tokio::test]
async fn catalog_skips_unrelated_accounts_and_static_tools_do_not_take_refresh_locks() {
    let (fixture, original) = exported_tools_fixture().await;
    let lock = original.resources.credentials.lock_account("fixture").await;
    let pins = std::collections::BTreeMap::from([(
        "gemini_subscription__web_search".into(),
        ("google".into(), "unavailable".into(), 1),
    )]);
    let catalog = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        super::catalog_accounts_for(
            &fixture.database,
            &original.resources.credentials,
            &original.resources.handles.provider_operations,
            "owner",
            Some(&pins),
        ),
    )
    .await
    .expect("unrelated accounts must not delay pinned tool setup")
    .unwrap();
    assert!(catalog
        .iter()
        .all(|(adapter, _, _)| adapter.spec().id == "google"));
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        super::catalog_accounts(
            &fixture.database,
            &original.resources.credentials,
            &original.resources.handles.provider_operations,
            "owner",
        ),
    )
    .await
    .expect("static account enumeration must not acquire its refresh lock")
    .unwrap();
    drop(lock);
    finish_exported_tools_fixture(fixture, original).await;
}

// Tool calls for different accounts are in flight at the same moment, and no
// call holds the runtime-wide credential boundary while it runs.
#[tokio::test]
async fn exported_tool_calls_for_different_accounts_run_concurrently() {
    let (fixture, original) = exported_tools_fixture().await;
    let adapter: &'static in_flight_export::InFlightExport = &DIFFERENT_ACCOUNTS;
    let mut one = spawn_exported(&fixture, &original, adapter, "custom__probe_one");
    let mut two = spawn_exported(&fixture, &original, adapter, "custom__probe_two");
    tokio::select! {
        permit = adapter.entered.acquire_many(2) => permit.unwrap().forget(),
        early = &mut one => panic!("a tool call ended before reaching its provider: {early:?}"),
        early = &mut two => panic!("a tool call ended before reaching its provider: {early:?}"),
        _ = tokio::time::sleep(std::time::Duration::from_secs(20)) => {
            panic!("tool calls for different accounts must be in flight together")
        }
    }
    assert!(
        original
            .resources
            .handles
            .provider_operations
            .try_lock()
            .is_ok(),
        "a tool call in flight must not hold the runtime-wide credential boundary"
    );
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        crate::tools::exported::definitions(
            &fixture.database,
            &original.resources.credentials,
            &original.resources.handles.provider_operations,
            "owner",
            &crate::tools::exported::capture_accounts(&fixture.database, "owner")
                .await
                .unwrap(),
        ),
    )
    .await
    .expect("preparing declared tools must not wait for unrelated in-flight tools")
    .unwrap();
    adapter.release.add_permits(2);
    assert_eq!(one.await.unwrap().unwrap().output, "done");
    assert_eq!(two.await.unwrap().unwrap().output, "done");
    finish_exported_tools_fixture(fixture, original).await;
}

// One account's credential is never refreshed twice at once: a second call for
// the same account waits for the first instead of failing.
#[tokio::test]
async fn a_second_exported_tool_call_for_the_same_account_waits_for_the_first() {
    let (fixture, original) = exported_tools_fixture().await;
    let adapter: &'static in_flight_export::InFlightExport = &SAME_ACCOUNT;
    let first = spawn_exported(&fixture, &original, adapter, "custom__probe_one");
    reaches_provider(adapter).await;
    let mut second = spawn_exported(&fixture, &original, adapter, "custom__probe_one");
    tokio::select! {
        _ = adapter.entered.acquire() => panic!("the second call must wait for the first"),
        early = &mut second => panic!("the second call must wait, not end: {early:?}"),
        _ = tokio::time::sleep(std::time::Duration::from_millis(500)) => {}
    }
    adapter.release.add_permits(1);
    assert_eq!(first.await.unwrap().unwrap().output, "done");
    reaches_provider(adapter).await;
    adapter.release.add_permits(1);
    assert_eq!(second.await.unwrap().unwrap().output, "done");
    finish_exported_tools_fixture(fixture, original).await;
}

async fn reaches_provider(adapter: &in_flight_export::InFlightExport) {
    tokio::time::timeout(
        std::time::Duration::from_secs(20),
        adapter.entered.acquire(),
    )
    .await
    .expect("the call must reach its provider")
    .unwrap()
    .forget();
}

// A tool that rotates the account's credential stores only that credential, and
// no edit or deletion of the account lands while it runs. When storing the
// rotation fails the account keeps the credential it had, and the secret the
// failed store left in custody is removed by the next startup's sweep.
