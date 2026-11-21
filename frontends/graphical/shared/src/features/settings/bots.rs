//! Settings › Bots on the wide layout: the bot defaults, then the list. Each bot
//! opens as its own page (`Bots / Kanto`), and a connection opens under it
//! (`Bots / Kanto / Telegram`). The phone keeps its own bot page.
mod detail;
mod engine;

use super::kit::{use_detail, DetailPage, SkCard, SkIcon, SkPage, SkRow, SkSection, SkSeg};
use crate::components::shared::avatar::BotAvatar;
use crate::features::bots::{self, NEW_BOT};
use crate::models::AppState;
use crate::primitives::controls::Button;
use dioxus::prelude::*;
use kanto_contracts::bots::CopyMethod;

pub(crate) use detail::{BotDetail, Link};

const STYLE: &str = include_str!("../../../assets/settings-bots.css");

#[component]
pub(crate) fn DesktopBotsPanel(app: Signal<AppState>, active: bool) -> Element {
    let detail = use_detail();
    let connection = try_consume_context::<crate::features::session::Connection>();
    bots::use_bots(app, connection, active);
    let state = app.read();
    let copy = state.preferences.bots.copy_method;
    let no_configuration = state.configuration.is_none();
    let items = state.bots.items.clone();
    let read_failed = state.bots.read_failed;
    let loading = state.bots.loading;
    let empty = items.is_empty();
    drop(state);
    let item = detail.item();
    rsx! {
        style { dangerous_inner_html: STYLE }
        style { dangerous_inner_html: crate::components::shared::avatar::STYLE }
        SkPage { label: "Bots",
            SkSection { title: "Bot defaults",
                SkCard {
                    SkRow { title: "Project copies", meta: "How a bot's own copy of a project is made",
                        end: rsx! { SkSeg { label: "Project copies", labels: vec!["Git worktree", "Plain copy"],
                            selected: Some(if copy == CopyMethod::PlainCopy { 1 } else { 0 }), disabled: no_configuration,
                            on_change: move |index: usize| crate::features::configuration::set_bot_copy_method(app,
                                if index == 1 { CopyMethod::PlainCopy } else { CopyMethod::Worktree }) } }
                    }
                }
            }
            SkSection { title: "Bots",
                actions: rsx! { Button { r#type: "button", class: "sk-btn", onclick: move |_| detail.open(NEW_BOT), SkIcon { name: "plus" } "New bot" } },
                div { class: "sk-card",
                    for bot in items {
                        SkRow { key: "{bot.id}", title: bot.name.clone(), meta: summary(&bot),
                            leading: rsx! { span { class: "sk-bot-face", BotAvatar { id: bot.id.clone(), size: 28 } } },
                            onclick: { let id = bot.id.clone(); move |_| detail.open(id.clone()) } }
                    }
                    if empty {
                        if loading && !read_failed {
                            crate::components::shared::sidebar::browse::LoadingRows {}
                        } else if !read_failed {
                            div { class: "sk-empty", "No bots" }
                        }
                    }
                }
            }
        }
        if let Some(item) = item.filter(|_| active) {
            BotPageRoute { key: "{item}", app, item,
                on_close: move |_| detail.close(),
                on_link: move |link: Link| link.open(app, dioxus::router::navigator()) }
        }
    }
}

/// The list's second line: where it runs and how it asks.
fn summary(bot: &kanto_contracts::bots::Bot) -> String {
    bot.engine.label().to_owned()
}

/// Takes the bot's draft once it is in the roster, and goes back to the list
/// when the draft is saved or the bot is gone.
#[component]
fn BotPageRoute(
    app: Signal<AppState>,
    item: String,
    on_close: EventHandler<()>,
    on_link: EventHandler<Link>,
) -> Element {
    let id = (item != NEW_BOT).then(|| item.clone());
    let mut owned = use_signal(|| false);
    let wanted = id.clone();
    use_effect(move || {
        if owned() {
            return;
        }
        let ready = {
            let state = app.read();
            !state.bots.saving
                && !state.bots.reloading
                && wanted
                    .as_deref()
                    .is_none_or(|id| state.bots.by_id(id).is_some())
        };
        if ready && bots::open_page(app, wanted.as_deref()) {
            owned.set(true);
        }
    });
    // A save clears `page_open`; so does nothing else while this page holds it.
    use_effect(move || {
        if owned() && !app.read().bots.page_open {
            on_close.call(());
        }
    });
    use_drop(move || {
        if *owned.peek() {
            bots::close_page(app);
        }
    });
    let connections = crate::features::connectors::desktop::use_connections(app);
    if !owned() {
        let state = app.read();
        let missing = id.is_some() && state.bots.loaded && !state.bots.saving;
        let title = id
            .as_deref()
            .and_then(|id| state.bots.by_id(id))
            .map_or_else(|| "New bot".to_owned(), |bot| bot.name.clone());
        return rsx! {
            DetailPage { title,
                if missing { div { class: "sk-empty", role: "status", "This bot no longer exists." } }
            }
        };
    }
    let epoch = app.read().bots.draft_epoch;
    rsx! {
        BotDetail { key: "{epoch}", app, connections, on_close, on_link }
        crate::features::connectors::desktop::ConnectionPage { app, connections }
    }
}
