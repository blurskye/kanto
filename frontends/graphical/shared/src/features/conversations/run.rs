//! Thin UI projection for durable backend agent runs.

mod projection;
use projection::{apply_agent_event, Projection};

use super::composer::access;
use crate::features::run_view::{self, Source};
#[cfg(test)]
use crate::primitives::controls::Div;
use dioxus::prelude::*;
use kanto_client::connection::{
    ClientError, RunEvents, RunSubmissionConnection, RuntimeConnection,
};
use kanto_client::conversations::ConversationConnection;
use std::time::Duration;

use futures_timer::Delay;

use kanto_contracts::{
    conversations::sessions::ChatRuntimeSelection,
    runs::{AgentChatIntent, AgentEvent, StartedAgentRun},
};

#[cfg(test)]
use crate::features::conversations::state::ToolStatus;
use kanto_frontend_shared::conversations::replay::{unsettled_replay, ReplayWindow};
#[cfg(test)]
use kanto_frontend_shared::presentation::tools::project_tool_outcome;

use crate::features::conversations::state::ChatMessage;
use crate::features::conversations::state::MessageRole;
use crate::features::conversations::state::RunEnding;
use crate::features::conversations::state::SidebarChat;
use crate::features::conversations::state::ToolCallDisplay;
use crate::features::live_run::LiveRun;
use crate::models::AppState;

/// Access restoration is feature-owned and captures both the source and edit
/// token before await. It deliberately does not overwrite runtime/model pins.
/// Conversation navigation can later reuse this exact token at its joined
/// runtime read instead of maintaining an alternate scope preference store.
pub(crate) fn provide_access(app: Signal<AppState>) {
    let view = use_memo(move || {
        let state = app.read();
        (
            state.auth.owner_identity(),
            state.chat.selected_chat,
            state.chat.attachment_epoch,
            state.projects.selected_id.clone(),
            state.auth.selection_epoch.clone(),
            state.runtime.selection_epoch.clone(),
            state.chat.loading_chat,
        )
    });
    use_effect(move || {
        let (_, chat, _, project, _, _, loading) = view();
        if loading {
            return;
        }
        let fresh = crate::features::projects::worktrees::follow_chat(app, chat, project);
        if chat == 0 {
            return;
        }
        let source = run_view::capture(app);
        let token = access::capture_restore(app);
        source.clone().spawn(async move {
            for attempt in 0..3 {
                if !source.current() {
                    return;
                }
                let result = async {
                    source.revalidate().await?;
                    source.endpoint()?.load_chat_runtime(source.chat_id).await
                }
                .await;
                match result {
                    Ok(saved) => {
                        access::restore(&source, token, saved.as_ref());
                        if fresh && source.current() {
                            crate::features::projects::worktrees::restore(
                                app,
                                chat,
                                saved.as_ref(),
                            );
                        }
                        return;
                    }
                    Err(ClientError::Offline | ClientError::Rejected(408 | 429 | 500..=599))
                        if attempt < 2 =>
                    {
                        Delay::new(Duration::from_millis(250 * (attempt + 1))).await;
                    }
                    // Failed or stale reads leave access unready, never authorize a fallback.
                    Err(_) => return,
                }
            }
        });
    });
}

pub(crate) fn send_message(app: Signal<AppState>) {
    submit(app, None, None);
}

pub(crate) fn submit_command(app: Signal<AppState>, command: String) {
    submit(app, Some(command), None);
}

pub(super) fn submit_queued(app: Signal<AppState>, item: super::queue::Item) {
    submit(app, None, Some(item));
}

fn submit(mut app: Signal<AppState>, command: Option<String>, queued: Option<super::queue::Item>) {
    crate::features::chat_sessions::prepare(app);
    if app.peek().auth.owner_identity().is_some()
        && crate::features::chat_sessions::active_owner(&app.peek()).is_none()
    {
        app.write().chat.submission_notice = Some("Open a chat to send a message.".into());
        return;
    }
    let (
        blocked,
        composing,
        input,
        attachments,
        attachment_uploads,
        selection_ready,
        selected_project_id,
        selected_chat,
        selected_agent_id,
        active_account_id,
        binding,
        provider,
        model,
        thinking,
        speed,
        draft,
        pinned_project_id,
        pending_bot,
    ) = {
        let snapshot = app.peek();
        (
            snapshot.chat.loading_chat
                || snapshot.chat.conversation_pending
                || snapshot.projects.pending.is_some()
                || snapshot.chat.pending_submission.is_some()
                || crate::features::goal::pending(&snapshot),
            snapshot.chat.draft_activity.composing,
            snapshot.chat.input.clone(),
            snapshot.chat.attachments.clone(),
            snapshot.chat.attachment_uploads,
            crate::features::projects::selection_ready(&snapshot),
            snapshot.projects.selected_id.clone(),
            snapshot.chat.selected_chat as i64,
            snapshot.effective_agent_id(),
            snapshot.auth.active_account_id.clone(),
            snapshot.auth.owner_identity(),
            snapshot.effective_provider(),
            snapshot.effective_model(),
            snapshot.effective_thinking(),
            snapshot.effective_speed(),
            snapshot.chat.draft_activity.edit.clone(),
            snapshot.chat.pinned_project_id,
            snapshot.bots.pending_chat_bot.clone(),
        )
    };
    if blocked {
        return;
    }
    // Also covers pointer Send while the input method still owns the draft.
    if composing {
        return;
    }
    if queued.is_none() && command.is_none() {
        if let Some(command) = kanto_frontend_shared::commands::goal::parse(&input) {
            if !run_view::capture(app).root_current() {
                app.write().chat.submission_notice =
                    Some("Reconnect before changing the goal.".into());
                return;
            }
            crate::features::goal::apply_typed(app, command);
            return;
        }
    }
    if !selection_ready {
        app.write().ui.project_load_error = Some("Open the project’s folder first.".into());
        return;
    }
    if queued.is_none()
        && (attachment_uploads > 0 || crate::features::attachments::blocks_send(&app.peek()))
    {
        return;
    }
    let clears_composer = command.is_none() && queued.is_none();
    let attachments = queued
        .as_ref()
        .map(|item| item.files.clone())
        .unwrap_or(attachments);
    let speed = queued.as_ref().map_or(speed, |item| item.speed);
    let submitted = queued
        .as_ref()
        .map(|item| item.text.clone())
        .or(command)
        .unwrap_or(input);
    let display_prompt = submitted.clone();
    let (prompt, mode) = match kanto_frontend_shared::commands::plan::parse(&submitted) {
        Some(prompt) => (prompt, kanto_contracts::runs::AgentRunMode::Plan),
        None => (submitted, kanto_contracts::runs::AgentRunMode::Build),
    };
    if prompt.trim().is_empty()
        && ((!clears_composer && queued.is_none()) || attachments.is_empty())
    {
        return;
    }
    let old_workspace = crate::features::workspace::Scope::capture(&app.peek());
    let mut request = AgentChatIntent {
        codemode: None,
        access_scope: Default::default(),
        model_selection: app.peek().runtime.model_selection.clone(),
        project_directory_id: selected_project_id,
        preferred_account_id: active_account_id,
        chat_id: selected_chat,
        bot_id: pending_bot,
        mode,
        prompt: prompt.clone(),
        agent_id: Some(selected_agent_id),
        preferred_provider_id: Some(provider),
        preferred_model_id: Some(model),
        thinking_variant: Some(thinking),
        speed_variant: Some(speed),
        attachment_ids: if clears_composer || queued.is_some() {
            attachments
                .iter()
                .map(|attachment| attachment.id.clone())
                .collect()
        } else {
            Vec::new()
        },
        worktree: None,
    };
    request.worktree = request
        .project_directory_id
        .as_ref()
        .and(app.peek().chat.worktree.clone());
    let selected_model = request.model_selection.clone();
    kanto_frontend_shared::commands::model_selection::bind(&mut request, selected_model);
    // Bind before the first await and before consuming a draft or publishing
    // pending state. Pending/failed scope persistence denies admission here too,
    // even when a caller bypasses the composer's disabled Send button.
    if let Err(error) = access::bind_intent(app, &mut request) {
        app.write().chat.submission_notice = Some(error);
        return;
    }
    if crate::features::chat_sessions::pending_send::blocked(&app.peek()) {
        app.write().chat.submission_notice = Some("Your last message is still sending.".into());
        return;
    }
    let composer_ticket = if clears_composer {
        match crate::features::chat_sessions::shared_draft::capture_send(app) {
            Ok(ticket) => Some(ticket),
            Err(_) => {
                app.write().chat.submission_notice =
                    Some("Couldn't send the message. Try again.".into());
                return;
            }
        }
    } else {
        None
    };
    let project_view = app.peek().ui.project_selection_view.clone();
    let origin_epoch = app.peek().chat.attachment_epoch;
    let retained = run_view::RetainedSubmission {
        binding,
        chat_id: request.chat_id,
        project_directory_id: request.project_directory_id.clone(),
        prompt: display_prompt.clone(),
        attachments: if clears_composer || queued.is_some() {
            attachments
        } else {
            Vec::new()
        },
    };
    let source = run_view::capture(app);
    if !source.root_current() {
        if let Some(ticket) = &composer_ticket {
            crate::features::chat_sessions::shared_draft::rejected_send(app, ticket);
        }
        app.write().chat.submission_notice = Some("Reconnect before sending.".into());
        return;
    }
    let Some(origin_owner) = crate::features::chat_sessions::active_owner(&app.peek()) else {
        return;
    };
    let Some(binding) = retained.binding.as_ref().filter(|b| b.is_valid()) else {
        if let Some(ticket) = &composer_ticket {
            crate::features::chat_sessions::shared_draft::rejected_send(app, ticket);
        }
        return;
    };
    let reference = match queued
        .map(|item| Ok(item.reference))
        .unwrap_or_else(|| crate::platform::submission_identity::new_reference(&binding.runtime_id))
    {
        Ok(reference) => reference,
        Err(_) => {
            if let Some(ticket) = &composer_ticket {
                crate::features::chat_sessions::shared_draft::rejected_send(app, ticket);
            }
            app.write().chat.submission_notice =
                Some("Couldn't send the message. Try again.".into());
            return;
        }
    };
    let ticket = crate::features::draft::Edit::default();
    app.with_mut(|state| {
        state.chat.pending_submission = Some(ticket.clone());
        state.chat.pending_run_chat_id = Some(request.chat_id);
        state.chat.activity_run = None;
        state.chat.active_run_plan = request.mode == kanto_contracts::runs::AgentRunMode::Plan;
        state.chat.run_activity = Some("Thinking".into());
    });
    crate::features::chat_sessions::pending_send::start(
        app,
        crate::features::chat_sessions::pending_send::Send {
            source,
            owner: origin_owner,
            ticket,
            edit: draft,
            epoch: origin_epoch,
            retained,
            composer: composer_ticket,
            clears: clears_composer,
            old_workspace,
            project_view,
            pinned_project: pinned_project_id,
        },
        request,
        reference,
    );
}

/// Apply the answer only to the editor that sent this message.
pub(crate) async fn message_sent(
    send: crate::features::chat_sessions::pending_send::Send,
    admission: kanto_contracts::runs::submissions::ComposerAdmission,
) {
    let mut app = send.source.app;
    crate::features::chat_sessions::prepare(app);
    let current = send.source.current();
    if let Some(ticket) = &send.composer {
        crate::features::chat_sessions::shared_draft::accepted_send(
            app,
            ticket,
            &admission.receipt.draft,
        );
    }
    if !app.with_mut(|state| {
        crate::features::chat_sessions::state::finish_send(state, &send, &admission)
    }) {
        return;
    }
    let started = &admission.receipt.run;
    if app.peek().auth.owner_identity() == send.retained.binding {
        app.with_mut(|state| list_new_chat(state, started, send.pinned_project));
    }
    if !current || crate::features::chat_sessions::active_owner(&app.peek()) != Some(send.owner) {
        return;
    }
    let mut source = send.source.clone();
    let accepted_epoch = app.peek().chat.attachment_epoch;
    source.submitted(started.chat_id, accepted_epoch);
    let endpoint = source.connection.endpoint.clone();
    if reconcile_admission(
        &source,
        send.old_workspace.as_ref(),
        &send.retained,
        send.owner,
        &send.ticket,
        &send.project_view,
        accepted_epoch,
        started,
        &endpoint,
    )
    .await
    {
        source.admitted_project();
    }
    if source.current() {
        observe(source);
    }
}

async fn bounded_stop<T>(
    future: impl std::future::Future<Output = Result<T, ClientError>>,
) -> Result<T, ClientError> {
    use futures_util::future::{select, Either};
    match select(
        Box::pin(future),
        Box::pin(Delay::new(Duration::from_secs(15))),
    )
    .await
    {
        Either::Left((result, _)) => result,
        // A timed-out stop is unconfirmed, never proof of physical stop/retry.
        Either::Right(_) => Err(ClientError::Offline),
    }
}
pub(crate) fn cancel_current_run(app: Signal<AppState>) {
    let chat_id = app.peek().chat.selected_chat as i64;
    if chat_id <= 0 {
        return;
    }
    if crate::features::chat_sessions::pending_send::unresolved_for_chat(&app.peek(), chat_id) {
        let mut app = app;
        app.write().chat.submission_notice = Some("Your last message is still sending.".into());
        return;
    }
    let source = run_view::capture(app);
    source.clone().spawn(async move {
        let result = bounded_stop(async {
            source.revalidate().await?;
            let run = source.retained_endpoint()?.active_run(chat_id).await?;
            if let Some(run) = run {
                source.endpoint()?.cancel_run(&run.run_id).await?;
            }
            Ok::<_, ClientError>(())
        })
        .await;
        if source.current() || source.retained_view_current() {
            stop_feedback(app, result);
        }
    });
}

fn stop_feedback(mut app: Signal<AppState>, result: Result<(), ClientError>) {
    const NOTICE: &str = "Couldn't stop the run. Try again.";
    if result.is_err() {
        app.write().ui.shortcut_status = Some(NOTICE.into());
        crate::features::shortcuts::clear_shortcut_status(app);
    } else if app.peek().ui.shortcut_status.as_deref() == Some(NOTICE) {
        app.write().ui.shortcut_status = None;
    }
}

pub(crate) fn persist_empty_runtime(
    mut app: Signal<AppState>,
    selection: kanto_contracts::conversations::sessions::DefaultRuntimeSelection,
) {
    app.with_mut(|state| {
        state.empty_runtime = Some(selection.clone());
        if state.chat.selected_chat == 0 {
            state.apply_runtime_selection(&selection);
        }
    });
    app.write().settings.runtime_save_pending = true;
    app.write().settings.runtime_error = None;
    let source = run_view::capture(app);
    let receipt = crate::features::configuration::save_default(app, selection);
    spawn(async move {
        let result = receipt.await;
        app.with_mut(|state| {
            state.settings.runtime_save_pending = false;
            if source.current() {
                state.settings.runtime_error = result
                    .is_err()
                    .then(|| "Couldn't save the model. Try again.".into());
            }
        });
    });
}

pub(crate) fn runtime_save_pending(app: &AppState) -> bool {
    app.settings.runtime_save_pending || app.configuration_pending
}

pub(crate) fn persist_runtime(mut app: Signal<AppState>) {
    if runtime_save_pending(&app.peek()) {
        return;
    }
    let (chat_id, selection) = {
        let snapshot = app.peek();
        (
            snapshot.chat.selected_chat as i64,
            snapshot.current_runtime_selection(),
        )
    };

    if chat_id == 0 {
        persist_empty_runtime(app, selection);
    } else {
        let selection = ChatRuntimeSelection {
            // Runtime pin writes must not replace the independently saved scope.
            access_scope: None,
            chat_id,
            agent_id: selection.agent_id,
            model_selection: selection.model_selection,
            provider_id: selection.provider_id,
            model_id: selection.model_id,
            thinking_variant: selection.thinking_variant,
            worktree: None,
        };
        let source = run_view::capture(app);
        app.write().settings.runtime_save_pending = true;
        app.write().settings.runtime_error = None;
        spawn(async move {
            let result = async {
                source.revalidate().await?;
                source.endpoint()?.save_chat_runtime(selection).await
            }
            .await;
            app.write().settings.runtime_save_pending = false;
            if source.current() {
                app.write().settings.runtime_error = result
                    .is_err()
                    .then(|| "Couldn't save the model. Try again.".into());
            }
        });
    }
}

pub(crate) fn resume_chat_run(app: Signal<AppState>, chat_id: i64) {
    let source = run_view::capture(app);
    if source.chat_id == chat_id && source.current() {
        if crate::features::chat_sessions::pending_send::unresolved_for_chat(&app.peek(), chat_id) {
            return;
        }
        observe(source);
    }
}

fn observe(mut source: Source) {
    let resource =
        crate::features::chat_sessions::Key::capture(&source.app.peek(), source.chat_id as usize);
    source.clone().observe(async move {
        let mut transcript_message_id = None;
        loop {
            let result = async {
                source.revalidate().await?;
                let run = source.endpoint()?.active_run(source.chat_id).await?;
                if !source.current() {
                    return Err(ClientError::StaleContext);
                }
                let Some(run) = run else {
                    let waiting = source
                        .app
                        .peek()
                        .chat
                        .queue
                        .waiting_run()
                        .map(str::to_owned);
                    if let Some(message_id) = transcript_message_id.filter(|_| waiting.is_none()) {
                        // Detect work that finished between polls without replacing
                        // unchanged history or resetting its reading position.
                        let latest = source
                            .endpoint()?
                            .transcript_page(
                                kanto_contracts::conversations::transcript::TranscriptRequest {
                                    chat_id: source.chat_id,
                                    before: None,
                                    through: i64::MAX,
                                    limit: 1,
                                },
                            )
                            .await?;
                        if latest.entries.len() > 1
                            || latest.entries.iter().any(|entry| {
                                entry.message.chat_id != source.chat_id || entry.message.id <= 0
                            })
                        {
                            return Err(ClientError::InvalidResponse);
                        }
                        if !source.current() {
                            return Err(ClientError::StaleContext);
                        }
                        if latest.entries.first().map_or(0, |entry| entry.message.id) == message_id
                        {
                            return Ok(true);
                        }
                    }
                    flush_live(source.app, source.live);
                    transcript_message_id =
                        Some(refresh_transcript_through(&source, i64::MAX).await?);
                    if let Some(waiting) = waiting {
                        reconcile_queue_ending(&source, &waiting).await?;
                    }
                    return Ok(true);
                };
                flush_live(source.app, source.live);
                refresh_transcript_through(&source, run.transcript_message_id).await?;
                if !source.current() {
                    return Err(ClientError::StaleContext);
                }
                source.app.write().chat.active_run_plan =
                    run.mode == kanto_contracts::runs::AgentRunMode::Plan;
                set_pending_run(source.app, source.chat_id);
                read_activity_start(&source, &run.run_id);
                let completed = consume_run(
                    &source,
                    &run.run_id,
                    run.replay_after,
                    Some(run.snapshot_sequence),
                )
                .await?;
                if completed {
                    if !source.current() {
                        return Err(ClientError::StaleContext);
                    }
                    flush_live(source.app, source.live);
                    transcript_message_id =
                        Some(refresh_transcript_through(&source, i64::MAX).await?);
                    let ending = source
                        .app
                        .peek()
                        .chat
                        .last_run_ending
                        .filter(|(chat, _)| *chat == source.chat_id)
                        .map(|(_, ending)| ending);
                    if let Some(ending) = ending {
                        super::queue::settled(&source, &run.run_id, ending);
                    }
                }
                Ok::<_, ClientError>(completed)
            }
            .await;
            if result.as_ref().err().is_some_and(super::denied) && source.authority_current() {
                if let Some(key) = &resource {
                    let mut app = source.app;
                    app.with_mut(|state| crate::features::chat_sessions::state::revoke(state, key));
                    if source.current() {
                        crate::features::chat_sessions::clear_live();
                    }
                }
            }
            let Some(delay) = observer_retry_delay(&source, &result) else {
                return;
            };
            Delay::new(delay).await;
        }
    });
}

// A queued turn may finish before the new observer's first active-run read.
// Read the exact accepted run instead of treating "no active run" as completion.
async fn reconcile_queue_ending(source: &Source, waiting: &str) -> Result<(), ClientError> {
    use kanto_contracts::runs::RunLifecycleState;
    let result = source.endpoint()?.inspect_run(waiting).await?;
    if !source.current() {
        return Err(ClientError::StaleContext);
    }
    let mut app = source.app;
    if app.peek().chat.queue.waiting_run() != Some(waiting) {
        return Ok(());
    }
    match result {
        Some(run) if run.run_id == waiting && run.chat_id == source.chat_id => {
            if run.status.is_active() {
                return Ok(());
            }
            let completed = run.status == RunLifecycleState::Completed
                && run.latest_continuation_run_id.is_none();
            clear_pending_run(app, source.chat_id);
            if completed {
                super::queue::settled(source, waiting, RunEnding::Completed);
            } else {
                app.write().chat.queue.pause_waiting();
            }
        }
        _ => app.write().chat.queue.pause_waiting(),
    }
    Ok(())
}

fn observer_retry_delay(source: &Source, result: &Result<bool, ClientError>) -> Option<Duration> {
    if !source.current() || matches!(result, Err(ClientError::StaleContext)) {
        return None;
    }
    // Read failures retain the last actual activity. Only reads retry here.
    Some(if matches!(result, Ok(true)) {
        Duration::from_secs(3)
    } else {
        Duration::from_millis(500)
    })
}

async fn reconcile_admission(
    source: &Source,
    old: Option<&crate::features::workspace::Scope>,
    retained: &run_view::RetainedSubmission,
    owner: crate::features::chat_sessions::EditorOwner,
    ticket: &crate::features::draft::Edit,
    project_view: &crate::features::draft::Edit,
    origin_epoch: u64,
    started: &StartedAgentRun,
    endpoint: &Result<crate::features::session::Endpoint, ClientError>,
) -> bool {
    let Some(binding) = retained.binding.as_ref() else {
        return false;
    };
    let matches = |state: &AppState| {
        crate::features::chat_sessions::state::matches_admission(
            state,
            owner,
            ticket,
            binding,
            retained.chat_id,
            started,
        )
    };
    if !source.app.try_peek().is_ok_and(|state| matches(&state)) {
        return false;
    }
    let Some(old) = old else {
        return false;
    };
    // The handle carries no project/checkout. Read the actual assignment on the
    // captured endpoint. Its backend still enforces current session/grants.
    let Ok(endpoint) = endpoint else {
        return false;
    };
    if source.revalidate_runtime().await.is_err() {
        return false;
    }
    let Ok(page) = endpoint
        .transcript_page(
            kanto_contracts::conversations::transcript::TranscriptRequest {
                chat_id: started.chat_id,
                before: None,
                through: i64::MAX,
                limit: 1,
            },
        )
        .await
    else {
        return false;
    };
    if source.revalidate_runtime().await.is_err() {
        return false;
    }
    if page.entries.len() > 1
        || page
            .entries
            .iter()
            .any(|row| row.message.chat_id != started.chat_id)
    {
        return false;
    }
    let Some(project) = page.project else {
        return false;
    };
    let directory = project.directory.as_ref().map(|d| d.id.clone());
    if retained
        .project_directory_id
        .as_ref()
        .is_some_and(|id| Some(id) != directory.as_ref())
    {
        return false;
    }
    let runtime_current = source.runtime_current();
    let mut app = source.app;
    let Ok(mut state) = app.try_write() else {
        return false;
    };
    if !matches(&state) {
        return false;
    }
    // Origin mapping may reconcile an inactive pane, but no unrelated selectors
    // are changed. Newer manual pins/epochs always win over assignment replies.
    let current = runtime_current
        && crate::features::chat_sessions::active_owner(&state) == Some(owner)
        && state.chat.selected_chat as i64 == started.chat_id
        && state.chat.attachment_epoch == origin_epoch
        && state.ui.project_selection_view == *project_view
        && state.projects.pending.is_none()
        && (state.projects.selected_id == old.project_directory_id
            || state.projects.selected_id == directory);
    if current {
        crate::features::projects::apply_chat_snapshot(&mut state, project.clone());
    }
    // Map only the original admitted owner; paired metadata retains its actual
    // ClientSession proof and never substitutes a cookie binding.
    crate::features::workspace::accepted_origin(
        &mut state, old, binding, ticket, started, &project,
    );
    current
}

/// Puts a chat created by an accepted send in the sidebar right away, whichever
/// tab is showing, and refreshes the paged list behind it.
fn list_new_chat(state: &mut AppState, started: &StartedAgentRun, project_id: Option<usize>) {
    crate::features::projects::state::invalidate_chat_list_epoch(state);
    if !state
        .projects
        .chats
        .iter()
        .any(|chat| chat.id == started.chat_id as usize)
    {
        state.projects.chats.insert(
            0,
            SidebarChat {
                id: started.chat_id as usize,
                title: started.title.clone(),
                project_id,
            },
        );
    }
}

async fn consume_run(
    source: &Source,
    run_id: &str,
    replay_after: i64,
    replay_through: Option<i64>,
) -> Result<bool, ClientError> {
    let app = source.app;
    let chat_id = source.chat_id;
    // Reconnect reads history; it never repeats submission. Snapshot high-water
    // separates replay from live events without duplicating persisted messages.
    source.revalidate().await?;
    let mut stream = source
        .endpoint()?
        .subscribe_run(run_id, replay_after)
        .await?;
    if !source.current() {
        return Err(ClientError::StaleContext);
    }
    let mut projection = Projection::new(app, chat_id);
    let mut replay = ReplayWindow::default();
    let mut cursor = replay_after;
    let mut replaying = replay_through.is_some_and(|sequence| sequence > replay_after);
    let mut completed = false;
    while let Some(envelope) = stream.next().await? {
        if !source.current() {
            return Err(ClientError::StaleContext);
        }
        if cursor.checked_add(1) != Some(envelope.sequence) {
            return Err(ClientError::InvalidResponse);
        }
        cursor = envelope.sequence;
        if replaying {
            replay
                .push(envelope)
                .map_err(|_| ClientError::ResponseTooLarge)?;
            if cursor < replay_through.unwrap_or_default() {
                continue;
            }
            let window = std::mem::take(&mut replay)
                .into_frames()
                .into_iter()
                .map(|frame| frame.event)
                .collect::<Vec<_>>();
            for event in unsettled_replay(&window) {
                if apply_agent_event(app, source.live, chat_id, event, &mut projection) {
                    completed = true;
                }
            }
            replaying = false;
            if completed {
                break;
            }
            continue;
        }
        remember_live_failure(app, chat_id, run_id, &envelope.event);
        if apply_agent_event(app, source.live, chat_id, envelope.event, &mut projection) {
            completed = true;
            break;
        }
    }
    if !source.current() {
        return Err(ClientError::StaleContext);
    }
    if replaying {
        return Err(ClientError::InvalidResponse);
    }
    Ok(completed)
}

/// Called only for frames beyond the captured replay boundary of this stream.
fn remember_live_failure(
    mut app: Signal<AppState>,
    chat_id: i64,
    run_id: &str,
    event: &AgentEvent,
) {
    // Usage-limit failures already have their own resume action.
    if matches!(event, AgentEvent::RunFailed { stop: None, .. })
        && app.peek().chat.selected_chat as i64 == chat_id
    {
        app.write().chat.live_failed_run = Some((chat_id, run_id.to_owned()));
    }
}

fn set_run_activity(mut app: Signal<AppState>, activity: &str) {
    // Per-delta events repeat the same label; a redundant write would mark the
    // whole state dirty and defeat the LiveRun split.
    if app.peek().chat.run_activity.as_deref() == Some(activity) {
        return;
    }
    app.with_mut(|state| state.chat.run_activity = Some(activity.into()));
}

async fn refresh_transcript_through(
    source: &Source,
    through_message_id: i64,
) -> Result<i64, ClientError> {
    let mut app = source.app;
    let chat_id = source.chat_id;
    let messages = source
        .endpoint()?
        .transcript_page(
            kanto_contracts::conversations::transcript::TranscriptRequest {
                chat_id,
                before: None,
                through: through_message_id,
                limit: kanto_contracts::conversations::transcript::PAGE_SIZE,
            },
        )
        .await?;
    let context_usage = source.endpoint()?.load_chat_context_usage(chat_id).await?;
    if messages
        .entries
        .iter()
        .any(|entry| entry.message.chat_id != chat_id || entry.message.id <= 0)
        || context_usage
            .as_ref()
            .is_some_and(|usage| usage.chat_id != chat_id)
    {
        return Err(ClientError::InvalidResponse);
    }
    if !source.current() {
        return Err(ClientError::StaleContext);
    }
    let message_id = messages.entries.last().map_or(0, |entry| entry.message.id);
    app.with_mut(|state| {
        if state.chat.pending_run_chat_id == Some(chat_id) {
            state.chat.pending_run_chat_id = None;
        }
        state.chat.context_usage = context_usage;
        crate::features::conversations::history::replace(state, messages, through_message_id);
    });
    Ok(message_id)
}

fn set_pending_run(mut app: Signal<AppState>, chat_id: i64) {
    app.with_mut(|state| {
        if state.chat.selected_chat as i64 == chat_id {
            state.chat.pending_run_chat_id = Some(chat_id);
            state.chat.last_run_ending = None;
            state.chat.live_failed_run = None;
            state.chat.run_activity = Some("Thinking".into());
        }
    });
}

// Read the exact run once; the clock ticks locally without more requests.
fn read_activity_start(source: &Source, run_id: &str) {
    let mut app = source.app;
    if app
        .peek()
        .chat
        .activity_run
        .as_ref()
        .is_some_and(|(chat, id, _)| *chat == source.chat_id && id == run_id)
    {
        return;
    }
    app.write().chat.activity_run = Some((source.chat_id, run_id.to_owned(), None));
    let run_id = run_id.to_owned();
    let source = source.clone();
    source.clone().spawn(async move {
        let Ok(endpoint) = source.endpoint() else {
            return;
        };
        let Ok(Some(run)) = endpoint.inspect_run(&run_id).await else {
            return;
        };
        if !source.current()
            || run.run_id != run_id
            || run.chat_id != source.chat_id
            || !run.status.is_active()
        {
            return;
        }
        let Some(elapsed) = run
            .elapsed_ms
            .filter(|value| *value <= kanto_contracts::runs::MAX_LIVE_ELAPSED_MS)
        else {
            return;
        };
        let mut state = app.write();
        if let Some((chat, id, start)) = &mut state.chat.activity_run {
            if *chat == source.chat_id && *id == run_id {
                *start = Some((elapsed, crate::platform::frame::now()));
            }
        }
    });
}

fn record_run_ending(mut app: Signal<AppState>, chat_id: i64, ending: RunEnding) {
    app.with_mut(|state| {
        // The chat's title and project are settled by now; refresh the sidebar lists.
        crate::features::projects::state::invalidate_chat_list_epoch(state);
        if state.chat.selected_chat as i64 == chat_id {
            state.chat.last_run_ending = Some((chat_id, ending));
        }
    });
}

fn clear_pending_run(mut app: Signal<AppState>, chat_id: i64) {
    app.with_mut(|state| {
        if state.chat.pending_run_chat_id == Some(chat_id)
            || (chat_id > 0 && state.chat.pending_run_chat_id == Some(0))
        {
            state.chat.pending_run_chat_id = None;
            state.chat.activity_run = None;
            state.chat.run_activity = None;
            state.chat.activity_retry = None;
        }
    });
}

fn promote_thinking_message(
    mut app: Signal<AppState>,
    live: Option<Signal<LiveRun>>,
    message_id: usize,
) {
    app.with_mut(|state| {
        if let Some(message) = state
            .chat
            .messages
            .iter_mut()
            .find(|message| message.id == message_id)
        {
            message.role = MessageRole::Assistant;
        }
    });
    if let Some(mut live) = live {
        let mut current = live.write();
        if current.message_id == message_id {
            current.role = MessageRole::Assistant;
        }
    }
}

fn persist_message(mut app: Signal<AppState>, message_id: usize) {
    app.with_mut(|state| {
        if let Some(message) = state
            .chat
            .messages
            .iter_mut()
            .find(|message| message.id == message_id)
        {
            message.persisted = true;
        }
    });
}

/// Commit the streamed tail into its durable row and mark it persisted.
fn mark_message_completed(
    mut app: Signal<AppState>,
    live: Option<Signal<LiveRun>>,
    message_id: usize,
) {
    let Some(mut live) = live else {
        return persist_message(app, message_id);
    };
    let content = {
        let mut current = live.write();
        if current.message_id != message_id {
            drop(current);
            return persist_message(app, message_id);
        }
        let content = std::mem::take(&mut current.content);
        *current = LiveRun::default();
        content
    };
    app.with_mut(|state| {
        if let Some(message) = state
            .chat
            .messages
            .iter_mut()
            .find(|message| message.id == message_id)
        {
            message.content.push_str(&content);
            message.persisted = true;
        }
    });
}

/// Keep a partial stream visible when a run ends without completing the
/// message (cancel/interrupt/failure) and clear the live tail.
fn flush_live(mut app: Signal<AppState>, live: Option<Signal<LiveRun>>) {
    let Some(mut live) = live else { return };
    let (message_id, content) = {
        let mut current = live.write();
        if !current.is_streaming() {
            return;
        }
        let message_id = current.message_id;
        let content = std::mem::take(&mut current.content);
        *current = LiveRun::default();
        (message_id, content)
    };
    if content.is_empty() {
        return;
    }
    app.with_mut(|state| {
        if let Some(message) = state
            .chat
            .messages
            .iter_mut()
            .find(|message| message.id == message_id)
        {
            message.content.push_str(&content);
        }
    });
}

/// Keep token deltas in the live signal. When streams interleave, save the
/// previous tail in its own row before giving the signal to another message.
fn append_to_message(
    mut app: Signal<AppState>,
    live: Option<Signal<LiveRun>>,
    chat_id: i64,
    message_id: usize,
    role: MessageRole,
    text: &str,
) {
    if let Some(mut live) = live {
        let same_message = {
            let current = live.peek();
            current.message_id == message_id && current.chat_id == chat_id
        };
        if same_message {
            live.write().content.push_str(text);
        } else {
            flush_live(app, Some(live));
            *live.write() = LiveRun {
                message_id,
                chat_id,
                role,
                content: text.to_owned(),
            };
        }
        return;
    }
    app.with_mut(|state| {
        if let Some(message) = state
            .chat
            .messages
            .iter_mut()
            .find(|message| message.id == message_id)
        {
            message.content.push_str(text);
        }
    });
}

#[cfg(test)]
mod tests;

#[test]
fn stop_failure_uses_the_toast_without_adding_a_message() {
    let mut dom = VirtualDom::new(|| {
        let app = use_signal(AppState::default);
        use_hook(move || {
            let before = app.peek().chat.messages.clone();
            stop_feedback(app, Err(ClientError::Rejected(500)));
            assert!(app.peek().chat.messages == before);
            assert_eq!(
                app.peek().ui.shortcut_status.as_deref(),
                Some("Couldn't stop the run. Try again.")
            );
            stop_feedback(app, Ok(()));
            assert!(app.peek().ui.shortcut_status.is_none());
        });
        rsx! {}
    });
    dom.rebuild_in_place();
}

#[test]
fn observer_failures_keep_activity_and_stop_retrying_after_navigation() {
    let mut dom = VirtualDom::new(|| {
        let relay = crate::features::authority_retirement::provide();
        crate::features::authority_retirement::provide_root_authority(&relay.capture());
        let mut app = use_signal(|| {
            let mut state = AppState::default();
            state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
                runtime_id: "a".repeat(32),
                principal_id: "owner".into(),
                session_id: "b".repeat(64),
            });
            state.chat.selected_chat = 7;
            state.chat.run_activity = Some("Reading".into());
            state
        });
        use_hook(move || {
            let source = run_view::capture(app);
            for error in [ClientError::Offline, ClientError::InvalidResponse] {
                assert!(observer_retry_delay(&source, &Err(error)).is_some());
                assert_eq!(app.peek().chat.run_activity.as_deref(), Some("Reading"));
            }
            app.write().chat.selected_chat = 8;
            assert!(observer_retry_delay(&source, &Err(ClientError::Offline)).is_none());
        });
        rsx! {}
    });
    dom.rebuild_in_place();
}

fn push_message(
    mut app: Signal<AppState>,
    role: MessageRole,
    content: String,
    tool: Option<ToolCallDisplay>,
) -> usize {
    let mut state = app.write();
    let id = state.chat.next_message_id;
    state.chat.next_message_id += 1;
    state.chat.messages.push(ChatMessage {
        plan_request: false,
        attachments: Vec::new(),
        id,
        role,
        content,
        tool,
        persisted: false,
    });
    drop(state);
    id
}
