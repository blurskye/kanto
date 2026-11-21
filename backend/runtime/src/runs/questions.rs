//! Ask, wait and answer. SQLite owns the answer; Notify only wakes its waiter.
use crate::{
    resources::RuntimeHandles,
    storage::db::{queries::runs::questions as queries, Database},
};
use kanto_contracts::runs::questions::*;
use std::{sync::Arc, time::Duration};
use tokio::sync::Notify;

/// How often a waiting ask rereads its durable answer. A committed answer whose
/// wake-up was lost must still be seen, so Notify only lowers the latency.
const RECHECK: Duration = Duration::from_millis(500);

struct Waiter<'a> {
    handles: &'a RuntimeHandles,
    id: String,
}
impl Drop for Waiter<'_> {
    fn drop(&mut self) {
        self.handles
            .questions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}

pub(crate) async fn ask(
    database: &Database,
    handles: &RuntimeHandles,
    run: &str,
    chat: i64,
    call: &str,
    input: AskUser,
) -> anyhow::Result<String> {
    input.validate().map_err(anyhow::Error::msg)?;
    let id = crate::runs::service::new_run_id();
    let notify = Arc::new(Notify::new());
    handles
        .questions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.clone(), notify.clone());
    let _waiter = Waiter {
        handles,
        id: id.clone(),
    };
    let question = PendingQuestion {
        id: id.clone(),
        chat_id: chat,
        run_id: run.into(),
        tool_call_id: call.into(),
        questions: input.questions.clone(),
        created_at: crate::storage::unix_timestamp()? as i64,
        answers: None,
        answered_at: None,
        status: QuestionStatus::Pending,
    };
    let mut tx = database.write_transaction().await?;
    queries::insert_in(&mut tx, &question).await?;
    tx.commit().await?;
    loop {
        let question = queries::load_in(&mut database.transaction().await?, &id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Question is unavailable."))?;
        match question.status {
            QuestionStatus::Answered => {
                return Ok(input.format_answers(question.answers.as_deref().unwrap_or_default()))
            }
            QuestionStatus::Dismissed => return Ok(r#"{"dismissed":true}"#.into()),
            QuestionStatus::Cancelled => anyhow::bail!("The user stopped the run."),
            QuestionStatus::Pending => {}
        }
        tokio::select! {
            _ = notify.notified() => {},
            () = tokio::time::sleep(RECHECK) => {},
            _ = crate::runs::cancellation::wait_for_cancellation(database, run, &handles.lifecycle) => {
                queries::cancel_run(database, run).await?;
            }
        }
    }
}

pub async fn answer(
    resources: &crate::resources::RuntimeResources,
    caller: &crate::identity::caller::AuthenticatedCaller,
    answer: AnswerQuestion,
) -> anyhow::Result<PendingQuestion> {
    anyhow::ensure!(
        caller.runtime_matches(resources),
        "Question belongs to another runtime."
    );
    let mut tx = resources.store.database.write_transaction().await?;
    caller.verify_in_transaction(&mut tx).await?;
    let mut question = queries::load_in(&mut tx, &answer.question_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Question is unavailable."))?;
    let status = crate::storage::db::queries::runs::observation::scoped_state_in(
        &mut tx,
        caller.principal().user_id(),
        &question.run_id,
    )
    .await?;
    anyhow::ensure!(
        status.as_deref() == Some("running"),
        "Question is not available to this chat owner or the run has stopped."
    );
    anyhow::ensure!(
        question.status == QuestionStatus::Pending,
        "Question was already answered or cancelled."
    );
    AskUser {
        questions: question.questions.clone(),
    }
    .validate_answers(&answer.answers)
    .map_err(anyhow::Error::msg)?;
    queries::finish_in(
        &mut tx,
        &mut question,
        queries::Resolution::Answered(answer.answers),
    )
    .await?;
    caller.verify_in_transaction(&mut tx).await?;
    tx.commit().await?;
    wake_waiter(&resources.handles, &question.id);
    Ok(question)
}

#[derive(Debug)]
pub enum DismissFailure {
    Forbidden,
    QuestionNotPending,
    Other(anyhow::Error),
}

impl From<anyhow::Error> for DismissFailure {
    fn from(error: anyhow::Error) -> Self {
        Self::Other(error)
    }
}

pub async fn dismiss(
    resources: &crate::resources::RuntimeResources,
    caller: &crate::identity::caller::AuthenticatedCaller,
    request: DismissQuestion,
) -> Result<PendingQuestion, DismissFailure> {
    if !caller.runtime_matches(resources) {
        return Err(DismissFailure::Forbidden);
    }
    let mut tx = resources.store.database.write_transaction().await?;
    caller
        .verify_in_transaction(&mut tx)
        .await
        .map_err(|_| DismissFailure::Forbidden)?;
    let status = crate::storage::db::queries::runs::observation::scoped_state_in(
        &mut tx,
        caller.principal().user_id(),
        &request.run_id,
    )
    .await?
    .ok_or(DismissFailure::Forbidden)?;
    let mut question = queries::load_in(&mut tx, &request.question_id)
        .await?
        .filter(|question| question.run_id == request.run_id)
        .ok_or(DismissFailure::QuestionNotPending)?;
    match question.status {
        QuestionStatus::Dismissed => return Ok(question),
        QuestionStatus::Pending if status == "running" => {}
        _ => return Err(DismissFailure::QuestionNotPending),
    }

    queries::finish_in(&mut tx, &mut question, queries::Resolution::Dismissed).await?;
    caller
        .verify_in_transaction(&mut tx)
        .await
        .map_err(|_| DismissFailure::Forbidden)?;
    tx.commit().await?;
    wake_waiter(&resources.handles, &question.id);
    Ok(question)
}

fn wake_waiter(handles: &RuntimeHandles, id: &str) {
    if let Some(notify) = handles
        .questions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
    {
        notify.notify_one();
    }
}
