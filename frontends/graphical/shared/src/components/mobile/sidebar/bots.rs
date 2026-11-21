//! The drawer's Bots list: the desktop rows sized for a thumb. A face, the
//! name and when its chat last moved, then the last words. Tapping a row opens
//! the bot (and its face looks at you); holding it, or a right click, opens its
//! sheet. Group chats follow as their faces together, then New bot.
use super::hold::{use_hold, HoldPoint};
use crate::components::desktop::sidebar::icons::Icon;
use crate::components::shared::avatar::{AvatarHost, BotAvatar, BotCluster};
use crate::components::shared::sidebar::StatusGlyph;
use crate::features::attention::{sidebar_status, Live};
use crate::features::bots::latest::Thread;
use crate::features::conversations::menu::{Anchor, Menu};
use crate::models::AppState;
use crate::primitives::controls::Button;
use dioxus::prelude::*;
use kanto_contracts::attention::AttentionFeed;
use kanto_contracts::bots::Bot;
use kanto_frontend_shared::presentation::row_status::{waiting_first, RowStatus};

/// The mock's 44px face at the phone's 90 % draw.
const FACE: u32 = 40;

/// A row's second line: working, else the last thing said, else nothing yet.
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
    attention: Memo<Option<AttentionFeed>>,
    selected_chat: usize,
    on_load_chat: EventHandler<usize>,
    #[props(default)] on_open_bot: Option<EventHandler<String>>,
    /// Hold (or right click) on a bot: its sheet.
    on_hold: EventHandler<(Bot, HoldPoint)>,
    /// The finger that opened a bot's sheet lifted.
    on_release: EventHandler<()>,
) -> Element {
    let connection = try_consume_context::<crate::features::session::Connection>();
    let latest = crate::features::bots::latest::use_latest(app);
    let state = app.read();
    let bots = state.bots.items.clone();
    let pending_bot = state.bots.pending_chat_bot.clone();
    let loading = bots.is_empty() && state.bots.loading && !state.bots.read_failed;
    let empty = bots.is_empty() && !state.bots.loading && !state.bots.read_failed;
    let latest = latest();
    let live = try_consume_context::<Live>();
    let feed = attention.read();
    let mut bots: Vec<_> = bots
        .into_iter()
        .map(|bot| {
            let id = latest
                .threads
                .get(&bot.id)
                .map_or(0, |thread| thread.chat.id);
            let raw = sidebar_status(&state, live, feed.as_ref(), id, Some(&bot.id));
            (bot, raw)
        })
        .collect();
    waiting_first(&mut bots, |(_, raw)| *raw);
    rsx! {
        if loading { crate::components::shared::sidebar::browse::LoadingRows {} }
        if empty { p { class: "sidebar-empty", "No bots yet." } }
        for (bot, raw) in bots {
            BotItem {
                key: "{bot.id}",
                selected: pending_bot.as_deref() == Some(bot.id.as_str())
                    || latest.threads.get(&bot.id).is_some_and(|thread| thread.chat.id == selected_chat),
                raw,
                thread: latest.threads.get(&bot.id).cloned(),
                on_open: { let bot = bot.clone(); let connection = connection.clone(); move |_| {
                    if let Some(open) = on_open_bot {
                        open.call(bot.id.clone());
                    } else {
                        crate::features::bots::open_thread(app, connection.as_ref(), &bot);
                    }
                } },
                on_hold: { let bot = bot.clone(); move |point| on_hold.call((bot.clone(), point)) },
                on_release,
                bot,
            }
        }
        for group in latest.groups.clone() {
            GroupItem {
                key: "group-{group.chat.id}",
                selected: group.chat.id == selected_chat,
                raw: sidebar_status(&state, live, feed.as_ref(), group.chat.id, None),
                on_open: { let chat = group.chat.clone(); move |_| crate::features::conversations::navigation::select(app, chat.clone(), on_load_chat) },
                group,
            }
        }
        Button { class: "nav-row sidebar-pane-action", r#type: "button", aria_label: "Create bot",
            onclick: move |_| crate::features::bots::open_create(app, None),
            Icon { name: "plus" }
            "New bot"
        }
    }
}

/// The row's name line and last words, shared by bots and group chats.
#[component]
fn RowText(name: String, detail: String, raw: RowStatus) -> Element {
    rsx! {
        span { class: "phone-bot-text",
            span { class: "phone-bot-line",
                span { class: "phone-bot-name ellipsis", "{name}" }
                StatusGlyph { raw }
            }
            span { class: "phone-bot-detail ellipsis", "{detail}" }
        }
    }
}

#[component]
fn BotItem(
    bot: Bot,
    thread: Option<Thread>,
    selected: bool,
    raw: RowStatus,
    on_open: EventHandler<()>,
    on_hold: EventHandler<HoldPoint>,
    on_release: EventHandler<()>,
) -> Element {
    let hold = use_hold(
        Callback::new(move |point| on_hold.call(point)),
        Callback::new(move |()| on_release.call(())),
    );
    let name = bot.name.clone();
    let working = raw == RowStatus::Working;
    let attention = matches!(
        raw,
        RowStatus::Ask | RowStatus::Question | RowStatus::Failed
    );
    rsx! {
        AvatarHost { class: if selected { "sidebar-bot-row phone-bot-row selected" } else { "sidebar-bot-row phone-bot-row" },
            Button { class: "sidebar-bot-open", r#type: "button", aria_label: "Open {name}", aria_haspopup: "dialog",
                onpointerdown: move |event| hold.down(event),
                onpointermove: move |event| hold.moved(event),
                onpointerup: move |_| hold.up(),
                onpointercancel: move |_| hold.up(),
                onpointerleave: move |_| hold.up(),
                oncontextmenu: move |event| hold.menu(event),
                onclick: move |event: MouseEvent| if !hold.swallowed(&event) { on_open.call(()) },
                BotAvatar { id: bot.id.clone(), size: FACE, working, attention }
                RowText { name: name.clone(), detail: detail(thread.as_ref(), working), raw }
            }
        }
    }
}

/// A chat with more than one bot: their faces together. Holding it opens the
/// chat's own sheet (Rename, Delete).
#[component]
fn GroupItem(group: Thread, selected: bool, raw: RowStatus, on_open: EventHandler<()>) -> Element {
    let menu = try_consume_context::<Menu>();
    let chat = group.chat.clone();
    let hold = use_hold(
        Callback::new(move |point: HoldPoint| {
            if let Some(menu) = menu {
                menu.open(chat.clone(), point.held, Anchor::Point(point.x, point.y));
            }
        }),
        Callback::new(move |()| {
            if let Some(menu) = menu {
                menu.released();
            }
        }),
    );
    let title = group.chat.title.clone();
    rsx! {
        AvatarHost { class: if selected { "sidebar-bot-row phone-bot-row selected" } else { "sidebar-bot-row phone-bot-row" },
            Button { class: "sidebar-bot-open", r#type: "button", aria_label: "Open {title}", aria_haspopup: "dialog",
                onpointerdown: move |event| hold.down(event),
                onpointermove: move |event| hold.moved(event),
                onpointerup: move |_| hold.up(),
                onpointercancel: move |_| hold.up(),
                onpointerleave: move |_| hold.up(),
                oncontextmenu: move |event| hold.menu(event),
                onclick: move |event: MouseEvent| if !hold.swallowed(&event) { on_open.call(()) },
                BotCluster { ids: group.bot_ids.clone(), size: FACE }
                RowText { name: title.clone(), detail: detail(Some(&group), raw == RowStatus::Working), raw }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_says_working_then_its_last_words_then_no_chats() {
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
    fn bots_pane_lists_faces_and_ends_with_new_bot() {
        fn fixture() -> Element {
            let mut app = use_signal(AppState::default);
            use_context_provider(|| app);
            use_hook(move || {
                let bot: Bot = serde_json::from_value(serde_json::json!({
                    "id": "b1", "name": "Researcher", "icon": "", "instructions": "",
                    "agent_id": "a", "provider": "p", "model": "m",
                    "thinking_variant": "Default", "created_at": 1,
                }))
                .unwrap();
                app.write().bots.items = vec![bot];
            });
            let attention = use_memo(|| None);
            rsx! { BotsPane { app, attention, selected_chat: 0, on_load_chat: |_| {}, on_hold: |_| {}, on_release: |_| {} } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        for expected in [
            "phone-bot-row",
            "aria-label=\"Open Researcher\"",
            "bot-avatar",
            "No chats yet",
            "aria-label=\"Create bot\"",
            "New bot",
        ] {
            assert!(html.contains(expected), "{expected}: {html}");
        }
        // Options live in the hold sheet, not on the row.
        for absent in ["Edit Researcher", "Remove Researcher", "No bots yet."] {
            assert!(!html.contains(absent), "{absent}");
        }
        assert!(html.find("Researcher").unwrap() < html.find("New bot").unwrap());
    }
}
