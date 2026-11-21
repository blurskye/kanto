//! Workflow requests retain their inputs until the daemon confirms the result.
use super::model::{
    due_polls, find_entry, listed_for, owner_key, parse_args, parse_criteria, parse_limits,
    upsert_accepted_run, validate_run_text, Confirm, Draft, Editing, ListStatus, Opening, OwnerKey,
    Panel, Replacement, Request, Run, RunControl, RunForm, RunNotice, Settle, SyncState,
    Unresolved,
};
use crate::{
    features::run_view::{self, Source},
    models::AppState,
};
use dioxus::prelude::*;
use kanto_client::{
    connection::ClientError, tasks::TaskControlConnection, workflows::WorkflowsConnection,
};
use kanto_contracts::{
    runs::{AgentChatIntent, AgentRunMode},
    tasks::SubmitTask,
    workflows::{Reference, SaveWorkflow, StartWorkflow, WorkflowView},
};

fn is_owner(panel: Panel, owner: &OwnerKey) -> bool {
    owner_key(&panel.app.peek()).as_ref() == Some(owner)
}

fn source_for(panel: Panel, owner: &OwnerKey) -> Option<Source> {
    if is_owner(panel, owner) {
        let source = run_view::capture(panel.app);
        if source.connection.endpoint.is_ok() {
            return Some(source);
        }
    }
    panel.set_notice(Some(
        "Return to the machine that owns this workflow to continue.".into(),
    ));
    None
}

async fn operation_id(source: &Source) -> Result<String, ClientError> {
    source
        .connection
        .endpoint
        .as_ref()
        .map_err(Clone::clone)?
        .task_operation_id()
        .await
}

pub(super) fn update_draft(panel: Panel, key: u64, apply: impl FnOnce(&mut Draft)) {
    panel.update_drafts(|drafts| {
        if let Some(editing) = drafts.iter_mut().find(|editing| editing.key == key) {
            apply(&mut editing.draft);
        }
    });
}

pub(super) fn held_write(panel: Panel, editing: &Editing) -> Option<Unresolved> {
    let id = editing.draft.workflow_id()?;
    find_entry(
        &panel.unresolved.peek(),
        &editing.owner,
        |entry| match &entry.request {
            Request::Save(save) => save.id == id,
            Request::Retire(reference) => reference.id == id,
            Request::Start(_) => false,
        },
    )
    .cloned()
}

pub(super) fn held_start_for(panel: Panel, editing: &Editing) -> Option<Unresolved> {
    let reference = editing.draft.reference()?;
    find_entry(
        &panel.unresolved.peek(),
        &editing.owner,
        |entry| matches!(&entry.request, Request::Start(start) if start.reference == *reference),
    )
    .cloned()
}

fn saved_draft(panel: Panel, owner: &OwnerKey, view: &WorkflowView, editable: bool) -> Draft {
    let mut draft = Draft::saved(view, editable);
    if let Some(entry) = find_entry(
        &panel.unresolved.peek(),
        owner,
        |entry| matches!(&entry.request, Request::Save(save) if save.id == view.reference.id),
    ) {
        if let Request::Save(save) = &entry.request {
            draft.buffer = save.definition.clone();
        }
    }
    draft
}

fn navigation_block(panel: Panel) -> bool {
    let owner = owner_key(&panel.app.peek());
    panel.unresolved.peek().iter().any(|entry| {
        Some(&entry.owner) == owner.as_ref()
            && entry.state == Settle::Sending
            && !matches!(entry.request, Request::Start(_))
    }) || panel
        .editing_now()
        .is_some_and(|editing| editing.draft.sync == SyncState::Pending)
}

fn unsaved_on_screen(panel: Panel) -> bool {
    panel.editing_now().is_some_and(|editing| {
        (editing.draft.dirty() && held_write(panel, &editing).is_none())
            || editing.draft.run.typed()
    })
}

fn reload_listing(panel: Panel, after: Option<String>) {
    let Some(owner) = owner_key(&panel.app.peek()) else {
        return;
    };
    panel.update_listing(|listing| listing.begin_load(owner.clone()));
    let generation = panel.listing.peek().generation;
    let source = run_view::capture(panel.app);
    source.clone().spawn(async move {
        let result = async {
            source
                .connection
                .endpoint
                .as_ref()
                .map_err(Clone::clone)?
                .list_workflow_definitions(after.clone())
                .await
        }
        .await;
        if !is_owner(panel, &owner) {
            return;
        }
        panel.update_listing(|listing| {
            if listing.generation != generation {
                return;
            }
            match result {
                Ok(page) => {
                    if after.is_none() {
                        listing.items.clear();
                    }
                    listing.items.extend(page.workflows);
                    listing.next_after = page.next_after;
                    listing.status = ListStatus::Ready;
                }
                Err(error) => listing.status = ListStatus::Failed(error.to_string()),
            }
        });
    });
}

pub(super) fn sync_owner(panel: Panel) {
    let owner = owner_key(&panel.app.peek());
    if *panel.seen_owner.peek() != owner {
        let mut seen = panel.seen_owner;
        seen.set(owner.clone());
        panel.begin_switch();
        panel.set_opening(None);
        panel.set_confirm(None);
        panel.set_notice(None);
        panel.set_detail(false);
    }
    if owner.is_some() {
        refresh(panel);
    } else {
        panel.update_listing(|listing| {
            listing.generation += 1;
            listing.owner = None;
            listing.items.clear();
            listing.next_after = None;
            listing.status = ListStatus::Idle;
        });
    }
}

pub(super) fn refresh(panel: Panel) {
    reload_listing(panel, None);
}

pub(super) fn load_more(panel: Panel) {
    let listing = panel.listing.peek();
    if listing.owner != owner_key(&panel.app.peek()) || listing.status == ListStatus::Loading {
        return;
    }
    let after = listing.next_after.clone();
    drop(listing);
    if after.is_some() {
        reload_listing(panel, after);
    }
}

pub(super) fn pick(panel: Panel, id: String) {
    let owner = owner_key(&panel.app.peek());
    let view = listed_for(&panel.listing.peek(), owner.as_ref())
        .iter()
        .find(|view| view.reference.id == id)
        .cloned();
    if let Some(view) = view {
        request_replace(panel, Replacement::Listed(view));
    }
}

pub(super) fn new_draft(panel: Panel) {
    request_replace(panel, Replacement::New);
}

pub(super) fn request_replace(panel: Panel, replacement: Replacement) {
    if navigation_block(panel) {
        panel.set_notice(Some("Wait for the save to finish first.".into()));
    } else if unsaved_on_screen(panel) {
        ask(panel, Confirm::Replace(replacement));
    } else {
        perform_replace(panel, replacement);
    }
}

fn perform_replace(panel: Panel, replacement: Replacement) {
    let Some(owner) = owner_key(&panel.app.peek()) else {
        return;
    };
    let source = run_view::capture(panel.app);
    let key = panel.begin_switch();
    panel.set_detail(true);
    let draft = match replacement {
        Replacement::New => Some(Draft::new()),
        Replacement::Listed(ref view) => Some(saved_draft(panel, &owner, view, true)),
        _ => None,
    };
    if let Some(draft) = draft {
        panel.put_draft(Editing { key, owner, draft });
        panel.set_opening(None);
        return;
    }
    panel.drop_draft();
    panel.set_opening(Some(Opening::Loading));
    source.clone().spawn(async move {
        let editable = matches!(replacement, Replacement::Latest(_));
        let result = async {
            let endpoint = source.connection.endpoint.as_ref().map_err(Clone::clone)?;
            match replacement {
                Replacement::Revision(reference) => {
                    endpoint.load_workflow_definition(reference).await
                }
                Replacement::Latest(id) => {
                    let mut after = None;
                    loop {
                        let page = endpoint.list_workflow_definitions(after).await?;
                        if let Some(view) = page
                            .workflows
                            .into_iter()
                            .find(|view| view.reference.id == id)
                        {
                            break Ok(view);
                        }
                        let Some(next) = page.next_after else {
                            break Err(ClientError::Conflict);
                        };
                        after = Some(next);
                    }
                }
                _ => unreachable!(),
            }
        }
        .await;
        if !panel.is_current_switch(key) || !is_owner(panel, &owner) {
            return;
        }
        match result {
            Ok(view) => {
                let draft = saved_draft(panel, &owner, &view, editable);
                panel.put_draft(Editing { key, owner, draft });
                panel.set_opening(None);
            }
            Err(error) => panel.set_opening(Some(Opening::Failed(error.to_string()))),
        }
    });
}

pub(super) fn ask(panel: Panel, confirm: Confirm) {
    panel.set_confirm(Some(confirm));
}

pub(super) fn request_close(panel: Panel) {
    if navigation_block(panel) {
        panel.set_notice(Some("Wait for the save to finish first.".into()));
    } else if unsaved_on_screen(panel) {
        ask(panel, Confirm::Close);
    } else {
        close(panel);
    }
}

fn close(panel: Panel) {
    panel.begin_switch();
    panel.drop_draft();
    panel.set_opening(None);
    panel.set_detail(false);
}

pub(super) fn back_to_list(panel: Panel) {
    if panel.opening.peek().is_some() {
        panel.begin_switch();
        panel.set_opening(None);
    }
    panel.set_detail(false);
}

pub(super) fn run_confirmed(panel: Panel, confirm: Confirm, on_open_chat: EventHandler<i64>) {
    match confirm {
        Confirm::Replace(replacement) => perform_replace(panel, replacement),
        Confirm::Close => close(panel),
        Confirm::Revert => {
            if let Some(editing) = panel.editing_now() {
                if held_write(panel, &editing).is_none() {
                    update_draft(panel, editing.key, Draft::revert);
                }
            }
        }
        Confirm::Retire => retire(panel, on_open_chat),
    }
}

pub(super) fn save(panel: Panel, on_open_chat: EventHandler<i64>) {
    let Some(editing) = panel.editing_now() else {
        return;
    };
    if let Some(held) = held_write(panel, &editing) {
        send(panel, held.ticket, on_open_chat);
        return;
    }
    if !editing.draft.can_save() {
        return;
    }
    let Some(source) = source_for(panel, &editing.owner) else {
        return;
    };
    update_draft(panel, editing.key, |draft| draft.sync = SyncState::Pending);
    source.clone().spawn(async move {
        let id = match editing.draft.workflow_id() {
            Some(id) => Ok(id),
            None => operation_id(&source).await,
        };
        match id {
            Ok(id) => {
                update_draft(panel, editing.key, |draft| draft.set_new_id(id.clone()));
                let request = Request::Save(SaveWorkflow {
                    id,
                    expected_revision: editing.draft.expected_revision(),
                    definition: editing.draft.buffer.clone(),
                });
                submit(panel, &editing, source, request, on_open_chat).await;
            }
            Err(error) => update_draft(panel, editing.key, |draft| draft.sync_failed(&error)),
        }
    });
}

fn retire(panel: Panel, on_open_chat: EventHandler<i64>) {
    let Some(editing) = panel.editing_now() else {
        return;
    };
    if !editing.draft.editable()
        || editing.draft.sync == SyncState::Pending
        || held_write(panel, &editing).is_some()
    {
        return;
    }
    let Some(reference) = editing.draft.reference().cloned() else {
        return;
    };
    let Some(source) = source_for(panel, &editing.owner) else {
        return;
    };
    update_draft(panel, editing.key, |draft| draft.sync = SyncState::Pending);
    source.clone().spawn(async move {
        submit(
            panel,
            &editing,
            source,
            Request::Retire(reference),
            on_open_chat,
        )
        .await;
    });
}

pub(super) fn start_run(panel: Panel, on_open_chat: EventHandler<i64>) {
    let Some(editing) = panel.editing_now() else {
        return;
    };
    if let Some(held) = held_start_for(panel, &editing) {
        send(panel, held.ticket, on_open_chat);
        return;
    }
    if !editing.draft.can_run() {
        return;
    }
    let Some(source) = source_for(panel, &editing.owner) else {
        return;
    };
    let input = build_submission(
        panel.app,
        &editing.draft.run,
        editing.draft.reference().unwrap().clone(),
    );
    match input {
        Ok(input) => {
            update_draft(panel, editing.key, |draft| {
                draft.run.notice = RunNotice::None
            });
            // Install before fetching the operation ID so a double click cannot start twice.
            let entry = pending(panel, &editing, Request::Start(input));
            source
                .clone()
                .spawn(async move { deliver(panel, entry, source, on_open_chat).await });
        }
        Err(message) => update_draft(panel, editing.key, |draft| {
            draft.run.notice = RunNotice::Invalid(message)
        }),
    }
}

fn build_submission(
    app: Signal<AppState>,
    form: &RunForm,
    reference: Reference,
) -> Result<StartWorkflow, String> {
    let args = parse_args(&form.args)?;
    let limits = parse_limits(
        &form.model_attempts,
        &form.tool_operations,
        &form.parallel_workers,
        &form.elapsed_seconds,
    )?;
    let acceptance_criteria = parse_criteria(&form.criteria);
    validate_run_text(&form.objective, &acceptance_criteria)?;
    let mut request = task_request(app)?;
    request.prompt = form.objective.clone();
    Ok(StartWorkflow {
        reference,
        args,
        task: SubmitTask {
            operation_id: String::new(),
            request,
            acceptance_criteria,
            limits,
        },
    })
}

fn task_request(app: Signal<AppState>) -> Result<AgentChatIntent, String> {
    let mut request = {
        let state = app.peek();
        if state.chat.loading_chat
            || state.chat.conversation_pending
            || state.projects.pending.is_some()
            || !crate::features::projects::selection_ready(&state)
        {
            return Err("Finish choosing the conversation and project first.".into());
        }
        let mut request = AgentChatIntent {
            codemode: None,
            access_scope: Default::default(),
            chat_id: state.chat.selected_chat as i64,
            bot_id: state.bots.pending_chat_bot.clone(),
            prompt: String::new(),
            model_selection: state.runtime.model_selection.clone(),
            mode: AgentRunMode::Build,
            agent_id: Some(state.effective_agent_id()),
            preferred_provider_id: (!state.effective_model().is_empty())
                .then(|| state.effective_provider()),
            preferred_model_id: (!state.effective_model().is_empty())
                .then(|| state.effective_model()),
            preferred_account_id: (!state.effective_model().is_empty())
                .then(|| state.auth.active_account_id.clone())
                .flatten(),
            thinking_variant: Some(state.effective_thinking()),
            speed_variant: Some(state.effective_speed()),
            project_directory_id: state.projects.selected_id.clone(),
            attachment_ids: vec![],
            worktree: None,
        };
        kanto_frontend_shared::commands::model_selection::bind(
            &mut request,
            state.runtime.model_selection.clone(),
        );
        request
    };
    crate::features::conversations::composer::access::bind_intent(app, &mut request)?;
    Ok(request)
}

fn pending(panel: Panel, editing: &Editing, request: Request) -> Unresolved {
    let entry = Unresolved {
        ticket: panel.next_ticket(),
        owner: editing.owner.clone(),
        title: editing.draft.buffer.title.clone(),
        request,
        state: Settle::Sending,
        may_have_committed: false,
    };
    panel.update_unresolved(|entries| entries.push(entry.clone()));
    entry
}

async fn submit(
    panel: Panel,
    editing: &Editing,
    source: Source,
    request: Request,
    on_open_chat: EventHandler<i64>,
) {
    deliver(
        panel,
        pending(panel, editing, request),
        source,
        on_open_chat,
    )
    .await;
}

pub(super) fn send(panel: Panel, ticket: u64, on_open_chat: EventHandler<i64>) {
    let entry = panel
        .unresolved
        .peek()
        .iter()
        .find(|entry| entry.ticket == ticket)
        .cloned();
    let Some(mut entry) = entry else { return };
    if entry.state == Settle::Sending {
        return;
    }
    let Some(source) = source_for(panel, &entry.owner) else {
        return;
    };
    entry.state = Settle::Sending;
    panel.update_unresolved(|entries| {
        if let Some(stored) = entries.iter_mut().find(|stored| stored.ticket == ticket) {
            *stored = entry.clone();
        }
    });
    source
        .clone()
        .spawn(async move { deliver(panel, entry, source, on_open_chat).await });
}

fn draft_for(panel: Panel, entry: &Unresolved) -> Option<u64> {
    panel
        .drafts
        .peek()
        .iter()
        .find(|editing| {
            editing.owner == entry.owner
                && match &entry.request {
                    Request::Save(save) => {
                        editing.draft.workflow_id().as_deref() == Some(save.id.as_str())
                    }
                    Request::Retire(reference) => editing.draft.reference() == Some(reference),
                    Request::Start(start) => editing.draft.reference() == Some(&start.reference),
                }
        })
        .map(|editing| editing.key)
}

async fn deliver(
    panel: Panel,
    mut entry: Unresolved,
    source: Source,
    on_open_chat: EventHandler<i64>,
) {
    let mut sent = false;
    let result = async {
        if let Request::Start(start) = &mut entry.request {
            if start.task.operation_id.is_empty() {
                start.task.operation_id = operation_id(&source).await?;
            }
        }
        panel.update_unresolved(|entries| {
            if let Some(stored) = entries
                .iter_mut()
                .find(|stored| stored.ticket == entry.ticket)
            {
                stored.request = entry.request.clone();
            }
        });
        let endpoint = source.connection.endpoint.as_ref().map_err(Clone::clone)?;
        sent = true;
        match entry.request.clone() {
            Request::Start(start) => {
                let handle = endpoint.start_workflow(start).await?;
                panel.update_runs(|runs| {
                    upsert_accepted_run(
                        runs,
                        Run {
                            run_id: handle.run_id,
                            chat_id: handle.chat_id,
                            title: entry.title.clone(),
                            owner: entry.owner.clone(),
                            view: None,
                            summary: None,
                            busy: false,
                            notice: None,
                        },
                    )
                });
                if let Some(key) = draft_for(panel, &entry) {
                    update_draft(panel, key, |draft| draft.run.notice = RunNotice::Started);
                    if is_owner(panel, &entry.owner) {
                        on_open_chat.call(handle.chat_id);
                    }
                }
            }
            request => {
                match request {
                    Request::Save(save) => {
                        // A retry after a lost reply first checks the immutable
                        // version the original write would have created.
                        let saved = if entry.may_have_committed {
                            match endpoint
                                .load_workflow_definition(Reference {
                                    id: save.id.clone(),
                                    revision: save.expected_revision + 1,
                                })
                                .await
                            {
                                Ok(view) if view.definition == save.definition => Some(view),
                                Ok(_) => {
                                    entry.may_have_committed = false;
                                    return Err(ClientError::Conflict);
                                }
                                Err(ClientError::Rejected(404)) => None,
                                Err(error) => return Err(error),
                            }
                        } else {
                            None
                        };
                        let view = match saved {
                            Some(view) => view,
                            None => endpoint.save_workflow_definition(save).await?,
                        };
                        if let Some(key) = draft_for(panel, &entry) {
                            update_draft(panel, key, |draft| draft.saved_as(&view));
                        }
                    }
                    Request::Retire(reference) => {
                        endpoint.retire_workflow_definition(reference).await?;
                        if let Some(key) = draft_for(panel, &entry) {
                            update_draft(panel, key, Draft::retired_as);
                        }
                    }
                    _ => unreachable!(),
                }
                if is_owner(panel, &entry.owner) {
                    refresh(panel);
                }
            }
        }
        Ok::<_, ClientError>(())
    }
    .await;
    let mut keep = false;
    if let Err(error) = result {
        keep = entry.failed(&error, sent);
        if let Some(key) = draft_for(panel, &entry) {
            update_draft(panel, key, |draft| match entry.request {
                Request::Start(_) => draft.start_refused(&error, keep),
                _ if keep => {
                    draft.sync = SyncState::Failed(format!(
                        "{error}. The result is not confirmed. Retry sends the same request."
                    ))
                }
                _ => draft.sync_failed(&error),
            });
        } else if is_owner(panel, &entry.owner) {
            panel.set_notice(Some(error.to_string()));
        }
    }
    panel.update_unresolved(|entries| {
        entries.retain(|stored| stored.ticket != entry.ticket);
        if keep {
            entries.push(entry);
        }
    });
}

pub(super) fn control_run(panel: Panel, run_id: String, control: RunControl) {
    let current = owner_key(&panel.app.peek());
    let owner = panel
        .runs
        .peek()
        .iter()
        .find(|run| run.run_id == run_id && current.as_ref() == Some(&run.owner) && !run.busy)
        .map(|run| run.owner.clone());
    let Some(owner) = owner else { return };
    let Some(source) = source_for(panel, &owner) else {
        return;
    };
    inspect_run(panel, owner, run_id, source, Some(control));
}

fn inspect_run(
    panel: Panel,
    owner: OwnerKey,
    run_id: String,
    source: Source,
    control: Option<RunControl>,
) {
    panel.update_runs(|runs| {
        if let Some(run) = runs
            .iter_mut()
            .find(|run| run.run_id == run_id && run.owner == owner)
        {
            run.busy = true;
        }
    });
    source.clone().spawn(async move {
        let result = async {
            let endpoint = source.connection.endpoint.as_ref().map_err(Clone::clone)?;
            match control {
                Some(RunControl::Pause(paused)) => {
                    endpoint.pause_workflow_run(run_id.clone(), paused).await
                }
                Some(RunControl::Stop) => endpoint.stop_workflow_run(run_id.clone()).await,
                None => endpoint.inspect_workflow_run(run_id.clone()).await,
            }
        }
        .await;
        panel.update_runs(|runs| {
            if let Some(run) = runs
                .iter_mut()
                .find(|run| run.run_id == run_id && run.owner == owner)
            {
                run.busy = false;
                match result {
                    Ok(view) => {
                        run.view = Some(view);
                        run.notice = None;
                    }
                    Err(error) => run.notice = Some(error.to_string()),
                }
            }
        });
    });
}

pub(super) fn poll_runs(panel: Panel) {
    let due = due_polls(&panel.runs.peek(), owner_key(&panel.app.peek()).as_ref());
    for (run_id, owner) in due {
        if let Some(source) = source_for(panel, &owner) {
            inspect_run(panel, owner, run_id, source, None);
        }
    }
}
