//! Typed asynchronous replies and their application to captured TUI owners.
use super::*;
use kanto_contracts::conversations::sessions::DefaultRuntimeSelection;

/// Typed completions preserve origin BEFORE awaiting, including errors/EOF.
pub(super) enum Completion {
    Runtime(RuntimeEnvelope),
    Retry(RequestOwner, retry::Reply),
    UsageLimit(RequestOwner, BlockId, usage_limit::Reply),
    RunChanged(crate::connection::Session, i64, String),
    BotAskAnswer(RequestOwner, String, Result<(), ClientError>),
    QuestionAnswer(
        RequestOwner,
        String,
        &'static str,
        Result<kanto_contracts::runs::questions::PendingQuestion, ClientError>,
    ),
    Picker(PickerReply),
    Sidebar(
        PickerReply,
        Option<kanto_contracts::attention::AttentionFeed>,
    ),
    RowStatuses(
        crate::connection::Session,
        Option<Vec<kanto_contracts::conversations::sessions::StoredChatSummary>>,
        Option<kanto_contracts::attention::AttentionFeed>,
        Option<kanto_contracts::runs::history::RunPage>,
    ),
    Agents(Result<Vec<kanto_contracts::configuration::StoredAgent>, ClientError>),
    SidebarBot(RequestOwner, u64, Result<Option<i64>, ClientError>),
    Settings(settings::Outcome),
    Hub(settings::hub::Outcome),
    LeaderSaved(TabId, leader::SaveResult),
    Backup(RequestOwner, settings::hub::backup::Reply),
    BrowserProfiles(RequestOwner, settings::hub::browser::Reply),
    ContextSettings(settings::context::Outcome),
    McpSettings(settings::mcp::Outcome),
    SkillsSettings(settings::skills::Outcome),
    MemorySettings(settings::memory::Outcome),
    EditorPreferences(editor_preferences::Outcome),
    Snapshot(RequestOwner, Result<sessions::ChatSnapshot, ClientError>),
    Project(RequestOwner, Result<ProjectSelection, ClientError>),
    Folder(RequestOwner, Result<ProjectSelection, ClientError>),
    Binding(RequestOwner, Result<Option<ProjectSelection>, ClientError>),
    BindingRetry(
        RequestOwner,
        u8,
        Result<Option<ProjectSelection>, ClientError>,
    ),
    History(
        RequestOwner,
        TranscriptRequest,
        Result<TranscriptPage, ClientError>,
    ),
    CopyContent(
        RequestOwner,
        transcript::BlockTarget,
        &'static str,
        ContentRequest,
        Result<ContentPage, ClientError>,
    ),
    Content(
        RequestOwner,
        ContentRequest,
        Result<ContentPage, ClientError>,
    ),
    Presentation(
        RequestOwner,
        ToolTarget,
        ToolSource,
        u8,
        Result<Option<String>, ClientError>,
    ),
    Syntax(
        RequestOwner,
        transcript::SyntaxTicket,
        ToolSource,
        kanto_client::connection::Reply<
            kanto_contracts::conversations::captured_syntax::CapturedSyntaxView,
        >,
    ),
    Workbench(RequestOwner, WorkbenchOutcome<NativeConnection>),
    Machine(machines::Reply),
    MachineCheck(machines::Check),
    DefaultRuntime(String, Result<Option<DefaultRuntimeSelection>, ClientError>),
    ChatTitles(
        crate::connection::Session,
        Result<Vec<kanto_contracts::conversations::sessions::StoredChatSummary>, ClientError>,
    ),
    WorkersChanged(crate::connection::Session, i64),
    Subagents(RequestOwner, SubagentCompletion<RunEvents>),
    SubagentFeedEnded(RequestOwner),
    SubagentUpdate(
        RequestOwner,
        subagents::RunUpdate,
        subagents::RunFeed<RunEvents, NativeConnection>,
    ),
}

/// Failure notices these completions set. The same request's success clears its notice.

impl TuiApp {
    fn binding_completion(
        &mut self,
        owner: RequestOwner,
        attempt: u8,
        result: Result<Option<ProjectSelection>, ClientError>,
    ) {
        let retry = self.sessions.with_request(&owner, |chat| {
            let project = match result {
                Ok(Some(project)) => project,
                Ok(None) => return false,
                Err(_) => return true,
            };
            if let Some(directory) = &project.directory {
                if directory.id.is_empty() {
                    return true;
                }
                let session = chat.session().clone();
                let chat_id = chat.chat_id();
                // mount may replace a clean pane before rejecting its new context.
                // Retain the old pane until the replacement actually mounts.
                let replace = chat
                    .workbench
                    .pane
                    .as_ref()
                    .is_some_and(|pane| pane.project_id() != directory.id && pane.can_retire());
                let previous = (replace || chat.workbench.pane.is_none())
                    .then(|| (chat.workbench.pane.take(), chat.workbench.scope.take()));
                if chat
                    .workbench
                    .mount(&session, chat_id, &directory.id, owner.tab)
                    .is_err()
                {
                    if let Some((pane, scope)) = previous {
                        chat.workbench.pane = pane;
                        chat.workbench.scope = scope;
                    }
                    return true;
                }
            }
            chat.chat_project = Some(project);
            false
        });
        if retry == Some(true) && attempt < 2 {
            if let Some(runtime) = self.state.runtime.clone() {
                let sender = self.sender.clone();
                runtime.spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(
                        250 * u64::from(attempt + 1),
                    ))
                    .await;
                    let result = owner
                        .session
                        .connection()
                        .transcript_page(TranscriptRequest {
                            chat_id: owner.source_chat,
                            before: None,
                            through: 0,
                            limit: 1,
                        })
                        .await
                        .map(|page| page.project);
                    let _ = sender.send(Completion::BindingRetry(owner, attempt + 1, result));
                });
                return;
            }
        }
        let _ = self.sessions.finish_request(&owner);
    }

    /// Reads the agent list once when the terminal starts, so the status line can name the main agent.
    pub(super) fn load_agents(&self) {
        let Some(runtime) = self.state.runtime.clone() else {
            return;
        };
        let session = self.state.connection.clone();
        let sender = self.sender.clone();
        runtime.spawn(async move {
            let result = session.connection().list_agents().await;
            let _ = sender.send(Completion::Agents(result));
        });
    }
}

impl TuiApp {
    pub(super) fn apply_completion(&mut self, completion: Completion) -> anyhow::Result<()> {
        let previous = self.workbench_input_owner();
        let result = self.apply_completion_inner(completion);
        self.release_transferred_workbench_prefix(previous);
        result
    }
    pub(super) fn apply_completion_inner(&mut self, completion: Completion) -> anyhow::Result<()> {
        match completion {
            Completion::Runtime(frame) => self.apply_runtime_envelope(frame)?,
            Completion::Retry(owner, reply) => self.retry_reply(owner, reply)?,
            Completion::BotAskAnswer(owner, id, result) => {
                if result.is_err() {
                    self.sessions.with_request(&owner, |chat| {
                        chat.transcript.transcript.bot_ask_answer_failed(id);
                    });
                }
                let _ = self.sessions.finish_request(&owner);
            }
            Completion::QuestionAnswer(owner, id, failure, result) => {
                self.sessions.with_request(&owner, |chat| match result {
                    Ok(question) => {
                        if let Err(error) = chat.transcript.transcript.question_answered(&question)
                        {
                            log::debug!("{error} (showing the answer)");
                        }
                    }
                    Err(error) => {
                        log::debug!("{error} (resolving the question)");
                        chat.transcript
                            .transcript
                            .question_submitting(&id, false, Some(failure));
                    }
                });
                let _ = self.sessions.finish_request(&owner);
            }
            Completion::Settings(outcome) => self.settings_completion(outcome),
            Completion::Hub(outcome) => self.hub_completion(outcome),
            Completion::LeaderSaved(tab, result) => self.leader_saved(tab, result),
            Completion::Backup(owner, reply) => self.backup_reply(owner, reply),
            Completion::BrowserProfiles(owner, reply) => self.browser_profiles_reply(owner, reply),
            Completion::ContextSettings(outcome) => self.context_settings_completion(outcome),
            Completion::McpSettings(outcome) => self.mcp_settings_completion(outcome),
            Completion::SkillsSettings(outcome) => self.skills_settings_completion(outcome),
            Completion::MemorySettings(outcome) => self.memory_settings_completion(outcome),
            Completion::EditorPreferences(outcome) => self.editor_preferences_completion(outcome),
            Completion::Sidebar(reply, feed) => self.sidebar_completion(reply, feed),
            Completion::RowStatuses(session, chats, feed, runs) => {
                self.row_status_reply(session, chats, feed, runs)
            }
            Completion::Machine(reply) => self.machine_completion(reply)?,
            Completion::MachineCheck(check) => self.machine_check_completion(check),
            Completion::ChatTitles(session, Ok(chats)) => {
                // Only tabs on the machine the list came from; a failed read
                // keeps the current titles.
                let ids = self
                    .sessions
                    .states()
                    .filter(|s| s.session().context() == session.context())
                    .map(|s| (s.id(), s.chat_id()))
                    .collect::<Vec<_>>();
                for (id, chat_id) in ids {
                    let Some(chat) = chats.iter().find(|c| c.id == chat_id && chat_id != 0) else {
                        continue;
                    };
                    let tab = self.sessions.get_mut(id).unwrap();
                    if tab.title() != chat.title && !chat.title.trim().is_empty() {
                        tab.set_title(chat.title.clone());
                    }
                }
            }
            Completion::ChatTitles(_, Err(_)) => {}
            Completion::DefaultRuntime(runtime, result) => {
                // A failed read leaves the composer showing "Select model".
                if self.default_runtime.0.as_deref() == Some(runtime.as_str()) {
                    self.default_runtime.1 = result.ok().flatten();
                }
            }
            Completion::SidebarBot(owner, generation, result) => {
                self.sidebar_bot_completion(owner, generation, result)?
            }
            Completion::Agents(result) => {
                if let Ok(agents) = result {
                    self.agents = agents;
                }
            }
            Completion::Picker(reply) => {
                let owner = reply.ticket.owner.clone();
                let retry = self.sessions.with_request(&owner, |chat| {
                    let id = chat.id();
                    let session = chat.session().clone();
                    let selection = chat.selection_generation();
                    let chat_id = chat.chat_id();
                    let palette = &mut chat.transcript.palette;
                    if palette.apply(reply, id, &session, selection, chat_id) {
                        palette.take_read_retry()
                    } else {
                        None
                    }
                });
                self.spawn_picker(retry.flatten());
                // Query/page refresh uses this same captured picker owner until
                // overlay close. Finishing after page one would reject page two.
            }
            Completion::UsageLimit(owner, block, reply) => {
                self.usage_limit_reply(owner, block, reply)?
            }
            Completion::RunChanged(session, chat_id, run) => {
                let chat = self.selected();
                if chat.chat_id() == chat_id
                    && !chat.transcript.running
                    && chat.pending().is_none()
                    && session.reply(Ok(())).into_current(chat.session()).is_ok()
                    && chat
                        .run()
                        .is_none_or(|current| current.ticket.run_id != run)
                {
                    self.read_usage_limit(chat.id(), true)?;
                }
            }
            Completion::Snapshot(owner, result) => {
                if self.sessions.with_request(&owner, |chat| {
                    chat.transcript.history_read.0 <= owner.request_generation
                }) != Some(true)
                {
                    return Ok(());
                }
                match result {
                    Ok(snapshot) => {
                        if snapshot.history.entries.iter().any(|entry| {
                            entry.message.content.chars().count() as u64 > entry.content_chars
                        }) {
                            self.retry_chat_snapshot(owner);
                            return Ok(());
                        }
                        let project = snapshot
                            .history
                            .project
                            .as_ref()
                            .and_then(|project| project.directory.as_ref())
                            .map(|directory| directory.id.clone());
                        let through = snapshot
                            .active
                            .as_ref()
                            .map_or(i64::MAX, |run| run.transcript_message_id);
                        let settled = self.sessions.get(owner.tab).and_then(|chat| {
                            chat.run()
                                .filter(|run| !run.unresolved())
                                .map(|run| run.ticket.run_id.clone())
                        });
                        let preflight = self.sessions.with_request(&owner, |chat| {
                            chat.transcript.transcript.validate_settled_chat_page(
                                &snapshot.history,
                                through,
                                settled.as_deref(),
                            )
                        });
                        match preflight {
                            Some(Ok(())) => {}
                            Some(Err(_)) => {
                                self.retry_chat_snapshot(owner);
                                return Ok(());
                            }
                            None => return Ok(()),
                        }
                        let mut rejected = false;
                        if self
                            .sessions
                            .install_snapshot(snapshot, |view, snapshot| {
                                view.history_pending = false;
                                let mut limit = view
                                    .transcript
                                    .retire_settled_run(settled.as_deref(), &snapshot.history);
                                view.through = through;
                                view.next_before = snapshot.history.next_before;
                                view.transcript.load_todos(snapshot.todos.clone());
                                for entry in &snapshot.history.entries {
                                    match view.transcript.upsert_entry(entry.clone()) {
                                        Ok(id) => {
                                            view.content.insert(entry.message.id, id);
                                            if limit.as_ref().is_some_and(|(message, _)| {
                                                *message == entry.message.id
                                            }) {
                                                let (_, notice) = limit.take().unwrap();
                                                view.transcript.usage_limits.insert(id, notice);
                                            }
                                        }
                                        Err(_) => {
                                            rejected = true;
                                            break;
                                        }
                                    }
                                }
                            })
                            .is_err()
                        {
                            self.retry_chat_snapshot(owner);
                            return Ok(());
                        }
                        // Preflight checks every retained entry before any upsert.
                        debug_assert!(!rejected);
                        let chat = self.sessions.get_mut(owner.tab).unwrap();
                        if let Some(project) = project {
                            let session = chat.session().clone();
                            let chat_id = chat.chat_id();
                            chat.workbench
                                .mount(&session, chat_id, &project, owner.tab)?;
                        }
                        let active = chat.run().is_some();
                        if active {
                            chat.transcript.running = true;
                            self.subscribe(owner.tab)?;
                        }
                        self.prefetch_content(owner.tab)?;
                        if !active {
                            self.read_usage_limit(owner.tab, false)?;
                        }
                    }
                    Err(_) => self.retry_chat_snapshot(owner),
                }
            }
            Completion::Binding(owner, result) => self.binding_completion(owner, 0, result),
            Completion::BindingRetry(owner, attempt, result) => {
                self.binding_completion(owner, attempt, result)
            }
            Completion::Folder(owner, result) => self.folder_completion(owner, result),
            Completion::Project(owner, result) => {
                let mut picker_owner = None;
                let settled = result
                    .as_ref()
                    .map_or_else(|error| error.definitely_rejected(), |_| true);
                self.sessions.with_request(&owner, |chat| match result {
                    Ok(project) => {
                        chat.context.project = project
                            .directory
                            .as_ref()
                            .map_or(ContextPin::Auto, |directory| {
                                ContextPin::Pinned(directory.id.clone())
                            });
                        chat.chat_project = Some(project);
                        if chat
                            .transcript
                            .palette
                            .finish_project_change(owner.request_generation, true)
                        {
                            chat.transcript.focus = chat.transcript.restore_focus;
                            picker_owner = chat.transcript.picker_owner.take();
                        }
                    }
                    Err(error) if error.definitely_rejected() => {
                        chat.transcript
                            .palette
                            .finish_project_change(owner.request_generation, false);
                    }
                    // An uncertain write keeps its custody and is never replayed.
                    Err(_) => {}
                });
                if settled {
                    let _ = self.sessions.finish_request(&owner);
                }
                if let Some(picker_owner) = picker_owner {
                    let _ = self.sessions.finish_request(&picker_owner);
                }
            }
            Completion::History(owner, request, result) => {
                let mut loaded = false;
                let attempt = self
                    .sessions
                    .with_request(&owner, |chat| {
                        if chat.transcript.history_read.0 > owner.request_generation {
                            return None;
                        }
                        chat.transcript.history_pending = false;
                        if let Ok(page) = result {
                            if request.chat_id == chat.chat_id()
                                && request.through == chat.transcript.through
                                && request.before == chat.transcript.next_before
                                && sessions::valid_transcript_page(&request, &page)
                                && chat
                                    .transcript
                                    .transcript
                                    .validate_canonical_page(&page, request.through)
                                    .is_ok()
                            {
                                let next_before = page.next_before;
                                loaded = true;
                                for entry in page.entries {
                                    let message = entry.message.id;
                                    match chat.transcript.transcript.upsert_entry(entry) {
                                        Ok(id) => {
                                            chat.transcript.content.insert(message, id);
                                        }
                                        Err(_) => {
                                            loaded = false;
                                            break;
                                        }
                                    }
                                }
                                if loaded {
                                    chat.transcript.next_before = next_before;
                                }
                            }
                        }
                        Some(chat.transcript.history_read.1 + 1)
                    })
                    .flatten();
                if !loaded
                    && attempt.is_some_and(|attempt| {
                        self.read_history_page(owner.clone(), request, attempt)
                    })
                {
                    return Ok(());
                }
                let _ = self.sessions.finish_request(&owner);
                self.prefetch_content(owner.tab)?;
            }
            Completion::CopyContent(owner, target, label, request, result) => {
                let mut updated = None;
                self.sessions.with_request(&owner, |chat| {
                    let transcript = &mut chat.transcript.transcript;
                    if transcript.block_target(target.block).as_ref() == Some(&target) {
                        if let Ok(page) = result {
                            if transcript.append_content(&request, page).is_ok() {
                                updated = transcript.block_target(target.block);
                            }
                        }
                    }
                });
                let _ = self.sessions.finish_request(&owner);
                if owner.tab == self.selected_id() {
                    if let Some(target) = updated {
                        self.copy_block(target, label)?;
                    }
                }
            }
            Completion::Content(owner, request, result) => {
                let menu = self
                    .copy_menu
                    .as_ref()
                    .and_then(|menu| menu.capture(owner.tab));
                let mut refreshed_menu = None;
                let mut more = false;
                let attempt = self
                    .sessions
                    .with_request(&owner, |chat| {
                        if chat.transcript.content_read.0 > owner.request_generation {
                            return None;
                        }
                        chat.transcript.content_pending = false;
                        chat.transcript.content_error = false;
                        if let Ok(page) = result {
                            let transcript = &mut chat.transcript.transcript;
                            let captured = menu.filter(|(target, _)| {
                                transcript.tool_target(target.block).as_ref() == Some(target)
                            });
                            if transcript.append_content(&request, page).is_ok() {
                                more = true;
                                if let Some((target, source)) = captured {
                                    refreshed_menu = transcript
                                        .tool_target(target.block)
                                        .filter(|new| new != &target)
                                        .map(|new| (new, source));
                                }
                                refresh_inspector(&mut chat.transcript);
                            }
                        }
                        Some(chat.transcript.content_read.1 + 1)
                    })
                    .flatten();
                if !more
                    && attempt.is_some_and(|attempt| {
                        self.read_message_content(owner.clone(), request, attempt)
                    })
                {
                    return Ok(());
                }
                let _ = self.sessions.finish_request(&owner);
                if owner.tab == self.selected_id() {
                    if let Some((target, source)) = refreshed_menu {
                        self.open_tool_copy(target, Some(source))?;
                    }
                }
                if more {
                    self.prefetch_content(owner.tab)?;
                }
            }
            Completion::Syntax(owner, ticket, source, reply) => {
                self.sessions.with_request(&owner, |chat| {
                    let session = chat.session().clone();
                    if chat
                        .transcript
                        .transcript
                        .accept_captured_syntax(&session, &ticket, reply)
                    {
                        if let Some((target, selected_source, lines, _)) =
                            &mut chat.transcript.inspector
                        {
                            if *target == ticket.target && *selected_source == source {
                                if let Ok(styled) = chat::inspector_lines(
                                    &chat.transcript.transcript,
                                    target,
                                    source,
                                ) {
                                    *lines = styled;
                                }
                            }
                        }
                    }
                });
                let _ = self.sessions.finish_request(&owner);
            }
            Completion::Presentation(owner, target, source, attempt, result) => {
                let mut inspect = None;
                let mut retry = false;
                self.sessions.with_request(&owner, |chat| {
                    let view = &mut chat.transcript;
                    if view.inspector.is_none()
                        || view.inspection_read.as_ref()
                            != Some(&(owner.request_generation, target.clone(), source))
                        || view.transcript.tool_target(target.block).as_ref() != Some(&target)
                    {
                        return;
                    }
                    match result {
                        Ok(Some(raw)) => match view.transcript.apply_presentation(&target, raw) {
                            Ok(()) => inspect = view.transcript.tool_target(target.block),
                            Err(_) if attempt < 2 => retry = true,
                            Err(_) => chat::inspection_failed(view, target.clone(), source),
                        },
                        Ok(None) => chat::inspection_failed(view, target.clone(), source),
                        Err(error) if error.definitely_rejected() => {
                            chat::inspection_failed(view, target.clone(), source);
                        }
                        // A lost read is not a user failure, even after the quiet retries.
                        Err(_) => retry = attempt < 2,
                    }
                    if !retry {
                        view.inspection_read = None;
                    }
                });
                if retry && self.read_tool_presentation(owner.clone(), target, source, attempt + 1)
                {
                    return Ok(());
                }
                let _ = self.sessions.finish_request(&owner);
                if let Some(target) = inspect {
                    self.inspect_tool(target, source);
                }
            }
            Completion::Workbench(owner, outcome) => {
                let _ = self.sessions.with_request(&owner, |chat| {
                    let scope = chat
                        .workbench
                        .scope
                        .as_ref()
                        .ok_or(ClientError::StaleContext)?;
                    chat.workbench
                        .pane
                        .as_mut()
                        .ok_or(ClientError::InvalidRequest)?
                        .apply(outcome, scope)
                });
                // The leaf retains uncertain mutation custody independently.
                let _ = self.sessions.finish_request(&owner);
            }
            Completion::WorkersChanged(session, chat_id) => {
                if session
                    .reply(Ok(()))
                    .into_current(self.selected().session())
                    .is_ok()
                {
                    self.refresh_subagent_bar(Some(chat_id))?;
                }
            }
            Completion::Subagents(owner, outcome) => {
                let feed = self.sessions.with_request(&owner, |chat| {
                    chat.workbench
                        .subagents
                        .as_mut()
                        .unwrap()
                        .accept(chat.workbench.subagent_scope.as_ref().unwrap(), outcome)
                });
                if let Some(Ok(Some(mut feed))) = feed {
                    if let Some(runtime) = self.state.runtime.clone() {
                        let sender = self.sender.clone();
                        runtime.spawn(async move {
                            let update = feed.next().await;
                            let _ = sender.send(Completion::SubagentUpdate(owner, update, feed));
                        });
                    }
                } else {
                    let _ = self.sessions.finish_request(&owner);
                }
            }
            Completion::SubagentUpdate(owner, update, mut feed) => {
                let result = self.sessions.with_request(&owner, |chat| {
                    let pane = chat.workbench.subagents.as_mut().unwrap();
                    let result =
                        pane.accept_update(chat.workbench.subagent_scope.as_ref().unwrap(), update);
                    let retry = match &result {
                        Ok(false) | Err(ClientError::InvalidResponse | ClientError::Offline) => {
                            pane.retry_cursor(feed.run_id())
                        }
                        _ => None,
                    };
                    (result, retry)
                });
                let advance = matches!(result, Some((Ok(true), _)));
                let retry = result.and_then(|(_, retry)| retry);
                if advance || retry.is_some() {
                    if let Some(runtime) = self.state.runtime.clone() {
                        let sender = self.sender.clone();
                        runtime.spawn(async move {
                            if advance {
                                feed.recovered();
                            }
                            if let Some(cursor) = retry {
                                if !feed.reconnect(cursor).await {
                                    let _ = sender.send(Completion::SubagentFeedEnded(owner));
                                    return;
                                }
                            }
                            let update = feed.next().await;
                            let _ = sender.send(Completion::SubagentUpdate(owner, update, feed));
                        });
                    }
                } else {
                    let _ = self.sessions.finish_request(&owner);
                }
            }
            Completion::SubagentFeedEnded(owner) => {
                let _ = self.sessions.finish_request(&owner);
            }
        }
        Ok(())
    }
}
