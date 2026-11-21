//! Transition rules for Workflows: what may be saved, run or retired, which writes
//! stay held until settled, which owner a request belongs to, and which request
//! bounds are checked locally.
use super::model::*;
use kanto_client::connection::ClientError;
use kanto_contracts::{
    runs::{access::AccessScope, AgentRunMode},
    workflows::{Definition, Reference, SaveWorkflow, StartWorkflow, WorkflowView},
};

fn script(title: &str, code: &str) -> Definition {
    Definition {
        title: title.into(),
        description: String::new(),
        code: code.into(),
    }
}

fn version(revision: i64, code: &str) -> WorkflowView {
    WorkflowView {
        reference: Reference {
            id: "fetch-news".into(),
            revision,
        },
        definition: script("Fetch news", code),
        retired: false,
    }
}

fn owner(principal: &str) -> OwnerKey {
    OwnerKey {
        runtime_id: "a".repeat(32),
        principal_id: principal.into(),
    }
}

fn held_save(state: Settle) -> Unresolved {
    Unresolved {
        ticket: 1,
        owner: owner("owner"),
        title: "Fetch news".into(),
        request: Request::Save(SaveWorkflow {
            id: "fetch-news".into(),
            expected_revision: 3,
            definition: script("Fetch news", "print(2)"),
        }),
        state,
        may_have_committed: false,
    }
}

#[test]
fn blank_title_or_script_is_rejected_before_send() {
    assert!(definition_error(&script("", "print(1)")).is_some());
    assert!(definition_error(&script("Fetch", "   ")).is_some());
    assert!(definition_error(&script("Fetch", "print(1)\0")).is_some());
    assert!(definition_error(&script("Fetch", "print(1)")).is_none());
}

#[test]
fn arguments_must_be_one_json_object() {
    assert!(parse_args("{}").is_ok());
    assert!(parse_args("[]").is_err());
    assert!(parse_args("{").is_err());
}

#[test]
fn limits_are_typed_never_defaulted() {
    assert!(parse_limits("", "", "", "").is_err());
    assert!(parse_limits("0", "0", "0", "60").is_err());
    assert!(parse_limits("3", "0", "2", "60").is_ok());
    assert!(parse_limits("3", "0", "70000", "60").is_err());
}

#[test]
fn run_text_obeys_runtime_byte_and_criteria_limits() {
    assert!(validate_run_text(&"x".repeat(8192), &vec!["x".repeat(4096); 32]).is_ok());
    assert!(validate_run_text(&"x".repeat(8193), &[]).is_err());
    assert!(validate_run_text("objective", &vec!["criterion".into(); 33]).is_err());
    assert!(validate_run_text("objective", &["x".repeat(4097)]).is_err());
}

#[test]
fn criteria_keep_only_non_blank_lines() {
    assert_eq!(
        parse_criteria(" one \n\n two\n"),
        vec!["one".to_owned(), "two".to_owned()]
    );
}

#[test]
fn only_a_dirty_editable_version_can_be_saved() {
    let mut draft = Draft::saved(&version(3, "print(1)"), true);
    assert!(!draft.dirty());
    assert!(!draft.can_save());
    draft.buffer.code = "print(2)".into();
    assert!(draft.can_save());
    assert!(!Draft::saved(&version(2, "print(1)"), false).editable());
}

#[test]
fn conflict_keeps_text_and_blocks_resend() {
    let mut draft = Draft::saved(&version(3, "print(1)"), true);
    draft.buffer.code = "print(2)".into();
    draft.sync_failed(&ClientError::Conflict);
    assert_eq!(draft.sync, SyncState::Conflict);
    assert_eq!(draft.buffer.code, "print(2)");
    assert!(!draft.can_save());
}

#[test]
fn held_writes_are_found_only_for_their_owner() {
    let entries = vec![held_save(Settle::Unconfirmed)];
    assert!(find_entry(&entries, &owner("owner"), |_| true).is_some());
    assert!(find_entry(&entries, &owner("someone-else"), |_| true).is_none());
}

#[test]
fn another_owners_listing_is_not_shown() {
    let listing = Listing {
        owner: Some(owner("owner")),
        items: vec![version(3, "print(1)")],
        next_after: None,
        status: ListStatus::Ready,
        generation: 1,
    };
    assert_eq!(listed_for(&listing, Some(&owner("owner"))).len(), 1);
    assert!(listed_for(&listing, Some(&owner("someone-else"))).is_empty());
    assert!(listed_for(&listing, None).is_empty());
}

#[test]
fn runs_need_a_clean_saved_version() {
    let mut draft = Draft::saved(&version(3, "print(1)"), true);
    assert!(draft.can_run());
    draft.buffer.code = "print(2)".into();
    assert!(!draft.can_run());
    assert!(!Draft::new().can_run());
}

#[test]
fn a_save_reply_after_retirement_keeps_the_draft_read_only() {
    let mut draft = Draft::new();
    let mut saved = version(1, "print(1)");
    saved.retired = true;
    draft.saved_as(&saved);
    assert!(!draft.editable());
    assert!(!draft.can_run());
    assert!(!draft.dirty());
    assert_eq!(draft.reference(), Some(&saved.reference));
}

#[test]
fn retirement_locks_the_version() {
    let mut draft = Draft::saved(&version(3, "print(1)"), true);
    draft.buffer.code = "print('unsaved')".into();
    draft.retired_as();
    assert_eq!(draft.buffer.code, "print('unsaved')");
    assert!(!draft.editable());
    assert!(!draft.can_run());
}

#[test]
fn an_unopened_new_script_holds_no_work() {
    let mut draft = Draft::new();
    assert!(!draft.dirty());
    assert!(!draft.has_unsaved_input());
    draft.buffer.title = "Fetch".into();
    assert!(draft.has_unsaved_input());
}

#[test]
fn typed_run_inputs_count_as_unsaved_work() {
    let mut draft = Draft::new();
    assert!(!draft.has_unsaved_input());
    draft.run.objective = "Find the regression".into();
    assert!(draft.has_unsaved_input());
}

/// A start shaped like the composer's, with the operation id the test chooses.
fn start(operation_id: &str) -> StartWorkflow {
    StartWorkflow {
        reference: Reference {
            id: "fetch-news".into(),
            revision: 3,
        },
        args: serde_json::json!({}),
        task: serde_json::from_value(serde_json::json!({
            "operation_id": operation_id,
            "request": {
                "chat_id": 7,
                "prompt": "Find the news",
                "access_scope": AccessScope::default(),
                "mode": AgentRunMode::Build,
                "preferred_provider_id": "fixture",
                "preferred_model_id": "model",
                "preferred_account_id": "account",
                "attachment_ids": []
            },
            "acceptance_criteria": [],
            "limits": {"model_attempts": 1, "tool_calls": 0, "parallel_workers": 0, "elapsed_seconds": 60}
        }))
        .unwrap(),
    }
}

#[test]
fn a_failed_reload_for_another_owner_shows_none_of_the_previous_owners_rows() {
    let mut listing = Listing {
        owner: Some(owner("alice")),
        items: vec![version(3, "print('alice')")],
        next_after: Some("page-2".into()),
        status: ListStatus::Ready,
        generation: 1,
    };
    listing.begin_load(owner("bob"));
    listing.status = ListStatus::Failed("offline".into());
    assert!(listed_for(&listing, Some(&owner("bob"))).is_empty());
    assert!(listed_for(&listing, Some(&owner("alice"))).is_empty());
    assert!(listing.next_after.is_none());
}

#[test]
fn a_refusal_after_a_lost_start_reply_keeps_the_same_operation_held() {
    let request = Request::Start(start("operation-1"));
    let mut entry = Unresolved {
        ticket: 1,
        owner: owner("owner"),
        title: "Fetch news".into(),
        request: request.clone(),
        state: Settle::Sending,
        may_have_committed: false,
    };
    assert!(entry.failed(&ClientError::Offline, true));
    assert!(
        entry.failed(&ClientError::Unauthorized, true),
        "a refused retry stays held"
    );
    assert!(
        entry.failed(&ClientError::Conflict, true),
        "later refusals stay held too"
    );
    assert_eq!(entry.state, Settle::Unconfirmed);
    assert_eq!(
        entry.request, request,
        "the retry keeps the exact start and its operation id"
    );
    let mut draft = Draft::saved(&version(3, "print(1)"), true);
    draft.start_refused(&ClientError::Unauthorized, true);
    assert!(
        matches!(draft.run.notice, RunNotice::Failed(message) if message.contains("same request"))
    );
}

#[test]
fn a_refusal_with_no_earlier_lost_reply_shows_the_error_without_holding_the_request() {
    let mut entry = Unresolved {
        ticket: 2,
        owner: owner("owner"),
        title: "Fetch news".into(),
        request: Request::Start(start("operation-2")),
        state: Settle::Sending,
        may_have_committed: false,
    };
    assert!(!entry.failed(&ClientError::Unauthorized, true));
    assert!(
        !entry.failed(&ClientError::Offline, false),
        "an operation ID failure sent no start"
    );
    let mut draft = Draft::saved(&version(3, "print(1)"), true);
    draft.start_refused(&ClientError::Unauthorized, false);
    assert_eq!(
        draft.run.notice,
        RunNotice::Failed(ClientError::Unauthorized.to_string())
    );
}

#[test]
fn a_run_accepted_after_discovery_listed_it_keeps_one_row() {
    let listed = Run {
        run_id: "run-1".into(),
        chat_id: 7,
        title: "Fetch news".into(),
        owner: owner("alice"),
        view: None,
        summary: None,
        busy: true,
        notice: Some("Checking".into()),
    };
    let accepted = Run {
        busy: false,
        notice: None,
        ..listed.clone()
    };
    let mut runs = vec![listed];
    upsert_accepted_run(&mut runs, accepted);
    assert_eq!(runs.len(), 1, "discovery's row is the only row for the run");
    assert!(runs[0].busy, "an inspection in flight keeps its busy flag");
    assert_eq!(runs[0].notice.as_deref(), Some("Checking"));
    let other_owner = Run {
        owner: owner("bob"),
        ..runs[0].clone()
    };
    upsert_accepted_run(&mut runs, other_owner);
    assert_eq!(
        runs.len(),
        2,
        "the same run id under another owner is another run"
    );
}

#[test]
fn a_run_recorded_under_an_earlier_sign_in_is_still_polled() {
    let runs = vec![Run {
        run_id: "run-1".into(),
        chat_id: 7,
        title: "Fetch news".into(),
        owner: owner("alice"),
        view: None,
        summary: None,
        busy: false,
        notice: None,
    }];
    assert!(
        due_polls(&runs, None).is_empty(),
        "nothing is polled while signed out"
    );
    assert_eq!(
        due_polls(&runs, Some(&owner("alice"))),
        vec![("run-1".to_owned(), owner("alice"))]
    );
    assert!(due_polls(&runs, Some(&owner("bob"))).is_empty());
}
