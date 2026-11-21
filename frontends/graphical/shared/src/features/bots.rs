//! Durable bots: create, edit, retire, and open the thread a bot owns.
//! A bot is not an agent: the agent is the power source, the bot is the identity
//! that keeps its own instructions, runtime and history.
pub(crate) mod state;
use crate::features::bots::state::BotDraft;
use crate::models::AppState;
use crate::models::ModalView;
use dioxus::prelude::*;
use kanto_client::{bots::BotConnection, connection::ClientError};
use kanto_contracts::bots::{Bot, NewBot};
use kanto_frontend_shared::presentation::bot_face::new_seed;
pub(crate) mod latest;
pub(crate) mod setup;

/// The single endpoint every bot call goes through. A raw server-fn call would
/// skip the session-binding precondition and be rejected with HTTP 428.
fn endpoint(
    connection: Option<&crate::features::session::Connection>,
) -> Option<crate::features::session::Endpoint> {
    connection?.endpoint.clone().ok()
}

/// The wire name of a thinking variant, or empty when the agent leaves it default.
fn variant_key(variant: &kanto_contracts::providers::ThinkingVariant) -> String {
    if *variant == kanto_contracts::providers::ThinkingVariant::Default {
        String::new()
    } else {
        variant.label().to_owned()
    }
}

pub(crate) fn use_bots(
    mut app: Signal<AppState>,
    connection: Option<crate::features::session::Connection>,
    active: bool,
) {
    let key = use_memo(move || {
        let state = app.read();
        (
            state.auth.owner_identity(),
            state.chat_sessions.authority.clone(),
        )
    });
    let loading = use_memo(move || app.read().bots.loading);
    let mut visible = use_signal(|| active);
    let attempted = use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(None)));
    use_effect(use_reactive!(|active| {
        visible.set(active);
        if !active {
            attempted.borrow_mut().take();
            return;
        }
        let key = key();
        let _ = loading();
        if app.peek().bots.loading
            || app.peek().bots.loaded
            || attempted.borrow().as_ref() == Some(&key)
        {
            return;
        }
        if key.0.is_none() || endpoint(connection.as_ref()).is_none() {
            return;
        }
        *attempted.borrow_mut() = Some(key);
        let source = crate::features::run_view::capture(app);
        app.write().bots.loading = true;
        // Keep the lock until this read returns, even if its view closes.
        source.clone().spawn(async move {
            let current =
                || visible.try_peek().is_ok_and(|active| *active) && source.authority_current();
            let read = || async {
                source.revalidate_retained().await?;
                if !current() {
                    return Err(ClientError::StaleContext);
                }
                source.retained_endpoint()?.bots().await
            };
            let mut result = Err(ClientError::StaleContext);
            for delay in [0, 250, 500, 1000] {
                if delay != 0 {
                    futures_timer::Delay::new(std::time::Duration::from_millis(delay)).await;
                }
                if !current() {
                    break;
                }
                result = read().await;
                if !matches!(&result, Err(error) if !error.definitely_rejected()) {
                    break;
                }
            }
            let current = current();
            if app.try_peek().is_ok() {
                app.with_mut(|state| {
                    if current {
                        publish_list(state, result);
                    } else {
                        state.bots.loading = false;
                    }
                });
            }
        });
    }));
}

fn publish_list(state: &mut AppState, result: Result<Vec<Bot>, ClientError>) {
    state.bots.loading = false;
    state.bots.read_failed = result.is_err();
    if let Ok(items) = result {
        state.bots.items = items;
        state.bots.loaded = true;
    }
}

/// Keep the provider and model together when opening a bot; selecting an
/// account alone does not change the runtime provider.
fn select_runtime(state: &mut AppState, bot: &Bot) {
    if let Some(agent) = state
        .agents
        .items
        .iter()
        .find(|agent| agent.id == bot.agent_id)
        .cloned()
    {
        state.select_agent_runtime(agent);
    }
    // A missing profile must not accidentally run the previously selected one.
    state.runtime.selected_agent_id = bot.agent_id.clone();
    // The bot's runtime replaces the whole choice, so an old pool alias or Fast tier must not survive it.
    state.runtime.model_selection = None;
    state.runtime.pool_label = None;
    state.runtime.speed_override = None;
    if !bot.provider.is_empty() {
        let changed = state.runtime.provider != bot.provider;
        state.runtime.provider = bot.provider.clone();
        state.auth.select_provider(&bot.provider, changed);
    }
    // The bot's own selection replaces any pool alias the composer had chosen.
    state.runtime.model_selection = None;
    state.runtime.pool_label = None;
    if !bot.model.is_empty() {
        state
            .runtime
            .set_model_override(&bot.provider, bot.model.clone());
    }
    let variant = if bot.thinking_variant.is_empty() {
        "Default"
    } else {
        &bot.thinking_variant
    };
    if let Ok(variant) = serde_json::from_value::<kanto_contracts::providers::ThinkingVariant>(
        serde_json::Value::String(variant.to_owned()),
    ) {
        state.runtime.set_thinking_override(variant);
    }
}

/// A new bot's draft, seeded from the agent it should run on.
fn create_draft(seed: &AppState, agent_id: Option<String>) -> BotDraft {
    let agent = agent_id
        .or_else(|| Some(seed.effective_agent_id()))
        .and_then(|id| {
            seed.agents
                .items
                .iter()
                .find(|agent| agent.id == id)
                .cloned()
        });
    let mut draft = BotDraft {
        // The face the editor shows is the one that saves.
        avatar_seed: new_seed("", random),
        ..BotDraft::default()
    };
    if let Some(agent) = agent {
        draft.name = String::new();
        draft.agent_id = agent.id;
        draft.provider = agent.provider;
        draft.model = agent.model;
        draft.thinking_variant = variant_key(&agent.default_thinking_variant);
        if draft.provider.is_empty() && draft.model.is_empty() {
            let selection = seed.current_runtime_selection();
            draft.provider = selection.provider_id;
            draft.model = selection.model_id;
            draft.thinking_variant = variant_key(&selection.thinking_variant);
        }
    }
    draft
}

/// Hand an editor a fresh draft. The caller says which surface shows it.
fn begin(state: &mut AppState, draft: BotDraft, editing: Option<String>) {
    state.bots.draft = draft;
    state.bots.draft_epoch = state.bots.draft_epoch.wrapping_add(1);
    state.bots.editing = editing;
    state.bots.save_error = None;
    state.bots.save_conflict = false;
}

/// The phone page or the wide Settings page holds the draft.
fn editor_open(state: &AppState) -> bool {
    state.ui.active_modal == Some(ModalView::CreateBot) || state.bots.page_open
}

/// Open the phone's create page, seeded from the agent the bot should run on.
pub(crate) fn open_create(mut app: Signal<AppState>, agent_id: Option<String>) {
    if app.peek().bots.saving || app.peek().bots.reloading {
        return;
    }
    let draft = create_draft(&app.peek(), agent_id);
    app.with_mut(|state| {
        begin(state, draft, None);
        state.ui.active_modal = Some(ModalView::CreateBot);
    });
}

pub(crate) fn open_edit(mut app: Signal<AppState>, bot: &Bot) {
    if app.peek().bots.saving || app.peek().bots.reloading {
        return;
    }
    let draft = BotDraft::from_bot(bot);
    let id = bot.id.clone();
    app.with_mut(|state| {
        begin(state, draft, Some(id));
        state.ui.active_modal = Some(ModalView::CreateBot);
    });
}

/// The item a wide Settings link uses for a bot that isn't saved yet.
pub(crate) const NEW_BOT: &str = "new";

/// Wide layout: open a bot's own Settings page, or New bot's.
pub(crate) fn open_settings(navigator: dioxus::router::Navigator, id: Option<&str>) {
    navigator.push(crate::routes::AppRoute::SettingsDetail {
        section: "bots".into(),
        item: id.unwrap_or(NEW_BOT).into(),
    });
}

/// The wide Settings page takes the draft: a saved bot by id, or a new one.
/// False while a save is in flight or the bot isn't in the roster.
pub(crate) fn open_page(mut app: Signal<AppState>, id: Option<&str>) -> bool {
    if app.peek().bots.saving || app.peek().bots.reloading {
        return false;
    }
    let (draft, editing) = match id {
        Some(id) => {
            let Some(bot) = app.peek().bots.by_id(id).cloned() else {
                return false;
            };
            (BotDraft::from_bot(&bot), Some(bot.id))
        }
        None => (create_draft(&app.peek(), None), None),
    };
    app.with_mut(|state| {
        begin(state, draft, editing);
        state.bots.page_open = true;
    });
    true
}

/// The wide page closed: its draft is no longer anyone's.
pub(crate) fn close_page(mut app: Signal<AppState>) {
    if !app.peek().bots.page_open {
        return;
    }
    app.with_mut(|state| {
        state.bots.page_open = false;
        state.bots.editing = None;
        state.bots.save_error = None;
        state.bots.save_conflict = false;
    });
}

/// The seed the editor's face is drawn from: the draft's own, else the edited
/// bot's id (an older bot without a stored seed), else its name.
pub(crate) fn draft_look(state: &AppState) -> String {
    let draft = &state.bots.draft;
    [
        Some(&draft.avatar_seed),
        state.bots.editing.as_ref(),
        Some(&draft.name),
    ]
    .into_iter()
    .flatten()
    .find(|seed| !seed.is_empty())
    .cloned()
    .unwrap_or_default()
}

/// New look: a fresh seed whose face differs in body or eyes, and in colour.
/// It saves with the bot.
pub(crate) fn new_look(mut app: Signal<AppState>) {
    if app.peek().bots.saving || app.peek().bots.reloading {
        return;
    }
    let seed = new_seed(&draft_look(&app.peek()), random);
    app.write().bots.draft.avatar_seed = seed;
}

/// Randomness for a new face; the face itself never depends on it.
fn random() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        (js_sys::Math::random() * 9_007_199_254_740_992.0) as u64
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::hash::{BuildHasher, Hasher};
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
    }
}

/// Persist the page. Creates when no bot is being edited, updates otherwise.
pub(crate) fn save(
    mut app: Signal<AppState>,
    connection: Option<&crate::features::session::Connection>,
) {
    if app.peek().bots.saving || app.peek().bots.reloading || app.peek().bots.save_conflict {
        return;
    }
    let validation_error = setup::validation(&app.peek());
    if let Some(error) = validation_error {
        app.write().bots.save_error = Some(error.into());
        return;
    }
    let Some(endpoint) = endpoint(connection) else {
        app.write().bots.save_error = Some(SAVE_FAILURE.into());
        return;
    };
    let request: NewBot = app.peek().bots.draft.request();
    let editing = app.peek().bots.editing.clone();
    let draft = app.peek().bots.draft.clone();
    let epoch = app.peek().bots.draft_epoch;
    let source = crate::features::run_view::capture(app);
    app.with_mut(|state| {
        state.bots.saving = true;
        state.bots.save_error = None;
    });
    source.clone().spawn(async move {
        let result = match editing.clone() {
            Some(id) => match draft.update_request(id) {
                Some(request) => endpoint.update_bot(request).await,
                None => Err(ClientError::InvalidRequest),
            },
            None => endpoint.create_bot(request).await,
        };
        if !source.authority_current() {
            return;
        }
        match result {
            Ok(bot) => app.with_mut(|state| publish_saved(state, bot, &editing, &draft)),
            Err(error) => app.with_mut(|state| publish_save_error(state, error, &editing, epoch)),
        }
    });
}

const SAVE_FAILURE: &str = "Couldn't save this bot.";
const RELOAD_FAILURE: &str = "Couldn't reload the bot. Try again.";
const DELETE_FAILURE: &str = "Couldn't delete the bot. Try again.";

fn publish_save_error(
    state: &mut AppState,
    error: ClientError,
    editing: &Option<String>,
    epoch: u64,
) {
    state.bots.saving = false;
    if !editor_open(state) || &state.bots.editing != editing || state.bots.draft_epoch != epoch {
        return;
    }
    state.bots.save_conflict = error == ClientError::Conflict;
    state.bots.save_error = Some(if state.bots.save_conflict {
        "This bot changed elsewhere. Reload to see the latest version (this discards your edits)."
            .into()
    } else {
        SAVE_FAILURE.into()
    });
}

/// Only an explicit reload may replace a conflicted editor's unsaved fields.
pub(crate) fn reload(
    mut app: Signal<AppState>,
    connection: Option<&crate::features::session::Connection>,
) {
    if app.peek().bots.saving || app.peek().bots.reloading || !app.peek().bots.save_conflict {
        return;
    }
    let Some(id) = app.peek().bots.editing.clone() else {
        return;
    };
    let Some(endpoint) = endpoint(connection) else {
        app.write().bots.save_error = Some(RELOAD_FAILURE.into());
        return;
    };
    let epoch = app.peek().bots.draft_epoch;
    let draft = app.peek().bots.draft.clone();
    let source = crate::features::run_view::capture(app);
    app.write().bots.reloading = true;
    source.clone().spawn(async move {
        let result = endpoint.bots().await;
        if source.authority_current() {
            app.with_mut(|state| publish_reloaded(state, result, &id, epoch, &draft));
        }
    });
}

fn publish_reloaded(
    state: &mut AppState,
    result: Result<Vec<Bot>, ClientError>,
    id: &str,
    epoch: u64,
    draft: &BotDraft,
) {
    state.bots.reloading = false;
    if !editor_open(state)
        || state.bots.editing.as_deref() != Some(id)
        || state.bots.draft_epoch != epoch
        || &state.bots.draft != draft
    {
        return;
    }
    match result {
        Ok(items) => {
            if let Some(bot) = items.iter().find(|bot| bot.id == id) {
                state.bots.draft = BotDraft::from_bot(bot);
                state.bots.draft_epoch = state.bots.draft_epoch.wrapping_add(1);
                state.bots.save_conflict = false;
                state.bots.save_error = None;
            } else {
                state.bots.save_error = Some(RELOAD_FAILURE.into());
            }
            state.bots.items = items;
        }
        Err(_) => state.bots.save_error = Some(RELOAD_FAILURE.into()),
    }
}

/// A completed save updates the roster even after its editor closes, but cannot
/// dismiss another surface or consume a different draft. The wide page sees
/// `page_open` drop and goes back to the list.
fn publish_saved(state: &mut AppState, bot: Bot, editing: &Option<String>, draft: &BotDraft) {
    state.bots.saving = false;
    if let Some(existing) = state.bots.items.iter_mut().find(|item| item.id == bot.id) {
        *existing = bot;
    } else {
        state.bots.items.insert(0, bot);
    }
    if editor_open(state) && &state.bots.editing == editing && &state.bots.draft == draft {
        if state.ui.active_modal == Some(ModalView::CreateBot) {
            state.ui.active_modal = None;
        }
        state.bots.page_open = false;
        state.bots.editing = None;
    }
    state.bots.save_error = None;
    state.bots.save_conflict = false;
}

pub(crate) fn remove(
    app: Signal<AppState>,
    connection: Option<&crate::features::session::Connection>,
    id: String,
) {
    let mut app = app;
    if app.peek().bots.deleting.contains(&id) {
        return;
    }
    let Some(endpoint) = endpoint(connection) else {
        publish_removed(app, &id, Err(ClientError::Offline));
        return;
    };
    let source = crate::features::run_view::capture(app);
    app.write().bots.deleting.push(id.clone());
    source.clone().spawn(async move {
        let result = endpoint.delete_bot(id.clone()).await;
        if source.authority_current() {
            publish_removed(app, &id, result);
        }
    });
}

fn publish_removed(mut app: Signal<AppState>, bot_key: &str, result: Result<(), ClientError>) {
    let failed = result.is_err();
    app.with_mut(|state| {
        state.bots.deleting.retain(|pending| pending != bot_key);
        if failed {
            state.ui.shortcut_status = Some(DELETE_FAILURE.into());
        } else {
            state.bots.items.retain(|bot| bot.id != bot_key);
            if state.bots.pending_chat_bot.as_deref() == Some(bot_key) {
                state.bots.pending_chat_bot = None;
            }
            if state.ui.shortcut_status.as_deref() == Some(DELETE_FAILURE) {
                state.ui.shortcut_status = None;
            }
        }
    });
    if failed {
        crate::features::shortcuts::clear_shortcut_status(app);
    }
}

/// Start a fresh draft whose first message binds to this bot.
pub(crate) fn start_chat(mut app: Signal<AppState>, bot: &Bot) -> bool {
    if !crate::features::conversations::try_start_new_chat(app) {
        return false;
    }
    app.with_mut(|state| {
        select_runtime(state, bot);
        state.bots.pending_chat_bot = Some(bot.id.clone());
        state.ui.sidebar_open = false;
    });
    true
}

/// Open the bot's own thread: its newest chat when one exists, otherwise a new
/// chat that the first message binds to this bot.
pub(crate) fn open_thread(
    app: Signal<AppState>,
    connection: Option<&crate::features::session::Connection>,
    bot: &Bot,
) {
    let Some(endpoint) = endpoint(connection) else {
        return;
    };
    let bot = bot.clone();
    if !start_chat(app, &bot) {
        return;
    }
    spawn(async move {
        if let Ok(Some(chat_id)) = endpoint.bot_thread(bot.id.clone()).await {
            if chat_id > 0 {
                crate::features::conversations::load_chat_by_id(app, chat_id as usize);
            }
        }
    });
}
