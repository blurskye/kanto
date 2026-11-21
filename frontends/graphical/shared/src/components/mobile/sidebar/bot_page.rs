//! The phone shows a bot's own chats, not the group's threads.
use crate::{
    components::shared::sidebar::{DragScroll, StatusGlyph},
    features::{
        attention::{sidebar_status, Live},
        run_view,
    },
    models::AppState,
    primitives::controls::{Button, Div},
};
use dioxus::prelude::*;
use kanto_client::conversations::ConversationConnection;
use kanto_contracts::{
    attention::{AttentionFeed, AttentionKind},
    bots::Bot,
    conversations::sessions::StoredChatSummary,
};
use kanto_frontend_shared::presentation::relative_time::parse_timestamp;

fn own_chats(chats: Vec<StoredChatSummary>, bot: &str) -> Vec<StoredChatSummary> {
    let mut chats: Vec<_> = chats
        .into_iter()
        .filter(|chat| matches!(chat.bot_ids.as_slice(), [id] if id == bot))
        .collect();
    chats.sort_by_key(|chat| std::cmp::Reverse((parse_timestamp(&chat.updated_at), chat.id)));
    chats
}

pub(super) fn selected_bot<'a>(id: Option<&str>, bots: &'a [Bot]) -> Option<&'a Bot> {
    let id = id?;
    bots.iter().find(|bot| bot.id == id)
}

fn waiting(feed: Option<&AttentionFeed>, bot: &str, chat: i64) -> Option<String> {
    feed?
        .rows
        .iter()
        .find(|row| {
            row.chat_id == Some(chat)
                && row.bot_id.as_deref() == Some(bot)
                && !row.seen
                && matches!(&row.kind, AttentionKind::BotAsk { .. })
        })
        .map(|row| row.event_id.clone())
}

#[component]
pub(super) fn BotPage(
    app: Signal<AppState>,
    bot: Bot,
    query: String,
    attention: Memo<Option<AttentionFeed>>,
    on_load_chat: EventHandler<usize>,
    on_ask: EventHandler<String>,
    on_new_chat: EventHandler<()>,
    on_edit: EventHandler<()>,
) -> Element {
    let live = try_consume_context::<Live>();
    let revision = use_memo(move || {
        let state = app.read();
        (
            state.auth.owner_identity(),
            state.projects.chat_list_epoch.clone(),
            live.map(|live| (live.runs)()),
        )
    });
    let owner = use_hook(|| bot.id.clone());
    let listed = use_resource(move || {
        let _ = revision();
        let id = owner.clone();
        let source = run_view::capture(app);
        async move {
            source.revalidate_runtime().await.ok()?;
            let chats = own_chats(source.endpoint().ok()?.list_chats().await.ok()?, &id);
            source.runtime_current().then_some(chats)
        }
    });
    let feed = attention.read();
    let result = listed.read();
    let chats = result.as_ref().and_then(Option::as_ref);
    let needle = query.trim().to_lowercase();
    let state = app.read();
    let name = bot.name.clone();
    rsx! {
        DragScroll { class: "sidebar-pane-scroll", role: "region", aria_label: "{name} chats",
            Div { class: "phone-results",
                Div { class: "phone-results-actions phone-bot-actions",
                    Button { class: "phone-bot-action", r#type: "button", aria_label: "New chat with {name}", onclick: move |_| on_new_chat.call(()), "New chat" }
                    Button { class: "phone-bot-action", r#type: "button", aria_label: "Edit {name}", onclick: move |_| on_edit.call(()), "Edit bot" }
                }
                if let Some(chats) = chats {
                    if chats.is_empty() {
                        Button { class: "phone-bot-chat", r#type: "button", onclick: move |_| on_new_chat.call(()), "New chat with {name}" }
                    } else if !chats.iter().any(|chat| chat.title.to_lowercase().contains(&needle)) {
                        p { class: "phone-status", "No results found" }
                    }
                    for chat in chats.iter().filter(|chat| chat.title.to_lowercase().contains(&needle)) {
                        {
                            let id = chat.id as usize;
                            let ask = waiting(feed.as_ref(), &bot.id, chat.id);
                            let paused = ask.is_some();
                            let raw = if paused {
                                kanto_frontend_shared::presentation::row_status::RowStatus::Ask
                            } else {
                                sidebar_status(&state, live, feed.as_ref(), id, None)
                            };
                            rsx! {
                                Button { key: "{chat.id}", class: "phone-bot-chat", r#type: "button",
                                    "data-chat-id": "{id}", aria_current: (state.chat.selected_chat == id).then_some("page"),
                                    onclick: move |_| if let Some(event) = &ask { on_ask.call(event.clone()); } else { on_load_chat.call(id); },
                                    span { class: "phone-bot-chat-title", span { class: "ellipsis", "{chat.title}" } StatusGlyph { raw } }
                                    if paused {
                                        span { class: "phone-bot-chat-detail", "Waiting for your OK" }
                                    }
                                }
                            }
                        }
                    }
                } else if result.is_none() {
                    crate::components::shared::sidebar::browse::LoadingRows {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bot_page_excludes_groups_and_other_bots_and_shows_latest_first() {
        let chat = |id, bots: &[&str]| StoredChatSummary {
            id,
            title: format!("Chat {id}"),
            updated_at: "2026-11-19T00:00:00Z".into(),
            project_id: None,
            bot_ids: bots.iter().map(|id| (*id).into()).collect(),
            limited: false,
            resets_at: None,
            stop: None,
            last_message_id: None,
            seen_through: None,
        };
        let ids = own_chats(
            vec![
                chat(1, &["a"]),
                chat(4, &["b"]),
                chat(2, &["a", "b"]),
                chat(3, &["a"]),
            ],
            "a",
        )
        .into_iter()
        .map(|chat| chat.id)
        .collect::<Vec<_>>();
        assert_eq!(ids, [3, 1]);
    }

    #[test]
    fn removed_bot_is_no_longer_a_browse_destination() {
        let bot: Bot = serde_json::from_value(serde_json::json!({
            "id": "b", "name": "Helper", "icon": "", "instructions": "",
            "agent_id": "a", "provider": "p", "model": "m",
            "thinking_variant": "Default", "created_at": 1,
        }))
        .unwrap();
        let mut bots = vec![bot];
        assert!(selected_bot(Some("b"), &bots).is_some());
        bots.clear();
        assert!(selected_bot(Some("b"), &bots).is_none());
    }
}
