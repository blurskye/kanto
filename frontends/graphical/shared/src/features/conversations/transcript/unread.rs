//! Keep the opening boundary after acknowledging the rendered page.
#[cfg(any(target_arch = "wasm32", test))]
use super::ChatMessage;

pub(super) const ANCHOR: &str = "new-divider";

#[cfg(any(target_arch = "wasm32", test))]
fn first_unseen(messages: &[ChatMessage], seen: Option<i64>, through: i64) -> Option<usize> {
    let seen = seen?;
    messages
        .iter()
        .find(|message| {
            let id = message.id as i64;
            message.persisted && seen < id && id <= through
        })
        .map(|message| message.id)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn use_opening(
    app: dioxus::prelude::Signal<crate::models::AppState>,
    messages: &[ChatMessage],
) -> Option<usize> {
    use crate::features::{conversations::history, run_view};
    use dioxus::prelude::*;
    use kanto_client::conversations::ConversationConnection;

    let summary = use_resource(move || {
        let source = run_view::capture(app);
        async move {
            if source.chat_id <= 0 {
                return None;
            }
            let chats = source.owner_endpoint().ok()?.list_chats().await.ok()?;
            if !source.file_current() {
                return None;
            }
            let row = chats.into_iter().find(|row| row.id == source.chat_id)?;
            Some((row.seen_through, row.last_message_id?))
        }
    });

    // Capture the boundary once. A refresh or a new message in the current
    // chat must not move the divider or acknowledge an unrendered message.
    let mut opened = use_signal(|| None::<(Option<usize>, Option<i64>)>);
    let mut requested = use_signal(|| None::<i64>);
    let opening = *opened.read();
    let summary = *summary.read();
    let state = app.read();
    let ready = !state.chat.loading_chat
        && state.chat.history.chat > 0
        && state.chat.history.chat == state.chat.selected_chat as i64
        && !history::replacing(&state.chat.history);
    let before = state.chat.history.before;
    let pending = state.chat.history.pending;
    let through = state
        .chat
        .history
        .entries
        .last_key_value()
        .map(|(id, _)| *id as i64);
    drop(state);
    let (page_back, settle) = match (opening, summary.flatten(), through) {
        (None, Some((seen, last)), Some(through)) if ready => {
            let through = through.min(last);
            if let Some(before) = before.filter(|before| seen.is_some_and(|seen| *before > seen)) {
                ((!pending).then_some(before), None)
            } else {
                (
                    None,
                    Some((
                        first_unseen(messages, seen, through),
                        (seen.unwrap_or(0) < through).then_some(through),
                    )),
                )
            }
        }
        _ => (None, None),
    };
    use_effect(use_reactive!(|(page_back, settle)| {
        if let Some(before) = page_back {
            if *requested.peek() != Some(before) && history::older(app) {
                requested.set(Some(before));
            }
        } else if let Some(settle) = settle {
            opened.set(Some(settle));
        }
    }));

    let mark = opening.and_then(|(_, through)| through);
    use_effect(use_reactive!(|mark| {
        if let Some(through) = mark {
            let source = run_view::capture(app);
            source.clone().spawn(async move {
                crate::platform::frame::next().await;
                if !source.file_current() {
                    return;
                }
                if let Ok(endpoint) = source.owner_endpoint() {
                    if endpoint.mark_seen(source.chat_id, through).await.is_ok()
                        && source.authority_current()
                    {
                        let mut app = source.app;
                        app.with_mut(|state| {
                            if let Some(summary) = state
                                .projects
                                .chat_activity
                                .get_mut(&(source.chat_id as usize))
                                .and_then(|activity| activity.summary.as_mut())
                            {
                                summary.seen_through =
                                    Some(summary.seen_through.unwrap_or(0).max(through));
                            }
                            crate::features::projects::state::invalidate_chat_list_epoch(state);
                        });
                    }
                }
            });
        }
    }));
    opening.and_then(|(id, _)| id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::conversations::state::MessageRole;

    fn rows() -> Vec<ChatMessage> {
        [10, 12, 15]
            .into_iter()
            .map(|id| ChatMessage {
                id,
                role: MessageRole::Assistant,
                persisted: id != 15,
                attachments: Vec::new(),
                content: "Answer".into(),
                plan_request: false,
                tool: None,
            })
            .collect()
    }

    #[test]
    fn divider_goes_before_the_first_unseen_message() {
        assert_eq!(first_unseen(&rows(), Some(10), 15), Some(12));
    }

    #[test]
    fn already_seen_messages_have_no_divider() {
        assert_eq!(first_unseen(&rows(), Some(12), 15), None);
        assert_eq!(first_unseen(&rows(), None, 15), None);
    }
}
