//! What the wide sidebar's Bots view shows under each name: the bot's own
//! newest chat, its last words and when it last moved; and the group chats
//! (more than one bot), each with its faces. Fetched on load and whenever the
//! bots, the chat list or the running chat change. Live updates come with the
//! machine event stream.
use crate::models::AppState;
use dioxus::prelude::*;
use kanto_client::{bots::BotConnection, conversations::ConversationConnection};
use kanto_contracts::conversations::{
    sessions::StoredChatSummary,
    transcript::{TranscriptEntry, TranscriptRequest, PAGE_SIZE},
};
use std::collections::BTreeMap;

/// One chat a bot row or group row opens.
#[derive(Clone, PartialEq)]
pub(crate) struct Thread {
    pub chat: crate::features::conversations::state::SidebarChat,
    pub bot_ids: Vec<String>,
    /// Unix seconds.
    pub updated_at: Option<i64>,
    /// The last thing said in it, flattened to one line; empty when nothing was.
    pub preview: String,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Latest {
    /// Bot id to its own newest chat. A bot without one is absent.
    pub threads: BTreeMap<String, Thread>,
    /// Chats with more than one bot, newest first.
    pub groups: Vec<Thread>,
}

/// One line of plain text: markdown marks dropped, whitespace collapsed.
pub(crate) fn one_line(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '#' | '*' | '_' | '`' | '>' | '[' | ']'))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The newest message you or a bot wrote, ignoring tools, thinking and errors.
pub(crate) fn last_words(entries: &[TranscriptEntry]) -> String {
    entries
        .iter()
        .rev()
        .map(|entry| &entry.message)
        .filter(|message| matches!(message.role.as_str(), "user" | "assistant"))
        .map(|message| one_line(&message.content))
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

/// Chats with more than one bot, newest first.
pub(crate) fn groups(chats: &[StoredChatSummary]) -> Vec<&StoredChatSummary> {
    use kanto_frontend_shared::presentation::relative_time::parse_timestamp;
    let mut groups: Vec<_> = chats.iter().filter(|chat| chat.bot_ids.len() > 1).collect();
    groups.sort_by_key(|chat| {
        std::cmp::Reverse((parse_timestamp(&chat.updated_at).unwrap_or(0), chat.id))
    });
    groups
}

pub(crate) fn use_latest(app: Signal<AppState>) -> Memo<Latest> {
    let key = use_memo(move || {
        let state = app.read();
        (
            state.auth.owner_identity(),
            state.projects.chat_list_epoch.clone(),
            state.chat.pending_run_chat_id,
            state
                .bots
                .items
                .iter()
                .map(|bot| (bot.id.clone(), bot.revision))
                .collect::<Vec<_>>(),
        )
    });
    let latest = use_resource(move || {
        let (_, _, _, bots) = key();
        let source = crate::features::run_view::capture(app);
        async move {
            let endpoint = source.endpoint().ok()?;
            let chats = endpoint.list_chats().await.ok()?;
            let words = |chat_id: i64| async move {
                endpoint
                    .transcript_page(TranscriptRequest {
                        chat_id,
                        before: None,
                        through: i64::MAX,
                        limit: PAGE_SIZE,
                    })
                    .await
                    .map(|page| last_words(&page.entries))
                    .unwrap_or_default()
            };
            let thread = |chat: &StoredChatSummary, preview: String| Thread {
                chat: crate::features::conversations::state::sidebar_chat_from_store(chat.clone()),
                bot_ids: chat.bot_ids.clone(),
                updated_at: kanto_frontend_shared::presentation::relative_time::parse_timestamp(
                    &chat.updated_at,
                ),
                preview,
            };
            let owned = futures_util::future::join_all(bots.iter().map(|(id, _)| async move {
                let chat_id = endpoint.bot_thread(id.clone()).await.ok().flatten()?;
                Some((id.clone(), chat_id, words(chat_id).await))
            }))
            .await;
            let mut latest = Latest::default();
            for (id, chat_id, preview) in owned.into_iter().flatten() {
                if let Some(chat) = chats.iter().find(|chat| chat.id == chat_id) {
                    latest.threads.insert(id, thread(chat, preview));
                }
            }
            let grouped = groups(&chats);
            let previews =
                futures_util::future::join_all(grouped.iter().map(|chat| words(chat.id))).await;
            latest.groups = grouped
                .into_iter()
                .zip(previews)
                .map(|(chat, preview)| thread(chat, preview))
                .collect();
            if !source.authority_current() {
                return None;
            }
            let mut app = app;
            app.with_mut(|state| {
                for chat in &chats {
                    crate::features::conversations::browse::record_activity(state, chat);
                }
            });
            Some(latest)
        }
    });
    use_memo(move || latest.read().clone().flatten().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::conversations::sessions::StoredMessage;

    fn entry(role: &str, content: &str) -> TranscriptEntry {
        TranscriptEntry {
            message: StoredMessage {
                steered: false,
                attachments: Vec::new(),
                id: 1,
                chat_id: 1,
                role: role.into(),
                content: content.into(),
                tool_name: None,
                tool_title: None,
                tool_target: None,
                tool_success: None,
                tool_presentation_json: None,
                provider_payload_json: None,
                bot_id: None,
            },
            content_chars: content.chars().count() as u64,
            tool_call_id: None,
            presentation_deferred: false,
            usage_limit: None,
            failed_run: None,
        }
    }

    #[test]
    fn a_bot_row_shows_the_last_thing_said_on_one_line() {
        let entries = [
            entry("user", "Check the **tests**"),
            entry(
                "assistant",
                "## Done\n\nThree checks   now run `before` anything.",
            ),
            entry("tool", "ls -la"),
            entry("assistant", "  "),
        ];
        assert_eq!(
            last_words(&entries),
            "Done Three checks now run before anything."
        );
        assert_eq!(last_words(&entries[2..]), "");
    }

    #[test]
    fn only_chats_with_several_bots_are_groups_newest_first() {
        let chat = |id: i64, at: &str, bots: &[&str]| StoredChatSummary {
            id,
            title: format!("Chat {id}"),
            updated_at: at.into(),
            seen_through: None,
            last_message_id: None,
            project_id: None,
            bot_ids: bots.iter().map(|b| (*b).into()).collect(),
            limited: false,
            resets_at: None,
            stop: None,
        };
        let chats = [
            chat(1, "2026-11-14 10:00:00", &["a", "b"]),
            chat(2, "2026-11-14 11:00:00", &["a"]),
            chat(3, "2026-11-14 12:00:00", &["b", "c", "a"]),
            chat(4, "2026-11-14 13:00:00", &[]),
        ];
        let ids: Vec<_> = groups(&chats).iter().map(|chat| chat.id).collect();
        assert_eq!(ids, [3, 1]);
    }
}
