//! Questions through the same scripted provider and native loop as worker tests.
use super::*;
use kanto_contracts::runs::questions::{AnswerQuestion, PendingQuestion, QuestionStatus};

async fn start_question(h: &Harness, mode: AgentRunMode) -> PendingQuestion {
    start_run_and_wait_for_question(h, mode, "ASK-USER-TEST").await
}

pub(super) async fn start_run_and_wait_for_question(
    h: &Harness,
    mode: AgentRunMode,
    prompt: &str,
) -> PendingQuestion {
    accepted_fixture::queue(
        &h.resources,
        &h.caller,
        AgentChatIntent {
            codemode: None,
            chat_id: 1,
            prompt: prompt.into(),
            mode,
            access_scope: AccessScope::ReadOnly,
            preferred_provider_id: Some("custom".into()),
            preferred_account_id: Some(ACCOUNT.into()),
            preferred_model_id: Some(MODEL.into()),
            project_directory_id: None,
            agent_id: Some("lead".into()),
            bot_id: None,
            thinking_variant: None,
            speed_variant: None,
            attachment_ids: vec![],
            model_selection: None,
            worktree: None,
        },
        ROOT,
    )
    .await;
    ensure_run_started(&accepted_fixture::context(&h.resources, &h.caller), ROOT)
        .await
        .unwrap();
    // A read can lose a race with a result being written; the next poll sees it.
    let mut waiting;
    until!(h, "question", {
        waiting = pending_question(h).await;
        waiting.is_some()
    });
    waiting.unwrap()
}

pub(super) async fn pending_question(h: &Harness) -> Option<PendingQuestion> {
    let run = crate::runs::service::latest_active(h.database(), 1)
        .await
        .ok()??;
    run.pending_questions.into_iter().next()
}

#[tokio::test]
async fn ask_user_waits_without_spending_budget_and_delivers_custom_answer_in_plan_mode() {
    let h = Harness::start(false, 1, false).await;
    accepted_fixture::consent(&h.resources, &h.caller, 10, 8, 5).await;
    let baseline = crate::device_notifications::page(
        h.database(),
        h.caller.principal(),
        "fixture-runtime",
        kanto_contracts::device_notifications::NotificationPageRequest {
            after: None,
            limit: 32,
        },
    )
    .await
    .unwrap()
    .baseline;
    let q = start_question(&h, AgentRunMode::Plan).await;
    for _ in 0..2 {
        let page = crate::device_notifications::page(
            h.database(),
            h.caller.principal(),
            "fixture-runtime",
            kanto_contracts::device_notifications::NotificationPageRequest {
                after: Some(baseline),
                limit: 32,
            },
        )
        .await
        .unwrap();
        assert_eq!(page.events.len(), 1);
        assert_eq!(
            page.events[0].kind,
            kanto_contracts::device_preferences::NotificationKind::Question
        );
        assert_eq!(page.events[0].event_id, format!("question:{}", q.id));
    }
    let snapshot = crate::runs::observation::snapshot(&h.resources, &h.caller, ROOT)
        .await
        .unwrap();
    assert_eq!(snapshot.pending_questions, vec![q.clone()]);
    // Spend longer than the accepted deadline waiting, without altering its limits.
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(h.script.requests.lock().unwrap().len(), 1);
    assert_eq!(h.status(ROOT).await, Some(RunLifecycleState::Running));
    let answer = AnswerQuestion {
        question_id: q.id.clone(),
        answers: vec![vec!["Green".into()]],
    };
    let answered = crate::runs::questions::answer(&h.resources, &h.caller, answer.clone())
        .await
        .unwrap();
    assert_eq!(answered.status, QuestionStatus::Answered);
    assert!(
        crate::runs::questions::answer(&h.resources, &h.caller, answer)
            .await
            .is_err()
    );
    original_fixture::terminal(h.database(), ROOT).await;
    assert_eq!(
        h.status(ROOT).await,
        Some(RunLifecycleState::Completed),
        "{}",
        h.explain().await
    );
    assert_eq!(h.script.requests.lock().unwrap().len(), 2);
    let events = crate::runs::events::events_after(h.database(), ROOT, 0)
        .await
        .unwrap();
    assert!(events.iter().any(|(_, e)| matches!(e, kanto_contracts::runs::AgentEvent::QuestionUpdated { question } if question.status == QuestionStatus::Answered)));
    let result =
        crate::storage::db::queries::runs::questions::for_call(h.database(), ROOT, "question-call")
            .await
            .unwrap()
            .unwrap();
    assert_eq!(result.answers, Some(vec![vec!["Green".into()]]));
    h.close().await;
}

#[tokio::test]
async fn asking_and_answering_a_question_touch_the_person_who_is_asked() {
    let h = Harness::start(false, 1, false).await;
    let person = h.caller.principal().user_id().to_owned();
    let q = start_question(&h, AgentRunMode::Build).await;
    assert!(h.database().signals().take_touched().contains(&person));
    crate::runs::questions::answer(
        &h.resources,
        &h.caller,
        AnswerQuestion {
            question_id: q.id,
            answers: vec![vec!["Allow".into()]],
        },
    )
    .await
    .unwrap();
    assert!(h.database().signals().take_touched().contains(&person));
    h.close().await;
}

#[tokio::test]
async fn ask_user_preserves_comma_label_selections_in_model_responses() {
    for (answers, expected) in [
        (
            vec![vec!["A".to_string(), "B".to_string()]],
            "\"Question\" = [\"A\",\"B\"]",
        ),
        (vec![vec!["A, B".to_string()]], "\"Question\" = [\"A, B\"]"),
    ] {
        let h = Harness::start(false, 1, false).await;
        let question =
            start_run_and_wait_for_question(&h, AgentRunMode::Build, "ASK-USER-COMMA-TEST").await;
        crate::runs::questions::answer(
            &h.resources,
            &h.caller,
            AnswerQuestion {
                question_id: question.id,
                answers,
            },
        )
        .await
        .unwrap();
        original_fixture::terminal(h.database(), ROOT).await;
        assert_eq!(
            h.status(ROOT).await,
            Some(RunLifecycleState::Completed),
            "{}",
            h.explain().await
        );
        let requests = h.script.requests.lock().unwrap().clone();
        assert!(requests.iter().any(
            |request| request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["role"] == "tool"
                    && m["tool_call_id"] == "question-call"
                    && m["content"] == expected)
        ));
        h.close().await;
    }
}

#[tokio::test]
async fn dismissing_questions_resumes_the_run_without_an_answer() {
    use kanto_contracts::runs::{questions::DismissQuestion, AgentEvent};

    let h = Harness::start(false, 1, false).await;
    let question =
        start_run_and_wait_for_question(&h, AgentRunMode::Build, "ASK-USER-COMMA-TEST").await;
    let dismissed = crate::runs::questions::dismiss(
        &h.resources,
        &h.caller,
        DismissQuestion {
            run_id: ROOT.into(),
            question_id: question.id,
        },
    )
    .await
    .unwrap();
    assert_eq!(dismissed.status, QuestionStatus::Dismissed);
    assert_eq!(dismissed.answers, None);
    original_fixture::terminal(h.database(), ROOT).await;
    assert_eq!(h.status(ROOT).await, Some(RunLifecycleState::Completed));
    let requests = h.script.requests.lock().unwrap().clone();
    assert!(requests[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|message| {
            message["tool_call_id"] == "question-call"
                && message["content"] == r#"{"dismissed":true}"#
        }));
    let events = crate::runs::events::events_after(h.database(), ROOT, 0)
        .await
        .unwrap();
    assert!(events.iter().any(|(_, event)| {
        matches!(event, AgentEvent::QuestionUpdated { question } if question == &dismissed)
    }));
    let presentation: String = sqlx::query_scalar(
        "select tool_presentation_json from messages where tool_name='ask_user'",
    )
    .fetch_one(h.database().sqlite_pool().unwrap())
    .await
    .unwrap();
    let presentation: kanto_contracts::tools::ToolPresentation =
        serde_json::from_str(&presentation).unwrap();
    assert_eq!(presentation.question, Some(dismissed));
    h.close().await;
}

#[tokio::test]
async fn ask_user_stop_cancels_pending_question_and_records_stopped_result() {
    let h = Harness::start(false, 1, false).await;
    let q = start_question(&h, AgentRunMode::Build).await;
    cancellation::request_cancellation(h.database(), ROOT)
        .await
        .unwrap();
    original_fixture::terminal(h.database(), ROOT).await;
    let stored =
        crate::storage::db::queries::runs::questions::for_call(h.database(), ROOT, "question-call")
            .await
            .unwrap()
            .unwrap();
    assert_eq!(stored.status, QuestionStatus::Cancelled);
    assert_eq!(stored.id, q.id);
    assert!(crate::runs::events::events_after(h.database(), ROOT, 0).await.unwrap().iter().any(|(_,e)| matches!(e,
        kanto_contracts::runs::AgentEvent::ToolResult { output, ok: false, outcome: Some(outcome), .. } if output == "The user stopped the run." && *outcome != kanto_contracts::runs::ToolOutcome::Success)));
    assert_eq!(h.script.requests.lock().unwrap().len(), 1);
    h.close().await;
}

#[tokio::test]
async fn ask_user_restart_cancels_question_without_replaying_model() {
    let h = Harness::start(false, 1, false).await;
    // Persist an interrupted running call with no live waiter, as a dead daemon leaves it.
    let request = accepted_fixture::queue(
        &h.resources,
        &h.caller,
        AgentChatIntent {
            codemode: None,
            chat_id: 1,
            prompt: "ASK-USER-TEST".into(),
            mode: AgentRunMode::Build,
            access_scope: AccessScope::ReadOnly,
            preferred_provider_id: Some("custom".into()),
            preferred_account_id: Some(ACCOUNT.into()),
            preferred_model_id: Some(MODEL.into()),
            project_directory_id: None,
            agent_id: Some("lead".into()),
            bot_id: None,
            thinking_variant: None,
            speed_variant: None,
            attachment_ids: vec![],
            model_selection: None,
            worktree: None,
        },
        ROOT,
    )
    .await;
    lifecycle::mark_running(h.database(), ROOT).await.unwrap();
    crate::runs::events::append_event(
        h.database(),
        ROOT,
        &kanto_contracts::runs::AgentEvent::ToolStarted {
            call_id: "question-call".into(),
            name: "ask_user".into(),
            target: None,
            presentation_json: None,
        },
    )
    .await
    .unwrap();
    let input: kanto_contracts::runs::questions::AskUser =
        serde_json::from_value(json!({"questions":[{
            "question":"Which color?", "options":[{"label":"Red"},{"label":"Blue"}]
        }]}))
        .unwrap();
    let q = PendingQuestion {
        id: "restart-question".into(),
        chat_id: request.chat_id(),
        run_id: ROOT.into(),
        tool_call_id: "question-call".into(),
        questions: input.questions,
        created_at: crate::storage::unix_timestamp().unwrap() as i64,
        answers: None,
        answered_at: None,
        status: QuestionStatus::Pending,
    };
    let mut tx = h.database().write_transaction().await.unwrap();
    crate::storage::db::queries::runs::questions::insert_in(&mut tx, &q)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    ensure_run_started(&h.resources.run_context(), ROOT)
        .await
        .unwrap();
    assert_eq!(h.status(ROOT).await, Some(RunLifecycleState::Interrupted));
    assert_eq!(
        crate::storage::db::queries::runs::questions::for_call(h.database(), ROOT, "question-call")
            .await
            .unwrap()
            .unwrap()
            .status,
        QuestionStatus::Cancelled
    );
    assert!(h.script.requests.lock().unwrap().is_empty());
    let raw: String = sqlx::query_scalar(
        "select tool_presentation_json from messages where tool_name='ask_user'",
    )
    .fetch_one(h.database().sqlite_pool().unwrap())
    .await
    .unwrap();
    let presentation: kanto_contracts::tools::ToolPresentation =
        serde_json::from_str(&raw).unwrap();
    assert_eq!(
        presentation.question.unwrap().status,
        QuestionStatus::Cancelled
    );
    h.close().await;
}

#[tokio::test]
async fn bot_ask_restart_closes_the_wait_without_replaying_model() {
    use kanto_contracts::bots::{BotAsk, BotAskAnswer, BotScope, NewBot};
    let h = Harness::start(false, 1, false).await;
    let bot = crate::bots::create(
        h.database(),
        h.caller.principal(),
        &NewBot {
            name: "Fixture bot".into(),
            agent_id: "lead".into(),
            ask_first: vec![BotScope::Commands],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let request = accepted_fixture::queue(
        &h.resources,
        &h.caller,
        AgentChatIntent {
            chat_id: 0,
            prompt: "run a command".into(),
            agent_id: Some("lead".into()),
            bot_id: Some(bot.id.clone()),
            preferred_provider_id: Some("custom".into()),
            preferred_account_id: Some(ACCOUNT.into()),
            preferred_model_id: Some(MODEL.into()),
            codemode: None,
            project_directory_id: None,
            mode: AgentRunMode::Build,
            access_scope: AccessScope::ReadOnly,
            thinking_variant: None,
            speed_variant: None,
            attachment_ids: Vec::new(),
            model_selection: None,
            worktree: None,
        },
        ROOT,
    )
    .await;
    assert!(lifecycle::mark_running(h.database(), ROOT).await.unwrap());
    let q = crate::storage::db::queries::runs::bot_asks::pending_for_principal;
    let ask = BotAsk {
        id: "restart-bot-ask".into(),
        run_id: ROOT.into(),
        bot_id: bot.id,
        chat_id: request.chat_id(),
        call_id: Some("command".into()),
        scope: BotScope::Commands,
        action: "run a command".into(),
        command: Some("git status".into()),
        created_at: crate::storage::unix_timestamp().unwrap() as i64,
        answer: None,
    };
    let mut tx = h.database().write_transaction().await.unwrap();
    crate::storage::db::queries::runs::bot_asks::insert_in(&mut tx, &ask)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let principal = h.caller.principal().user_id();
    assert_eq!(q(h.database(), principal, 10).await.unwrap().len(), 1);
    let notifications = crate::device_notifications::page(
        h.database(),
        h.caller.principal(),
        "fixture-runtime",
        kanto_contracts::device_notifications::NotificationPageRequest {
            after: Some(0),
            limit: 32,
        },
    )
    .await
    .unwrap();
    assert_eq!(notifications.events.len(), 1);
    assert_eq!(notifications.events[0].event_id, "bot-ask:restart-bot-ask");
    assert_eq!(
        notifications.events[0].kind,
        kanto_contracts::device_preferences::NotificationKind::BotAsk
    );
    ensure_run_started(&h.resources.run_context(), ROOT)
        .await
        .unwrap();
    assert_eq!(h.status(ROOT).await, Some(RunLifecycleState::Interrupted));
    assert!(q(h.database(), principal, 10).await.unwrap().is_empty());
    assert!(crate::runs::events::events_after(h.database(), ROOT, 0)
        .await
        .unwrap()
        .iter()
        .any(|(_, e)| matches!(
            e,
            kanto_contracts::runs::AgentEvent::BotAskUpdated {
                waiting: None,
                outcome: Some(BotAskAnswer::Stopped),
                ..
            }
        )));
    assert!(h.script.requests.lock().unwrap().is_empty());
    h.close().await;
}
