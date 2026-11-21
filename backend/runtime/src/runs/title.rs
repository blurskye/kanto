//! One optional title after the final answer. It shares the run's current
//! authority, reservations, attempt budget and usage owner. Refusal leaves the
//! title made from the prompt; no extra inference is retried or substituted.
use crate::runs::{
    context::AdmittedRunRequest,
    coordinator::{RunContext, RuntimeCandidate},
    execution::{send_runtime_attempt, TurnPurpose},
};
use crate::storage::db::queries::conversations::chats::{chat_title, is_new_chat, name_new_chat};
use kanto_contracts::providers::wire::{ChatMessage, ChatRole};

const INSTRUCTION: &str = "Write a title of at most six words for a conversation that starts with the message below. Reply with the title only, no quotes or punctuation at the end.";

pub(crate) async fn generate(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    runtime: &RuntimeCandidate,
    run_id: &str,
) {
    if request.voice_call.is_some() || request.bot_id.is_some() || request.prompt.trim().is_empty()
    {
        return;
    }
    let (Some(model), Some(account)) = (runtime.model_ids.first(), runtime.accounts.first()) else {
        return;
    };
    let title = chat_title(&request.prompt);
    let work = async {
        if !is_new_chat(context.database, request.chat_id, &title).await? {
            return anyhow::Ok(());
        }
        let messages = vec![ChatMessage::text(
            ChatRole::User,
            format!(
                "{INSTRUCTION}\n\n{}",
                request.prompt.chars().take(1000).collect::<String>()
            ),
        )];
        let result = Box::pin(send_runtime_attempt(
            context,
            runtime,
            model,
            account,
            &messages,
            &[],
            None,
            None,
            run_id,
            request.chat_id,
            TurnPurpose::Title,
            None,
        ))
        .await?;
        name_new_chat(
            context.database,
            request.chat_id,
            run_id,
            &title,
            first_line(&result.response.text),
        )
        .await?;
        Ok(())
    };
    // The provider stage applies the title deadline only after its owned
    // stream exists. Never drop reservation/runtime preparation on a timer:
    // it still owns the confirmed-unsent settlement until the pump takes it.
    if let Err(error) = work.await {
        tracing::debug!(%error, "Chat title was not generated");
    }
}

fn first_line(text: &str) -> &str {
    text.lines()
        .next()
        .unwrap_or_default()
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '.' | '*'))
        .trim()
}
