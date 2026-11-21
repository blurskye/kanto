//! Original issued caller + real existing writer/lifecycle regressions.
use super::*;
use crate::storage::db::queries::configuration::writer_tests as fixture_queries;
use std::{path::PathBuf, time::Duration};

struct Fixture {
    root: PathBuf,
    resources: RuntimeResources,
    caller: AuthenticatedCaller,
    token: String,
}
impl Fixture {
    async fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "kanto-configuration-writer-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&root).unwrap();
        // Real file permits reads while the original BEGIN IMMEDIATE writer is
        // held. An in-memory shared-cache lock is not the production wait race.
        let url = format!("sqlite://{}", root.join("fixture.sqlite3").display());
        let store = crate::storage::installed::DurableStore::connect_at(&url, &root)
            .await
            .unwrap();
        store
            .identity()
            .create_initial_admin("owner", "owner", "fixture", now())
            .await
            .unwrap();
        let resources = RuntimeResources::from_store(store, &root).unwrap();
        let session = resources
            .store
            .identity()
            .issue_session("owner", now())
            .await
            .unwrap();
        let caller = AuthenticatedCaller::from_session(resources.clone(), session.token.clone())
            .await
            .unwrap();
        Self {
            root,
            resources,
            caller,
            token: session.token,
        }
    }
    fn database(&self) -> &Database {
        &self.resources.store.database
    }
    async fn original(&self) -> (i64, String) {
        queries::configuration::load(self.database()).await.unwrap()
    }
    async fn value(&self) -> Configuration {
        load(self.database(), self.caller.principal())
            .await
            .unwrap()
    }
    async fn fresh(&self) -> AuthenticatedCaller {
        let session = self
            .resources
            .store
            .identity()
            .issue_session("owner", now())
            .await
            .unwrap();
        AuthenticatedCaller::from_session(self.resources.clone(), session.token)
            .await
            .unwrap()
    }
    async fn device(
        &self,
    ) -> (
        AuthenticatedCaller,
        crate::machines::DeviceAuthority,
        String,
    ) {
        let machines = self.resources.store.machines();
        let invitation = "invite_AAAAAAAAAAAAAAAAAAAAAA";
        let device = "dev_AAAAAAAAAAAAAAAAAAAAAA";
        let endpoint = "a".repeat(64);
        let time = now();
        machines
            .create_pairing_invitation(
                self.caller.principal(),
                invitation,
                &crate::machines::secret_hash(&[1; 32]),
                time + 60,
                time,
            )
            .await
            .unwrap();
        machines
            .pair_device(
                invitation,
                &[1; 32],
                &endpoint,
                device,
                "Fixture phone",
                &[3; 32],
                time,
            )
            .await
            .unwrap();
        let authority = machines
            .authenticate_device_authority(&endpoint, device, &[3; 32], time)
            .await
            .unwrap();
        let caller = AuthenticatedCaller::from_device(self.resources.clone(), authority.clone())
            .await
            .unwrap();
        (caller, authority, device.into())
    }
    fn finish(self) {
        let Self {
            root,
            resources,
            caller,
            token,
        } = self;
        drop(token);
        drop(caller);
        drop(resources);
        std::fs::remove_dir_all(root).unwrap();
    }
}
fn now() -> i64 {
    i64::try_from(crate::storage::unix_timestamp().unwrap()).unwrap()
}

type Saved = anyhow::Result<Configuration>;
async fn waiting_save(
    f: &Fixture,
    caller: AuthenticatedCaller,
    value: Configuration,
) -> tokio::task::JoinHandle<Saved> {
    let resources = f.resources.clone();
    let mut task = tokio::spawn(async move { save_verified(&resources, &caller, value).await });
    // The test holds SQLite's real writer. Saving cannot complete until it is released.
    assert!(tokio::time::timeout(Duration::from_millis(100), &mut task)
        .await
        .is_err());
    task
}
async fn joined(task: tokio::task::JoinHandle<Saved>) -> Saved {
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_session_revocation_while_waiting_is_denied_and_new_login_cannot_revive_it() {
    let f = Fixture::new().await;
    let original = f.original().await;
    let mut value = f.value().await;
    value.preferences.custom_instructions = " retained 日本 e\u{301}\r\n\r\nlast\n".into();
    let retained = value.clone();
    let mut writer = f.database().write_transaction().await.unwrap();
    let task = waiting_save(&f, f.caller.clone(), value).await;
    assert!(
        !task.is_finished(),
        "original writer still holds publication"
    );
    fixture_queries::revoke_session_in(&mut writer, &f.token, false).await;
    writer.commit().await.unwrap();
    let fresh = f.fresh().await;
    assert_eq!(fresh.principal(), f.caller.principal());
    assert!(joined(task).await.is_err());
    assert_eq!(
        f.original().await,
        original,
        "no payload or revision changed"
    );
    assert!(save_verified(&f.resources, &f.caller, retained.clone())
        .await
        .is_err());
    let saved = save_verified(&f.resources, &fresh, retained.clone())
        .await
        .unwrap();
    assert_eq!(saved.preferences, retained.preferences);
    drop(fresh);
    f.finish();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exact_session_row_aba_behind_writer_does_not_revive_original_epoch() {
    let f = Fixture::new().await;
    let original = f.original().await;
    let value = f.value().await;
    let mut writer = f.database().write_transaction().await.unwrap();
    let task = waiting_save(&f, f.caller.clone(), value.clone()).await;
    fixture_queries::revoke_session_in(&mut writer, &f.token, true).await;
    writer.commit().await.unwrap();
    let current = f
        .resources
        .store
        .identity()
        .authenticate(&f.token, now())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        &current,
        f.caller.principal(),
        "equal current row is not captured authority"
    );
    assert!(joined(task).await.is_err());
    assert_eq!(f.original().await, original);
    // A freshly authenticated proof captures the NEW epoch; original stays dead.
    let fresh = AuthenticatedCaller::from_session(f.resources.clone(), f.token.clone())
        .await
        .unwrap();
    save_verified(&f.resources, &fresh, value).await.unwrap();
    assert!(f.caller.verify().await.is_err());
    drop(fresh);
    f.finish();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn role_revocation_role_aba_and_enabled_aba_after_wait_do_not_publish() {
    for change in ["role-revoke", "role-aba", "enabled-aba"] {
        let f = Fixture::new().await;
        let original = f.original().await;
        let value = f.value().await;
        let mut writer = f.database().write_transaction().await.unwrap();
        let task = waiting_save(&f, f.caller.clone(), value).await;
        match change {
            "role-revoke" => fixture_queries::role_in(&mut writer, "owner", "user").await,
            "role-aba" => {
                fixture_queries::role_in(&mut writer, "owner", "user").await;
                fixture_queries::role_in(&mut writer, "owner", "admin").await;
            }
            _ => {
                fixture_queries::enabled_in(&mut writer, "owner", false).await;
                fixture_queries::enabled_in(&mut writer, "owner", true).await;
            }
        }
        writer.commit().await.unwrap();
        assert!(joined(task).await.is_err(), "{change}");
        assert_eq!(f.original().await, original, "{change}");
        if change == "role-revoke" {
            let current = f
                .resources
                .store
                .identity()
                .authenticate(&f.token, now())
                .await
                .unwrap()
                .unwrap();
            assert!(!current.is_admin());
            assert!(load(f.database(), &current).await.is_err());
            assert!(
                AuthenticatedCaller::from_session(f.resources.clone(), f.token.clone())
                    .await
                    .is_err()
            );
            let mut writer = f.database().write_transaction().await.unwrap();
            fixture_queries::role_in(&mut writer, "owner", "admin").await;
            writer.commit().await.unwrap();
        }
        assert!(
            f.caller.verify().await.is_err(),
            "restored role cannot revive original"
        );
        let fresh = f.fresh().await;
        save_verified(&f.resources, &fresh, f.value().await)
            .await
            .unwrap();
        drop(fresh);
        f.finish();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paired_device_revocation_and_disable_enable_aba_use_actual_original_device_proof() {
    for aba in [false, true] {
        let f = Fixture::new().await;
        let (caller, authority, device) = f.device().await;
        let original = f.original().await;
        let value = f.value().await;
        let mut writer = f.database().write_transaction().await.unwrap();
        let task = waiting_save(&f, caller.clone(), value.clone()).await;
        if aba {
            fixture_queries::device_enabled_in(&mut writer, &device, false).await;
            fixture_queries::device_enabled_in(&mut writer, &device, true).await;
        } else {
            fixture_queries::device_revoke_in(&mut writer, &device).await;
        }
        writer.commit().await.unwrap();
        assert!(joined(task).await.is_err());
        assert_eq!(f.original().await, original);
        assert!(save_verified(&f.resources, &caller, value.clone())
            .await
            .is_err());
        if aba {
            authority.revalidate().await.unwrap(); // final row is genuinely active
            let fresh = AuthenticatedCaller::from_device(f.resources.clone(), authority.clone())
                .await
                .unwrap();
            save_verified(&f.resources, &fresh, value).await.unwrap();
            drop(fresh);
        } else {
            assert!(authority.revalidate().await.is_err());
        }
        drop(caller);
        drop(authority);
        f.finish();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn different_runtime_lifecycle_and_custody_are_not_a_configuration_authority() {
    let f = Fixture::new().await;
    let other = Fixture::new().await;
    let original = f.original().await;
    let foreign_original = other.original().await;
    let value = f.value().await;
    assert!(save_verified(&other.resources, &f.caller, value.clone())
        .await
        .is_err());
    let mut wrong_lifecycle = f.resources.clone();
    wrong_lifecycle.handles.lifecycle = other.resources.handles.lifecycle.clone();
    assert!(save_verified(&wrong_lifecycle, &f.caller, value.clone())
        .await
        .is_err());
    let mut wrong_custody = f.resources.clone();
    wrong_custody.credentials = other.resources.credentials.clone();
    assert!(save_verified(&wrong_custody, &f.caller, value)
        .await
        .is_err());
    assert_eq!(f.original().await, original);
    assert_eq!(other.original().await, foreign_original);
    drop(wrong_custody);
    drop(wrong_lifecycle);
    other.finish();
    f.finish();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn runtime_stop_while_waiting_denies_publication_but_isolated_runtime_remains_authorized() {
    let f = Fixture::new().await;
    let other = Fixture::new().await;
    let original = f.original().await;
    let value = f.value().await;
    let writer = f.database().write_transaction().await.unwrap();
    let task = waiting_save(&f, f.caller.clone(), value).await;
    f.resources.handles.lifecycle.request_stop();
    writer.rollback().await.unwrap();
    assert!(joined(task).await.is_err());
    assert_eq!(f.original().await, original);
    save_verified(&other.resources, &other.caller, other.value().await)
        .await
        .unwrap();
    other.finish();
    f.finish();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revision_change_by_original_writer_is_conflict_without_legacy_merge_overwrite() {
    let f = Fixture::new().await;
    let mut stale = f.value().await;
    stale.machine_name = None; // old client cannot erase a concurrent rename
    stale.preferences.custom_instructions = "retained losing edit\r\n".into();
    let mut winner = stale.clone();
    winner.machine_name = Some("Winner machine".into());
    winner.preferences.custom_instructions = " winning 日本\r\n末\n".into();
    let (expected, payload) = prepare_payload(&mut winner).unwrap();
    let mut writer = f.database().write_transaction().await.unwrap();
    let task = waiting_save(&f, f.caller.clone(), stale.clone()).await;
    f.caller.verify_in_transaction(&mut writer).await.unwrap();
    assert_eq!(
        queries::configuration::save_in(&mut writer, winner.revision, &payload, expected)
            .await
            .unwrap(),
        1
    );
    f.caller.verify_in_transaction(&mut writer).await.unwrap();
    writer.commit().await.unwrap();
    let error = joined(task).await.unwrap_err();
    assert!(matches!(
        error.downcast_ref::<Failure>(),
        Some(Failure::Conflict)
    ));
    assert_eq!(f.value().await, winner);
    assert_eq!(
        stale.preferences.custom_instructions,
        "retained losing edit\r\n"
    );
    assert_eq!(f.original().await, (winner.revision, payload));
    f.finish();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_verified_saves_have_one_revision_winner_and_no_lost_update() {
    let f = Fixture::new().await;
    let mut left = f.value().await;
    left.preferences.display_name = "left".into();
    let mut right = left.clone();
    right.preferences.display_name = "right".into();
    let (left_result, right_result) = tokio::join!(
        save_verified(&f.resources, &f.caller, left),
        save_verified(&f.resources, &f.caller, right),
    );
    let (winner, loser) = match (left_result, right_result) {
        (Ok(winner), Err(loser)) | (Err(loser), Ok(winner)) => (winner, loser),
        _ => panic!("exactly one CAS must win"),
    };
    assert!(matches!(
        loser.downcast_ref::<Failure>(),
        Some(Failure::Conflict)
    ));
    assert_eq!(f.value().await, winner);
    f.finish();
}

#[tokio::test]
async fn authenticated_scoped_save_preserves_exact_text_disabled_roles_pins_memory_and_absent_budget(
) {
    let f = Fixture::new().await;
    let memory = queries::settings_context_memory::settings(f.database(), "owner")
        .await
        .unwrap();
    assert!(!memory.settings.mode.enabled());
    let mut value = f.value().await;
    value.machine_name = Some("Exact machine".into());
    value.preferences.display_name = " 日本 e\u{301}\r\n末\n".into();
    value.preferences.custom_instructions = "  日本語 e\u{301}\r\n\r\nlast\n".into();
    value.preferences.subagents_enabled = false;
    value.preferences.chat_budget = None;
    value.preferences.instruction_bundles =
        vec![kanto_contracts::extension_settings::ExtensionRef {
            id: "explicit".into(),
            revision: 9,
        }];
    let pin = kanto_contracts::providers::pools::ModelSelection::Direct {
        provider_id: "removed-provider".into(),
        account_id: "exact-disabled-account".into(),
        model_id: "exact/removed-model".into(),
        protocol: kanto_contracts::providers::catalog::ModelProtocol::OpenAiCompatible,
    };
    value.agents.push(StoredAgent {
        tools: None,
        id: "disabled-kept".into(),
        name: "Kept 日本".into(),
        is_main_agent: false,
        is_subagent: false,
        description: " exact\r\n".into(),
        icon: String::new(),
        provider: "removed-provider".into(),
        model: "exact/removed-model".into(),
        default_thinking_variant: "unavailable-exact".into(),
        prompt: " agent 字\r\n\n末\n".into(),
        tail: Some(kanto_contracts::configuration::TailFile {
            path: "日本/尾.md".into(),
            every_turns: 10,
        }),
        model_selection: Some(pin.clone()),
    });
    value.default_runtime = Some(DefaultRuntimeSelection {
        agent_id: "disabled-kept".into(),
        provider_id: "removed-provider".into(),
        model_id: "exact/removed-model".into(),
        thinking_variant: kanto_contracts::providers::ThinkingVariant::Default,
        model_selection: Some(pin),
    });
    let first = save_verified(&f.resources, &f.caller, value).await.unwrap();
    let mut scoped = first.clone();
    scoped.machine_name = None;
    scoped.preferences.editor.vim_mode = true;
    let saved = save_verified(&f.resources, &f.caller, scoped)
        .await
        .unwrap();
    let mut expected = first;
    expected.revision += 1;
    expected.preferences.editor.vim_mode = true;
    assert_eq!(
        saved, expected,
        "only revision and explicitly edited Vim preference changed"
    );
    assert_eq!(f.value().await, expected);
    assert_eq!(
        queries::settings_context_memory::settings(f.database(), "owner")
            .await
            .unwrap(),
        memory
    );
    assert!(saved.preferences.chat_budget.is_none());
    assert_eq!(
        saved.preferences.custom_instructions.as_bytes(),
        b"  \xe6\x97\xa5\xe6\x9c\xac\xe8\xaa\x9e e\xcc\x81\r\n\r\nlast\n"
    );
    f.finish();
}

#[tokio::test]
async fn invalid_payloads_do_not_mutate_revision_or_unrelated_bytes() {
    let f = Fixture::new().await;
    let original = f.original().await;
    let value = f.value().await;
    let mut variants = Vec::new();
    for revision in [0, i64::MAX] {
        let mut bad = value.clone();
        bad.revision = revision;
        variants.push(bad);
    }
    let mut budget = value.clone();
    budget.preferences.chat_budget = Some(kanto_contracts::configuration::OrdinaryChatBudget {
        model_attempts: 0,
        tool_calls: 0,
        elapsed_seconds: 1,
    });
    variants.push(budget);
    let mut duplicate = value.clone();
    duplicate.preferences.instruction_bundles = vec![
            kanto_contracts::extension_settings::ExtensionRef {
                id: "same".into(),
                revision: 1
            };
            2
        ];
    variants.push(duplicate);
    let mut too_large = value.clone();
    too_large.preferences.custom_instructions = "字".repeat(256 * 1024);
    variants.push(too_large);
    for bad in variants {
        let error = save_verified(&f.resources, &f.caller, bad)
            .await
            .unwrap_err();
        assert!(matches!(
            error.downcast_ref::<Failure>(),
            Some(Failure::Invalid)
        ));
        assert_eq!(f.original().await, original);
    }
    f.finish();
}
