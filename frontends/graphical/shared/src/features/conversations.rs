//! Root conversation navigation; chat sessions retain local buffers, not authority.
pub(crate) mod browse;
pub(crate) mod composer;
pub(crate) mod history;
pub(crate) mod menu;
pub(crate) mod navigation;
pub(crate) mod organize;
pub(crate) mod plan;
pub(crate) mod queue;
pub(crate) mod run;
pub(crate) mod state;
pub(crate) mod subagent_bar;
pub(crate) mod todo_list;
pub(crate) mod transcript;
use super::{chat_sessions, run_view};
use crate::features::conversations::state::SidebarChat;
use crate::models::AppState;
use dioxus::prelude::*;
use kanto_client::{connection::ClientError, conversations::ConversationConnection};
use kanto_contracts::conversations::sessions::DefaultRuntimeSelection;

fn show_action_failure(mut app: Signal<AppState>, message: &'static str) {
    app.write().ui.shortcut_status = Some(message.into());
    super::shortcuts::clear_shortcut_status(app);
}

fn clear_action_failure(mut app: Signal<AppState>, message: &'static str) {
    if app.peek().ui.shortcut_status.as_deref() == Some(message) {
        app.write().ui.shortcut_status = None;
    }
}

const FORK_FAILURE: &str = "Couldn't fork the chat. Try again.";

pub(crate) fn fork(mut app: Signal<AppState>, through: i64) {
    chat_sessions::prepare(app);
    if chat_sessions::state::blocker(&app.peek()).is_some() {
        return;
    }
    let source = run_view::capture(app);
    clear_action_failure(app, FORK_FAILURE);
    app.write().chat.conversation_pending = true;
    source.clone().spawn(async move {
        let result = async {
            let fork = source
                .endpoint()?
                .fork_chat(source.chat_id, through)
                .await?;
            if source.authority_current() {
                app.with_mut(|state| {
                    state.chat.conversation_pending = false;
                    crate::features::projects::state::invalidate_chat_list_epoch(state);
                    if !state
                        .projects
                        .chats
                        .iter()
                        .any(|chat| chat.id as i64 == fork.id)
                    {
                        state.projects.chats.insert(
                            0,
                            SidebarChat {
                                id: fork.id as usize,
                                title: fork.title,
                                project_id: fork.project_id.map(|id| id as usize),
                            },
                        );
                    }
                });
            }
            if source.current() {
                load_chat_by_id(app, fork.id as usize);
            }
            Ok::<_, ClientError>(())
        }
        .await;
        if result.is_err() && source.authority_current() {
            app.write().chat.conversation_pending = false;
            if source.current() {
                show_action_failure(app, FORK_FAILURE);
            }
        }
    });
}

#[cfg(test)]
mod navigation_tests {
    use super::*;

    #[test]
    fn failed_fork_shows_one_toast() {
        fn root() -> Element {
            let relay = crate::features::authority_retirement::provide();
            crate::features::authority_retirement::provide_root_authority(&relay.capture());
            let app = use_signal(|| {
                let mut state = AppState::default();
                state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
                    runtime_id: "a".repeat(32),
                    principal_id: "alice".into(),
                    session_id: "b".repeat(64),
                });
                state.chat.selected_chat = 7;
                chat_sessions::state::synchronize(&mut state);
                state
            });
            use_hook(move || fork(app, 17));
            rsx! { crate::routes::ShortcutStatus { app } }
        }
        let mut dom = VirtualDom::new(root);
        dom.rebuild_in_place();
        dom.render_immediate_to_vec();
        let html = dioxus::ssr::render(&dom);
        assert_eq!(html.matches("class=\"kanto-toast ").count(), 1);
        assert!(
            html.contains("Couldn&#39;t fork the chat. Try again."),
            "{html}"
        );
    }

    #[test]
    fn refused_new_chat_keeps_chat_runtime_bot_and_draft() {
        fn root() -> Element {
            let mut app = use_signal(AppState::default);
            for composing in [false, true] {
                app.with_mut(|state| {
                    state.chat.selected_chat = 42;
                    state.chat.input = "unsent draft".into();
                    state.chat.attachment_uploads = usize::from(!composing);
                    state.chat.draft_activity.composing = composing;
                    state.bots.pending_chat_bot = Some("original-bot".into());
                });
                let before = app.peek().clone();
                assert!(!try_start_new_chat(app));
                assert!(app.peek().chat == before.chat);
                assert!(app.peek().runtime == before.runtime);
                assert_eq!(
                    app.peek().bots.pending_chat_bot,
                    before.bots.pending_chat_bot
                );
            }
            rsx! {}
        }
        VirtualDom::new(root).rebuild_in_place();
    }
}

pub(crate) fn start_new_chat(app: Signal<AppState>) {
    try_start_new_chat(app);
}

/// True only when the new-chat destination is active and safe to change.
pub(crate) fn try_start_new_chat(app: Signal<AppState>) -> bool {
    if chat_sessions::state::blocker(&app.peek()).is_some() {
        return false;
    }
    navigate(app, 0, chat_sessions::state::activate);
    app.peek().chat.selected_chat == 0
        && app.peek().chat_sessions.active_key()
            == chat_sessions::Key::capture(&app.peek(), 0).as_ref()
}

pub(crate) fn load_chat_by_id(app: Signal<AppState>, chat_id: usize) {
    load(app, chat_id, chat_sessions::state::activate);
}

/// Opens a chat picked from a list (sidebar, search, dashboard). An untouched
/// New chat tab gives its place to the chat instead of staying open beside it.
pub(crate) fn open_listed_chat(app: Signal<AppState>, chat_id: usize) {
    load(app, chat_id, chat_sessions::state::open_in_place);
}

type Activate = fn(&mut AppState, usize) -> Result<bool, &'static str>;

fn load(app: Signal<AppState>, chat_id: usize, activate: Activate) {
    let changed = navigate(app, chat_id, activate);
    let retry_current = {
        let state = app.peek();
        state.chat.selected_chat == chat_id
            && !state.chat.loading_chat
            && chat_sessions::state::blocker(&state).is_none()
    };
    if chat_id > 0 && (changed || retry_current) {
        read_selected_chat(app, true);
    }
}

// Existing explicit Delete invalidates this legacy VIEW-cache address only.
// It is never loaded by navigation and contains no canonical application data.
// Parent should replace this remaining menu-only call with scoped invalidation.
fn transcript_scope(runtime_id: &str, chat_id: usize) -> String {
    format!("transcript::{runtime_id}::{chat_id}")
}

fn navigate(mut app: Signal<AppState>, chat_id: usize, activate: Activate) -> bool {
    chat_sessions::prepare(app);
    // Repeated New/current-tab activation is a no-op even during IME/admission.
    if app.peek().chat.selected_chat == chat_id
        && chat_sessions::Key::capture(&app.peek(), chat_id).as_ref()
            == app.peek().chat_sessions.active_key()
    {
        return false;
    }
    let blocker = chat_sessions::state::blocker(&app.peek());
    if let Some(error) = blocker {
        app.write().chat.submission_notice = Some(error.into());
        return false;
    }
    chat_sessions::freeze_live(app);
    let result = app.with_mut(|state| activate(state, chat_id));
    match result {
        Ok(changed) => {
            if changed {
                crate::primitives::focus::current().invalidate();
            }
            changed
        }
        Err(error) => {
            app.write().chat.submission_notice = Some(error.into());
            false
        }
    }
}

fn denied(error: &ClientError) -> bool {
    matches!(
        error,
        ClientError::Unauthorized | ClientError::Forbidden | ClientError::Rejected(401 | 403 | 404)
    )
}

/// Revalidate the selected resource without replacing its unsent editor owner.
/// Disk cache is never rendered before this authenticated request succeeds.
pub(crate) fn reload_selected_chat(app: Signal<AppState>) {
    read_selected_chat(app, false);
}

fn read_selected_chat(mut app: Signal<AppState>, user_started: bool) {
    const OPEN_FAILURE: &str = "Couldn't open the chat. Try again.";
    let chat_id = app.peek().chat.selected_chat;
    if chat_id == 0 {
        return;
    }
    let Some(key) = chat_sessions::Key::capture(&app.peek(), chat_id) else {
        return;
    };
    app.write().chat.loading_chat = true;
    let source = run_view::capture(app);
    let binding = app.peek().auth.binding.clone();
    source.clone().spawn(async move {
        let result = async {
            let endpoint = source.endpoint()?;
            futures_util::try_join!(
                endpoint.transcript_page(
                    kanto_contracts::conversations::transcript::TranscriptRequest {
                        chat_id: chat_id as i64,
                        before: None,
                        through: i64::MAX,
                        limit: kanto_contracts::conversations::transcript::PAGE_SIZE,
                    }
                ),
                endpoint.load_chat_runtime(chat_id as i64),
                endpoint.load_chat_context_usage(chat_id as i64),
            )
        }
        .await;
        // A stale denial still revokes ONLY its affected retained private view.
        // It must not wipe B's current draft/history when A was rejected late.
        if result.as_ref().err().is_some_and(denied) && source.authority_current() {
            app.with_mut(|state| chat_sessions::state::revoke(state, &key));
            if source.current() {
                chat_sessions::clear_live();
            }
        }
        if !source.current() {
            source.release_loading();
            return;
        }
        match result {
            Ok((rows, saved_runtime, context_usage)) => {
                if rows
                    .entries
                    .iter()
                    .any(|e| e.message.chat_id != chat_id as i64 || e.message.id <= 0)
                    || rows.entries.len()
                        > kanto_contracts::conversations::transcript::PAGE_SIZE as usize
                    || saved_runtime
                        .as_ref()
                        .is_some_and(|r| r.chat_id != chat_id as i64)
                    || context_usage
                        .as_ref()
                        .is_some_and(|c| c.chat_id != chat_id as i64)
                {
                    app.with_mut(|state| chat_sessions::state::revoke(state, &key));
                    chat_sessions::clear_live();
                    if user_started {
                        show_action_failure(app, OPEN_FAILURE);
                    }
                    return;
                }
                // Web acknowledges after its New divider captures the opening boundary.
                // Other platforms mark only the rows this authenticated read opened.
                #[cfg(not(target_arch = "wasm32"))]
                let seen = user_started
                    .then(|| rows.entries.iter().map(|entry| entry.message.id).max())
                    .flatten()
                    .and_then(|through| {
                        let needs_mark = app
                            .peek()
                            .projects
                            .chat_activity
                            .get(&chat_id)
                            .and_then(|activity| activity.summary.as_ref())
                            .and_then(|summary| summary.seen_through)
                            .is_none_or(|seen| seen < through);
                        needs_mark.then_some((source.endpoint().ok()?.clone(), through))
                    });
                #[cfg(not(target_arch = "wasm32"))]
                if let Some((endpoint, through)) = seen {
                    let owner = source.clone();
                    source.spawn(async move {
                        if endpoint.mark_seen(chat_id as i64, through).await.is_ok()
                            && owner.authority_current()
                        {
                            app.with_mut(|state| {
                                if let Some(summary) = state
                                    .projects
                                    .chat_activity
                                    .get_mut(&chat_id)
                                    .and_then(|activity| activity.summary.as_mut())
                                {
                                    summary.seen_through =
                                        Some(summary.seen_through.unwrap_or(0).max(through));
                                }
                                crate::features::projects::state::invalidate_chat_list_epoch(state);
                            });
                        }
                    });
                }
                let cached_page = rows.clone();
                app.with_mut(|state| {
                    crate::features::conversations::history::replace(state, rows, i64::MAX);
                    state.chat.loading_chat = false;
                    state.chat.context_usage = context_usage;
                    // Local pins may have changed while the read was pending;
                    // Source.current checks runtime/account edit identities.
                    if let Some(runtime) = saved_runtime {
                        state.apply_runtime_selection(&DefaultRuntimeSelection {
                            agent_id: runtime.agent_id,
                            model_selection: runtime.model_selection,
                            provider_id: runtime.provider_id,
                            model_id: runtime.model_id,
                            thinking_variant: runtime.thinking_variant,
                        });
                    } else {
                        state.restore_empty_runtime();
                    }
                });
                // Captured verified owner + actual returned project, never sidebar
                // label/prompt-derived scope. The bounded cache is a write-through
                // optimization; offline reads do not grant access to private text.
                if let Some(binding) = binding {
                    source.spawn(async move {
                        chat_sessions::save_authorized(binding, chat_id as i64, cached_page).await;
                    });
                }
                let current = app.peek();
                if chat_sessions::Key::capture(&current, current.chat.selected_chat).as_ref()
                    != Some(&key)
                {
                    return;
                }
                drop(current);
                crate::features::conversations::run::resume_chat_run(app, chat_id as i64);
            }
            Err(error) => {
                app.write().chat.loading_chat = false;
                if user_started {
                    show_action_failure(
                        app,
                        crate::features::errors::client_message(&error, OPEN_FAILURE),
                    );
                }
            }
        }
    });
}

/// Adopt a canonical first-use chat while retaining this exact editor, draft,
/// upload owners and workspace pane. Never recapture newer authority epochs.
pub(crate) fn materialize_pending(
    source: &run_view::Source,
    chat_id: i64,
    title: &str,
) -> Option<run_view::Source> {
    if source.chat_id != 0 || chat_id <= 0 || !source.file_current() {
        return None;
    }
    let mut app = source.app;
    let bound = app.with_mut(|state| {
        if state.chat.loading_chat
            || state.chat.conversation_pending
            || state.projects.pending.is_some()
            || state.chat.pending_submission.is_some()
        {
            return false;
        }
        let Some(old) = crate::features::workspace::Scope::capture(state) else {
            return false;
        };
        let new = crate::features::workspace::Scope {
            chat_id,
            ..old.clone()
        };
        let retained_pane = state.workspace.get(&old).is_some();
        if retained_pane && state.workspace.get(&new).is_some() {
            return false;
        }
        if !chat_sessions::state::materialize(state, 0, chat_id, title) {
            return false;
        }
        crate::features::attachments::materialized(state, 0, chat_id);
        if retained_pane {
            state.workspace.accepted(&old, new);
        }
        crate::features::projects::state::invalidate_chat_list_epoch(state);
        if !state
            .projects
            .chats
            .iter()
            .any(|chat| chat.id as i64 == chat_id)
        {
            state.projects.chats.insert(
                0,
                SidebarChat {
                    id: chat_id as usize,
                    title: title.into(),
                    project_id: state.chat.pinned_project_id,
                },
            );
        }
        true
    });
    if !bound {
        return None;
    }
    let admitted = source.materialized_chat(chat_id);
    admitted.file_current().then_some(admitted)
}
