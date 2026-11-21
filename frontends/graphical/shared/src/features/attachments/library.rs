//! Project-scoped stale-while-refresh metadata and bounded thumbnail custody.
use super::*;
use crate::platform::diagnostics::media as log;
use std::{collections::VecDeque, rc::Rc};

// Iroh authenticates through the root's immutable connection and may not expose
// an HTTP cookie binding. Never treat that native session as an empty gallery.
#[derive(Clone, PartialEq)]
pub(super) struct Scope {
    owner: Edit,
    binding: Option<kanto_contracts::identity::SessionBinding>,
    principal: Option<String>,
    project: String,
    identity: Option<crate::features::session::OwnerIdentity>,
    authority: Edit,
}
const THUMBNAILS: usize = 32;
#[cfg(test)]
mod tests;
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Cache {
    pub videos: video::Cache,
    pub loaded: bool,
    pub(crate) error: Option<String>,
    thumbnails: VecDeque<(String, Rc<selection::Image>)>,
    slots: Slots,
    epoch: Edit,
}

impl Cache {
    fn insert(&mut self, id: String, image: Rc<selection::Image>) {
        self.thumbnails.retain(|(key, _)| key != &id);
        self.thumbnails.push_back((id, image));
        while self.thumbnails.len() > THUMBNAILS {
            self.thumbnails.pop_front();
        }
    }
}

pub(super) fn scope(state: &AppState) -> Option<Scope> {
    Some(Scope {
        owner: state.attachment_state.library_owner.clone(),
        binding: state.auth.binding.clone(),
        principal: state.auth.principal_id.clone(),
        project: workspace::directory_id(state)?,
        identity: state.auth.owner_identity(),
        authority: state.chat_sessions.authority.clone(),
    })
}

fn discard_denied(data: &mut State, error: &ClientError) {
    if matches!(
        error,
        ClientError::Unauthorized | ClientError::Forbidden | ClientError::StaleContext
    ) {
        data.library.clear();
        data.library_more = false;
        data.cache = Cache::default();
    }
}

pub(super) fn invalidate(state: &mut AppState) {
    // Keep the last snapshot visible; only its in-flight refresh is invalidated.
    state.attachment_state.operation = Edit::default();
    state.attachment_state.library_loading = false;
}

pub(super) fn uploaded(state: &mut AppState, attachment: &Attachment) {
    if scope(state).is_none()
        || scope(state) != state.attachment_state.scope
        || workspace::directory_id(state).as_ref() != Some(&attachment.project_directory_id)
    {
        return;
    }
    invalidate(state);
    if !state
        .attachment_state
        .library
        .iter()
        .any(|a| a.file.id == attachment.file.id)
    {
        state.attachment_state.library.insert(0, attachment.clone());
    }
}

pub(crate) fn use_prefetch(app: Signal<AppState>) {
    workspace::use_workspace(app);
    let scope = scope(&app.read());
    use_effect(use_reactive!(|scope| {
        if scope.is_some() {
            load(app, false);
        }
    }));
}

pub(super) fn cached(state: &AppState, id: &str) -> Option<Rc<selection::Image>> {
    if state.attachment_state.scope != scope(state) {
        return None;
    }
    state
        .attachment_state
        .cache
        .thumbnails
        .iter()
        .find(|(key, _)| key == id)
        .map(|(_, image)| image.clone())
}

pub(super) async fn thumbnail(
    mut app: Signal<AppState>,
    source: run_view::Source,
    scope: Option<Scope>,
    file: StoredAttachment,
) -> Option<Rc<selection::Image>> {
    let scope = scope?;
    if !(file.is_image() || file.is_video())
        || !source.authority_current()
        || self::scope(&app.peek()).as_ref() != Some(&scope)
    {
        return None;
    }
    if let Some(image) = cached(&app.peek(), &file.id) {
        return Some(image);
    }
    let epoch = app.peek().attachment_state.cache.epoch.clone();
    let slots = app.peek().attachment_state.cache.slots.0.clone();
    let _permit = slots.acquire_arc().await;
    if !source.authority_current()
        || self::scope(&app.peek()).as_ref() != Some(&scope)
        || app.peek().attachment_state.cache.epoch != epoch
    {
        return None;
    }
    if let Some(image) = cached(&app.peek(), &file.id) {
        return Some(image);
    }
    let preview = source
        .connection
        .endpoint
        .as_ref()
        .ok()?
        .attachment_preview(scope.project.clone(), file.id.clone(), false)
        .await
        .ok()?;
    if !source.authority_current()
        || self::scope(&app.peek()).as_ref() != Some(&scope)
        || app.peek().attachment_state.cache.epoch != epoch
        || preview.id != file.id
    {
        return None;
    }
    let png = preview
        .png_base64
        .filter(|png| png.len() <= ATTACHMENT_PREVIEW_BYTES)?;
    let image = selection::Image::data("image/png", &STANDARD.decode(png).ok()?);
    app.with_mut(|state| {
        if state.attachment_state.scope.as_ref() != Some(&scope) {
            return;
        }
        state.attachment_state.cache.insert(file.id, image.clone());
    });
    Some(image)
}

const MAX_ROWS: usize = 1024;

pub(crate) fn snapshot(state: &AppState) -> State {
    if scope(state).is_some() && scope(state) == state.attachment_state.scope {
        state.attachment_state.clone()
    } else {
        State::default()
    }
}

pub(crate) fn restart(mut app: Signal<AppState>) {
    if app.peek().attachment_state.library_loading {
        return;
    }
    app.write().attachment_state.library_start = None;
    load(app, false);
}

fn bound_window(data: &mut State) {
    let excess = data.library.len().saturating_sub(MAX_ROWS);
    if excess > 0 {
        data.library_start = Some(data.library[excess - 1].file.id.clone());
        data.library.drain(..excess);
    }
}

pub(crate) fn load(mut app: Signal<AppState>, append: bool) {
    let source = run_view::capture(app);
    let Some(scope) = scope(&app.peek()) else {
        return;
    };
    {
        let state = app.peek();
        let data = &state.attachment_state;
        if data.scope.as_ref() == Some(&scope) {
            if data.library_loading {
                return;
            }
        }
    }
    let edit = Edit::default();
    let (after, wanted) = app.with_mut(|s| {
        let data = &mut s.attachment_state;
        if data.scope.as_ref() != Some(&scope) {
            data.library.clear();
            data.library_more = false;
            data.library_start = None;
            data.cache = Cache::default();
            data.scope = Some(scope.clone());
        }
        data.operation = edit.clone();
        data.library_loading = true;
        data.cache.error = None;
        (
            if append {
                data.library.last().map(|a| a.file.id.clone())
            } else {
                data.library_start.clone()
            },
            if append { 1 } else { data.library.len().max(1) },
        )
    });
    log(format!(
        "saved list start append={append} cached={}",
        app.peek().attachment_state.library.len()
    ));
    source.clone().spawn(async move {
        // Refresh every already-loaded page before atomically replacing the list.
        // The old list and images stay visible throughout the request.
        let result = async {
            let endpoint = source.connection.endpoint.as_ref().map_err(Clone::clone)?;
            let mut cursor = after;
            let mut rows = Vec::new();
            loop {
                let page = endpoint
                    .attachments_page(scope.project.clone(), cursor.clone())
                    .await?;
                if !source.authority_current() || self::scope(&app.peek()).as_ref() != Some(&scope)
                {
                    return Err(ClientError::StaleContext);
                }
                let more = page.len() == 256;
                let next = page.last().map(|a| a.file.id.clone());
                if more && next == cursor {
                    return Err(ClientError::InvalidResponse);
                }
                rows.extend(page);
                if !more || rows.len() >= wanted {
                    return Ok((rows, more));
                }
                cursor = next;
            }
        }
        .await;
        if !source.authority_current()
            || self::scope(&app.peek()).as_ref() != Some(&scope)
            || app.peek().attachment_state.operation != edit
        {
            log("saved list stale result discarded");
            return;
        }
        let prefetch = app.with_mut(|s| {
            let data = &mut s.attachment_state;
            data.library_loading = false;
            match result {
                Ok((rows, more)) => {
                    log(format!(
                        "saved list complete rows={} videos={}",
                        rows.len(),
                        rows.iter().filter(|a| a.file.is_video()).count()
                    ));
                    data.library_more = more;
                    data.cache.loaded = true;
                    if !append {
                        data.library = rows;
                    } else {
                        for row in rows {
                            if !data.library.iter().any(|old| old.file.id == row.file.id) {
                                data.library.push(row);
                            }
                        }
                    }
                    bound_window(data);
                    data.cache
                        .thumbnails
                        .retain(|(id, _)| data.library.iter().any(|a| &a.file.id == id));
                    data.library
                        .iter()
                        .take(12)
                        .filter(|a| a.file.is_image() || a.file.is_video())
                        .map(|a| a.file.clone())
                        .collect::<Vec<_>>()
                }
                Err(error) => {
                    log(format!("saved list failed kind={error:?}"));
                    discard_denied(data, &error);
                    // Show failures in Saved, not as an unrelated composer error.
                    data.cache.error = Some(format!("Could not refresh saved files: {error}"));
                    Vec::new()
                }
            }
        });
        for file in prefetch {
            let source = source.clone();
            let scope = scope.clone();
            source.clone().spawn(async move {
                thumbnail(app, source, Some(scope), file).await;
            });
        }
    });
}
