//! View-level tests on GPUI's test context. They feed the chat the same run
//! events the daemon streams, through the real projection and fold code. No
//! daemon is started; the session points at a loopback origin nothing listens on.

use super::rows::{ActivityRow, ActivityStep, Fold};
use super::{
    opening_page, opening_rows, ActiveRun, ChatView, Draft, Row, Session, MAX_OPEN_ENTRIES,
};
use gpui::{AppContext, Entity, TestAppContext};
use kanto_client::{connection::ClientError, http::HttpConnection};
use kanto_contracts::device_preferences::{CodemodeCallView, ThinkingView, ToolCallView};
use kanto_contracts::{
    conversations::{
        drafts::ComposerDraft,
        transcript::{TranscriptEntry, TranscriptPage},
    },
    providers::accounts::ProviderAccountView,
    runs::{AgentEvent, SequencedAgentEvent},
};
use kanto_frontend_shared::conversations::run_projection::RunProjection;
use kanto_frontend_shared::presentation::runtime_selection::ready_account;

pub(super) fn session() -> Session {
    let origin = "http://localhost:9";
    Session {
        connection: HttpConnection::new(origin, "test-session-token")
            .expect("the loopback test origin is accepted")
            .into(),
        runtime_id: "test-runtime".to_owned(),
    }
}

pub(super) fn opening_entry(id: i64) -> TranscriptEntry {
    TranscriptEntry {
        message: serde_json::from_value(serde_json::json!({
            "chat_id": 7, "id": id, "role": "assistant", "content": "Reply"
        }))
        .unwrap(),
        content_chars: 5,
        tool_call_id: None,
        presentation_deferred: false,
        usage_limit: None,
        failed_run: None,
    }
}

#[tokio::test]
async fn failed_seen_read_still_loads_the_chat_without_a_divider() {
    let (page, seen) = opening_page(
        7,
        i64::MAX,
        false,
        Err(ClientError::InvalidResponse),
        |request| {
            assert_eq!(request.before, None, "do not scan for an unknown mark");
            std::future::ready(Ok(TranscriptPage {
                project: None,
                entries: vec![opening_entry(42)],
                next_before: Some(42),
            }))
        },
    )
    .await
    .unwrap();
    let (rows, divider) = opening_rows(&page.entries, seen);
    assert!(matches!(&rows[..], [Row::Assistant { id: Some(42), .. }]));
    assert_eq!(divider, None);
}

#[tokio::test]
async fn older_seen_mark_caps_the_open_and_shows_the_divider_at_the_top() {
    let tail = MAX_OPEN_ENTRIES as i64 + 100;
    let (mut page, seen) = opening_page(7, tail, false, Ok(Some(1)), |request| {
        let end = request.before.unwrap_or(tail + 1);
        let start = end - i64::from(request.limit);
        assert!(
            start > 1,
            "the eager read must stop before reaching the mark"
        );
        std::future::ready(Ok(TranscriptPage {
            project: None,
            entries: (start..end).map(opening_entry).collect(),
            next_before: Some(start),
        }))
    })
    .await
    .unwrap();
    assert_eq!(page.entries.len(), MAX_OPEN_ENTRIES);
    assert_eq!(page.next_before, Some(101), "older history stays available");
    page.entries.sort_by_key(|entry| entry.message.id);
    assert_eq!(opening_rows(&page.entries, seen).1, Some(0));
}

#[gpui::test]
fn failed_history_reads_keep_rows_cursor_and_position(cx: &mut TestAppContext) {
    network(cx);
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.chat_id = Some(7);
        chat.rows = vec![Row::Assistant {
            text: "Complete reply".into(),
            id: Some(9),
        }];
        chat.activity.resize(1, ActivityRow::default());
        chat.list.reset(1);
        chat.older = Some(8);
        let position = chat.list.logical_scroll_top();
        chat.load(7, cx);
        chat.on_loaded(Err("raw history failure".into()), cx);
        chat.on_older(Err("raw page failure".into()), cx);
        assert_eq!(
            chat.rows,
            vec![Row::Assistant {
                text: "Complete reply".into(),
                id: Some(9)
            }]
        );
        assert_eq!(chat.older, Some(8));
        assert_eq!(chat.list.logical_scroll_top().item_ix, position.item_ix);
        assert_eq!(
            chat.list.logical_scroll_top().offset_in_item,
            position.offset_in_item
        );
        assert!(chat.notice.is_none());
    });
}

#[gpui::test]
fn failed_catalog_reads_keep_choices_without_a_notice(cx: &mut TestAppContext) {
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.runtime = Some(choice());
        chat.model_list = Some(vec![super::ModelChoice {
            id: "model".into(),
            label: "Model".into(),
            selection: None,
            notice: None,
            efforts: vec![],
        }]);
        chat.agents = Some(vec![]);
        chat.on_models(Err("raw catalog failure".into()), cx);
        chat.on_agents(Err("raw agent failure".into()), cx);
        assert_eq!(chat.model_list.as_ref().unwrap()[0].label, "Model");
        assert!(chat.agents.is_some() && chat.notice.is_none());
    });
}

#[gpui::test]
fn interactive_throttle_counts_down_on_the_live_line(cx: &mut TestAppContext) {
    let chat = following_a_run(cx);
    chat.update(cx, |chat, cx| {
        chat.apply_events(
            0,
            vec![event(
                1,
                AgentEvent::RetryScheduled {
                    turn: 1,
                    attempt: 2,
                    max: 5,
                    delay_ms: 1500,
                    reason: kanto_contracts::providers::ProviderFailureReason::RateLimit,
                    user_started: true,
                },
            )],
            cx,
        );
        let retry = chat.run.as_ref().unwrap().retry.as_ref().unwrap();
        assert!(retry
            .label(std::time::Instant::now())
            .starts_with("Rate limited · retrying in "));
        chat.apply_events(
            0,
            vec![event(
                2,
                AgentEvent::TurnStarted {
                    turn: 1,
                    attempt: 3,
                },
            )],
            cx,
        );
        assert!(chat.run.as_ref().unwrap().retry.is_none());
    });
}

#[gpui::test]
fn live_and_reloaded_failures_show_one_action_line(cx: &mut TestAppContext) {
    for failure in [
        AgentEvent::Error {
            message: "raw provider failure".into(),
        },
        AgentEvent::RunFailed {
            message: "raw run failure".into(),
            stop: None,
            user_started: true,
        },
        AgentEvent::RunInterrupted {
            message: "raw interruption".into(),
        },
    ] {
        let chat = following_a_run(cx);
        chat.update(cx, |chat, cx| {
            chat.apply_events(0, vec![event(1, failure),
                event(2, AgentEvent::RunFailed {
                    message: "duplicate".into(),
                    stop: None,
                    user_started: true,
                })], cx);
            assert_eq!(chat.rows, vec![Row::Failed]);
            let entry = serde_json::from_value::<kanto_contracts::conversations::transcript::TranscriptEntry>(
                serde_json::json!({
                    "message": { "id": 9, "chat_id": 7, "role": "error", "content": "raw stored failure" },
                    "content_chars": 18, "tool_call_id": null, "presentation_deferred": false
                })).unwrap();
            assert_eq!(super::rows_from_stored(&[entry.clone(), entry]), chat.rows);
        });
    }
}

#[gpui::test]
fn failed_tool_is_pinned_and_keeps_its_complete_output(cx: &mut TestAppContext) {
    let chat = following_a_run(cx);
    chat.update(cx, |chat, cx| {
        let output = "Traceback\nprint('authored code')\nterminal output";
        let failed = event(
            2,
            AgentEvent::ToolResult {
                call_id: "a".into(),
                name: "file_read".into(),
                target: Some("src/a.rs".into()),
                presentation_json: read("src/a.rs"),
                output: output.into(),
                ok: false,
                outcome: None,
                duration_ms: Some(3),
            },
        );
        chat.apply_events(0, vec![tool_started(1, "a", "src/a.rs"), failed], cx);
        chat.show_views(ToolCallView::Compressed, CodemodeCallView::Tools, cx);
        assert_eq!(chat.activity[0].step, ActivityStep::Pinned);
        assert_eq!(chat.folds[0], Fold::Plain);
        let Row::Tool(tool) = &chat.rows[0] else {
            panic!("missing tool")
        };
        assert_eq!(tool.details, output);
        assert_eq!(
            tool.status,
            kanto_frontend_shared::conversations::run_projection::ToolStatus::Failed
        );
    });
}

fn network(cx: &mut TestAppContext) {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
    cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
}

fn choice() -> super::RuntimeChoice {
    super::RuntimeChoice {
        agent_id: "coding".into(),
        provider_id: "openai".into(),
        model_id: "model".into(),
        model_label: "Model".into(),
        thinking_variant: Default::default(),
        model_selection: None,
    }
}

#[test]
fn saved_chat_and_default_keep_exact_account_and_pool_selections() {
    use kanto_contracts::{
        conversations::sessions::{ChatRuntimeSelection, DefaultRuntimeSelection},
        providers::{catalog::ModelProtocol, pools::ModelSelection},
    };
    for selection in [
        ModelSelection::Direct {
            provider_id: "custom".into(),
            account_id: "second-account".into(),
            model_id: "model".into(),
            protocol: ModelProtocol::OpenAiResponses,
        },
        ModelSelection::PoolAlias {
            pool_id: "pool".into(),
            alias_id: "alias".into(),
            revision: 9,
        },
    ] {
        let defaults = DefaultRuntimeSelection {
            agent_id: "agent".into(),
            provider_id: "custom".into(),
            model_id: "model".into(),
            thinking_variant: Default::default(),
            model_selection: Some(selection.clone()),
        };
        let (runtime, _) = super::runtime_choice(None, Some(defaults.clone()));
        assert_eq!(runtime.unwrap().model_selection, Some(selection.clone()));
        let chat = ChatRuntimeSelection {
            chat_id: 1,
            access_scope: None,
            agent_id: defaults.agent_id,
            provider_id: defaults.provider_id,
            model_id: defaults.model_id,
            thinking_variant: defaults.thinking_variant,
            model_selection: Some(selection.clone()),
            worktree: None,
        };
        let (runtime, _) = super::runtime_choice(Some(chat), None);
        assert_eq!(runtime.unwrap().model_selection, Some(selection));
    }
}

#[test]
fn model_choices_keep_exact_pins_without_catalog_captions() {
    use kanto_contracts::providers::{
        catalog::*, operations::ProviderOperation, pools::ModelSelection,
    };
    let model = CatalogModelView {
        id: "model".into(),
        label: "Model".into(),
        protocol: ModelProtocol::OpenAiResponses,
        speed_variants: vec![],
        supports_forced_tool_choice: false,
        operations: vec![ProviderOperation::Conversation],
        capabilities: Default::default(),
        selection_notice: Some("Official Claude Agent SDK with Kanto tools. Uses your Claude sign-in and the installed pinned helper. Individual HTTP inference attempts/output caps and token-reservation pool limits cannot be enforced inside the SDK; finite model-attempt limits are refused. Tool/time limits and session capacity remain enforced. SDK private sessions stay bound to this account, model and captured instructions.".into()),
        cached_at: 0,
    };
    let choices = super::model_choices("custom", "second-account", &[model.clone()]);
    assert!(choices[0].notice.is_none());
    let mut unknown = model;
    unknown.selection_notice = Some("Private transport details".into());
    assert!(
        super::model_choices("custom", "second-account", &[unknown])[0]
            .notice
            .is_none()
    );
    assert_eq!(
        choices[0].selection,
        Some(ModelSelection::Direct {
            provider_id: "custom".into(),
            account_id: "second-account".into(),
            model_id: "model".into(),
            protocol: ModelProtocol::OpenAiResponses,
        })
    );
}

#[gpui::test]
fn switching_provider_keeps_the_models_exact_account(cx: &mut TestAppContext) {
    use kanto_contracts::providers::{catalog::ModelProtocol, pools::ModelSelection};
    network(cx);
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.runtime = Some(choice());
        let selection = ModelSelection::Direct {
            provider_id: "custom".into(),
            account_id: "second-account".into(),
            model_id: "model".into(),
            protocol: ModelProtocol::OpenAiResponses,
        };
        chat.model_list = Some(vec![super::ModelChoice {
            id: "model".into(),
            label: "Other model".into(),
            selection: Some(selection.clone()),
            notice: None,
            efforts: vec![],
        }]);
        chat.set_model("custom/model".into(), cx);
        let runtime = chat.runtime.as_ref().unwrap();
        assert_eq!(runtime.provider_id, "custom");
        assert_eq!(runtime.model_id, "model");
        assert_eq!(runtime.model_selection, Some(selection));
    });
}

#[gpui::test]
fn first_send_failure_restores_exact_multiline_text(cx: &mut TestAppContext) {
    network(cx);
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.runtime = Some(choice());
        chat.composer
            .update(cx, |composer, cx| composer.set_text("first\n日本語\n", cx));
        chat.send(cx);
        assert_eq!(chat.composer.read(cx).text(cx), "");
        chat.on_created(
            chat.epoch,
            "first\n日本語\n".into(),
            choice(),
            Err("offline".into()),
            cx,
        );
        assert_eq!(chat.composer.read(cx).text(cx), "first\n日本語\n");
        assert_eq!(chat.drafts[&0].text, "first\n日本語\n");
        assert_eq!(
            chat.notice.as_deref(),
            Some("Couldn't send the message. Try again.")
        );
        chat.on_edited(cx);
        assert!(chat.notice.is_none());
    });
}

#[gpui::test]
fn first_send_transfers_newer_typing_without_consuming_it(cx: &mut TestAppContext) {
    network(cx);
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.runtime = Some(choice());
        chat.composer
            .update(cx, |composer, cx| composer.set_text("first\nmessage", cx));
        chat.send(cx);
        chat.composer
            .update(cx, |composer, cx| composer.set_text("next\nmessage\n", cx));
        chat.on_edited(cx);
        chat.on_created(chat.epoch, "first\nmessage".into(), choice(), Ok(7), cx);
        chat.apply_draft(
            7,
            ComposerDraft {
                chat_id: 7,
                revision: 2,
                text: String::new(),
            },
            cx,
        );
        assert_eq!(chat.drafts[&7].text, "next\nmessage\n");
        assert_eq!(chat.composer.read(cx).text(cx), "next\nmessage\n");
        assert!(matches!(&chat.rows[0], Row::User { text, .. } if text == "first\nmessage"));
    });
}

fn event(sequence: i64, event: AgentEvent) -> SequencedAgentEvent {
    SequencedAgentEvent { sequence, event }
}

/// A chat that is following run `run-1` in chat 7, with no rows yet.
fn following_a_run(cx: &mut TestAppContext) -> Entity<ChatView> {
    network(cx);
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, _| {
        chat.chat_id = Some(7);
        chat.run = Some(ActiveRun {
            run_id: "run-1".to_owned(),
            created_at: None,
            retry: None,
            after: 0,
            projection: RunProjection::new(7),
            live_rows: Vec::new(),
            cancel_requested: false,
            replay: Default::default(),
        });
    });
    chat
}

#[gpui::test]
fn menu_escape_and_held_escape_leave_the_run_going(cx: &mut TestAppContext) {
    network(cx);
    let (workspace, cx) =
        cx.add_window_view(|_, cx| crate::workspace::Workspace::new(session(), cx));
    let chat = workspace.read_with(cx, |workspace, _| workspace.active_chat().unwrap().clone());
    chat.update_in(cx, |chat, window, cx| {
        chat.run = Some(ActiveRun {
            run_id: "run-1".into(),
            created_at: None,
            retry: None,
            after: 0,
            projection: RunProjection::new(7),
            live_rows: vec![],
            cancel_requested: false,
            replay: Default::default(),
        });
        chat.choose_category(crate::composer::Category::Model, window, cx);
    });
    cx.simulate_keystrokes("escape");
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse("escape").unwrap(),
        is_held: true,
    });
    chat.update_in(cx, |chat, window, cx| {
        assert!(!chat.run.as_ref().unwrap().cancel_requested);
        assert!(
            !chat.close_surface(window, cx),
            "direct picker Escape must leave no parent menu open"
        );
    });
}

#[gpui::test]
fn bare_escape_requests_stop_once_and_ignores_repeats(cx: &mut TestAppContext) {
    network(cx);
    let (workspace, cx) =
        cx.add_window_view(|_, cx| crate::workspace::Workspace::new(session(), cx));
    let chat = workspace.read_with(cx, |workspace, _| workspace.active_chat().unwrap().clone());
    chat.update_in(cx, |chat, window, cx| {
        chat.run = Some(ActiveRun {
            run_id: "run-1".into(),
            created_at: None,
            retry: None,
            after: 0,
            projection: RunProjection::new(7),
            live_rows: vec![],
            cancel_requested: false,
            replay: Default::default(),
        });
        chat.focus_composer(window, cx);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        for is_held in [false, true, false] {
            workspace.on_key_down(
                &gpui::KeyDownEvent {
                    keystroke: gpui::Keystroke::parse("escape").unwrap(),
                    is_held,
                },
                window,
                cx,
            );
            assert!(chat.read(cx).run.as_ref().unwrap().cancel_requested);
        }
    });
}

#[gpui::test]
fn reasoning_disclosure_keeps_full_text_and_toggles_each_block(cx: &mut TestAppContext) {
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        let text = "Long reasoning 日本語\n".repeat(500);
        chat.rows = vec![
            Row::Thinking { text: text.clone() },
            Row::Thinking {
                text: "second".into(),
            },
        ];
        chat.activity.resize(2, ActivityRow::default());
        chat.list.reset(2);
        chat.toggle_reasoning_row(0, cx);
        assert!(chat.closed_reasoning.contains(&0));
        assert!(!chat.closed_reasoning.contains(&1));
        assert_eq!(chat.rows[0], Row::Thinking { text });
        chat.toggle_reasoning_row(0, cx);
        assert!(chat.closed_reasoning.is_empty());
        chat.toggle_reasoning(cx);
        assert_eq!(chat.thinking, ThinkingView::Compressed);
        chat.toggle_reasoning_row(1, cx);
        assert!(chat.closed_reasoning.contains(&1));
        chat.toggle_reasoning(cx);
        assert_eq!(chat.thinking, ThinkingView::Full);
        assert!(chat.closed_reasoning.is_empty());
    });
}

#[gpui::test]
fn copy_last_response_does_not_copy_an_unfinished_turn(cx: &mut TestAppContext) {
    let chat = following_a_run(cx);
    chat.update(cx, |chat, cx| {
        chat.rows = vec![
            Row::Assistant {
                text: "Completed 日本語".into(),
                id: Some(1),
            },
            Row::User {
                text: "Next".into(),
                files: vec![],
            },
            Row::Assistant {
                text: "Still streaming".into(),
                id: None,
            },
        ];
        chat.copy_last_response(cx);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("Completed 日本語")
        );
        chat.run = None;
        chat.copy_last_response(cx);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("Still streaming")
        );
    });
}

/// A file read's presentation, which the views fold.
fn read(target: &str) -> Option<String> {
    Some(format!(
        r#"{{"version":1,"kind":"read","title":"Read","target":"{target}","arguments":{{}},"before":null,"after":null,"preview_omitted":null,"duration_ms":null}}"#
    ))
}

fn tool_started(sequence: i64, call_id: &str, target: &str) -> SequencedAgentEvent {
    event(
        sequence,
        AgentEvent::ToolStarted {
            call_id: call_id.to_owned(),
            name: "file_read".to_owned(),
            target: Some(target.to_owned()),
            presentation_json: read(target),
        },
    )
}

fn tool_finished(sequence: i64, call_id: &str, target: &str) -> SequencedAgentEvent {
    event(
        sequence,
        AgentEvent::ToolResult {
            call_id: call_id.to_owned(),
            name: "file_read".to_owned(),
            target: Some(target.to_owned()),
            presentation_json: read(target),
            output: "contents".to_owned(),
            ok: true,
            outcome: None,
            duration_ms: Some(3),
        },
    )
}

#[gpui::test]
fn streamed_text_appends_to_one_row(cx: &mut TestAppContext) {
    let chat = following_a_run(cx);
    let batch = vec![
        event(
            1,
            AgentEvent::AssistantDelta {
                text: "Hel".to_owned(),
            },
        ),
        event(
            2,
            AgentEvent::AssistantDelta {
                text: "lo".to_owned(),
            },
        ),
    ];
    let kept = chat.update(cx, |chat, cx| chat.apply_events(0, batch, cx));
    assert!(kept, "the run is still going");
    chat.read_with(cx, |chat, _| {
        assert_eq!(chat.rows.len(), 1, "tokens extend the same row");
        match &chat.rows[0] {
            Row::Assistant { text, .. } => assert_eq!(text, "Hello"),
            other => panic!("expected assistant text, got {other:?}"),
        }
    });
}

/// Three finished reads in a row.
fn three_reads(cx: &mut TestAppContext) -> Entity<ChatView> {
    let chat = following_a_run(cx);
    let batch = vec![
        tool_started(1, "a", "src/a.rs"),
        tool_finished(2, "a", "src/a.rs"),
        tool_started(3, "b", "src/b.rs"),
        tool_finished(4, "b", "src/b.rs"),
        tool_started(5, "c", "src/c.rs"),
        tool_finished(6, "c", "src/c.rs"),
    ];
    chat.update(cx, |chat, cx| {
        chat.apply_events(0, batch, cx);
    });
    chat
}

#[gpui::test]
fn completed_turn_shows_one_summary_and_full_opens_its_steps(cx: &mut TestAppContext) {
    let chat = following_a_run(cx);
    chat.update(cx, |chat, cx| {
        chat.apply_events(
            0,
            vec![
                tool_started(1, "a", "src/a.rs"),
                tool_finished(2, "a", "src/a.rs"),
                event(
                    3,
                    AgentEvent::AssistantDelta {
                        text: "One more check.".into(),
                    },
                ),
                tool_started(4, "b", "src/b.rs"),
                tool_finished(5, "b", "src/b.rs"),
                event(6, AgentEvent::RunCompleted),
            ],
            cx,
        );
        chat.show_views(ToolCallView::Minimal, CodemodeCallView::Tools, cx);
        assert_eq!(
            chat.activity[0].line.as_ref().unwrap().label,
            "Worked for 1s · 2 steps"
        );
        assert!(chat.activity[1..].iter().all(|row| row.line.is_none()));
        assert_eq!(
            chat.activity[1].step,
            ActivityStep::Plain,
            "the answer stays visible"
        );
        assert_eq!(chat.activity[2].step, ActivityStep::Hidden);
        chat.toggle_activity(0, cx);
        assert_eq!(chat.activity[2].step, ActivityStep::Inset);
        chat.show_views(ToolCallView::Full, CodemodeCallView::Tools, cx);
        assert!(chat.activity[0].line.as_ref().unwrap().open);
        assert_eq!(chat.activity[2].step, ActivityStep::Inset);
    });
}

#[gpui::test]
fn minimal_and_full_keep_each_call_on_its_own_line(cx: &mut TestAppContext) {
    let chat = three_reads(cx);
    for view in [ToolCallView::Minimal, ToolCallView::Full] {
        chat.update(cx, |chat, cx| {
            chat.show_views(view, CodemodeCallView::Tools, cx)
        });
        chat.read_with(cx, |chat, _| {
            assert!(chat.folds.iter().all(|fold| *fold == Fold::Plain));
        });
    }
}

#[gpui::test]
fn changing_the_tool_view_drops_calls_opened_by_hand(cx: &mut TestAppContext) {
    let chat = three_reads(cx);
    chat.update(cx, |chat, cx| {
        chat.show_views(ToolCallView::Minimal, CodemodeCallView::Tools, cx);
        chat.toggle_call(1, cx);
        chat.toggle_output(2, cx);
    });
    chat.read_with(cx, |chat, _| {
        assert!(chat.flipped_calls.contains(&1));
        assert!(chat.unfolded_outputs.contains(&2));
    });
    chat.update(cx, |chat, cx| {
        chat.show_views(ToolCallView::Full, CodemodeCallView::Tools, cx)
    });
    chat.read_with(cx, |chat, _| {
        assert!(
            chat.flipped_calls.is_empty(),
            "every call takes the new view"
        );
        assert!(chat.unfolded_outputs.is_empty());
    });
}

#[gpui::test]
fn drafts_are_kept_separately_for_each_chat(cx: &mut TestAppContext) {
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.set_draft_text(1, "first chat".to_owned(), cx);
        chat.set_draft_text(2, "second chat".to_owned(), cx);
    });
    chat.read_with(cx, |chat, _| {
        let first: &Draft = &chat.drafts[&1];
        let second: &Draft = &chat.drafts[&2];
        assert_eq!(first.text, "first chat");
        assert_eq!(second.text, "second chat");
        assert!(first.dirty && second.dirty, "both wait for their save");
    });
}

#[gpui::test]
fn a_run_end_releases_the_composer(cx: &mut TestAppContext) {
    let chat = following_a_run(cx);
    let batch = vec![
        event(
            1,
            AgentEvent::AssistantDelta {
                text: "Done".to_owned(),
            },
        ),
        event(2, AgentEvent::RunCompleted),
    ];
    let kept = chat.update(cx, |chat, cx| chat.apply_events(0, batch, cx));
    assert!(!kept, "a terminal event ends the stream");
    chat.read_with(cx, |chat, _| assert!(chat.run.is_none()));
}

#[gpui::test]
fn a_stale_draft_reply_cannot_replace_newer_text(cx: &mut TestAppContext) {
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.drafts.insert(
            7,
            Draft {
                text: "newer".to_owned(),
                revision: 5,
                loaded: true,
                ..Default::default()
            },
        );
        chat.apply_draft(
            7,
            ComposerDraft {
                chat_id: 7,
                revision: 4,
                text: "older".to_owned(),
            },
            cx,
        );
    });
    chat.read_with(cx, |chat, _| {
        let draft = &chat.drafts[&7];
        assert_eq!(draft.text, "newer");
        assert_eq!(draft.revision, 5);
    });
}

#[gpui::test]
fn a_failed_stop_request_leaves_the_run_stoppable(cx: &mut TestAppContext) {
    let chat = following_a_run(cx);
    chat.update(cx, |chat, cx| {
        chat.run.as_mut().expect("a run is going").cancel_requested = true;
        chat.stop_failed(chat.epoch, "run-1", "offline".to_owned(), cx);
    });
    chat.read_with(cx, |chat, _| {
        let run = chat.run.as_ref().expect("the run is still going");
        assert!(!run.cancel_requested, "Stop can be pressed again");
        assert_eq!(
            chat.notice.as_deref(),
            Some("Couldn't stop the reply. Try again.")
        );
    });
}

#[gpui::test]
fn send_waits_for_autosave_and_keeps_follow_up_text_separate(cx: &mut TestAppContext) {
    network(cx);
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.chat_id = Some(7);
        chat.runtime = Some(choice());
        chat.drafts.insert(
            7,
            Draft {
                text: "AB".into(),
                revision: 4,
                loaded: true,
                dirty: true,
                saving: true,
                ..Default::default()
            },
        );
        chat.composer
            .update(cx, |composer, cx| composer.set_text("AB", cx));
        chat.send(cx);
        assert!(chat.rows.is_empty(), "send must wait for the earlier save");
        assert_eq!(chat.drafts[&7].pending_send.as_ref().unwrap().text, "AB");
        chat.composer
            .update(cx, |composer, cx| composer.set_text("follow up", cx));
        chat.on_edited(cx);
        chat.save_draft(7, cx);
        chat.on_draft_saved(
            7,
            Ok((
                "A".into(),
                ComposerDraft {
                    chat_id: 7,
                    revision: 5,
                    text: "A".into(),
                },
            )),
            cx,
        );
        assert_eq!(chat.drafts[&7].revision, 5);
        assert!(chat.drafts[&7].sending);
        assert!(
            !chat.drafts[&7].saving,
            "follow-up autosave waits for submission"
        );
        assert!(chat.drafts[&7].pending_send.is_none());
        assert_eq!(chat.drafts[&7].text, "follow up");
        assert!(matches!(&chat.rows[0], Row::User { text, .. } if text == "AB"));
        chat.save_draft(7, cx);
        assert!(!chat.drafts[&7].saving);
    });
}

#[gpui::test]
fn a_late_save_reply_cannot_roll_the_draft_back(cx: &mut TestAppContext) {
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.drafts.insert(
            7,
            Draft {
                text: "newer".to_owned(),
                revision: 5,
                loaded: true,
                saving: true,
                ..Default::default()
            },
        );
        let saved = ComposerDraft {
            chat_id: 7,
            revision: 4,
            text: "older".to_owned(),
        };
        chat.on_draft_saved(7, Ok(("older".to_owned(), saved)), cx);
    });
    chat.read_with(cx, |chat, _| {
        let draft = &chat.drafts[&7];
        assert_eq!(draft.revision, 5);
        assert_eq!(draft.text, "newer");
    });
}

#[test]
fn advanced_settings_need_exactly_one_ready_account() {
    let account = |id: &str, enabled: bool, claim_required: bool| ProviderAccountView {
        region: String::new(),
        connection_message: None,
        method: String::new(),
        revision: None,
        operation_id: None,
        claim_required,
        id: id.to_owned(),
        provider_id: "openai".to_owned(),
        label: id.to_owned(),
        enabled,
        credential_present: true,
        signed_in_as: None,
        plan: None,
    };
    let picked = |accounts: &[ProviderAccountView]| {
        ready_account(accounts).map(|account| account.id.clone())
    };
    assert_eq!(picked(&[account("a", true, false)]), Some("a".to_owned()));
    assert!(picked(&[account("a", true, false), account("b", true, false)]).is_none());
    assert!(picked(&[account("a", true, true)]).is_none());
    assert!(picked(&[account("a", false, false)]).is_none());
    assert!(picked(&[]).is_none());
}

#[gpui::test]
fn an_empty_chat_centres_the_composer_under_its_hint(cx: &mut TestAppContext) {
    network(cx);
    let (_chat, cx) = cx.add_window_view(|_, cx| ChatView::new(session(), cx));
    cx.run_until_parked();
    let view = cx.debug_bounds("chat-view").expect("the chat is drawn");
    let composer = cx
        .debug_bounds("chat-empty-composer")
        .expect("an empty chat shows its composer in the middle");
    // Without a model there is something to say, 32px above the composer.
    let hint = cx
        .debug_bounds("chat-empty-hint")
        .expect("the connect hint is shown");
    assert_eq!(hint.bottom() + gpui::px(32.), composer.top());
    let middle = |bounds: gpui::Bounds<gpui::Pixels>| bounds.top() + bounds.size.height / 2.;
    assert!((f32::from(middle(composer)) - f32::from(middle(view))).abs() < 1.);
}

#[gpui::test]
fn latest_is_hidden_while_following(cx: &mut TestAppContext) {
    cx.new(|cx| {
        let mut chat = ChatView::new(session(), cx);
        chat.rows.push(Row::User {
            text: "Hello".into(),
            files: vec![],
        });
        chat.list_bottom = true;
        chat.list = super::new_transcript_list(cx, true, 1);
        assert!(!chat.latest_shown());
        chat
    });
}

#[gpui::test]
fn latest_shows_only_with_messages_scrolled_up(cx: &mut TestAppContext) {
    cx.new(|cx| {
        let mut chat = ChatView::new(session(), cx);
        chat.rows.push(Row::User {
            text: "Hello".into(),
            files: vec![],
        });
        chat.list_bottom = true;
        chat.list = super::new_transcript_list(cx, true, 1);
        chat.list.scroll_to(gpui::ListOffset::default());
        assert!(chat.latest_shown());
        chat.rows.clear();
        assert!(!chat.latest_shown());
        chat
    });
}

#[gpui::test]
fn latest_click_resumes_following_and_hides_the_pill(cx: &mut TestAppContext) {
    cx.new(|cx| {
        let mut chat = ChatView::new(session(), cx);
        chat.rows.push(Row::User {
            text: "Hello".into(),
            files: vec![],
        });
        chat.list_bottom = true;
        chat.list = super::new_transcript_list(cx, true, 1);
        chat.list.scroll_to(gpui::ListOffset::default());
        chat.jump_latest(cx);
        assert!(!chat.latest_shown());
        chat.list.splice(1..1, 1);
        assert_eq!(chat.list.logical_scroll_top().item_ix, 2);
        chat
    });
}

#[gpui::test]
fn show_and_clear_before_first_message_need_no_model_or_run(cx: &mut TestAppContext) {
    network(cx);
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        for command in ["/goal", "/goal --clear"] {
            chat.composer
                .update(cx, |composer, cx| composer.set_text(command, cx));
            chat.on_edited(cx);
            chat.sync_composer(cx);
            assert!(chat.composer.read(cx).can_send(cx));
            chat.send(cx);
            assert_eq!(chat.notice.as_deref(), Some("No goal is set."));
            assert!(chat.chat_id.is_none() && chat.run.is_none() && chat.rows.is_empty());
            assert_eq!(chat.composer.read(cx).text(cx), "");
        }
    });
}

#[gpui::test]
fn setting_a_goal_waits_for_save_then_dispatches_one_plan(cx: &mut TestAppContext) {
    network(cx);
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.runtime = Some(choice());
        chat.composer.update(cx, |composer, cx| composer.set_text("/goal Inspect the project", cx));
        chat.on_edited(cx);
        chat.send(cx);
        chat.send(cx); // A second submit while creating/saving must not dispatch.
        chat.on_goal_created(chat.epoch, Ok(7), cx);
        assert!(chat.rows.is_empty() && chat.run.is_none());
        chat.composer.update(cx, |composer, cx| composer.set_text("next draft", cx));
        chat.on_edited(cx);
        chat.runtime = None; // The plan keeps the submitted runtime, not today's picker.
        let saved = kanto_contracts::conversations::ChatGoal { chat_id: 7, revision: 1, value: Some("Inspect the project".into()) };
        chat.on_goal_saved(chat.epoch, Ok(saved.clone()), cx);
        chat.on_goal_saved(chat.epoch, Ok(saved), cx);
        assert!(matches!(&chat.rows[..], [Row::User { text, .. }] if text == "/plan Inspect the project"));
        assert!(chat.drafts[&7].sending);
        assert_eq!(chat.composer.read(cx).text(cx), "next draft");
        chat.drafts.get_mut(&7).unwrap().dirty = false; // Earlier autosave acknowledged this edit.
        chat.on_sent(chat.epoch, 7, "/plan Inspect the project".into(), vec![], Err("rejected".into()), cx);
        assert_eq!(chat.composer.read(cx).text(cx), "next draft");
        assert!(chat.drafts[&7].dirty); // Restore it over the plan text saved for admission.
        assert_eq!(chat.notice.as_deref(), Some("Couldn't send the message. Try again."));
    });
}

#[gpui::test]
fn failed_or_stale_goal_save_keeps_the_draft_and_starts_no_run(cx: &mut TestAppContext) {
    network(cx);
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.chat_id = Some(7);
        chat.drafts.insert(
            7,
            Draft {
                loaded: true,
                ..Default::default()
            },
        );
        chat.runtime = Some(choice());
        for stale in [false, true] {
            chat.composer
                .update(cx, |composer, cx| composer.set_text("/goal Keep this", cx));
            chat.on_edited(cx);
            chat.send(cx);
            let epoch = chat.epoch;
            let result = if stale {
                chat.epoch += 1;
                Ok(kanto_contracts::conversations::ChatGoal {
                    chat_id: 7,
                    revision: 1,
                    value: Some("Keep this".into()),
                })
            } else {
                Err("conflict".into())
            };
            chat.on_goal_saved(epoch, result, cx);
            if !stale {
                assert_eq!(
                    chat.notice.as_deref(),
                    Some("Couldn't save the goal. Try again.")
                );
            } else {
                assert!(chat.notice.is_none());
            }
            assert_eq!(chat.composer.read(cx).text(cx), "/goal Keep this");
            assert!(chat.rows.is_empty() && chat.run.is_none() && !chat.drafts[&7].sending);
        }
    });
}

#[gpui::test]
fn failed_autosave_keeps_dirty_multiline_draft_without_notice(cx: &mut TestAppContext) {
    network(cx);
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.drafts.insert(
            7,
            Draft {
                text: "first\n日本語\n".into(),
                revision: 5,
                loaded: true,
                dirty: true,
                saving: true,
                ..Default::default()
            },
        );
        chat.on_draft_saved(7, Err(kanto_client::connection::ClientError::Offline), cx);
        let draft = &chat.drafts[&7];
        assert_eq!(draft.text, "first\n日本語\n");
        assert_eq!(draft.revision, 5);
        assert!(draft.dirty && !draft.saving && draft.timer.is_some());
        assert!(chat.notice.is_none());
    });
}

#[gpui::test]
fn dropped_feed_keeps_run_and_replays_without_another_send(cx: &mut TestAppContext) {
    let chat = following_a_run(cx);
    chat.update(cx, |chat, cx| {
        chat.apply_events(
            0,
            vec![event(1, AgentEvent::AssistantDelta { text: "Hel".into() })],
            cx,
        );
        for result in [Err("raw feed failure".into()), Ok(())] {
            chat.on_stream_closed(0, result, cx);
            let run = chat.run.as_ref().unwrap();
            assert_eq!((&*run.run_id, run.after), ("run-1", 1));
            assert!(!run.cancel_requested && chat.tasks.stream.is_some());
            assert!(chat.notice.is_none() && !chat.creating && !chat.sending());
        }
        chat.apply_events(
            0,
            vec![
                event(1, AgentEvent::AssistantDelta { text: "Hel".into() }),
                event(2, AgentEvent::AssistantDelta { text: "lo".into() }),
            ],
            cx,
        );
        assert!(matches!(&chat.rows[..], [Row::Assistant { text, .. }] if text == "Hello"));
        assert_eq!(chat.run.as_ref().unwrap().after, 2);
        chat.apply_events(0, vec![event(3, AgentEvent::RunCompleted)], cx);
        assert!(chat.run.is_none() && chat.notice.is_none());
    });
}

#[gpui::test]
fn fork_failure_has_one_plain_notice_and_success_clears_it(cx: &mut TestAppContext) {
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.forking = true;
        chat.on_forked(Err("raw fork failure".into()), cx);
        assert!(!chat.forking);
        assert_eq!(
            chat.notice.as_deref(),
            Some("Couldn't fork the chat. Try again.")
        );
        chat.on_forked(Ok(8), cx);
        assert!(chat.notice.is_none());
    });
}

#[gpui::test]
fn rejected_tool_call_preference_names_the_setting(cx: &mut TestAppContext) {
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        assert_eq!(chat.tool_view_save_error(), None);
        chat.show_tool_view_save_error(cx);
        assert_eq!(
            chat.tool_view_save_error(),
            Some("Couldn't save the Tool calls setting. Try again.")
        );
    });
}

#[gpui::test]
fn rejected_preferences_keep_exact_selection_and_one_picker_line(cx: &mut TestAppContext) {
    use kanto_contracts::providers::{catalog::ModelProtocol, pools::ModelSelection};
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        let mut selected = choice();
        selected.model_selection = Some(ModelSelection::Direct {
            provider_id: selected.provider_id.clone(),
            account_id: "chosen-account".into(),
            model_id: selected.model_id.clone(),
            protocol: ModelProtocol::OpenAiResponses,
        });
        chat.runtime = Some(selected.clone());
        chat.access = super::AccessScope::ReadOnly;
        for access_picker in [false, true] {
            chat.on_preference_saved(
                Err("raw save failure".into()),
                Some((Some(choice()), None)),
                access_picker,
                cx,
            );
            let kept = chat.runtime.as_ref().unwrap();
            assert!(kept == &selected);
            assert_eq!(chat.access, super::AccessScope::ReadOnly);
            assert!(chat.notice.is_none());
            assert_eq!(
                chat.composer.read(cx).preference_error(access_picker),
                Some("Couldn't change the access level. Try again.")
            );
            let mut saved = selected.clone();
            saved.model_label = saved.model_id.clone();
            chat.on_preference_saved(
                Err("lost reply".into()),
                Some((Some(saved), Some(chat.access))),
                access_picker,
                cx,
            );
            assert!(chat
                .composer
                .read(cx)
                .preference_error(access_picker)
                .is_none());
        }
    });
}

#[gpui::test]
fn advanced_settings_read_failure_keeps_the_menu_quiet(cx: &mut TestAppContext) {
    let chat = cx.new(|cx| ChatView::new(session(), cx));
    chat.update(cx, |chat, cx| {
        chat.runtime = Some(choice());
        chat.on_advanced_settings(Err("raw account failure".into()), cx);
        assert!(chat.notice.is_none() && chat.composer.read(cx).notice.is_none());
        assert!(chat.runtime.as_ref().unwrap() == &choice());
    });
}
