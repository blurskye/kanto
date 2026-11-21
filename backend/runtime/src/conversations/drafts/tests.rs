use super::*;
use crate::{
    identity::IdentityService, storage::db::queries::conversations::drafts::tests::Fixture,
};

fn request(chat_id: i64, expected_revision: u64, text: &str) -> SaveComposerDraft {
    SaveComposerDraft {
        chat_id,
        expected_revision,
        text: text.into(),
    }
}
fn failure(error: anyhow::Error) -> DraftFailure {
    *error.downcast_ref::<DraftFailure>().unwrap()
}

#[tokio::test]
async fn exact_bytes_reopen_and_empty_tombstone_block_delayed_prompt_replay() {
    let mut f = Fixture::new().await;
    let text = " \t\r\n雪 e\u{301} 👩‍💻\0\r\n";
    assert_eq!(
        load(&f.db, &f.owner, 0, &f.guard()).await.unwrap().revision,
        0
    );
    let saved = save(&f.db, &f.owner, request(0, 0, text), &f.guard())
        .await
        .unwrap();
    assert_eq!(saved.text.as_bytes(), text.as_bytes());
    assert_eq!(
        save(&f.db, &f.owner, request(0, 0, text), &f.guard())
            .await
            .unwrap(),
        saved
    );
    f.reopen().await;
    assert_eq!(load(&f.db, &f.owner, 0, &f.guard()).await.unwrap(), saved);
    let cleared = save(&f.db, &f.owner, request(0, 1, ""), &f.guard())
        .await
        .unwrap();
    assert_eq!(
        cleared,
        ComposerDraft {
            chat_id: 0,
            revision: 2,
            text: String::new()
        }
    );
    assert_eq!(
        failure(
            save(&f.db, &f.owner, request(0, 1, text), &f.guard())
                .await
                .unwrap_err()
        ),
        DraftFailure::Conflict
    );
    f.reopen().await;
    assert_eq!(load(&f.db, &f.owner, 0, &f.guard()).await.unwrap(), cleared);
    assert!(f.branches("owner", 0).await.is_empty());
    assert_eq!(f.counts("owner").await, (1, 0));
}

#[tokio::test]
async fn concurrent_writers_return_one_success_and_keep_conflicts_on_the_client() {
    let mut f = Fixture::new().await;
    let guard = f.guard();
    let (a, b) = tokio::join!(
        save(&f.db, &f.owner, request(1, 0, "A\r\n"), &guard),
        save(&f.db, &f.owner, request(1, 0, "B 雪\n"), &guard),
    );
    let (winner, loser) = match (a, b) {
        (Ok(winner), Err(error)) => {
            assert_eq!(failure(error), DraftFailure::Conflict);
            (winner, "B 雪\n")
        }
        (Err(error), Ok(winner)) => {
            assert_eq!(failure(error), DraftFailure::Conflict);
            (winner, "A\r\n")
        }
        other => panic!("Expected exactly one CAS winner: {other:?}"),
    };
    assert_eq!(winner.revision, 1);
    assert_eq!(
        failure(
            save(&f.db, &f.owner, request(1, 0, loser), &guard)
                .await
                .unwrap_err()
        ),
        DraftFailure::Conflict
    );
    assert!(f.branches("owner", 1).await.is_empty());
    drop(guard);
    f.reopen().await;
    assert_eq!(load(&f.db, &f.owner, 1, &f.guard()).await.unwrap(), winner);
    assert!(f.branches("owner", 1).await.is_empty());
}

#[tokio::test]
async fn privacy_and_current_chat_project_bot_task_authority_are_not_role_labels() {
    let f = Fixture::new().await;
    save(&f.db, &f.owner, request(0, 0, "owner private"), &f.guard())
        .await
        .unwrap();
    save(
        &f.db,
        &f.owner,
        request(1, 0, "owner chat private"),
        &f.guard(),
    )
    .await
    .unwrap();
    let token = f
        .identity
        .issue_session("other", auth_now().unwrap())
        .await
        .unwrap()
        .token;
    let other = f
        .identity
        .authenticate(&token, auth_now().unwrap())
        .await
        .unwrap()
        .unwrap();
    let guard = || {
        let identity = f.identity.clone();
        let token = token.clone();
        let expected = other.clone();
        async move {
            anyhow::ensure!(
                identity.authenticate(&token, auth_now()?).await?.as_ref() == Some(&expected),
                "revoked"
            );
            Ok(())
        }
    };
    assert_eq!(load(&f.db, &other, 0, &guard).await.unwrap().text, "");
    assert_eq!(load(&f.db, &other, 1, &guard).await.unwrap().text, "");
    save(&f.db, &other, request(1, 0, "other private"), &guard)
        .await
        .unwrap();
    assert_eq!(
        load(&f.db, &f.owner, 1, &f.guard()).await.unwrap().text,
        "owner chat private"
    );
    f.foreign_task().await;
    for chat in [2, 3, 4, 999] {
        assert_eq!(
            failure(load(&f.db, &f.owner, chat, &f.guard()).await.unwrap_err()),
            DraftFailure::Unavailable
        );
        assert_eq!(
            failure(
                save(&f.db, &f.owner, request(chat, 0, "denied"), &f.guard())
                    .await
                    .unwrap_err()
            ),
            DraftFailure::Unavailable
        );
    }
    let anonymous = || async { anyhow::bail!("no verified session") };
    assert_eq!(
        failure(load(&f.db, &f.owner, 0, &anonymous).await.unwrap_err()),
        DraftFailure::Unauthorized
    );
    assert_eq!(
        failure(
            save(&f.db, &f.owner, request(0, 1, "denied"), &anonymous)
                .await
                .unwrap_err()
        ),
        DraftFailure::Unauthorized
    );
    assert_eq!(f.branches("owner", 2).await.len(), 0);
}

#[tokio::test]
async fn session_revoke_and_user_disable_deny_new_writes_and_existing_streams() {
    let f = Fixture::new().await;
    let mut stream = DraftSubscription::open(f.db.clone(), f.owner.clone(), 0, 0, f.guard())
        .await
        .unwrap();
    assert_eq!(stream.next().await.unwrap().text, "");
    f.identity.revoke_session(&f.token).await.unwrap();
    assert!(stream.next().await.is_none());
    assert_eq!(
        failure(
            save(&f.db, &f.owner, request(0, 0, "revoked"), &f.guard())
                .await
                .unwrap_err()
        ),
        DraftFailure::Unauthorized
    );
    let token = f
        .identity
        .issue_session("owner", auth_now().unwrap())
        .await
        .unwrap()
        .token;
    let identity = f.identity.clone();
    let expected = f.owner.clone();
    let guard = move || {
        let identity = identity.clone();
        let token = token.clone();
        let expected = expected.clone();
        async move {
            anyhow::ensure!(
                identity.authenticate(&token, auth_now()?).await?.as_ref() == Some(&expected),
                "disabled"
            );
            Ok(())
        }
    };
    let mut stream = DraftSubscription::open(f.db.clone(), f.owner.clone(), 0, 0, guard)
        .await
        .unwrap();
    f.disable_owner().await;
    assert!(
        stream.next().await.is_none(),
        "even an unpolled initial snapshot requires current authority"
    );
    assert_eq!(f.counts("owner").await, (0, 0));
}

#[tokio::test]
async fn revoked_while_waiting_for_writer_reservation_cannot_save() {
    let f = Fixture::new().await;
    let mut blocker = f.db.write_transaction().await.unwrap();
    let db = f.db.clone();
    let owner = f.owner.clone();
    let guard = f.guard();
    let (started, waiting) = tokio::sync::oneshot::channel();
    let writer = tokio::spawn(async move {
        started.send(()).unwrap();
        save(&db, &owner, request(0, 0, "must not commit"), &guard).await
    });
    waiting.await.unwrap();
    f.revoke_in_transaction(&mut blocker).await;
    blocker.commit().await.unwrap();
    assert_eq!(
        failure(writer.await.unwrap().unwrap_err()),
        DraftFailure::Unauthorized
    );
    assert_eq!(f.counts("owner").await, (0, 0));
}

#[tokio::test]
async fn streaming_initial_empty_newer_snapshots_reconnect_and_close_have_no_effects() {
    let f = Fixture::new().await;
    let mut first = DraftSubscription::open(f.db.clone(), f.owner.clone(), 1, 99, f.guard())
        .await
        .unwrap();
    assert_eq!(
        first.next().await.unwrap(),
        ComposerDraft {
            chat_id: 1,
            revision: 0,
            text: "".into()
        }
    );
    let one = save(&f.db, &f.owner, request(1, 0, "one\r\n"), &f.guard())
        .await
        .unwrap();
    assert_eq!(first.next().await.unwrap(), one);
    // Slow consumers get the complete latest state, not a partial delta/gap.
    save(&f.db, &f.owner, request(1, 1, "two"), &f.guard())
        .await
        .unwrap();
    let three = save(&f.db, &f.owner, request(1, 2, "三\n"), &f.guard())
        .await
        .unwrap();
    assert_eq!(first.next().await.unwrap(), three);
    drop(first);
    let mut reconnect =
        DraftSubscription::open(f.db.clone(), f.owner.clone(), 1, three.revision, f.guard())
            .await
            .unwrap();
    assert_eq!(
        reconnect.next().await.unwrap(),
        three,
        "initial snapshot even with up-to-date cursor"
    );
    let cleared = save(&f.db, &f.owner, request(1, 3, ""), &f.guard())
        .await
        .unwrap();
    assert_eq!(reconnect.next().await.unwrap(), cleared);
    reconnect.deadline = Instant::now();
    assert!(reconnect.next().await.is_none());
    assert_eq!(load(&f.db, &f.owner, 1, &f.guard()).await.unwrap(), cleared);
}

#[tokio::test]
async fn deletion_ends_stream_and_cascades_only_matching_chat_drafts_and_branches() {
    let f = Fixture::new().await;
    save(
        &f.db,
        &f.owner,
        request(0, 0, "New chat retained"),
        &f.guard(),
    )
    .await
    .unwrap();
    save(&f.db, &f.owner, request(1, 0, "chat text"), &f.guard())
        .await
        .unwrap();
    assert!(save(&f.db, &f.owner, request(1, 0, "losing"), &f.guard())
        .await
        .is_err());
    let mut stream = DraftSubscription::open(f.db.clone(), f.owner.clone(), 1, 0, f.guard())
        .await
        .unwrap();
    f.delete_chat(1).await;
    assert!(stream.next().await.is_none());
    assert_eq!(f.counts("owner").await, (1, 0));
    assert_eq!(
        failure(load(&f.db, &f.owner, 1, &f.guard()).await.unwrap_err()),
        DraftFailure::Unavailable
    );
    assert_eq!(
        load(&f.db, &f.owner, 0, &f.guard()).await.unwrap().text,
        "New chat retained"
    );
}

#[tokio::test]
async fn unchanged_revision_emits_no_duplicate_and_changed_ownership_discloses_no_empty_frame() {
    let f = Fixture::new().await;
    let mut stream = DraftSubscription::open(f.db.clone(), f.owner.clone(), 1, 0, f.guard())
        .await
        .unwrap();
    assert_eq!(stream.next().await.unwrap().revision, 0);
    save(&f.db, &f.owner, request(1, 0, ""), &f.guard())
        .await
        .unwrap();
    stream.deadline = Instant::now() + Duration::from_millis(600);
    assert!(
        stream.next().await.is_none(),
        "unchanged empty state is not repeatedly published"
    );
    save(&f.db, &f.owner, request(1, 0, "private"), &f.guard())
        .await
        .unwrap();
    let mut stream = DraftSubscription::open(f.db.clone(), f.owner.clone(), 1, 0, f.guard())
        .await
        .unwrap();
    f.change_chat_to_foreign_project(1).await;
    assert!(stream.next().await.is_none());
    assert_eq!(
        failure(load(&f.db, &f.owner, 1, &f.guard()).await.unwrap_err()),
        DraftFailure::Unavailable
    );
    assert_eq!(
        failure(
            save(&f.db, &f.owner, request(1, 1, "denied"), &f.guard())
                .await
                .unwrap_err()
        ),
        DraftFailure::Unavailable
    );
    assert_eq!(
        f.counts("owner").await,
        (1, 0),
        "authority loss never deletes private text"
    );
}

#[tokio::test]
async fn byte_bound_invalid_scope_revision_and_revision_exhaustion_fail_closed() {
    let f = Fixture::new().await;
    let text = "雪".repeat(MAX_COMPOSER_DRAFT_BYTES / 3) + "x";
    assert_eq!(text.len(), MAX_COMPOSER_DRAFT_BYTES);
    let saved = save(&f.db, &f.owner, request(0, 0, &text), &f.guard())
        .await
        .unwrap();
    for invalid in [
        request(0, 1, &(text + "x")),
        request(-1, 0, "x"),
        request(0, u64::MAX, "x"),
    ] {
        assert_eq!(
            failure(
                save(&f.db, &f.owner, invalid, &f.guard())
                    .await
                    .unwrap_err()
            ),
            DraftFailure::Invalid
        );
    }
    assert_eq!(load(&f.db, &f.owner, 0, &f.guard()).await.unwrap(), saved);
    f.set_revision(i64::MAX).await;
    assert_eq!(
        failure(
            save(
                &f.db,
                &f.owner,
                request(0, i64::MAX as u64, "changed"),
                &f.guard()
            )
            .await
            .unwrap_err()
        ),
        DraftFailure::Capacity
    );
}

#[tokio::test]
async fn repeated_conflicts_remain_usable_without_archiving_client_text() {
    let f = Fixture::new().await;
    let mut revision = 0;
    for index in 0..80 {
        let winner = save(
            &f.db,
            &f.owner,
            request(0, revision, &format!("winner {index}")),
            &f.guard(),
        )
        .await
        .unwrap();
        assert_eq!(
            failure(
                save(
                    &f.db,
                    &f.owner,
                    request(0, revision, &format!("loser {index}")),
                    &f.guard()
                )
                .await
                .unwrap_err()
            ),
            DraftFailure::Conflict
        );
        assert_eq!(load(&f.db, &f.owner, 0, &f.guard()).await.unwrap(), winner);
        revision = winner.revision;
    }
    assert!(f.branches("owner", 0).await.is_empty());
}

#[tokio::test]
async fn draft_slot_and_aggregate_byte_limits_preserve_existing_rows() {
    let f = Fixture::new().await;
    f.fill_draft_slots(MAX_DRAFT_SLOTS).await;
    assert_eq!(
        failure(
            save(&f.db, &f.owner, request(0, 0, "overflow"), &f.guard())
                .await
                .unwrap_err()
        ),
        DraftFailure::Capacity
    );
    assert_eq!(f.counts("owner").await, (MAX_DRAFT_SLOTS, 0));
    // A full slot quota still permits saving/clearing an existing slot.
    assert_eq!(
        save(&f.db, &f.owner, request(10, 1, "retained"), &f.guard())
            .await
            .unwrap()
            .revision,
        2
    );
    for chat in 10..10 + MAX_DRAFT_SLOTS {
        save(
            &f.db,
            &f.owner,
            request(chat, if chat == 10 { 2 } else { 1 }, ""),
            &f.guard(),
        )
        .await
        .unwrap();
    }
    assert!(save(&f.db, &f.owner, request(0, 0, "reused"), &f.guard())
        .await
        .is_ok());
    assert_eq!(
        failure(
            save(&f.db, &f.owner, request(11, 1, "stale"), &f.guard())
                .await
                .unwrap_err()
        ),
        DraftFailure::Conflict
    );
    let f = Fixture::new().await;
    f.owned_chats(42).await;
    let text = "x".repeat(MAX_COMPOSER_DRAFT_BYTES);
    for chat in 10..42 {
        save(&f.db, &f.owner, request(chat, 0, &text), &f.guard())
            .await
            .unwrap();
    }
    assert_eq!(
        failure(
            save(&f.db, &f.owner, request(42, 0, "overflow"), &f.guard())
                .await
                .unwrap_err()
        ),
        DraftFailure::Capacity
    );
    assert_eq!(
        load(&f.db, &f.owner, 10, &f.guard()).await.unwrap().text,
        text
    );
    save(&f.db, &f.owner, request(10, 1, ""), &f.guard())
        .await
        .unwrap();
    assert!(
        save(&f.db, &f.owner, request(42, 0, "now fits"), &f.guard())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn stale_clear_cannot_erase_newer_keystrokes_and_future_same_text_is_not_a_valid_ack() {
    let f = Fixture::new().await;
    let accepted = save(&f.db, &f.owner, request(0, 0, "submitted"), &f.guard())
        .await
        .unwrap();
    let newer = save(&f.db, &f.owner, request(0, 1, "new keystrokes"), &f.guard())
        .await
        .unwrap();
    assert_eq!(
        accepted.revision, 1,
        "an earlier ack remains bound to its own bytes"
    );
    assert_eq!(
        failure(
            save(&f.db, &f.owner, request(0, 1, ""), &f.guard())
                .await
                .unwrap_err()
        ),
        DraftFailure::Conflict
    );
    assert_eq!(
        failure(
            save(&f.db, &f.owner, request(0, 99, &newer.text), &f.guard())
                .await
                .unwrap_err()
        ),
        DraftFailure::Conflict
    );
    assert_eq!(load(&f.db, &f.owner, 0, &f.guard()).await.unwrap(), newer);
    assert!(
        f.branches("owner", 0).await.is_empty(),
        "empty clears/same canonical text create no visible empty branch"
    );
}

#[tokio::test]
async fn enabled_viewer_session_cannot_use_legacy_installation_chat_policy() {
    let f = Fixture::new().await;
    let token = f
        .identity
        .issue_session("viewer", auth_now().unwrap())
        .await
        .unwrap()
        .token;
    let viewer = f
        .identity
        .authenticate(&token, auth_now().unwrap())
        .await
        .unwrap()
        .unwrap();
    let guard = || {
        let identity = f.identity.clone();
        let token = token.clone();
        let expected = viewer.clone();
        async move {
            anyhow::ensure!(
                identity.authenticate(&token, auth_now()?).await?.as_ref() == Some(&expected),
                "revoked"
            );
            Ok(())
        }
    };
    assert_eq!(
        failure(load(&f.db, &viewer, 1, &guard).await.unwrap_err()),
        DraftFailure::Unavailable
    );
    assert_eq!(
        failure(
            save(&f.db, &viewer, request(0, 0, "denied"), &guard)
                .await
                .unwrap_err()
        ),
        DraftFailure::Unavailable
    );
    assert_eq!(f.counts("viewer").await, (0, 0));
}

#[tokio::test]
async fn exact_device_proof_revocation_stops_stream_and_write() {
    let f = Fixture::new().await;
    let machines =
        crate::machines::MachineService::new(f.db.clone(), IdentityService::new(f.db.clone()));
    let now = auth_now().unwrap();
    let invite = "invite_AAAAAAAAAAAAAAAAAAAA";
    let device = "device_AAAAAAAAAAAAAAAAAAAA";
    let endpoint = "a".repeat(64);
    machines
        .create_pairing_invitation(
            &f.owner,
            invite,
            &crate::machines::secret_hash(&[1; 32]),
            now + 60,
            now,
        )
        .await
        .unwrap();
    machines
        .pair_device(
            invite, &[1; 32], &endpoint, device, "Fixture", &[3; 32], now,
        )
        .await
        .unwrap();
    let proof = machines
        .authenticate_device_authority(&endpoint, device, &[3; 32], now)
        .await
        .unwrap();
    let guard = move || {
        let proof = proof.clone();
        async move { proof.revalidate().await }
    };
    let mut stream = DraftSubscription::open(f.db.clone(), f.owner.clone(), 0, 0, &guard)
        .await
        .unwrap();
    assert_eq!(stream.next().await.unwrap().revision, 0);
    machines.revoke_device(&f.owner, device, now).await.unwrap();
    assert!(stream.next().await.is_none());
    assert_eq!(
        failure(
            save(&f.db, &f.owner, request(0, 0, "revoked device"), &guard)
                .await
                .unwrap_err()
        ),
        DraftFailure::Unauthorized
    );
}
