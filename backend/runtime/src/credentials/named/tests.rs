use super::*;
use crate::storage::db::{migrations::named_secrets, queries::identity};
struct Fixture {
    root: std::path::PathBuf,
    secrets: NamedSecrets,
    principal: Principal,
}
impl Fixture {
    async fn new() -> Self {
        let root = std::env::temp_dir().join(format!("kanto-named-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let db = Database::connect("sqlite::memory:").await.unwrap();
        identity::migrate(&db).await.unwrap();
        crate::storage::db::queries::projects::migrate_workspaces(&db)
            .await
            .unwrap();
        crate::storage::db::queries::conversations::migrate_chat_core(&db)
            .await
            .unwrap();
        crate::storage::db::queries::projects::migrate(&db)
            .await
            .unwrap();
        crate::storage::db::migrations::projects::migrate(&db)
            .await
            .unwrap();
        named_secrets::migrate(&db).await.unwrap();
        identity::create_initial_admin(&db, "owner", "owner", "hash", 1)
            .await
            .unwrap();
        let custody = CredentialCustody::open(&root, Default::default()).unwrap();
        custody
            .set_credential("provider.preserved", "provider-token-kept")
            .unwrap();
        Self {
            root,
            secrets: NamedSecrets::new(db, custody),
            principal: Principal::verified("owner".into(), "admin".into()),
        }
    }
    fn request(&self, expected: Option<i64>, value: Option<&str>) -> SaveSecretRequest {
        SaveSecretRequest {
            id: "named-id".into(),
            expected_revision: expected,
            definition: SecretDefinition {
                name: "Service credential".into(),
                project_id: None,
                expires_at: None,
                consumers: vec![consumer()],
            },
            replacement: value.map(|v| SecretInput::new(v.into())),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
fn consumer() -> SecretConsumer {
    SecretConsumer {
        kind: SecretConsumerKind::HookEnvironment,
        id: "hook-id".into(),
        slot: "SERVICE_TOKEN".into(),
    }
}

#[tokio::test]
async fn committed_resolution_audits_coalesce_to_one_secret_change() {
    let f = Fixture::new().await;
    let mut request = f.request(None, Some("protected value"));
    let mut second = consumer();
    second.slot = "SECOND_TOKEN".into();
    request.definition.consumers.push(second);
    let view = f.secrets.save(&f.principal, request, 1).await.unwrap();
    let mut events = f.secrets.database.signals().subscribe();
    f.secrets
        .resolve_environment(
            "owner",
            None,
            SecretConsumerKind::HookEnvironment,
            "hook-id",
            &[
                ("SERVICE_TOKEN".into(), view.reference.clone()),
                ("SECOND_TOKEN".into(), view.reference),
            ],
            2,
        )
        .await
        .unwrap();
    let event = events.try_recv().unwrap();
    assert_eq!(event.principal, "owner");
    assert_eq!(
        event.event,
        kanto_contracts::events::AppEvent::DataChanged {
            domain: kanto_contracts::events::ChangeDomain::Secrets,
        }
    );
    assert!(events.try_recv().is_err());
    assert_eq!(
        f.secrets
            .audit(&f.principal, "named-id", None)
            .await
            .unwrap()
            .entries
            .len(),
        3
    );
}

#[tokio::test]
async fn rolled_back_resolution_audit_publishes_nothing() {
    let f = Fixture::new().await;
    let view = f
        .secrets
        .save(&f.principal, f.request(None, Some("protected value")), 1)
        .await
        .unwrap();
    let mut events = f.secrets.database.signals().subscribe();
    assert!(f
        .secrets
        .resolve_environment(
            "owner",
            None,
            SecretConsumerKind::HookEnvironment,
            "hook-id",
            &[
                ("SERVICE_TOKEN".into(), view.reference.clone()),
                ("OTHER_TOKEN".into(), view.reference)
            ],
            2,
        )
        .await
        .is_err());
    assert_eq!(
        f.secrets
            .audit(&f.principal, "named-id", None)
            .await
            .unwrap()
            .entries
            .len(),
        1
    );
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn captured_binding_metadata_rechecks_without_custody_lock_or_resolution_audit() {
    let f = Fixture::new().await;
    let first = f
        .secrets
        .save(
            &f.principal,
            f.request(None, Some("captured fixture secret")),
            1,
        )
        .await
        .unwrap();
    let before = f
        .secrets
        .audit(&f.principal, "named-id", None)
        .await
        .unwrap()
        .entries
        .len();
    let held = f.secrets.custody.operations().lock().await;
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        f.secrets.authorize_environment(
            "owner",
            None,
            SecretConsumerKind::HookEnvironment,
            "hook-id",
            &[("SERVICE_TOKEN".into(), first.reference.clone())],
            2,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    drop(held);
    assert_eq!(
        f.secrets
            .audit(&f.principal, "named-id", None)
            .await
            .unwrap()
            .entries
            .len(),
        before,
        "metadata check is not a second plaintext resolution/use audit"
    );
    f.secrets
        .revoke(&f.principal, &first.reference, 3)
        .await
        .unwrap();
    let restored = f
        .secrets
        .save(
            &f.principal,
            f.request(Some(2), Some("replacement fixture")),
            4,
        )
        .await
        .unwrap();
    assert_eq!(
        f.secrets
            .authorize_environment(
                "owner",
                None,
                SecretConsumerKind::HookEnvironment,
                "hook-id",
                &[("SERVICE_TOKEN".into(), first.reference.clone())],
                5
            )
            .await,
        Err(Failure::Conflict)
    );
    assert!(f
        .secrets
        .authorize_environment(
            "owner",
            None,
            SecretConsumerKind::HookEnvironment,
            "hook-id",
            &[("SERVICE_TOKEN".into(), restored.reference.clone())],
            5
        )
        .await
        .is_ok());
    assert!(f
        .secrets
        .authorize_environment(
            "owner",
            None,
            SecretConsumerKind::HookEnvironment,
            "other",
            &[("SERVICE_TOKEN".into(), restored.reference)],
            5
        )
        .await
        .is_err());
}

#[tokio::test]
async fn exact_consumer_owner_and_revoked_references_deny_resolution() {
    let f = Fixture::new().await;
    let first = f
        .secrets
        .save(&f.principal, f.request(None, Some("value")), 1)
        .await
        .unwrap();
    let mut wrong = consumer();
    wrong.id = "different-hook".into();
    assert_eq!(
        f.secrets
            .resolve_for_consumer("owner", None, &first.reference, &wrong, 2)
            .await
            .unwrap_err(),
        Failure::Forbidden
    );
    let other = Principal::verified("unknown".into(), "admin".into());
    assert_eq!(
        f.secrets.list(&other, None, None, 2).await.unwrap_err(),
        Failure::Forbidden
    );
    assert_eq!(
        f.secrets
            .revoke(&other, &first.reference, 2)
            .await
            .unwrap_err(),
        Failure::Forbidden
    );
    let revoked = f
        .secrets
        .revoke(&f.principal, &first.reference, 2)
        .await
        .unwrap();
    assert_eq!(revoked.state, SecretState::Revoked);
    assert_eq!(
        f.secrets
            .resolve_for_consumer("owner", None, &revoked.reference, &consumer(), 3)
            .await
            .unwrap_err(),
        Failure::Forbidden
    );
    assert_eq!(
        f.secrets
            .save(&f.principal, f.request(Some(2), None), 4)
            .await
            .unwrap_err(),
        Failure::Invalid
    );
    let restored = f
        .secrets
        .save(&f.principal, f.request(Some(2), Some("fresh")), 4)
        .await
        .unwrap();
    f.secrets
        .delete(&f.principal, &restored.reference, 5)
        .await
        .unwrap();
    assert!(f
        .secrets
        .list(&f.principal, None, None, 6)
        .await
        .unwrap()
        .items
        .is_empty());
    assert!(!f
        .secrets
        .audit(&f.principal, "named-id", None)
        .await
        .unwrap()
        .entries
        .is_empty());
    assert!(f
        .secrets
        .save(&f.principal, f.request(None, Some("id-reuse")), 6)
        .await
        .is_err());
}
#[tokio::test]
async fn project_ownership_and_enabled_identity_are_current_not_captured() {
    let f = Fixture::new().await;
    crate::storage::db::queries::projects::upsert_workspace(
        &f.secrets.database,
        "directory",
        "owner",
        "Project",
        "/disposable",
        "1",
        "1",
    )
    .await
    .unwrap();
    let mut request = f.request(None, Some("value"));
    request.definition.project_id = Some("directory".into());
    let view = f.secrets.save(&f.principal, request, 1).await.unwrap();
    assert_eq!(
        f.secrets
            .resolve_for_consumer("owner", None, &view.reference, &consumer(), 2)
            .await
            .unwrap_err(),
        Failure::Forbidden
    );
    assert!(f
        .secrets
        .resolve_for_consumer("owner", Some("directory"), &view.reference, &consumer(), 2)
        .await
        .is_ok());
    crate::storage::db::queries::settings_fixtures::transfer_project(
        &f.secrets.database,
        "directory",
        "other",
    )
    .await;
    assert_eq!(
        f.secrets
            .resolve_for_consumer("owner", Some("directory"), &view.reference, &consumer(), 3)
            .await
            .unwrap_err(),
        Failure::Forbidden
    );
    crate::storage::db::queries::settings_fixtures::disable_principal(&f.secrets.database, "owner")
        .await;
    assert_eq!(
        f.secrets
            .list(&f.principal, None, None, 4)
            .await
            .unwrap_err(),
        Failure::Forbidden
    );
}
#[tokio::test]
async fn environment_injects_only_exact_bound_slots_and_rejects_loader_control() {
    let f = Fixture::new().await;
    let view = f
        .secrets
        .save(&f.principal, f.request(None, Some("private")), 1)
        .await
        .unwrap();
    let env = f
        .secrets
        .resolve_environment(
            "owner",
            None,
            SecretConsumerKind::HookEnvironment,
            "hook-id",
            &[("SERVICE_TOKEN".into(), view.reference.clone())],
            2,
        )
        .await
        .unwrap();
    assert_eq!(format!("{env:?}"), "SecretEnvironment([REDACTED])");
    assert_eq!(env.redact_output("value=private"), "value=[REDACTED]");
    let mut command = tokio::process::Command::new("not-executed");
    env.apply_to(&mut command);
    let configured: Vec<_> = command.as_std().get_envs().collect();
    assert_eq!(configured.len(), 1);
    assert_eq!(configured[0].0, "SERVICE_TOKEN");
    for name in [
        "PATH",
        "LD_PRELOAD",
        "BASH_ENV",
        "GIT_SSH_COMMAND",
        "NODE_OPTIONS",
        "TOKEN=BAD",
    ] {
        assert!(!valid_environment_slot(name));
    }
    assert!(f
        .secrets
        .resolve_environment(
            "owner",
            None,
            SecretConsumerKind::HookEnvironment,
            "other-id",
            &[("SERVICE_TOKEN".into(), view.reference)],
            2
        )
        .await
        .is_err());
}
#[tokio::test]
async fn orphan_custody_write_is_reconciled_never_replayed_and_active_value_survives() {
    let f = Fixture::new().await;
    let view = f
        .secrets
        .save(&f.principal, f.request(None, Some("active")), 1)
        .await
        .unwrap();
    let mut tx = f.secrets.database.write_transaction().await.unwrap();
    queries::stage_value(&mut tx, "owner", "named-id", "named.crashed", 2)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    f.secrets
        .custody
        .set_credential("named.crashed", "never-published")
        .unwrap();
    assert_eq!(f.secrets.reconcile().await.unwrap(), 1);
    assert_eq!(f.secrets.custody.credential("named.crashed").unwrap(), None);
    assert_eq!(
        f.secrets
            .resolve_for_consumer("owner", None, &view.reference, &consumer(), 3)
            .await
            .unwrap()
            .expose(),
        "active"
    );
}
#[tokio::test]
async fn queued_resolution_checks_expiration_after_the_custody_wait() {
    let f = Fixture::new().await;
    let now = crate::storage::unix_timestamp().unwrap() as i64;
    let mut request = f.request(None, Some("must-not-escape"));
    request.definition.expires_at = Some(now + 2);
    let view = f.secrets.save(&f.principal, request, now).await.unwrap();
    let held = f.secrets.custody.operations().lock().await;
    let consumer = consumer();
    let resolution = f
        .secrets
        .resolve_for_consumer("owner", None, &view.reference, &consumer, now);
    tokio::pin!(resolution);
    tokio::select! {
        result = &mut resolution => panic!("resolution did not wait: {result:?}"),
        _ = tokio::time::sleep(std::time::Duration::from_secs(3)) => {}
    }
    drop(held);
    assert_eq!(resolution.await.unwrap_err(), Failure::Forbidden);
}

#[tokio::test]
async fn expiry_denies_resolution_and_failed_batch_leaves_no_partial_resolution_audit() {
    let f = Fixture::new().await;
    let mut request = f.request(None, Some("exact\r\nvalue"));
    request.definition.expires_at = Some(10);
    let view = f.secrets.save(&f.principal, request, 1).await.unwrap();
    assert!(f
        .secrets
        .resolve_environment(
            "owner",
            None,
            SecretConsumerKind::HookEnvironment,
            "hook-id",
            &[
                ("SERVICE_TOKEN".into(), view.reference.clone()),
                ("OTHER_TOKEN".into(), view.reference.clone())
            ],
            2
        )
        .await
        .is_err());
    let audit = f
        .secrets
        .audit(&f.principal, "named-id", None)
        .await
        .unwrap();
    assert!(!audit
        .entries
        .iter()
        .any(|e| e.action == SecretAuditAction::Resolved));
    assert_eq!(
        f.secrets
            .resolve_for_consumer("owner", None, &view.reference, &consumer(), 10)
            .await
            .unwrap_err(),
        Failure::Forbidden
    );
    assert_eq!(
        f.secrets
            .list(&f.principal, None, None, 10)
            .await
            .unwrap()
            .items[0]
            .state,
        SecretState::Expired
    );
}
#[tokio::test]
async fn missing_custody_value_is_unavailable_not_fake_configured() {
    let f = Fixture::new().await;
    f.secrets
        .save(&f.principal, f.request(None, Some("value")), 1)
        .await
        .unwrap();
    let mut tx = f.secrets.database.transaction().await.unwrap();
    let record = queries::record(&mut tx, "owner", "named-id", 2)
        .await
        .unwrap()
        .unwrap();
    let key = record.value_key.unwrap();
    tx.rollback().await.unwrap();
    f.secrets.custody.delete_credential(&key).unwrap();
    assert_eq!(
        f.secrets
            .list(&f.principal, None, None, 2)
            .await
            .unwrap()
            .items[0]
            .state,
        SecretState::Unavailable
    );
}
#[tokio::test]
async fn listing_a_full_page_of_large_values_preserves_availability() {
    let f = Fixture::new().await;
    let value = "x".repeat(64 * 1024);
    for n in 0..100 {
        let mut request = f.request(None, Some(&value));
        request.id = format!("secret-{n:03}");
        f.secrets.save(&f.principal, request, 1).await.unwrap();
    }
    let mut tx = f.secrets.database.transaction().await.unwrap();
    let missing = queries::record(&mut tx, "owner", "secret-050", 2)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    f.secrets
        .custody
        .delete_credential(missing.value_key.as_deref().unwrap())
        .unwrap();
    let page = f.secrets.list(&f.principal, None, None, 2).await.unwrap();
    assert_eq!(page.items.len(), 100);
    assert_eq!(
        page.items
            .iter()
            .filter(|r| r.state == SecretState::Configured)
            .count(),
        99
    );
    assert_eq!(page.items[50].state, SecretState::Unavailable);
}

#[tokio::test]
async fn mcp_consumer_ids_follow_the_server_id_contract() {
    let f = Fixture::new().await;
    for (n, id) in ["work.docs", "work:docs"].into_iter().enumerate() {
        let mut request = f.request(None, Some("bearer"));
        request.id = format!("secret-{n}");
        let consumer = SecretConsumer {
            kind: SecretConsumerKind::McpEnvironment,
            id: id.into(),
            slot: "BEARER_TOKEN".into(),
        };
        request.definition.consumers = vec![consumer.clone()];
        let view = f.secrets.save(&f.principal, request, 1).await.unwrap();
        assert_eq!(
            f.secrets
                .resolve_for_consumer("owner", None, &view.reference, &consumer, 2)
                .await
                .unwrap()
                .expose(),
            "bearer"
        );
        let other = SecretConsumer {
            id: "other.docs".into(),
            ..consumer
        };
        assert_eq!(
            f.secrets
                .resolve_for_consumer("owner", None, &view.reference, &other, 2)
                .await
                .unwrap_err(),
            Failure::Forbidden
        );
    }
}

#[tokio::test]
async fn concurrent_metadata_cas_accepts_one_revision_only() {
    let f = Fixture::new().await;
    f.secrets
        .save(&f.principal, f.request(None, Some("old")), 1)
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        f.secrets
            .save(&f.principal, f.request(Some(1), Some("a")), 2),
        f.secrets
            .save(&f.principal, f.request(Some(1), Some("b")), 2)
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let view = f
        .secrets
        .list(&f.principal, None, None, 3)
        .await
        .unwrap()
        .items
        .remove(0);
    assert_eq!(view.reference.revision, 2);
}

#[test]
fn redaction_masks_original_overlapping_ranges_in_any_binding_order() {
    for values in [
        vec!["abc", r#"{"token":"abc","password":"private"}"#],
        vec!["sk-", "sk-live-private-value"],
        vec!["abcde", "defgh"],
        vec!["aba"],
    ] {
        let output = match values[0] {
            "abc" => values[1],
            "sk-" => values[1],
            "abcde" => "abcdefgh",
            _ => "ababa",
        };
        for reversed in [false, true] {
            let mut values = values.clone();
            if reversed {
                values.reverse();
            }
            let environment = SecretEnvironment(
                values
                    .into_iter()
                    .enumerate()
                    .map(|(i, value)| (format!("TOKEN_{i}"), ResolvedSecret(value.into())))
                    .collect(),
            );
            assert_eq!(environment.redact_output(output), "[REDACTED]");
        }
    }
}

#[test]
fn json_redaction_masks_decoded_keys_and_values_with_quotes_and_newlines() {
    let secret = "private\"\nvalue";
    let environment = SecretEnvironment(vec![("TOKEN".into(), ResolvedSecret(secret.into()))]);
    let mut value = serde_json::json!({"properties":{secret:{"description":secret}}});
    environment.redact_json(&mut value);
    assert_eq!(
        value,
        serde_json::json!({"properties":{"[REDACTED]":{"description":"[REDACTED]"}}})
    );
    assert!(!environment
        .redact_output(&serde_json::to_string(secret).unwrap())
        .contains("private"));
}

mod hook_bindings {
    use super::super::*;
    use crate::storage::db::queries::credentials::named;
    use kanto_contracts::hooks::HookSecretBinding;

    async fn eligible(
        secrets: &NamedSecrets,
        principal: &str,
        project: &str,
        hook: &str,
        bindings: &[HookSecretBinding],
        now: i64,
    ) -> anyhow::Result<()> {
        let bindings: Vec<_> = bindings
            .iter()
            .map(|b| {
                (
                    b.environment_name.clone(),
                    SecretRef {
                        id: b.secret_id.clone(),
                        revision: b.expected_revision,
                    },
                )
            })
            .collect();
        secrets
            .authorize_environment(
                principal,
                Some(project),
                SecretConsumerKind::HookEnvironment,
                hook,
                &bindings,
                now,
            )
            .await?;
        Ok(())
    }
    use kanto_contracts::secrets::{SecretAuditAction, SecretDefinition};
    #[tokio::test]
    async fn exact_hook_environment_binding_checks_current_metadata_revision_expiry_and_revoke_without_reading_values(
    ) {
        let database = crate::storage::db::queries::hooks::tests::fixture().await;
        crate::storage::db::migrations::named_secrets::migrate(&database)
            .await
            .unwrap();
        let root =
            std::env::temp_dir().join(format!("kanto-hook-secrets-{}", uuid::Uuid::new_v4()));
        let custody = CredentialCustody::open(&root, Default::default()).unwrap();
        let secrets = NamedSecrets::new(database.clone(), custody);
        // Expiry is checked against the wall clock, so it must lie in the future.
        let expires = i64::try_from(crate::storage::unix_timestamp().unwrap()).unwrap() + 3600;
        let definition = SecretDefinition {
            name: "fixture-reference".into(),
            project_id: Some("directory".into()),
            consumers: vec![SecretConsumer {
                kind: SecretConsumerKind::HookEnvironment,
                id: "hook".into(),
                slot: "POLICY_TOKEN".into(),
            }],
            expires_at: Some(expires),
        };
        let mut tx = database.write_transaction().await.unwrap();
        let view = named::save(
            &mut tx,
            "owner",
            "secret",
            None,
            &definition,
            "protected-value-key",
            SecretAuditAction::Created,
            1,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let binding = HookSecretBinding {
            secret_id: "secret".into(),
            expected_revision: view.reference.revision,
            environment_name: "POLICY_TOKEN".into(),
        };
        assert!(eligible(
            &secrets,
            "owner",
            "directory",
            "hook",
            &[binding.clone()],
            2
        )
        .await
        .is_ok());
        assert!(eligible(
            &secrets,
            "owner",
            "directory",
            "different-hook",
            &[binding.clone()],
            2
        )
        .await
        .is_err());
        assert!(eligible(
            &secrets,
            "owner",
            "directory",
            "hook",
            &[binding.clone()],
            expires
        )
        .await
        .is_err());
        let mut stale = binding.clone();
        stale.expected_revision += 1;
        assert!(
            eligible(&secrets, "owner", "directory", "hook", &[stale], 2)
                .await
                .is_err()
        );
        let mut tx = database.write_transaction().await.unwrap();
        named::retire(&mut tx, "owner", &view.reference, false, 3)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert!(
            eligible(&secrets, "owner", "directory", "hook", &[binding], 4)
                .await
                .is_err()
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

async fn save_named(f: &Fixture, id: &str, name: &str, value: &str, project: Option<&str>) {
    f.secrets
        .save(
            &f.principal,
            SaveSecretRequest {
                id: id.into(),
                expected_revision: None,
                definition: SecretDefinition {
                    name: name.into(),
                    project_id: project.map(str::to_owned),
                    expires_at: None,
                    consumers: vec![consumer()],
                },
                replacement: Some(SecretInput::new(value.into())),
            },
            10,
        )
        .await
        .unwrap();
}

fn resolved_count(page: &SecretAuditPage) -> usize {
    page.entries
        .iter()
        .filter(|entry| entry.action == SecretAuditAction::Resolved)
        .count()
}

#[tokio::test]
async fn shell_secrets_inject_only_listed_names_and_audit_each_use() {
    let f = Fixture::new().await;
    save_named(
        &f,
        "github-id",
        "GITHUB_TOKEN",
        "ghp_example_token_value",
        None,
    )
    .await;
    save_named(&f, "npm-id", "NPM_TOKEN", "npm_example_token_value", None).await;
    let allowed = vec!["GITHUB_TOKEN".to_owned()];
    let env = f
        .secrets
        .command_environment(
            "owner",
            None,
            &["GITHUB_TOKEN".to_owned()],
            Some(allowed.as_slice()),
        )
        .await
        .unwrap();
    assert_eq!(env.names().collect::<Vec<_>>(), ["GITHUB_TOKEN"]);
    let refused = f
        .secrets
        .command_environment(
            "owner",
            None,
            &["NPM_TOKEN".to_owned()],
            Some(allowed.as_slice()),
        )
        .await
        .err()
        .unwrap();
    assert_eq!(
        refused.to_string(),
        "This chat can't use the secret NPM_TOKEN. Add it in the project or bot settings."
    );
    let page = f
        .secrets
        .audit(&f.principal, "github-id", None)
        .await
        .unwrap();
    assert_eq!(resolved_count(&page), 1);
}

#[tokio::test]
async fn unrestricted_shell_runs_may_use_any_saved_secret() {
    let f = Fixture::new().await;
    save_named(&f, "npm-id", "NPM_TOKEN", "npm_example_token_value", None).await;
    let env = f
        .secrets
        .command_environment("owner", None, &["NPM_TOKEN".to_owned()], None)
        .await
        .unwrap();
    assert_eq!(env.names().collect::<Vec<_>>(), ["NPM_TOKEN"]);
}

#[tokio::test]
async fn project_scoped_secrets_are_usable_only_in_their_project() {
    let f = Fixture::new().await;
    crate::storage::db::queries::projects::upsert_workspace(
        &f.secrets.database,
        "dir-a",
        "owner",
        "A",
        "/tmp/kanto-dir-a",
        "1",
        "2",
    )
    .await
    .unwrap();
    save_named(
        &f,
        "deploy-id",
        "DEPLOY_KEY",
        "deploy_example_value",
        Some("dir-a"),
    )
    .await;
    assert!(f
        .secrets
        .command_environment("owner", Some("dir-a"), &["DEPLOY_KEY".to_owned()], None)
        .await
        .is_ok());
    let outside = f
        .secrets
        .command_environment("owner", None, &["DEPLOY_KEY".to_owned()], None)
        .await
        .err()
        .unwrap();
    assert_eq!(
        outside.to_string(),
        "There's no saved secret named DEPLOY_KEY. Add it in Secrets."
    );
}

#[tokio::test]
async fn redaction_and_listing_read_values_without_writing_audit_rows() {
    let f = Fixture::new().await;
    save_named(
        &f,
        "github-id",
        "GITHUB_TOKEN",
        "ghp_example_token_value",
        None,
    )
    .await;
    save_named(&f, "pin-id", "PIN_CODE", "1234", None).await;
    let values = f
        .secrets
        .redaction_environment("owner", None, None, 20)
        .await
        .unwrap();
    assert_eq!(
        values.redact_named_output("token ghp_example_token_value and pin 1234"),
        "token [secret GITHUB_TOKEN] and pin 1234"
    );
    let allowed = vec!["GITHUB_TOKEN".to_owned()];
    let names = f
        .secrets
        .usable_names("owner", None, Some(allowed.as_slice()), 20)
        .await
        .unwrap();
    assert_eq!(names, ["GITHUB_TOKEN"]);
    let page = f
        .secrets
        .audit(&f.principal, "github-id", None)
        .await
        .unwrap();
    assert_eq!(resolved_count(&page), 0);
}

#[test]
fn secret_name_lists_trim_repeats_and_reject_non_variable_names() {
    let names = normalize_secret_names(&[
        "GITHUB_TOKEN".to_owned(),
        " GITHUB_TOKEN ".to_owned(),
        "NPM_TOKEN".to_owned(),
    ])
    .unwrap();
    assert_eq!(names, ["GITHUB_TOKEN", "NPM_TOKEN"]);
    for bad in ["github-token", "PATH", "1TOKEN", "LD_PRELOAD"] {
        assert!(
            normalize_secret_names(&[bad.to_owned()]).is_err(),
            "{bad} must be refused"
        );
    }
}

#[test]
fn tool_results_redact_text_file_diffs_and_the_stored_row() {
    use crate::tools::invocation::redact_result;
    use kanto_contracts::tools::project::{FileChange, FileChangeKind, ProjectToolDetails};
    use kanto_contracts::tools::ProjectToolResult;
    let values = SecretEnvironment::for_tests(&[
        ("GITHUB_TOKEN", "ghp_example_token_value"),
        ("PIN_CODE", "1234"),
    ]);
    let result = ProjectToolResult {
        ok: true,
        output: "stdout: ghp_example_token_value pin 1234".into(),
        sources: None,
        project_details: Some(ProjectToolDetails::FileEdits {
            files: vec![FileChange {
                path: "notes.txt".into(),
                kind: FileChangeKind::Created,
                before: String::new(),
                after: "token=ghp_example_token_value".into(),
            }],
            omitted_files: 0,
        }),
    };
    let redacted = redact_result(&values, result);
    assert_eq!(redacted.output, "stdout: [secret GITHUB_TOKEN] pin 1234");
    let stored = serde_json::to_string(&redacted).unwrap();
    assert!(!stored.contains("ghp_example_token_value"));
    assert!(stored.contains("token=[secret GITHUB_TOKEN]"));
}

#[tokio::test]
async fn a_secret_that_expires_while_queued_is_refused_at_resolution() {
    let f = Fixture::new().await;
    let now = crate::storage::unix_timestamp().unwrap() as i64;
    f.secrets
        .save(
            &f.principal,
            SaveSecretRequest {
                id: "short-id".into(),
                expected_revision: None,
                definition: SecretDefinition {
                    name: "SHORT_TOKEN".into(),
                    project_id: None,
                    expires_at: Some(now + 1),
                    consumers: vec![consumer()],
                },
                replacement: Some(SecretInput::new("short_example_value".into())),
            },
            now,
        )
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    let refused = f
        .secrets
        .command_environment("owner", None, &["SHORT_TOKEN".to_owned()], None)
        .await
        .err()
        .unwrap();
    assert_eq!(
        refused.to_string(),
        "The saved secret SHORT_TOKEN can't be used right now. Check it in Secrets."
    );
}
