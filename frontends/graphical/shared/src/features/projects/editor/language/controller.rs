use super::super::{
    buffer::Selection,
    store::{EditorScope, EditorStore},
};
use super::{
    presentation::syntax_window,
    state::{SyncRequest, MAX_FAILURES},
};
use crate::{
    features::{draft::Edit, run_view},
    models::AppState,
};
use dioxus::prelude::*;
use kanto_client::{
    configuration::ConfigurationConnection, connection::ClientError,
    projects::language::LanguageConnection,
};
use kanto_contracts::projects::{editor::FileTarget, language::*};
use kanto_frontend_shared::editor::language_id;
use std::time::Duration;

const OUT_OF_DATE: &str = "The language server's reply is out of date. Nothing was changed.";
/// The buffer must stay still this long before its change is sent.
const CHANGE_DEBOUNCE: Duration = Duration::from_millis(250);
/// A failed call, or a server still analyzing, is asked again after this long.
const RETRY_AFTER: Duration = Duration::from_secs(1);

/// What a document call answered.
enum SyncReply {
    Opened(DocumentOpened),
    Changed(DocumentVersion),
    Syntax(SyntaxView),
}

/// Called when the editor surface shows or changes. It reads the language settings once per open
/// file, then brings the server's copy up to date with one call at a time. Nothing waits in the
/// background: every call is sent here or retried by its own timer.
pub(in crate::features::projects::editor) fn synchronize(
    app: Signal<AppState>,
    mut store: Signal<EditorStore>,
    scope: EditorScope,
    index: usize,
    active: bool,
) {
    let retired = {
        let Ok(mut state) = store.try_write() else {
            return;
        };
        if !state.accepts(&scope, index) {
            return;
        }
        let d = &mut state.documents[index];
        let retired = d.language.activate(&scope);
        // The settings read needs the file's language before the first open answers.
        if d.language.path.is_none() {
            d.language.path = Some(d.buffer.target.path.clone());
        }
        retired
    };
    if let Some(version) = retired {
        close_server_copy(app, version);
    }
    if !active {
        return;
    }
    load_gate(app, store, scope.clone(), index, false);
    sync(app, store, &scope, index);
}

/// Sends the document call the buffer needs now, if none is out. A change waits until the buffer has
/// been still for a moment, so typing sends one change, not one per key.
pub(in crate::features::projects::editor) fn sync(
    app: Signal<AppState>,
    store: Signal<EditorStore>,
    scope: &EditorScope,
    index: usize,
) {
    sync_with(app, store, scope, index, false);
}

fn sync_with(
    app: Signal<AppState>,
    mut store: Signal<EditorStore>,
    scope: &EditorScope,
    index: usize,
    settled: bool,
) {
    if !scope.current(&app.peek()) {
        return;
    }
    let (request, debounce) = {
        let Ok(mut state) = store.try_write() else {
            return;
        };
        if !state.accepts(scope, index) {
            return;
        }
        let d = &mut state.documents[index];
        if d.closed || d.custody.is_some() || d.language.scope.as_ref() != Some(scope) {
            return;
        }
        // The server needs the language row before it can open the file.
        if !d.language.registered(&d.buffer.target.path) {
            return;
        }
        let range = syntax_window(&d.buffer);
        match d.language.plan(&d.buffer, range) {
            None => return,
            Some(SyncRequest::Change(request, text)) if !settled => {
                d.language.debounce += 1;
                (
                    SyncRequest::Change(request, text),
                    Some(d.language.debounce),
                )
            }
            Some(request) => {
                d.language.syncing = true;
                (request, None)
            }
        }
    };
    if let Some(serial) = debounce {
        let scope = scope.clone();
        spawn(async move {
            futures_timer::Delay::new(CHANGE_DEBOUNCE).await;
            let latest = store.try_peek().is_ok_and(|s| {
                s.accepts(&scope, index) && s.documents[index].language.debounce == serial
            });
            if latest {
                sync_with(app, store, &scope, index, true);
            }
        });
        return;
    }
    send(app, store, scope.clone(), index, request);
}

/// Sends one document call. The answer is applied by `finish`.
fn send(
    app: Signal<AppState>,
    store: Signal<EditorStore>,
    scope: EditorScope,
    index: usize,
    request: SyncRequest,
) {
    let source = run_view::capture(app);
    source.clone().spawn(async move {
        let result = async {
            source.revalidate().await?;
            let endpoint = source.endpoint()?;
            let reply = match &request {
                SyncRequest::Open(r) => {
                    SyncReply::Opened(endpoint.open_language_document(r.clone()).await?)
                }
                SyncRequest::Change(r, _) => {
                    SyncReply::Changed(endpoint.change_language_document(r.clone()).await?)
                }
                SyncRequest::Syntax(r) => {
                    SyncReply::Syntax(endpoint.project_syntax(r.clone()).await?)
                }
            };
            Ok::<_, ClientError>((reply, endpoint.clone()))
        }
        .await;
        let current = source.revalidate().await.is_ok()
            && scope.current(&app.peek())
            && store.try_peek().is_ok_and(|state| {
                state.accepts(&scope, index)
                    && state.documents[index].language.scope.as_ref() == Some(&scope)
            });
        if !current {
            if let Ok((reply, endpoint)) = result {
                let version = match reply {
                    SyncReply::Opened(reply) => Some(reply.document),
                    SyncReply::Changed(version) => Some(version),
                    _ => None,
                };
                if let Some(version) = version {
                    let _ = endpoint.close_language_document(version).await;
                }
            }
            return;
        }
        finish(
            app,
            store,
            scope,
            index,
            request,
            result.map(|(reply, _)| reply),
        );
    });
}

/// Applies a document call's answer. A failure starts the copy again from the text after a second.
/// The next call is then planned from what the answer established.
fn finish(
    app: Signal<AppState>,
    mut store: Signal<EditorStore>,
    scope: EditorScope,
    index: usize,
    request: SyncRequest,
    result: Result<SyncReply, ClientError>,
) {
    let mut retire = None;
    let mut retry = false;
    let mut answered = false;
    {
        let Ok(mut state) = store.try_write() else {
            return;
        };
        if !state.accepts(&scope, index) {
            return;
        }
        let d = &mut state.documents[index];
        d.language.syncing = false;
        if d.language.scope.as_ref() != Some(&scope) {
            // The answer belongs to a scope this file has left.
            return;
        }
        match (request, result) {
            (SyncRequest::Open(r), Ok(SyncReply::Opened(reply))) => {
                let version = reply.document.clone();
                if d.language.opened(&r, reply) {
                    answered = true;
                } else {
                    retire = Some(version);
                    retry = true;
                }
            }
            (SyncRequest::Change(r, text), Ok(SyncReply::Changed(version))) => {
                if d.language.changed(&r, text, version.clone()) {
                    answered = true;
                } else {
                    d.language.acknowledged = None;
                    retire = Some(version);
                    retry = true;
                }
            }
            (SyncRequest::Syntax(r), Ok(SyncReply::Syntax(view))) => {
                if d.language.parsed(&r, view, &d.buffer) {
                    answered = true;
                } else {
                    retry = true;
                }
            }
            (SyncRequest::Syntax(_), Err(ClientError::Rejected(404 | 410))) => {
                d.language.acknowledged = None;
                retry = true;
            }
            (SyncRequest::Syntax(_), Err(_)) => retry = true,
            (_, Err(_)) => {
                // The server's copy may be out of step with the text, so the next open starts again.
                retire = d.language.acknowledged.take().map(|a| a.document);
                retry = true;
            }
            _ => retry = true,
        }
        if answered {
            d.language.failures = 0;
        } else if retry {
            d.language.failures += 1;
            if d.language.failures > MAX_FAILURES {
                d.language.error = Some("Syntax highlighting is unavailable for this file.".into());
                retry = false;
            }
        }
    }
    if let Some(version) = retire {
        close_server_copy(app, version);
    }
    if retry {
        retry_sync_later(app, store, scope, index);
        return;
    }
    if answered {
        pump(app, store, &scope, index);
    }
    sync(app, store, &scope, index);
}

/// Sends the planned call again after a second, from the file's current state.
fn retry_sync_later(
    app: Signal<AppState>,
    store: Signal<EditorStore>,
    scope: EditorScope,
    index: usize,
) {
    spawn(async move {
        futures_timer::Delay::new(RETRY_AFTER).await;
        sync(app, store, &scope, index);
    });
}

/// Closes the server's copy of a file. Best effort: the server drops its copy with the session.
pub(in crate::features::projects::editor) fn close_server_copy(
    app: Signal<AppState>,
    version: DocumentVersion,
) {
    let source = run_view::capture(app);
    source.clone().spawn(async move {
        let result = async {
            source.revalidate().await?;
            source.endpoint()?.close_language_document(version).await
        }
        .await;
        let _ = result;
    });
}

fn cleanup_cancel(source: run_view::Source, request: LanguageRequest) {
    source.clone().spawn(async move {
        let result = async {
            source.revalidate().await?;
            source
                .endpoint()?
                .cancel_language_request(CancelLanguageRequest {
                    document: request.document,
                    request_id: request.request_id,
                })
                .await
        }
        .await;
        let _ = result;
    });
}

/// Ends what this surface started. Its tasks end with it, so their flags are cleared here, and the
/// next surface starts them again.
pub(in crate::features::projects::editor) fn cancel(
    app: Signal<AppState>,
    mut store: Signal<EditorStore>,
    scope: &EditorScope,
    index: usize,
) {
    let request = {
        let Ok(mut state) = store.try_write() else {
            return;
        };
        if !state.accepts(scope, index) {
            return;
        }
        let language = &mut state.documents[index].language;
        // Editor tabs share a document; only the tab that made the request ends it.
        if language
            .scope
            .as_ref()
            .is_some_and(|owner| owner.view != scope.view)
        {
            return;
        }
        language.queued = None;
        language.syncing = false;
        language.registry_pending = None;
        language.registry_loaded = false;
        language.lsp.take()
    };
    if let Some(request) = request {
        cleanup_cancel(run_view::capture(app), request);
    }
}

/// Hides the hover, for example once the pointer moves to another character.
pub(in crate::features::projects::editor) fn clear_hover(
    mut store: Signal<EditorStore>,
    scope: &EditorScope,
    index: usize,
) {
    if store
        .peek()
        .documents
        .get(index)
        .is_none_or(|d| d.language.hover.is_none())
    {
        return;
    }
    if let Ok(mut state) = store.try_write() {
        if state.accepts(scope, index) {
            state.documents[index].language.hover = None;
        }
    }
}

/// Closes the hover and the completion list, as a key press or a click in the text does.
pub(in crate::features::projects::editor) fn close_popups(
    mut store: Signal<EditorStore>,
    scope: &EditorScope,
    index: usize,
) {
    let open = store
        .peek()
        .documents
        .get(index)
        .is_some_and(|d| d.language.hover.is_some() || d.language.completion.is_some());
    if !open {
        return;
    }
    if let Ok(mut state) = store.try_write() {
        if state.accepts(scope, index) {
            let language = &mut state.documents[index].language;
            language.hover = None;
            language.completion = None;
        }
    }
}

/// Moves the highlighted completion up or down, wrapping at the ends.
pub(in crate::features::projects::editor) fn move_completion(
    mut store: Signal<EditorStore>,
    scope: &EditorScope,
    index: usize,
    delta: isize,
) {
    let Ok(mut state) = store.try_write() else {
        return;
    };
    if !state.accepts(scope, index) {
        return;
    }
    if let Some(completion) = state.documents[index].language.completion.as_mut() {
        let len = completion.items.len() as isize;
        if len > 0 {
            completion.selected = (completion.selected as isize + delta).rem_euclid(len) as usize;
        }
    }
}

/// Inserts a completion. Its edit replaces the text it names. Without an edit, the insert text
/// replaces the word before the caret. An item with neither cannot be inserted.
pub(in crate::features::projects::editor) fn accept_completion(
    app: Signal<AppState>,
    mut store: Signal<EditorStore>,
    scope: &EditorScope,
    index: usize,
    chosen: Option<usize>,
) {
    let replacement = {
        let Ok(mut state) = store.try_write() else {
            return;
        };
        if !state.accepts(scope, index) {
            return;
        }
        let d = &mut state.documents[index];
        let Some(completion) = d.language.completion.take() else {
            return;
        };
        let Some(item) = completion.items.get(chosen.unwrap_or(completion.selected)) else {
            return;
        };
        match (&item.edit, &item.insert_text) {
            (Some(edit), _) => Some((
                edit.range.start as usize..edit.range.end as usize,
                edit.text.clone(),
            )),
            (None, Some(text)) => {
                let caret = d.buffer.selections()[0].head;
                let source = d.buffer.source();
                let start = word_start(&source, caret.min(source.len()));
                Some((start..caret, text.clone()))
            }
            (None, None) => None,
        }
    };
    match replacement {
        Some((range, text)) => super::super::controller::edit(app, store, scope, index, move |b| {
            b.select(vec![Selection {
                anchor: range.start,
                head: range.end,
            }])?;
            let revision = b.revision();
            b.insert(revision, &text)
        }),
        None => set_notice(store, scope, index, "This completion can't be inserted."),
    }
}

/// Puts the caret at the start of a diagnostic in this file, as the Problems list does.
pub(in crate::features::projects::editor) fn reveal(
    app: Signal<AppState>,
    store: Signal<EditorStore>,
    scope: &EditorScope,
    index: usize,
    range: ByteRange,
) {
    super::super::controller::edit(app, store, scope, index, move |b| {
        b.select(vec![Selection::caret(range.start as usize)])?;
        b.reveal_primary();
        Ok(())
    });
}

/// The byte where the identifier that ends at `caret` starts.
fn word_start(text: &str, caret: usize) -> usize {
    text[..caret]
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
        .last()
        .map_or(caret, |(at, _)| at)
}

fn set_notice(mut store: Signal<EditorStore>, scope: &EditorScope, index: usize, message: &str) {
    if let Ok(mut state) = store.try_write() {
        if state.accepts(scope, index) {
            state.documents[index].language.notice = Some(message.into());
        }
    }
}

/// Asks for a hover, completion or definition at the file's current text. The server answers one
/// request at a time. A new hover replaces one in flight, and a hover waits behind a request the
/// user made. A user request replaces a queued hover and an in-flight one.
pub(in crate::features::projects::editor) fn ask(
    app: Signal<AppState>,
    mut store: Signal<EditorStore>,
    scope: &EditorScope,
    index: usize,
    operation: LanguageOperation,
) {
    if !scope.current(&app.peek()) {
        return;
    }
    let user = !matches!(operation, LanguageOperation::Hover { .. });
    // Settings may have changed since this file's server was read. Read them again: a request the
    // user made runs once a server is set up, and the reload says why it cannot otherwise.
    let registered = store
        .peek()
        .documents
        .get(index)
        .is_some_and(|d| d.language.registered(&d.buffer.target.path));
    if !registered {
        if user {
            if let Ok(mut state) = store.try_write() {
                if state.accepts(scope, index) {
                    let revision = state.documents[index].buffer.revision();
                    state.documents[index].language.queued = Some((operation, revision));
                }
            }
            load_gate(app, store, scope.clone(), index, true);
        }
        return;
    }
    let superseded = {
        let Ok(mut state) = store.try_write() else {
            return;
        };
        if !state.accepts(scope, index) {
            return;
        }
        let d = &mut state.documents[index];
        if d.custody.is_some() || d.language.scope.as_ref() != Some(scope) {
            return;
        }
        let waiting_user_request = matches!(
            d.language.queued,
            Some((ref queued, _)) if !matches!(queued, LanguageOperation::Hover { .. })
        );
        if !user && waiting_user_request {
            return;
        }
        if user {
            d.language.notice = None;
        }
        d.language.queued = Some((operation, d.buffer.revision()));
        let hover_in_flight = d
            .language
            .lsp
            .as_ref()
            .is_some_and(|flight| matches!(flight.operation, LanguageOperation::Hover { .. }));
        if hover_in_flight {
            d.language.lsp.take()
        } else {
            None
        }
    };
    if let Some(request) = superseded {
        cleanup_cancel(run_view::capture(app), request);
    }
    pump(app, store, scope, index);
}

/// Why no request can go out for the file: the server Settings chose is not registered.
fn gate_notice(language: &super::state::LanguageState, path: &str) -> String {
    match &language.selected_server {
        Some(server) => format!(
            "{server} isn't registered on this computer. Register it in Editor & terminal settings."
        ),
        None => format!(
            "Language services are off for {}. Choose a language server for it in Editor & terminal settings.",
            language_id(path)
        ),
    }
}

/// Asks for the diagnostics again shortly. A server that is still starting or analyzing answers
/// unavailable, and its answers improve as it works through the project.
fn retry_diagnostics_later(
    app: Signal<AppState>,
    mut store: Signal<EditorStore>,
    scope: EditorScope,
    index: usize,
) {
    spawn(async move {
        futures_timer::Delay::new(RETRY_AFTER).await;
        if let Ok(mut state) = store.try_write() {
            if state.accepts(&scope, index) {
                state.documents[index].language.diagnostics_due = true;
            }
        }
        pump(app, store, &scope, index);
    });
}

/// Sends the file's next language request if the server is free: the queued hover, completion or
/// definition for the current text, else diagnostics once the server's copy has changed.
/// The file was saved, and the server checked it again. Ask for its report once it is ready.
pub(in crate::features::projects::editor) fn request_diagnostics(
    app: Signal<AppState>,
    mut store: Signal<EditorStore>,
    scope: &EditorScope,
    index: usize,
) {
    {
        let Ok(mut state) = store.try_write() else {
            return;
        };
        if !state.accepts(scope, index) {
            return;
        }
        state.documents[index].language.diagnostics_due = true;
    }
    pump(app, store, scope, index);
}

pub(in crate::features::projects::editor) fn pump(
    app: Signal<AppState>,
    mut store: Signal<EditorStore>,
    scope: &EditorScope,
    index: usize,
) {
    if !scope.current(&app.peek()) {
        return;
    }
    let (request, preference, preference_revision, path) = {
        let Ok(mut state) = store.try_write() else {
            return;
        };
        if !state.accepts(scope, index) {
            return;
        }
        let d = &mut state.documents[index];
        if d.custody.is_some()
            || d.language.scope.as_ref() != Some(scope)
            || !d.language.can_request(&d.buffer)
        {
            return;
        }
        let revision = d.buffer.revision();
        let operation = match d.language.queued.take() {
            Some((operation, asked_at)) if asked_at == revision => operation,
            _ => {
                let due = d.language.diagnostics_due
                    && d.language
                        .preference
                        .as_ref()
                        .is_some_and(|p| p.diagnostics);
                if !due {
                    return;
                }
                d.language.diagnostics_due = false;
                LanguageOperation::Diagnostics
            }
        };
        let (Some(document), Some(server_id)) = (
            d.language.current_document(&d.buffer),
            d.language.selected_server.clone(),
        ) else {
            return;
        };
        match operation {
            LanguageOperation::Hover { .. } => d.language.hover = None,
            LanguageOperation::Completion { .. } => d.language.completion = None,
            _ => {}
        }
        d.language.request_serial += 1;
        let request = LanguageRequest {
            document,
            server_id,
            request_id: format!("editor-{}-{}", d.language.request_serial, revision),
            operation,
        };
        d.language.lsp = Some(request.clone());
        (
            request,
            d.language.preference.clone(),
            d.language.preference_revision,
            d.buffer.target.path.clone(),
        )
    };
    let source = run_view::capture(app);
    let scope = scope.clone();
    source.clone().spawn(async move {
        let result = async {
            source.revalidate().await?;
            let endpoint = source.endpoint()?;
            let configuration = endpoint.load_configuration().await?;
            source.revalidate().await?;
            if !configuration.preferences.editor.valid()
                || preference_revision.is_none_or(|r| configuration.revision < r)
                || configuration
                    .preferences
                    .editor
                    .language_servers
                    .iter()
                    .find(|p| p.language == language_id(&path))
                    != preference.as_ref()
                || !scope.current(&app.peek())
            {
                return Err(ClientError::StaleContext);
            }
            source.revalidate().await?;
            if !store.try_peek().is_ok_and(|state| {
                state.accepts(&scope, index)
                    && state.documents[index]
                        .language
                        .lsp
                        .as_ref()
                        .is_some_and(|pending| {
                            pending.request_id == request.request_id
                                && pending.document == request.document
                        })
            }) {
                return Err(ClientError::StaleContext);
            }
            let reply = endpoint.project_language_operation(request.clone()).await?;
            source.revalidate().await?;
            Ok(reply)
        }
        .await;
        let user = !matches!(
            request.operation,
            LanguageOperation::Hover { .. } | LanguageOperation::Diagnostics
        );
        let Ok(mut state) = store.try_write() else {
            return;
        };
        if !state.accepts(&scope, index) {
            return;
        }
        let d = &mut state.documents[index];
        if d.language.scope.as_ref() != Some(&scope)
            || d.language
                .lsp
                .as_ref()
                .is_none_or(|r| r.request_id != request.request_id)
        {
            // Superseded: the newer request owns the server now.
            return;
        }
        let mut definition = None;
        let mut reload = false;
        let mut retry_diagnostics = false;
        match result {
            Ok(reply) => {
                if let LanguageResult::Places(places) = &reply.result {
                    definition = Some(places.clone());
                }
                if matches!(reply.result, LanguageResult::Unavailable { .. })
                    && matches!(request.operation, LanguageOperation::Diagnostics)
                {
                    retry_diagnostics = true;
                }
                if !d.language.accept_lsp(&request, reply, &d.buffer) {
                    d.language.lsp = None;
                    if user {
                        d.language.notice = Some(OUT_OF_DATE.into());
                    }
                }
            }
            Err(ClientError::StaleContext) => {
                // Settings changed while the file was open. Read them again.
                d.language.lsp = None;
                d.language.notice = Some("Editor settings changed. Try again.".into());
                reload = true;
            }
            Err(error) => {
                d.language.lsp = None;
                if user {
                    d.language.notice = Some(format!("The language server didn't answer: {error}"));
                }
            }
        }
        drop(state);
        if let Some(places) = definition {
            go_to(app, store, &scope, index, places);
        }
        if reload {
            load_gate(app, store, scope.clone(), index, true);
        }
        if retry_diagnostics {
            retry_diagnostics_later(app, store, scope.clone(), index);
        }
        pump(app, store, &scope, index);
    });
}

/// Reads the server Editor & terminal settings chose for this file's language, and the servers this
/// viewer registered. It loads once per open file, and again when `force` is set.
pub(in crate::features::projects::editor) fn load_gate(
    app: Signal<AppState>,
    mut store: Signal<EditorStore>,
    scope: EditorScope,
    index: usize,
    force: bool,
) {
    if !scope.current(&app.peek()) {
        return;
    }
    let ticket = Edit::default();
    {
        let Ok(mut state) = store.try_write() else {
            return;
        };
        if !state.accepts(&scope, index) {
            return;
        }
        let language = &mut state.documents[index].language;
        if language.registry_pending.is_some() || (language.registry_loaded && !force) {
            return;
        }
        language.registry_pending = Some(ticket.clone());
        language.registry_loaded = true;
    }
    let source = run_view::capture(app);
    source.clone().spawn(async move {
        let result = async {
            source.revalidate().await?;
            let endpoint = source.endpoint()?;
            let configuration = endpoint.load_configuration().await?;
            source.revalidate().await?;
            if configuration.revision < 1 || !configuration.preferences.editor.valid() {
                return Err(ClientError::InvalidResponse);
            }
            let servers = endpoint.trusted_language_servers().await?;
            source.revalidate().await?;
            Ok((servers, configuration))
        }
        .await;
        let Ok(mut state) = store.try_write() else {
            return;
        };
        if !state.accepts(&scope, index) {
            return;
        }
        let language = &mut state.documents[index].language;
        if language.registry_pending.as_ref() != Some(&ticket) {
            return;
        }
        language.registry_pending = None;
        if language.scope.as_ref() != Some(&scope) {
            return;
        }
        let loaded = match result {
            Ok((mut servers, configuration)) if servers.len() <= 128 => {
                let path = language.path.clone().unwrap_or_default();
                language.preference = configuration
                    .preferences
                    .editor
                    .language_servers
                    .into_iter()
                    .find(|p| p.language == language_id(&path));
                language.preference_revision = Some(configuration.revision);
                language.selected_server = None;
                if let Some(choice) = &language.preference {
                    servers.retain(|server| {
                        server.language_id != choice.language
                            || choice.server_id.as_ref() == Some(&server.id)
                    });
                    language.selected_server = choice.server_id.clone();
                    if !choice.diagnostics {
                        language.diagnostics.clear();
                    }
                }
                language.servers = servers;
                true
            }
            Ok(_) => {
                language.notice = Some("Too many language servers to show.".into());
                false
            }
            Err(error) => {
                language.notice = Some(format!("Couldn't load language servers: {error}"));
                false
            }
        };
        if loaded {
            let path = language.path.clone().unwrap_or_default();
            if !language.registered(&path) {
                // Nothing can be sent. A request the user made says why; the rest waits for a server.
                let asked_by_user = language.queued.take().is_some_and(|(operation, _)| {
                    !matches!(operation, LanguageOperation::Hover { .. })
                });
                if asked_by_user {
                    let message = gate_notice(language, &path);
                    language.notice = Some(message);
                }
            }
        }
        drop(state);
        if loaded {
            sync(app, store, &scope, index);
            pump(app, store, &scope, index);
        }
    });
}

/// Goes to the first definition inside the project. The caret moves within this file, or the file
/// opens with the caret on the definition.
fn go_to(
    app: Signal<AppState>,
    store: Signal<EditorStore>,
    scope: &EditorScope,
    index: usize,
    places: Vec<Place>,
) {
    let found = !places.is_empty();
    let inside = places.into_iter().find(|place| {
        FileTarget {
            project_directory_id: scope.project_directory_id.clone(),
            path: place.path.clone(),
        }
        .valid()
    });
    let Some(place) = inside else {
        let message = if found {
            "The definition is outside this project."
        } else {
            "No definition found."
        };
        set_notice(store, scope, index, message);
        return;
    };
    let here = store
        .peek()
        .documents
        .get(index)
        .is_some_and(|d| d.buffer.target.path == place.path);
    // Without source text, navigate to the line rather than guessing wire units.
    let (line, column) = (place.line, place.column.unwrap_or(1));
    if here {
        super::super::controller::edit(app, store, scope, index, move |b| {
            let offset = super::super::controller::offset_at(b, line, column);
            b.select(vec![Selection::caret(offset)])?;
            b.reveal_primary();
            Ok(())
        });
    } else {
        super::super::controller::open_at(
            app,
            store,
            scope.clone(),
            place.path,
            Some((line, column)),
        );
    }
}
