use super::*;

#[test]
fn remembers_the_stream_run_id_only_for_the_selected_chat_and_not_quota() {
    let mut dom = VirtualDom::new(|| {
        let mut app = use_signal(AppState::default);
        use_hook(move || {
            use kanto_contracts::runs::RunStop;
            app.write().chat.selected_chat = 7;
            let failure = AgentEvent::RunFailed {
                message: "provider response".into(),
                stop: None,
                user_started: false,
            };
            remember_live_failure(app, 8, "some-other-chat", &failure);
            remember_live_failure(
                app,
                7,
                "interrupted",
                &AgentEvent::RunInterrupted {
                    message: String::new(),
                },
            );
            remember_live_failure(
                app,
                7,
                "quota",
                &AgentEvent::RunFailed {
                    message: String::new(),
                    stop: Some(RunStop::UsageLimit {
                        provider: "provider".into(),
                        account_id: "account".into(),
                        account_label: "Account".into(),
                        model: "model".into(),
                        resets_at: None,
                    }),
                    user_started: true,
                },
            );
            assert!(app.peek().chat.live_failed_run.is_none());
            remember_live_failure(app, 7, "exact-stream-id", &failure);
            assert_eq!(
                app.peek().chat.live_failed_run.as_ref().unwrap().1,
                "exact-stream-id"
            );
            set_pending_run(app, 7);
            assert!(app.peek().chat.live_failed_run.is_none());
        });
        rsx! {}
    });
    dom.rebuild_in_place();
}

#[test]
fn unread_access_preference_denies_real_sender_without_consuming_the_draft() {
    fn fixture() -> Element {
        let app = use_signal(|| {
            let mut state = AppState::default();
            state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
                runtime_id: "a".repeat(32),
                principal_id: "owner".into(),
                session_id: "b".repeat(64),
            });
            state.chat.selected_chat = 7;
            state.chat.input = "Keep this draft when access is unknown".into();
            crate::features::chat_sessions::state::synchronize(&mut state);
            state
        });
        crate::features::goal::provide(Err(ClientError::Unauthorized), String::new());
        access::provide();
        use_hook(move || {
            send_message(app);
            assert_eq!(
                app.peek().chat.input,
                "Keep this draft when access is unknown"
            );
            assert!(app.peek().chat.pending_submission.is_none());
            assert!(app.peek().chat.pending_run_chat_id.is_none());
            assert!(app
                .peek()
                .chat
                .submission_notice
                .as_ref()
                .is_some_and(|s| s.contains("saved access")));
        });
        rsx! {}
    }
    VirtualDom::new(fixture).rebuild_in_place();
}

#[test]
fn loading_does_not_admit_a_goal_command() {
    fn fixture() -> Element {
        let app = use_signal(|| {
            let mut state = AppState::default();
            state.chat.loading_chat = true;
            state.chat.input = "/goal keep this draft".into();
            state
        });
        use_hook(move || {
            // No goal/connection service is installed: loading must return
            // before looking one up, spawning work, or consuming the draft.
            send_message(app);
            assert_eq!(app.peek().chat.input, "/goal keep this draft");
            assert!(app.peek().chat.pending_submission.is_none());
            let mut app = app;
            app.write().chat.loading_chat = false;
            app.write().chat.conversation_pending = true;
            send_message(app);
            assert_eq!(app.peek().chat.input, "/goal keep this draft");
            assert!(app.peek().chat.pending_submission.is_none());
        });
        rsx! {}
    }
    VirtualDom::new(fixture).rebuild_in_place();
}

#[test]
fn streaming_deltas_stay_out_of_app_state_until_the_message_settles() {
    fn fixture() -> Element {
        let mut app = use_signal(AppState::default);
        let live = use_signal(LiveRun::default);
        use_hook(move || {
            app.write().chat.selected_chat = 3;
            let mut projection = Projection::new(app, app.peek().chat.selected_chat as i64);
            apply_agent_event(
                app,
                Some(live),
                3,
                AgentEvent::AssistantDelta { text: "Hel".into() },
                &mut projection,
            );
            let message_id = projection.rows[&0];
            assert_eq!(live.peek().content, "Hel");
            assert_eq!(
                app.peek()
                    .chat
                    .messages
                    .iter()
                    .find(|m| m.id == message_id)
                    .unwrap()
                    .content,
                "",
                "tokens must not be written into the durable row"
            );
            apply_agent_event(
                app,
                Some(live),
                3,
                AgentEvent::AssistantDelta { text: "lo".into() },
                &mut projection,
            );
            assert_eq!(live.peek().message_id, message_id);
            assert_eq!(live.peek().content, "Hello");
            apply_agent_event(
                app,
                Some(live),
                3,
                AgentEvent::AssistantMessageCompleted,
                &mut projection,
            );
            assert!(!live.peek().is_streaming());
            let settled = app
                .peek()
                .chat
                .messages
                .iter()
                .find(|m| m.id == message_id)
                .unwrap()
                .clone();
            assert_eq!(settled.content, "Hello");
            assert!(settled.persisted);
        });
        rsx! { div {} }
    }
    let mut dom = VirtualDom::new(fixture);
    dom.rebuild_in_place();
}

#[test]
fn interleaved_text_survives_switching_completion_and_replay() {
    fn received(app: Signal<AppState>, live: Signal<LiveRun>) -> Vec<(MessageRole, String)> {
        let tail = live.peek();
        app.peek()
            .chat
            .messages
            .iter()
            .map(|message| {
                let mut content = message.content.clone();
                if message.id == tail.message_id {
                    content.push_str(&tail.content);
                }
                (message.role, content)
            })
            .collect()
    }
    fn fixture() -> Element {
        let mut app = use_signal(AppState::default);
        let live = use_signal(LiveRun::default);
        use_hook(move || {
            app.write().chat.selected_chat = 7;
            let mut projection = Projection::new(app, 7);
            let reason = "思考 café🙂\n".repeat(1_000);
            let answer = "Answer 界🙂\n".repeat(1_000);
            let events = [
                AgentEvent::ThinkingDelta {
                    text: reason.clone(),
                },
                AgentEvent::AssistantDelta {
                    text: answer.clone(),
                },
                AgentEvent::ThinkingDelta {
                    text: "reason tail".into(),
                },
                AgentEvent::AssistantDelta {
                    text: "answer tail".into(),
                },
                AgentEvent::ThinkingDelta {
                    text: " 終".into()
                },
            ];
            let expected = vec![
                (MessageRole::Thinking, format!("{reason}reason tail 終")),
                (MessageRole::Assistant, format!("{answer}answer tail")),
            ];
            for event in events.iter().cloned() {
                apply_agent_event(app, Some(live), 7, event, &mut projection);
            }
            assert_eq!(received(app, live), expected);

            // Reconnect uses the same shared replay and graphical projection,
            // not a second text accumulator or another submission.
            flush_live(app, Some(live));
            assert_eq!(received(app, live), expected);
            app.write().chat.messages.clear();
            let mut projection = Projection::new(app, 7);
            for event in unsettled_replay(&events) {
                apply_agent_event(app, Some(live), 7, event, &mut projection);
            }
            assert_eq!(received(app, live), expected);
            // Complete the assistant while the live slot belongs to thinking.
            apply_agent_event(
                app,
                Some(live),
                7,
                AgentEvent::AssistantMessageCompleted,
                &mut projection,
            );
            assert_eq!(received(app, live), expected);
            apply_agent_event(
                app,
                Some(live),
                7,
                AgentEvent::ThinkingCompleted,
                &mut projection,
            );
            assert_eq!(received(app, live), expected);
            assert!(!live.peek().is_streaming());
            assert!(app
                .peek()
                .chat
                .messages
                .iter()
                .all(|message| message.persisted));
            assert!(apply_agent_event(
                app,
                Some(live),
                7,
                AgentEvent::RunCompleted,
                &mut projection,
            ));
            assert_eq!(received(app, live), expected);
        });
        rsx! {}
    }
    VirtualDom::new(fixture).rebuild_in_place();
}

#[test]
fn cancelled_stream_flushes_the_partial_tail_and_clears_the_live_signal() {
    fn fixture() -> Element {
        let mut app = use_signal(AppState::default);
        let live = use_signal(LiveRun::default);
        use_hook(move || {
            app.write().chat.selected_chat = 3;
            let mut projection = Projection::new(app, app.peek().chat.selected_chat as i64);
            apply_agent_event(
                app,
                Some(live),
                3,
                AgentEvent::AssistantDelta {
                    text: "partial".into(),
                },
                &mut projection,
            );
            let message_id = projection.rows[&0];
            apply_agent_event(
                app,
                Some(live),
                3,
                AgentEvent::RunCancelled {
                    message: "Cancelled by user".into(),
                },
                &mut projection,
            );
            assert!(!live.peek().is_streaming(), "the live tail must be cleared");
            assert_eq!(
                app.peek()
                    .chat
                    .messages
                    .iter()
                    .find(|m| m.id == message_id)
                    .unwrap()
                    .content,
                "partial",
                "the partial tail stays visible after cancellation"
            );
        });
        rsx! { div {} }
    }
    let mut dom = VirtualDom::new(fixture);
    dom.rebuild_in_place();
}

#[test]
fn framing_and_returning_to_a_chat_do_not_settle_or_retarget_work() {
    fn fixture() -> Element {
        let relay = crate::features::authority_retirement::provide();
        crate::features::authority_retirement::provide_root_authority(&relay.capture());
        let mut app = use_signal(AppState::default);
        use_hook(move || {
            app.write().auth.binding = Some(kanto_contracts::identity::SessionBinding {
                runtime_id: "a".repeat(32),
                principal_id: "owner".into(),
                session_id: "b".repeat(64),
            });
            app.write().chat.selected_chat = 7;
            app.write().chat.pending_run_chat_id = Some(7);
            let source = run_view::capture(app);
            assert!(
                source.current(),
                "real owner/root is current BEFORE the stale reader probe"
            );
            let mut projection = Projection::new(app, app.peek().chat.selected_chat as i64);
            assert!(!apply_agent_event(
                app,
                source.live,
                7,
                AgentEvent::Done,
                &mut projection,
            ));
            assert_eq!(app.peek().chat.pending_run_chat_id, Some(7));
            assert!(apply_agent_event(
                app,
                source.live,
                7,
                AgentEvent::RunCompleted,
                &mut projection,
            ));
            assert_eq!(app.peek().chat.pending_run_chat_id, None);
            app.write().chat.selected_chat = 8;
            app.write().chat.clear_attachments();
            app.write().chat.selected_chat = 7;
            app.write().chat.clear_attachments();
            assert!(
                !source.current(),
                "returning to the same chat cannot revive an old reader"
            );
        });
        rsx! { Div {} }
    }
    VirtualDom::new(fixture).rebuild_in_place();
}

#[test]
fn shared_terminal_trace_records_the_same_typed_ending_as_the_shared_projection() {
    let trace = [
        AgentEvent::AssistantMessageCompleted,
        AgentEvent::AssistantDelta {
            text: "partial".into(),
        },
        AgentEvent::RunInterrupted {
            message: "app restarted".into(),
        },
    ];
    assert_eq!(
        kanto_frontend_shared::conversations::ending::observed_ending(&trace),
        Some(RunEnding::Interrupted)
    );
    fn fixture() -> Element {
        let mut app = use_signal(AppState::default);
        use_hook(move || {
            app.write().chat.selected_chat = 7;
            app.write().chat.pending_run_chat_id = Some(7);
            let source = run_view::capture(app);
            let mut projection = Projection::new(app, app.peek().chat.selected_chat as i64);
            for event in [
                AgentEvent::AssistantMessageCompleted,
                AgentEvent::AssistantDelta {
                    text: "partial".into(),
                },
                AgentEvent::RunInterrupted {
                    message: "app restarted".into(),
                },
            ] {
                apply_agent_event(app, source.live, 7, event, &mut projection);
            }
            assert_eq!(
                app.peek().chat.last_run_ending,
                Some((7, RunEnding::Interrupted))
            );
            assert_eq!(app.peek().chat.pending_run_chat_id, None);
        });
        rsx! { div {} }
    }
    VirtualDom::new(fixture).rebuild_in_place();
}

#[test]
fn eof_without_a_terminal_trace_never_records_an_ending() {
    let trace = [AgentEvent::AssistantMessageCompleted, AgentEvent::Done];
    assert_eq!(
        kanto_frontend_shared::conversations::ending::observed_ending(&trace),
        None
    );
    fn fixture() -> Element {
        let mut app = use_signal(AppState::default);
        use_hook(move || {
            app.write().chat.selected_chat = 7;
            app.write().chat.pending_run_chat_id = Some(7);
            let source = run_view::capture(app);
            let mut projection = Projection::new(app, app.peek().chat.selected_chat as i64);
            for event in [AgentEvent::AssistantMessageCompleted, AgentEvent::Done] {
                assert!(!apply_agent_event(
                    app,
                    source.live,
                    7,
                    event,
                    &mut projection,
                ));
            }
            assert_eq!(app.peek().chat.last_run_ending, None);
            // Reader loss is reconnect state, never durable settlement.
            assert_eq!(app.peek().chat.pending_run_chat_id, Some(7));
        });
        rsx! { div {} }
    }
    VirtualDom::new(fixture).rebuild_in_place();
}

#[test]
fn failed_tool_lifecycle_status_remains_specific() {
    assert_eq!(
        ToolStatus::from(project_tool_outcome("file_read", true, "ok", None)),
        ToolStatus::Succeeded
    );
    assert_eq!(
        ToolStatus::from(project_tool_outcome(
            "file_read",
            false,
            "File not found: cancel.rs.",
            None
        )),
        ToolStatus::Failed
    );
    assert_eq!(
        ToolStatus::from(project_tool_outcome(
            "file_read",
            false,
            "File not found: interrupt.rs.",
            None
        )),
        ToolStatus::Failed
    );
    assert_eq!(
        ToolStatus::from(project_tool_outcome(
            "file_read",
            false,
            "permission denied",
            None
        )),
        ToolStatus::Failed
    );
}

#[test]
fn reconnect_replays_only_the_unsettled_reasoning_or_answer() {
    let events = vec![
        AgentEvent::AssistantDelta { text: "old".into() },
        AgentEvent::AssistantMessageCompleted,
        AgentEvent::TurnStarted {
            turn: 2,
            attempt: 1,
        },
        AgentEvent::ThinkingDelta {
            text: "reasoning".into(),
        },
        AgentEvent::AssistantDelta {
            text: "answer".into(),
        },
    ];
    let replay = unsettled_replay(&events);
    assert_eq!(replay, events[2..]);
    assert!(!replay
        .iter()
        .any(|event| { matches!(event, AgentEvent::AssistantDelta { text } if text == "old") }));
}

#[test]
fn reconnect_keeps_streaming_tool_retry_and_child_progress() {
    let events = vec![
        AgentEvent::AssistantMessageCompleted,
        AgentEvent::ToolStarted {
            call_id: "tool".into(),
            name: "subagent_start".into(),
            target: None,
            presentation_json: None,
        },
        AgentEvent::ToolArgumentsDelta {
            call_id: "tool".into(),
            delta: "{\"agent".into(),
        },
        AgentEvent::RetryScheduled {
            turn: 1,
            attempt: 2,
            max: 2,
            delay_ms: 250,
            reason: kanto_contracts::providers::ProviderFailureReason::RateLimit,
            user_started: true,
        },
        AgentEvent::ChildRunStarted {
            run_id: "child".into(),
            agent_id: "reviewer".into(),
            agent_name: Some("Vega".into()),
            task: Some("Check the sources".into()),
            depth: 1,
        },
        AgentEvent::ChildRunProgress {
            run_id: "child".into(),
            agent_id: "reviewer".into(),
            status: "retrying".into(),
            detail: "Retrying attempt 2".into(),
        },
    ];
    assert_eq!(unsettled_replay(&events), events[1..]);
}

#[test]
fn reconnect_projects_settled_tools_to_their_single_result() {
    let events = vec![
        AgentEvent::ToolStarted {
            call_id: "done".into(),
            name: "read".into(),
            target: None,
            presentation_json: None,
        },
        AgentEvent::ToolResult {
            call_id: "done".into(),
            name: "read".into(),
            target: None,
            presentation_json: None,
            output: "saved".into(),
            ok: true,
            outcome: Some(kanto_contracts::runs::ToolOutcome::Success),
            duration_ms: None,
        },
        AgentEvent::ToolStarted {
            call_id: "pending".into(),
            name: "read".into(),
            target: None,
            presentation_json: None,
        },
    ];
    assert_eq!(
        unsettled_replay(&events),
        vec![events[1].clone(), events[2].clone()],
        "a settled call must replay as its durable result, never an empty start"
    );
}

#[test]
fn replaying_a_settled_tool_updates_the_existing_card() {
    fn fixture() -> Element {
        let mut app = use_signal(AppState::default);
        use_hook(move || {
            let mut projection = Projection::new(app, app.peek().chat.selected_chat as i64);
            let started = AgentEvent::ToolStarted {
                call_id: "call-7".into(),
                name: "file_read".into(),
                target: None,
                presentation_json: None,
            };
            let result = AgentEvent::ToolResult {
                call_id: "call-7".into(),
                name: "file_read".into(),
                target: None,
                presentation_json: None,
                output: "done".into(),
                ok: true,
                outcome: Some(kanto_contracts::runs::ToolOutcome::Success),
                duration_ms: None,
            };
            assert!(!apply_agent_event(app, None, 7, started, &mut projection,));
            assert!(!apply_agent_event(
                app,
                None,
                7,
                result.clone(),
                &mut projection,
            ));
            assert!(!apply_agent_event(app, None, 7, result, &mut projection,));
            let cards = app
                .peek()
                .chat
                .messages
                .iter()
                .filter(|message| {
                    message
                        .tool
                        .as_ref()
                        .is_some_and(|tool| tool.id == "call-7")
                })
                .count();
            assert_eq!(
                cards, 1,
                "a replayed result must update the keyed card, not append one"
            );
        });
        rsx! { Div {} }
    }
    VirtualDom::new(fixture).rebuild_in_place();
}

#[test]
fn reconnect_retains_terminal_settlement_after_the_last_message() {
    let events = vec![
        AgentEvent::AssistantMessageCompleted,
        AgentEvent::RunCompleted,
        AgentEvent::Done,
    ];
    assert_eq!(unsettled_replay(&events), events[1..]);
}

#[test]
fn canonical_tools_keep_provider_call_ids_for_replay_deduplication() {
    let message = crate::features::conversations::state::chat_message_from_store(kanto_contracts::conversations::sessions::StoredMessage {
        steered: false,
        bot_id: None,
        attachments: Vec::new(),
        id: 42,
        chat_id: 1,
        role: "tool".into(),
        content: "done".into(),
        tool_name: Some("file_read".into()),
        tool_title: None,
        tool_target: None,
        tool_success: Some(true),
        provider_payload_json: Some(
            r#"{"role":"tool","content":"done","content_parts":[],"tool_calls":[],"tool_call_id":"call-7","tool_name":"file_read"}"#.into(),
        ),
        tool_presentation_json: None,
    });
    assert_eq!(message.tool.unwrap().id, "call-7");
}

#[test]
fn graphical_rows_and_live_tail_follow_the_shared_projection() {
    fn fixture() -> Element {
        let mut app = use_signal(AppState::default);
        let live = use_signal(LiveRun::default);
        use_hook(move || {
            use kanto_frontend_shared::conversations::run_projection::{
                MessageRole as Role, RunProjection,
            };
            app.write().chat.selected_chat = 7;
            app.write().chat.pending_run_chat_id = Some(7);
            let mut projection = Projection::new(app, 7);
            let mut expected = RunProjection::new(7);
            let events = [
                AgentEvent::ThinkingDelta {
                    text: "中文 café🙂\n".repeat(5_000),
                },
                AgentEvent::ThinkingPromotedToAnswer,
                AgentEvent::AssistantDelta {
                    text: "answer 尾".into(),
                },
                AgentEvent::AssistantMessageCompleted,
                AgentEvent::ToolStarted {
                    call_id: "delegate".into(),
                    name: "subagent_start".into(),
                    target: Some("reviewer".into()),
                    presentation_json: Some(
                        r#"{"title":"Review","arguments":{"agent":"reviewer"}}"#.into(),
                    ),
                },
                AgentEvent::ToolArgumentsDelta {
                    call_id: "delegate".into(),
                    delta: " tail".into(),
                },
                AgentEvent::ChildRunStarted {
                    run_id: "child".into(),
                    agent_id: "reviewer".into(),
                    agent_name: Some("Vega".into()),
                    task: Some("Check the sources".into()),
                    depth: 1,
                },
                AgentEvent::ChildRunProgress {
                    run_id: "child".into(),
                    agent_id: "reviewer".into(),
                    status: "working".into(),
                    detail: "checking 尾".into(),
                },
                AgentEvent::ChildRunCompleted {
                    run_id: "child".into(),
                    agent_id: "reviewer".into(),
                    ok: false,
                    summary: "needs work".into(),
                },
                AgentEvent::ToolResult {
                    call_id: "delegate".into(),
                    name: "subagent_start".into(),
                    target: None,
                    presentation_json: None,
                    output: "unobserved".into(),
                    ok: true,
                    outcome: Some(kanto_contracts::runs::ToolOutcome::Unknown),
                    duration_ms: Some(20),
                },
                AgentEvent::ContextCompaction { completed: false },
                AgentEvent::ContextCompaction { completed: true },
                AgentEvent::AssistantDelta {
                    text: "partial".into(),
                },
                AgentEvent::RunCancelled {
                    message: "Cancelled".into(),
                },
            ];
            for event in events {
                let update = expected.apply(&event);
                assert_eq!(
                    apply_agent_event(app, Some(live), 7, event, &mut projection),
                    update.ending.is_some()
                );
                for (index, projected) in expected.messages.iter().enumerate() {
                    let state = app.peek();
                    let row = state
                        .chat
                        .messages
                        .iter()
                        .find(|message| message.id == projection.rows[&index])
                        .unwrap();
                    let role = match projected.role {
                        Role::Thinking => MessageRole::Thinking,
                        Role::Assistant => MessageRole::Assistant,
                        Role::Tool => MessageRole::Tool,
                    };
                    assert_eq!(row.role, role);
                    let tail = live.peek();
                    let content = if tail.message_id == row.id {
                        format!("{}{}", row.content, tail.content)
                    } else {
                        row.content.clone()
                    };
                    assert_eq!(content, projected.content);
                    assert_eq!(row.tool, projected.tool);
                    assert_eq!(row.persisted, projected.persisted);
                }
            }
            assert_eq!(
                app.peek().chat.last_run_ending,
                Some((7, RunEnding::Cancelled))
            );
            assert!(!live.peek().is_streaming());
        });
        rsx! {}
    }
    VirtualDom::new(fixture).rebuild_in_place();
}

#[test]
fn a_new_chat_appears_in_the_sidebar_once_and_refreshes_the_lists() {
    let started = StartedAgentRun {
        run_id: "run".into(),
        chat_id: 9,
        title: "Fresh chat".into(),
    };
    let mut state = AppState::default();
    let before = state.projects.chat_list_epoch.clone();
    list_new_chat(&mut state, &started, Some(3));
    list_new_chat(&mut state, &started, Some(3));
    assert_eq!(state.projects.chats.len(), 1);
    assert_eq!(state.projects.chats[0].title, "Fresh chat");
    assert_eq!(state.projects.chats[0].project_id, Some(3));
    assert!(state.projects.chat_list_epoch != before);
}
