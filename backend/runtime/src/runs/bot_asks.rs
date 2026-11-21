//! Durable bot asks. Commit signals wake the live run; recovery closes its unanswered asks.
use crate::{
    resources::{RuntimeHandles, RuntimeResources},
    runs::context::AdmittedRunRequest,
    storage::db::{
        queries::runs::{bot_asks as q, observation},
        Database,
    },
};
use kanto_contracts::bots::{BotAsk, BotAskAnswer, BotScope};

pub(crate) const DENIED: &str = "The user didn't allow this, so it didn't run.";

#[allow(clippy::too_many_arguments)]
pub(crate) async fn ask(
    database: &Database,
    handles: &RuntimeHandles,
    request: &AdmittedRunRequest,
    run: &str,
    call: Option<&str>,
    scope: BotScope,
    action: String,
    command: Option<String>,
) -> anyhow::Result<BotAskAnswer> {
    let bot = request
        .bot_id
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Bot not found."))?;
    let _pause = crate::codemode::pause_for_bot_ask();
    // Subscribe before the write/read so even an immediate answer cannot be missed.
    let mut changes = database.signals().subscribe();
    let mut tx = database.write_transaction().await?;
    let ask = if let Some(ask) = q::find_in(&mut tx, run, call, &scope).await? {
        ask
    } else {
        let ask = BotAsk {
            id: crate::runs::service::new_run_id(),
            run_id: run.into(),
            bot_id: bot.into(),
            chat_id: request.chat_id,
            call_id: call.map(str::to_owned),
            scope,
            action,
            command,
            created_at: crate::storage::unix_timestamp()? as i64,
            answer: None,
        };
        q::insert_in(&mut tx, &ask).await?;
        ask
    };
    tx.commit().await?;
    loop {
        let mut tx = database.transaction().await?;
        let answer = q::load_in(&mut tx, &ask.id).await?.and_then(|a| a.answer);
        let running = q::running_in(&mut tx, run).await?;
        tx.commit().await?;
        if !running {
            q::stop_run(database, run).await?;
            return Ok(BotAskAnswer::Stopped);
        }
        if let Some(answer) = answer {
            return Ok(answer);
        }
        tokio::select! {
            _ = changes.recv() => {},
            _ = handles.lifecycle.wait_for_stop() => {
                q::stop_run(database, run).await?;
                return Ok(BotAskAnswer::Stopped);
            }
        }
    }
}

pub(crate) async fn before_tool(
    database: &Database,
    handles: &RuntimeHandles,
    credentials: &crate::credentials::CredentialCustody,
    request: &AdmittedRunRequest,
    run: &str,
    call: &kanto_contracts::providers::wire::ToolCall,
) -> anyhow::Result<()> {
    let policy = crate::policy::settings::ToolPolicies::new(database.clone());
    let scopes = policy.bot_tool_scopes(request, call).await?;
    if scopes.is_empty() {
        return Ok(());
    }
    let command = command_text(database, credentials, request, call).await;
    for scope in scopes {
        let action = if call.name == "command_run" {
            "run a command"
        } else {
            "change project files"
        };
        anyhow::ensure!(
            ask(
                database,
                handles,
                request,
                run,
                Some(&call.id),
                scope,
                action.into(),
                command.clone()
            )
            .await?
                == BotAskAnswer::Allowed,
            DENIED
        );
    }
    Ok(())
}

pub(crate) async fn command_text(
    database: &Database,
    credentials: &crate::credentials::CredentialCustody,
    request: &AdmittedRunRequest,
    call: &kanto_contracts::providers::wire::ToolCall,
) -> Option<String> {
    let raw = call.arguments.get("command")?.as_str()?;
    let redaction = crate::tools::invocation::secret_redaction(database, credentials, request)
        .await
        .ok()?;
    Some(
        redaction
            .redact_named_output(raw)
            .chars()
            .take(4096)
            .collect(),
    )
}

pub async fn answer(
    resources: &RuntimeResources,
    caller: &crate::identity::caller::AuthenticatedCaller,
    id: &str,
    allow: bool,
) -> anyhow::Result<()> {
    let refused = || anyhow::anyhow!("Couldn't answer the request. Try again.");
    anyhow::ensure!(caller.runtime_matches(resources), refused());
    let mut tx = resources.store.database.write_transaction().await?;
    caller.verify_in_transaction(&mut tx).await?;
    let mut ask = q::load_in(&mut tx, id).await?.ok_or_else(refused)?;
    let principal = caller.principal().user_id();
    anyhow::ensure!(
        observation::scoped_state_in(&mut tx, principal, &ask.run_id)
            .await?
            .is_some(),
        refused()
    );
    if ask.answer.is_none() {
        anyhow::ensure!(q::running_in(&mut tx, &ask.run_id).await?, refused());
        q::finish_in(
            &mut tx,
            &mut ask,
            if allow {
                BotAskAnswer::Allowed
            } else {
                BotAskAnswer::DeniedByYou
            },
        )
        .await?;
    }
    tx.commit().await
}
