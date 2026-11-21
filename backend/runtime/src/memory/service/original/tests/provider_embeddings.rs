//! Real Settings caller/journal, memory source and paid-job custody on a
//! disposable runtime. HTTP protocol behavior lives with the OpenAI adapter.
use super::*;
use crate::{
    memory::embedding::provider, storage::db::queries::memory::provider_embeddings as jobs,
};
use kanto_contracts::memory::ProviderEmbeddingConsent;

async fn selected(f: &Fixture) -> String {
    f.enable().await;
    let mut model = crate::storage::db::queries::providers::pools::tests::model(
        "text-embedding-3-small",
        kanto_contracts::providers::catalog::ModelProtocol::OpenAiCompatible,
    );
    model.operations = vec![kanto_contracts::providers::operations::ProviderOperation::Embeddings];
    crate::providers::adapters::openai::embeddings::capabilities(std::slice::from_mut(&mut model));
    crate::storage::db::queries::providers::pools::tests::seed_account(
        f.db(),
        "owner",
        "openai",
        "embedding-owned",
        model,
    )
    .await;
    let mut submitted = f.settings("consent-openai").await;
    let MemoryOperationIntent::Settings(v) = &mut submitted.intent else {
        panic!("settings")
    };
    let binding = ProviderEmbeddingConsent {
        provider_id: "openai".into(),
        account_id: "embedding-owned".into(),
        model_id: "text-embedding-3-small".into(),
        protocol: kanto_contracts::providers::catalog::ModelProtocol::OpenAiCompatible,
        dimensions: 2,
        consented_revision: v.value.revision + 1,
    };
    let id = provider::space_id("owner", &binding).unwrap();
    v.value.settings.embedding_descriptor = Some(id.clone());
    v.value.settings.provider_embedding = Some(binding);
    submitted.reference = reference(f.runtime.clone(), &submitted.intent).unwrap();
    let receipt = submit(&f.resources, &f.caller, &f.runtime, submitted.clone())
        .await
        .unwrap();
    assert!(receipt.matches(&submitted));
    assert!(matches!(
        receipt.outcome,
        MemoryOperationOutcome::ConfirmedSettings(_)
    ));
    id
}

#[tokio::test]
async fn consented_owned_space_cannot_be_used_by_another_principal_or_an_index_only_hit() {
    let f = Fixture::new().await;
    let space = selected(&f).await;
    let memory = f.remember().await;
    let ids = jobs::pending(f.db(), 4).await.unwrap();
    assert_eq!(ids.len(), 1);
    let (request, captured, source) = jobs::claim_job(f.db(), &ids[0]).await.unwrap().unwrap();
    assert_eq!(source.content.as_bytes(), EXACT.as_bytes());
    assert_eq!(captured.consent.dimensions, 2);
    let mut tx = f.db().write_transaction().await.unwrap();
    assert!(
        jobs::require_request_in(&mut tx, &request.id, "different-principal")
            .await
            .is_err()
    );
    let saved = settings::captured_settings(&mut tx).await.unwrap();
    assert!(
        jobs::require_settings_owner(&mut tx, "different-principal", &saved)
            .await
            .is_err()
    );
    tx.rollback().await.unwrap();
    crate::memory::vector_store::upsert(
        &f.resources.credential_store,
        &f.root,
        &space,
        2,
        &memory.id,
        memory.version,
        vec![1.0, 0.0],
    )
    .unwrap();
    assert!(
        !jobs::published(f.db(), "owner", &space, &memory.id, memory.version)
            .await
            .unwrap(),
        "An orphan vector is never a published semantic record."
    );
    let choices = provider::descriptors(f.db(), &f.root, f.caller.principal())
        .await
        .unwrap();
    assert_eq!(choices.iter().filter(|d| d.provider.is_some()).count(), 1);
    assert!(choices.iter().any(|d| d.id == space && d.dimensions == 2));
    f.finish();
}

#[tokio::test]
async fn original_consent_revoke_and_source_aba_fail_at_dispatch_and_publication() {
    for revoke in [false, true] {
        let f = Fixture::new().await;
        selected(&f).await;
        f.remember().await;
        let ids = jobs::pending(f.db(), 4).await.unwrap();
        let (request, _, _) = jobs::claim_job(f.db(), &ids[0]).await.unwrap().unwrap();
        if revoke {
            f.resources
                .store
                .identity()
                .revoke_session(&f.token)
                .await
                .unwrap();
            let newer = f.fresh().await;
            newer.verify().await.unwrap();
        } else {
            let mut tx = f.db().write_transaction().await.unwrap();
            db_fixture::project_aba_in(&mut tx, f.chat, f.a, f.b).await;
            tx.commit().await.unwrap();
        }
        let mut tx = f.db().write_transaction().await.unwrap();
        assert!(jobs::require_request_in(&mut tx, &request.id, "owner")
            .await
            .is_err());
        assert!(jobs::dispatch_in(&mut tx, &request.id, "owner")
            .await
            .is_err());
        tx.rollback().await.unwrap();
        f.finish();
    }
}

#[tokio::test]
async fn another_ordinary_turn_does_not_invalidate_a_claimed_embedding() {
    let f = Fixture::new().await;
    selected(&f).await;
    f.remember().await;
    let ids = jobs::pending(f.db(), 4).await.unwrap();
    let (request, _, _) = jobs::claim_job(f.db(), &ids[0]).await.unwrap().unwrap();
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
        f.db(),
        "next-memory-turn",
        f.chat,
        "{}",
    )
    .await
    .unwrap();
    let mut tx = f.db().write_transaction().await.unwrap();
    jobs::dispatch_in(&mut tx, &request.id, "owner")
        .await
        .unwrap();
    jobs::require_request_in(&mut tx, &request.id, "owner")
        .await
        .unwrap();
    jobs::settle_in(&mut tx, &request.id, "completed")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    f.finish();
}

#[tokio::test]
async fn unknown_paid_job_survives_restart_and_later_settings_save_without_requeue() {
    let f = Fixture::new().await;
    selected(&f).await;
    f.remember().await;
    let ids = jobs::pending(f.db(), 4).await.unwrap();
    let (request, _, _) = jobs::claim_job(f.db(), &ids[0]).await.unwrap().unwrap();
    let mut tx = f.db().write_transaction().await.unwrap();
    jobs::dispatch_in(&mut tx, &request.id, "owner")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    crate::memory::embedding::recover_embedding_jobs(f.db())
        .await
        .unwrap();
    let mut tx = f.db().transaction().await.unwrap();
    assert_eq!(
        jobs::request_in(&mut tx, &request.id).await.unwrap().state,
        "unknown"
    );
    tx.rollback().await.unwrap();
    let mut update = f.settings("budget-change-after-unknown").await;
    let MemoryOperationIntent::Settings(v) = &mut update.intent else {
        panic!("settings")
    };
    v.value.settings.context_budget_tokens = 512;
    update.reference = reference(f.runtime.clone(), &update.intent).unwrap();
    submit(&f.resources, &f.caller, &f.runtime, update)
        .await
        .unwrap();
    assert!(jobs::pending(f.db(), 4).await.unwrap().is_empty());
    assert!(jobs::claim_job(f.db(), &ids[0]).await.unwrap().is_none());
    f.finish();
}

#[tokio::test]
async fn disconnected_embedding_account_does_not_prevent_disabling_memory() {
    for mode in [MemoryMode::Off, MemoryMode::File] {
        let f = Fixture::new().await;
        selected(&f).await;
        sqlx::query("update provider_accounts set enabled=0 where id='embedding-owned'")
            .execute(f.db().sqlite_pool().unwrap())
            .await
            .unwrap();
        let mut request = f.settings("disable-disconnected-memory").await;
        let MemoryOperationIntent::Settings(value) = &mut request.intent else {
            panic!("settings")
        };
        value.value.settings.mode = mode;
        request.reference = reference(f.runtime.clone(), &request.intent).unwrap();
        let result = submit(&f.resources, &f.caller, &f.runtime, request)
            .await
            .unwrap();
        assert!(
            matches!(result.outcome, MemoryOperationOutcome::ConfirmedSettings(saved) if saved.settings.mode == mode)
        );
        let mut enabled = f.settings("reenable-disconnected-memory").await;
        let MemoryOperationIntent::Settings(value) = &mut enabled.intent else {
            panic!("settings")
        };
        value.value.settings.mode = MemoryMode::Direct;
        enabled.reference = reference(f.runtime.clone(), &enabled.intent).unwrap();
        let result = submit(&f.resources, &f.caller, &f.runtime, enabled)
            .await
            .unwrap();
        assert!(matches!(
            result.outcome,
            MemoryOperationOutcome::Refused(MemoryOperationRefusal::InvalidIntent)
        ));
        f.finish();
    }
}

#[tokio::test]
async fn forgetting_erases_provider_vectors_after_switching_to_off_or_file() {
    for mode in [MemoryMode::Off, MemoryMode::File] {
        let f = Fixture::new().await;
        let space = selected(&f).await;
        let memory = f.remember().await;
        // Seed a real derived vector without making a provider request.
        crate::memory::vector_store::upsert(
            &f.resources.credential_store,
            &f.root,
            &space,
            2,
            &memory.id,
            memory.version,
            vec![1.0, 0.0],
        )
        .unwrap();
        let deletion = f.request(MemoryOperationIntent::Delete(DeleteMemory {
            chat_id: f.chat,
            id: memory.id,
            expected_version: memory.version,
            mutation_id: "forget-before-disabling".into(),
            confirmed: true,
        }));
        let receipt = submit(&f.resources, &f.caller, &f.runtime, deletion)
            .await
            .unwrap();
        assert!(matches!(
            receipt.outcome,
            MemoryOperationOutcome::ConfirmedMemory(_)
        ));
        let mut off = f.settings("disable-before-index-cleanup").await;
        let MemoryOperationIntent::Settings(value) = &mut off.intent else {
            panic!("settings");
        };
        value.value.settings.mode = mode;
        off.reference = reference(f.runtime.clone(), &off.intent).unwrap();
        submit(&f.resources, &f.caller, &f.runtime, off)
            .await
            .unwrap();
        assert!(!jobs::deletions(f.db(), 4).await.unwrap().is_empty());
        let worker = crate::memory::worker::Worker::start(&f.resources.run_context());
        tokio::time::timeout(Duration::from_secs(10), async {
            while !jobs::deletions(f.db(), 4).await.unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("disabled memory stranded its erasure job");
        assert!(crate::memory::vector_store::search(
            &f.resources.credential_store,
            &f.root,
            &space,
            2,
            vec![1.0, 0.0],
            5,
            0,
        )
        .unwrap()
        .is_empty());
        assert!(jobs::pending(f.db(), 4).await.unwrap().is_empty());
        f.resources.handles.lifecycle.request_stop();
        assert!(worker.stop(Duration::from_secs(5)).await);
        assert!(f
            .resources
            .shutdown_owned_work(Duration::from_secs(5))
            .await
            .clean());
        f.finish();
    }
}

struct OriginalProof {
    request: String,
}
impl crate::credentials::service::WriteProof for OriginalProof {
    fn verify_in_transaction<'a, 'd: 'a>(
        &'a self,
        tx: &'a mut crate::storage::db::Transaction<'d>,
    ) -> futures_util::future::BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            jobs::require_request_in(tx, &self.request, "owner").await?;
            Ok(())
        })
    }
}
