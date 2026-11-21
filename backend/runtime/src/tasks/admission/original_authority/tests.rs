//! Actual task preparation/admission under the original sealed caller; fixture SQL
//! is revocation/fault injection only, not accepted authority.
use crate::runs::admission::original_authority::tests::{fixture, task};
use crate::{
    runs::{admission, service},
    storage::db::queries,
};
use std::sync::atomic::Ordering;

#[tokio::test]
async fn task_new_work_rejects_original_owner_aba_and_none_without_partial_acceptance() {
    let f = fixture().await;
    f.positive().await;
    let input = task("task-before-aba");
    let context = f.context();
    let accepted = admission::admit_task(&context, f.caller.principal(), &input)
        .await
        .unwrap();
    let original = crate::tasks::inspect(
        &f.resources.store.database,
        f.caller.principal(),
        accepted.task_id,
    )
    .await
    .unwrap();
    let hash = crate::tasks::intent_hash(&input).unwrap();
    let mut new = input.clone();
    new.operation_id = "task-after-aba".into();
    let prepared = admission::prepare_agent_chat(
        context.database,
        &context.data_dir,
        &context.credential_store,
        &context.credentials,
        &context.handles,
        f.caller.principal(),
        new.request.clone(),
        admission::AdmissionScope::Independent,
    )
    .await
    .unwrap();
    queries::credentials::named::http_identity::fixture_admin_enabled(
        context.database,
        "owner",
        false,
    )
    .await;
    queries::credentials::named::http_identity::fixture_admin_enabled(
        context.database,
        "owner",
        true,
    )
    .await;
    assert!(crate::tasks::admit(
        &context,
        f.caller.principal(),
        &new,
        prepared.request.clone()
    )
    .await
    .is_err());
    assert!(
        crate::tasks::admit(
            &f.resources.run_context(),
            f.caller.principal(),
            &new,
            prepared.request
        )
        .await
        .is_err(),
        "None is not trusted internal authority"
    );
    assert!(
        queries::tasks::find_submission(context.database, "owner", &new.operation_id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(crate::tasks::intent_hash(&input).unwrap(), hash);
    let fresh = f.fresh().await;
    let observer = f
        .resources
        .run_context()
        .with_authenticated_admission(fresh.clone());
    assert_eq!(
        admission::admit_task(&observer, fresh.principal(), &input)
            .await
            .unwrap(),
        accepted
    );
    let observed = crate::tasks::inspect(context.database, fresh.principal(), accepted.task_id)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(observed).unwrap(),
        serde_json::to_value(original).unwrap(),
        "observation cannot regrant/debit/rearm"
    );
    assert!(
        service::require_current_authority(context.database, &accepted.run_id)
            .await
            .is_err()
    );
    assert_eq!(f.calls.load(Ordering::SeqCst), 1);
    f.close().await;
}

#[tokio::test]
async fn original_task_caller_revoked_while_writer_waits_cannot_borrow_new_login_or_commit_rows() {
    let f = fixture().await;
    f.positive().await;
    let database = f.resources.store.database.clone();
    let original = f.caller.clone();
    let input = task("task-writer-original");
    let prepared = {
        let context = f.context();
        admission::prepare_agent_chat(
            &database,
            &context.data_dir,
            &context.credential_store,
            &context.credentials,
            &context.handles,
            original.principal(),
            input.request.clone(),
            admission::AdmissionScope::Independent,
        )
        .await
        .unwrap()
        .request
    };
    let before = f.resources.store.list_chats().await.unwrap();
    let mut writer = database.write_transaction().await.unwrap();
    let resources = f.resources.clone();
    let requested = input.clone();
    let (started, waiting) = tokio::sync::oneshot::channel();
    let blocked = tokio::spawn(async move {
        let context = resources
            .run_context()
            .with_authenticated_admission(original.clone());
        let _ = started.send(());
        crate::tasks::admit(&context, original.principal(), &requested, prepared).await
    });
    waiting.await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    queries::runs::original_authority::fixture_revoke_session_in(&mut writer, &f.token).await;
    writer.commit().await.unwrap();
    let fresh = f.fresh().await;
    fresh.verify().await.unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(10), blocked)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    assert_eq!(
        f.resources.store.list_chats().await.unwrap(),
        before,
        "all task/chat/message/run/budget/capture writes roll back"
    );
    assert!(
        queries::tasks::find_submission(&database, "owner", &input.operation_id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(f.calls.load(Ordering::SeqCst), 1);
    f.close().await;
}
