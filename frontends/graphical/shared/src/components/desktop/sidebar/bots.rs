//! The wide sidebar's Bots view: one 60px row per bot (face, name, when its
//! chat last moved, the last thing said), then the group chats, then New bot.
use super::icons::Icon;
use crate::components::shared::avatar::{AvatarHost, BotAvatar, BotCluster};
use crate::components::shared::sidebar::StatusGlyph;
use crate::features::attention::{sidebar_status, Live};
use crate::features::bots::latest::Thread;
use crate::models::AppState;
use crate::primitives::controls::Button;
use dioxus::prelude::*;
use kanto_contracts::bots::Bot;
use kanto_frontend_shared::presentation::{
    relative_time::relative_time,
    row_status::{waiting_first, RowStatus},
};

/// A bot or group row's second line.
fn detail(thread: Option<&Thread>, working: bool) -> String {
    if working {
        return "Working…".into();
    }
    thread
        .map(|thread| thread.preview.clone())
        .filter(|preview| !preview.is_empty())
        .unwrap_or_else(|| "No chats yet".into())
}

#[component]
pub(super) fn BotsPane(
    app: Signal<AppState>,
    now: Signal<i64>,
    selected_chat: usize,
    on_load_chat: EventHandler<usize>,
) -> Element {
    let connection = try_consume_context::<crate::features::session::Connection>();
    let latest = crate::features::bots::latest::use_latest(app);
    let state = app.read();
    let mut bots = state.bots.items.clone();
    let pending_bot = state.bots.pending_chat_bot.clone();
    let running = state.chat.pending_run_chat_id;
    let loading = bots.is_empty() && state.bots.loading && !state.bots.read_failed;
    let empty = bots.is_empty() && !state.bots.loading && !state.bots.read_failed;
    let latest = latest();
    let live = try_consume_context::<Live>();
    let feed = live.as_ref().map(|live| live.feed.read());
    let feed = feed.as_deref().and_then(Option::as_ref);
    let mut bots: Vec<_> = bots
        .drain(..)
        .map(|bot| {
            let id = latest
                .threads
                .get(&bot.id)
                .map_or(0, |thread| thread.chat.id);
            let raw = sidebar_status(&state, live, feed, id, Some(&bot.id));
            (bot, raw)
        })
        .collect();
    waiting_first(&mut bots, |(_, raw)| *raw);
    let groups = latest.groups.clone();
    let now = now();
    rsx! {
        if loading { crate::components::shared::sidebar::browse::LoadingRows {} }
        if empty { p { class: "sidebar-empty", "No bots yet." } }
        for (bot, raw) in bots {
            BotItem {
                key: "{bot.id}",
                thread: latest.threads.get(&bot.id).cloned(),
                selected: pending_bot.as_deref() == Some(bot.id.as_str())
                    || latest.threads.get(&bot.id).is_some_and(|thread| thread.chat.id == selected_chat),
                raw,
                now,
                on_open: { let bot = bot.clone(); let connection = connection.clone(); move |_| crate::features::bots::open_thread(app, connection.as_ref(), &bot) },
                on_edit: { let id = bot.id.clone(); move |_| crate::features::bots::open_settings(dioxus::router::navigator(), Some(&id)) },
                on_remove: { let id = bot.id.clone(); let connection = connection.clone(); move |_| crate::features::bots::remove(app, connection.as_ref(), id.clone()) },
                bot,
            }
        }
        // Group chats: more than one bot in the conversation, shown as their faces together.
        for group in groups {
            AvatarHost { key: "group-{group.chat.id}", class: if group.chat.id == selected_chat { "sidebar-bot-row selected" } else { "sidebar-bot-row" },
                Button { class: "sidebar-bot-open", r#type: "button", aria_label: "Open {group.chat.title}",
                    onclick: { let chat = group.chat.clone(); move |_| crate::features::conversations::navigation::select(app, chat.clone(), on_load_chat) },
                    BotCluster { ids: group.bot_ids.clone(), size: 44 }
                    span { class: "sidebar-bot-text",
                        span { class: "sidebar-bot-line",
                            span { class: "sidebar-bot-name ellipsis", "{group.chat.title}" }
                            StatusGlyph { raw: sidebar_status(&state, live, feed, group.chat.id, None) }
                            {time(group.updated_at, now)}
                        }
                        span { class: "sidebar-bot-detail ellipsis", {detail(Some(&group), running == Some(group.chat.id as i64))} }
                    }
                }
            }
        }
        Button { class: "nav-row sidebar-pane-action", r#type: "button", aria_label: "Create bot",
            onclick: move |_| crate::features::bots::open_settings(dioxus::router::navigator(), None),
            Icon { name: "plus" }
            "New bot"
        }
    }
}

fn time(at: Option<i64>, now: i64) -> Element {
    let when = relative_time(at, now);
    rsx! { if !when.is_empty() { span { class: "sidebar-bot-time", "{when}" } } }
}

#[component]
fn BotItem(
    bot: Bot,
    thread: Option<Thread>,
    selected: bool,
    raw: RowStatus,
    now: i64,
    on_open: EventHandler<()>,
    on_edit: EventHandler<()>,
    on_remove: EventHandler<()>,
) -> Element {
    let mut confirm = use_signal(|| false);
    let working = raw == RowStatus::Working;
    let attention = matches!(
        raw,
        RowStatus::Ask | RowStatus::Question | RowStatus::Failed
    ) || (!working
        && try_consume_context::<Live>().is_some_and(|live| {
            crate::features::attention::bot_needs_you(
                live.feed.read().as_ref(),
                &live.changes.read(),
                &bot.id,
            )
        }));
    let name = bot.name.clone();
    rsx! {
        AvatarHost { class: if selected { "sidebar-bot-row selected" } else { "sidebar-bot-row" },
            Button { class: "sidebar-bot-open", r#type: "button", aria_label: "Open {name}", onclick: move |_| on_open.call(()),
                BotAvatar { id: bot.id.clone(), size: 44, working, attention }
                span { class: "sidebar-bot-text",
                    span { class: "sidebar-bot-line",
                        span { class: "sidebar-bot-name ellipsis", "{name}" }
                        StatusGlyph { raw }
                        {time(thread.as_ref().and_then(|thread| thread.updated_at), now)}
                    }
                    span { class: "sidebar-bot-detail ellipsis", {detail(thread.as_ref(), working)} }
                }
            }
            span { class: "sidebar-bot-actions",
                Button { class: "sidebar-bot-action", r#type: "button", aria_label: "Edit {name}", title: "Edit bot",
                    onclick: move |_| on_edit.call(()), Icon { name: "settings" } }
                Button { class: "sidebar-bot-action", r#type: "button", aria_label: "Remove {name}", title: "Remove bot",
                    onclick: move |_| confirm.set(true), Icon { name: "x" } }
            }
        }
        if confirm() {
            crate::features::dialogs::ConfirmSettingsActionDialog {
                title: format!("Remove {name}?"),
                description: "Its chats stay. It stops answering.",
                action: "Remove",
                on_cancel: move |_| confirm.set(false),
                on_confirm: move |_| {
                    if !*confirm.peek() { return; }
                    confirm.set(false);
                    on_remove.call(());
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bot_row_says_working_then_its_last_words_then_no_chats() {
        let thread = Thread {
            chat: crate::features::conversations::state::SidebarChat {
                id: 4,
                title: "T".into(),
                project_id: None,
            },
            bot_ids: vec!["a".into()],
            updated_at: Some(10),
            preview: "Done".into(),
        };
        assert_eq!(detail(Some(&thread), true), "Working…");
        assert_eq!(detail(Some(&thread), false), "Done");
        let silent = Thread {
            preview: String::new(),
            ..thread
        };
        assert_eq!(detail(Some(&silent), false), "No chats yet");
        assert_eq!(detail(None, false), "No chats yet");
    }

    #[test]
    fn a_bot_avatar_lifts_its_eyes_when_its_chat_needs_you_but_not_while_running() {
        use kanto_contracts::attention::{AttentionFeed, AttentionKind, AttentionRow};
        let row = |chat_id: i64, kind: AttentionKind| AttentionRow {
            event_id: format!("e:{chat_id}"),
            kind,
            bot_id: None,
            project_id: None,
            chat_id: Some(chat_id),
            since: 0,
            seen: false,
        };
        let failed = AttentionKind::FailedRun {
            run_id: "r".into(),
            title: "t".into(),
            message: "m".into(),
            settled_at: 0,
        };
        let feed = AttentionFeed {
            rows: vec![row(4, failed)],
            count: 1,
        };
        let mut app = AppState::default();
        assert_eq!(
            sidebar_status(&app, None, Some(&feed), 4, Some("a")),
            RowStatus::Failed
        );
        app.chat.pending_run_chat_id = Some(4);
        assert_eq!(
            sidebar_status(&app, None, Some(&feed), 4, Some("a")),
            RowStatus::Working
        );
        assert_eq!(
            sidebar_status(&app, None, Some(&feed), 5, Some("a")),
            RowStatus::Idle
        );
    }
}
