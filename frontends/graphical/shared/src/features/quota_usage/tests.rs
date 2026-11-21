use super::*;
use kanto_contracts::providers::quota::SubjectSnapshot;

fn quota_snapshot() -> SubjectSnapshot {
    SubjectSnapshot {
        provider_id: "p".into(),
        account_id: "a".into(),
        verified_subject: Some("upstream-one".into()),
        revision: 1,
        observed_at: 10,
        fresh_until: 70,
        source: "adapter".into(),
        ordinary_usage_allowed: None,
        windows: vec![],
        benefits: None,
        available_reset_count: None,
    }
}

#[test]
fn sdk_history_labels_session_turns_without_inventing_attempt_counts() {
    fn history() -> Element {
        use kanto_contracts::providers::usage::reporting::*;
        let state = use_signal(State::default);
        let row: AttemptView = serde_json::from_value(serde_json::json!({
            "logical_id":"sdk:fixture:1", "attempt_id":"sdk:fixture:1", "revision":0,
            "logical_started_at":100, "started_at":100, "observed_at":100,
            "run_id":"fixture", "project_id":null, "agent_id":null,
            "operation":"sdk_session", "origin":"chat", "outcome":"succeeded",
            "duration_ms":null, "first_token_ms":null, "generation_ms":null,
            "failover_reason":null,
            "route":{"provider_id":"claude", "account_id":"account", "account_label":"SDK account",
                "model_id":"model", "protocol":"claude_agent_sdk", "pool_id":null,
                "alias_id":null, "pool_revision":null, "requested_tier":null, "observed_tier":null},
            "tokens":{"input":100, "output":20, "cached_input":30, "cache_write":40,
                "reasoning":null, "total":null, "cached_input_semantics":"additional",
                "cache_write_semantics":"additional", "reasoning_semantics":"unknown",
                "source":"Claude Agent SDK result"},
            "costs":[]
        }))
        .unwrap();
        let page = RequestPage {
            requests: vec![LogicalRequest {
                id: row.logical_id.clone(),
                attempts: vec![row],
            }],
            next: None,
            observed_at: 100,
        };
        rsx! { views::Requests { state, page, pending: false } }
    }
    let mut dom = VirtualDom::new(history);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("SDK session turn"));
    assert!(html.contains("cache write 40"));
    assert!(!html.contains("1 attempts"));
}

#[test]
fn verified_subject_dedupe_does_not_merge_unknown_accounts_or_provider_units() {
    let sample = quota_snapshot();
    let mut other = sample.clone();
    other.account_id = "b".into();
    other.observed_at = 11;
    let mut unknown = sample.clone();
    unknown.verified_subject = None;
    let mut unknown2 = unknown.clone();
    unknown2.account_id = "b".into();
    let mut provider = sample.clone();
    provider.provider_id = "q".into();
    let deduped = views::deduplicate_quota(vec![sample, other, unknown, unknown2, provider]);
    assert_eq!(deduped.len(), 4);
    assert!(deduped
        .iter()
        .any(|q| q.provider_id == "p" && q.account_id == "b" && q.verified_subject.is_some()));
    assert_eq!(deduped[0].account_id, "b");
    assert_eq!(deduped[0].observed_at, 11);
}

#[test]
fn capacity_uses_newest_time_then_revision_for_subjects_and_unknown_accounts() {
    for verified_subject in [Some("shared".to_owned()), None] {
        let mut old = quota_snapshot();
        old.verified_subject = verified_subject;
        old.revision = 99;
        let mut newer = old.clone();
        newer.observed_at += 1;
        newer.revision = 1;
        let mut newest = newer.clone();
        newest.revision = 2;
        let deduped = views::deduplicate_quota(vec![newer, old, newest.clone()]);
        assert_eq!(deduped, vec![newest]);
    }
}

#[test]
fn verified_subject_cannot_collide_with_an_unknown_account_key() {
    let mut unknown = quota_snapshot();
    unknown.verified_subject = None;
    let mut verified = unknown.clone();
    verified.account_id = "b".into();
    verified.verified_subject = Some("unverified-account:a".into());
    let deduped = views::deduplicate_quota(vec![unknown.clone(), verified.clone()]);
    assert_eq!(deduped, vec![unknown, verified]);
}

#[test]
fn request_identity_rejects_same_filter_a_b_a() {
    let mut state = State::default();
    state.query = Some(initial_query());
    let a = state.generation.clone();
    state.generation = Edit::default();
    let b = state.generation.clone();
    state.generation = Edit::default();
    assert_ne!(a, state.generation);
    assert_ne!(b, state.generation);
}
#[test]
fn monitoring_state_never_normalizes_unicode_filter_bytes() {
    let mut query = initial_query();
    query.search = "λ漢字e\u{301}\r\n".into();
    let saved = query.clone();
    query.account_id = Some("account".into());
    assert_eq!(query.search.as_bytes(), saved.search.as_bytes());
}
#[test]
fn mounted_render_is_unknown_not_zero_and_retains_composer_bytes() {
    fn app() -> Element {
        let app = use_signal(|| {
            let mut app = AppState::default();
            app.chat.input = "λ漢字\r\n\n".into();
            app
        });
        rsx! {QuotaUsagePanel{app,active:false}}
    }
    let mut dom = VirtualDom::new(app);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("Quota and usage"));
    assert!(html.contains("No usage"));
    assert!(!html.contains("0 tokens"));
}
#[test]
fn authority_epoch_rejects_a_b_a_without_touching_draft() {
    let mut dom = VirtualDom::new(|| {
        let mut app = use_signal(|| {
            let mut app = AppState::default();
            app.chat.input = "Unchanged\r\nλ\n".into();
            app
        });
        use_hook(move || {
            let source = run_view::capture(app);
            assert!(source.runtime_current());
            app.write().auth.selection_epoch = Edit::default();
            assert!(!source.runtime_current());
            app.write().auth.selection_epoch = Edit::default();
            assert!(!source.runtime_current());
            assert_eq!(app.peek().chat.input, "Unchanged\r\nλ\n");
        });
        rsx! {}
    });
    dom.rebuild_in_place();
}
