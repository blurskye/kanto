//! Needs you: one card of rows by band, each row with the action that settles it.
//! A refused action keeps the row and uses the app's toast.
use super::{Ctx, Glyph};
use crate::features::attention::needs::{self, Act, Actor, Need, FOLD};
use crate::features::run_view::Source;
use crate::primitives::controls::{Button, Div, Form, Input};
use dioxus::prelude::*;
use kanto_client::{
    attention::AttentionConnection, bots::BotConnection, connection::ClientError,
    connectors::ConnectorConnection, schedules::SchedulesConnection,
};
use kanto_contracts::{
    bots::BotChangeTarget,
    connectors::{ConnectorLifecycle, LifecycleAction},
    runs::questions::AnswerQuestion,
    schedules::{PauseSchedule, ScheduleMutation},
};

#[component]
pub(super) fn Needs(rows: Vec<Need>, count: u32, now: i64, quiet: String) -> Element {
    let mut show_all = use_signal(|| false);
    if rows.is_empty() {
        return rsx! {
            section { class: "dash-needs", aria_label: "Needs you",
                Div { class: "dash-empty", role: "status",
                    p { "Nothing needs you." }
                    if !quiet.is_empty() { p { "{quiet}" } }
                }
            }
        };
    }
    let total = rows.len();
    let folded = !show_all() && needs::folds(total);
    let shown = if folded { &rows[..FOLD] } else { &rows[..] };
    let groups = needs::bands(shown);
    let headers = groups.len() > 1;
    rsx! {
        section { class: "dash-needs", aria_label: "Needs you",
            h2 { class: "dash-label", "Needs you " span { "{count}" } }
            Div { class: "dash-card",
                for (band, rows) in groups {
                    Div { key: "{band.label()}", class: "dash-group",
                        if headers { h3 { class: "dash-band", "{band.label()}" } }
                        for need in rows { Row { key: "{need.id}", need, now } }
                    }
                }
                if needs::folds(total) {
                    Button { r#type: "button", class: "dash-more", aria_expanded: show_all().to_string(),
                        onclick: move |_| { let open = *show_all.peek(); show_all.set(!open); },
                        if show_all() { "Show less" } else { "{total - FOLD} more" }
                        Glyph { name: "chevron" }
                    }
                }
            }
        }
    }
}

/// A call one row's action makes.
pub(crate) enum Call {
    Dismiss(String),
    BotAsk { ask_id: String, allow: bool },
    Answer { question_id: String, answer: String },
    Reconnect(String),
    Pause(String),
    Merge(BotChangeTarget),
    Discard(BotChangeTarget),
}

pub(crate) async fn perform(source: &Source, call: Call) -> Result<(), ClientError> {
    source.revalidate_retained().await?;
    let endpoint = source.retained_endpoint()?;
    match call {
        Call::BotAsk { ask_id, allow } => endpoint.answer_bot_ask(ask_id, allow).await,
        Call::Dismiss(event_id) => endpoint.dismiss_attention(event_id).await,
        Call::Answer {
            question_id,
            answer,
        } => {
            endpoint
                .answer_question(AnswerQuestion {
                    question_id,
                    answers: vec![vec![answer]],
                })
                .await?;
            Ok(())
        }
        Call::Reconnect(id) => {
            let views = endpoint.connectors().await?;
            let view = views
                .into_iter()
                .find(|view| view.definition.id == id)
                .ok_or(ClientError::Conflict)?;
            endpoint
                .connector_lifecycle(ConnectorLifecycle {
                    id,
                    expected_revision: view.definition.revision,
                    action: LifecycleAction::Reconnect,
                })
                .await
        }
        Call::Pause(id) => {
            let schedule = endpoint.load_schedule(id).await?;
            endpoint
                .pause_schedule(PauseSchedule {
                    target: ScheduleMutation {
                        id: schedule.id,
                        expected_revision: schedule.revision,
                    },
                    paused: true,
                })
                .await?;
            Ok(())
        }
        Call::Merge(target) => {
            endpoint.merge_bot_changes(target).await?;
            Ok(())
        }
        Call::Discard(target) => endpoint.discard_bot_changes(target).await,
    }
}

impl Call {
    pub(crate) fn failure(&self) -> &'static str {
        match self {
            Self::Dismiss(_) => "Couldn't dismiss the item. Try again.",
            Self::BotAsk { .. } | Self::Answer { .. } => "Couldn't send the answer. Try again.",
            Self::Reconnect(_) => "Couldn't restore the connection. Try again.",
            Self::Pause(_) => "Couldn't pause the schedule. Try again.",
            Self::Merge(_) => "Couldn't merge the changes. Try again.",
            Self::Discard(_) => "Couldn't discard the changes. Try again.",
        }
    }
}

pub(crate) fn action_feedback(
    mut app: Signal<crate::models::AppState>,
    result: &Result<(), ClientError>,
    message: &'static str,
) {
    if result.is_err() {
        app.write().ui.shortcut_status = Some(message.into());
        crate::features::shortcuts::clear_shortcut_status(app);
    } else if app.peek().ui.shortcut_status.as_deref() == Some(message) {
        app.write().ui.shortcut_status = None;
    }
}

#[component]
fn Row(need: Need, now: i64) -> Element {
    let ctx = use_context::<Ctx>();
    let mut busy = use_signal(|| false);
    let mut popover = ctx.popover;
    // What is typed into Other… on a question.
    let mut draft = use_signal(String::new);
    let mut expanded = use_signal(|| false);
    let mut cut = use_signal(|| true);
    let mut command = use_signal(|| None::<std::rc::Rc<MountedData>>);
    let measure = move || {
        let Some(element) = command.peek().clone() else {
            return;
        };
        spawn(async move {
            if let (Ok(scroll), Ok(rect)) = (
                element.get_scroll_size().await,
                element.get_client_rect().await,
            ) {
                let over = scroll.width > rect.width() + 1.0;
                if *cut.peek() != over {
                    cut.set(over);
                }
            }
        });
    };
    let mut call = move |call: Call| {
        if *busy.peek() {
            return;
        }
        let source = crate::features::run_view::capture(ctx.app);
        let failure = call.failure();
        busy.set(true);
        spawn(async move {
            let result = perform(&source, call).await;
            busy.set(false);
            if !source.authority_current() {
                return;
            }
            action_feedback(ctx.app, &result, failure);
            if result.is_ok() {
                ctx.live.reload();
            }
        });
    };
    let open = move |_: MouseEvent| ctx.open_chat(need.chat_id);
    let settings = move |section: &'static str| {
        move |_: MouseEvent| {
            dioxus::router::navigator().push(crate::routes::AppRoute::SettingsSection {
                section: section.into(),
            });
        }
    };
    let id = need.id.clone();
    let other_open = popover().as_deref() == Some(id.as_str());
    let disabled = busy();
    let reset = ctx.live.resets.offered(ctx.live, &need.id, now);
    let reset_id = need.id.clone();
    let reset_action = rsx! {
        if let Some(pending) = reset {
            Button { r#type: "button", class: "dash-button dash-reset", disabled: disabled || pending,
                onclick: move |_| ctx.live.resets.redeem(ctx.live, &reset_id), "Use reset" }
        }
    };
    let meta = need.meta.clone();
    let actions = match need.act.clone() {
        Act::BotAsk { ask_id } => {
            let deny = ask_id.clone();
            rsx! {
                Button { r#type: "button", class: "dash-button", disabled,
                    onclick: move |_| call(Call::BotAsk { ask_id: deny.clone(), allow: false }), "Deny" }
                if !need.detail.is_empty() && cut() && !expanded() {
                    Button { r#type: "button", class: "dash-button", title: "See the whole command first",
                        onclick: move |_| expanded.set(true), "Allow…" }
                } else {
                    Button { r#type: "button", class: "dash-button", disabled,
                        onclick: move |_| call(Call::BotAsk { ask_id: ask_id.clone(), allow: true }), "Allow" }
                }
            }
        }
        Act::Choice {
            question_id,
            options,
            other,
        } => {
            let who = need.headline.clone();
            let send = {
                let question_id = question_id.clone();
                move || {
                    let answer = draft.peek().trim().to_owned();
                    if answer.is_empty() {
                        return;
                    }
                    popover.set(None);
                    call(Call::Answer {
                        question_id: question_id.clone(),
                        answer,
                    });
                }
            };
            rsx! {
                for option in options {
                    Button { key: "{option}", r#type: "button", class: "dash-button dash-chip", disabled,
                        onclick: { let question_id = question_id.clone(); let option = option.clone(); move |_| call(Call::Answer { question_id: question_id.clone(), answer: option.clone() }) },
                        "{option}" }
                }
                if other {
                    span { class: "dash-anchor",
                        Button { r#type: "button", class: "dash-button dash-chip", disabled, aria_haspopup: "dialog", aria_expanded: other_open.to_string(),
                            onclick: { let id = id.clone(); move |_| { if other_open { popover.set(None); } else { draft.set(String::new()); popover.set(Some(id.clone())); } } },
                            "Other…" }
                        if other_open {
                            Form { class: "dash-popover dash-other",
                                onsubmit: { let mut send = send.clone(); move |event: FormEvent| { event.prevent_default(); send(); } },
                                Input { autofocus: true, aria_label: "Answer {who}", placeholder: "Your answer", value: draft(),
                                    oninput: move |event: FormEvent| draft.set(event.value()) }
                                Button { r#type: "submit", disabled: draft().trim().is_empty(), Glyph { name: "send" } "Send" }
                                Button { r#type: "button", onclick: move |_| { popover.set(None); ctx.open_chat(need.chat_id); }, Glyph { name: "chat" } "Open chat" }
                            }
                        }
                    }
                }
            }
        }
        Act::Answer => rsx! {
            Button { r#type: "button", class: "dash-button", onclick: open, "Answer" }
        },
        Act::Failed { event_id } => rsx! {
            Button { r#type: "button", class: "dash-button", disabled, onclick: move |_| call(Call::Dismiss(event_id.clone())), "Dismiss" }
            Button { r#type: "button", class: "dash-button", onclick: open, "Open" }
        },
        Act::Connector { connection_id } => rsx! {
            Button { r#type: "button", class: "dash-button", disabled, onclick: move |_| call(Call::Reconnect(connection_id.clone())), "Reconnect" }
        },
        Act::Blocked { schedule_id } => rsx! {
            Button { r#type: "button", class: "dash-button", disabled, onclick: move |_| call(Call::Pause(schedule_id.clone())), "Pause" }
            Button { r#type: "button", class: "dash-button", onclick: move |_| ctx.open_scheduled(), "Fix" }
        },
        Act::Result { event_id } => {
            let seen = event_id.clone();
            rsx! {
                Button { r#type: "button", class: "dash-button", disabled, onclick: move |_| call(Call::Dismiss(event_id.clone())), "Dismiss" }
                // A result is seen once it's opened.
                Button { r#type: "button", class: "dash-button",
                    onclick: move |_| { call(Call::Dismiss(seen.clone())); ctx.open_chat(need.chat_id); }, "Open" }
            }
        }
        Act::Changes { target, merge } => {
            let discard = target.clone();
            rsx! {
                Button { r#type: "button", class: "dash-button", disabled, onclick: move |_| call(Call::Discard(discard.clone())), "Discard" }
                if need.chat_id.is_some() { Button { r#type: "button", class: "dash-button", onclick: open, "Review" } }
                if merge {
                    Button { r#type: "button", class: "dash-button", disabled, onclick: move |_| call(Call::Merge(target.clone())), "Merge" }
                }
            }
        }
        Act::Secret => rsx! {
            Button { r#type: "button", class: "dash-button", onclick: settings("secrets"), "Replace" }
        },
        Act::SignIn => rsx! {
            Button { r#type: "button", class: "dash-button", onclick: settings("providers"), "Sign in" }
        },
        Act::Quota => rsx! {
            Button { r#type: "button", class: "dash-button", onclick: settings("quota-usage"), "Usage" }
            {reset_action.clone()}
        },
        Act::Reset { event_id } => rsx! {
            Button { r#type: "button", class: "dash-button", disabled, onclick: move |_| call(Call::Dismiss(event_id.clone())), "Ignore" }
            {reset_action}
        },
    };
    let title = {
        let text = need.headline.clone();
        let chat = need.chat_id.is_some();
        match &need.act {
            Act::BotAsk { .. }
            | Act::Choice { .. }
            | Act::Answer
            | Act::Failed { .. }
            | Act::Result { .. }
            | Act::Changes { .. }
                if chat =>
            {
                rsx! { Button { r#type: "button", class: "dash-link", onclick: open, "{text}" } }
            }
            Act::Connector { .. } if need.bot_id.is_some() => {
                let bot = need.bot_id.clone().unwrap_or_default();
                rsx! {
                    Button { r#type: "button", class: "dash-link",
                        onclick: move |_| crate::features::bots::open_settings(dioxus::router::navigator(), Some(&bot)),
                        "{text}" }
                }
            }
            Act::Blocked { .. } => rsx! {
                Button { r#type: "button", class: "dash-link", onclick: move |_| ctx.open_scheduled(), "{text}" }
            },
            _ => rsx! { span { class: "dash-name", "{text}" } },
        }
    };
    let detail = match need.diff {
        Some((added, removed)) => {
            let share = if added + removed == 0 {
                1.0
            } else {
                f64::from(added) / f64::from(added + removed)
            };
            rsx! {
                span { class: "need-diff", b { "+{added}" } " " s { "−{removed}" } i { style: "--add:{share}" } }
                span { "{need.detail}" }
            }
        }
        None if matches!(need.act, Act::BotAsk { .. }) => rsx! {
            code {
                style: if expanded() { "white-space: pre-wrap; overflow-wrap: anywhere" } else { "" },
                onmounted: move |event: MountedEvent| { command.set(Some(event.data())); measure(); },
                onresize: move |_| measure(),
                "{need.detail}"
            }
        },
        None => rsx! { span { "{need.detail}" } },
    };
    let face = match &need.actor {
        Actor::Bot(id) => {
            rsx! { crate::components::shared::avatar::BotAvatar { id: id.clone(), size: 28, attention: need.attention() } }
        }
        Actor::Group(ids) => {
            rsx! { crate::components::shared::avatar::BotCluster { ids: ids.clone(), size: 28 } }
        }
        Actor::Agent(Some((id, name))) => rsx! {
            crate::components::shared::avatar::AgentFace { name: name.clone(), agent_id: Some(id.clone()), size: 22 }
        },
        Actor::Agent(None) => rsx! {},
        Actor::Error => rsx! { span { class: "dash-actor-icon error", Glyph { name: "error" } } },
        Actor::Key => rsx! { span { class: "dash-actor-icon", Glyph { name: "key" } } },
        Actor::Provider(logo) => {
            rsx! { span { class: "dash-actor-icon", crate::features::provider_settings::ProviderLogo { logo_svg: *logo } } }
        }
    };
    rsx! {
        crate::components::shared::avatar::AvatarHost { class: "need",
            span { class: "dash-actor", aria_hidden: "true", {face} }
            Div { class: "need-line",
                {title}
                if !meta.is_empty() { span { class: "dash-meta", "· {meta}" } }
            }
            if need.shows_age() { time { class: "need-age", {needs::age(need.since, now)} } }
            Div { class: "need-detail",
                if need.error_glyph() { Glyph { name: "error" } }
                {detail}
            }
            Div { class: "need-actions", {actions} }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::attention::needs::Band;
    use crate::models::AppState;

    fn need(id: &str, band: Band, act: Act, detail: &str) -> Need {
        Need {
            id: id.into(),
            band,
            actor: Actor::Agent(None),
            bot_id: None,
            headline: format!("Who {id}"),
            meta: "Kanto".into(),
            detail: detail.into(),
            diff: None,
            since: 0,
            chat_id: Some(4),
            act,
        }
    }

    fn render(rows: Vec<Need>) -> String {
        let mut dom = VirtualDom::new_with_props(
            |rows: Vec<Need>| {
                let app = use_context_provider(|| Signal::new(AppState::default()));
                let live = crate::features::attention::provide(app);
                let notice = use_signal(|| None::<String>);
                let popover = use_signal(|| None::<String>);
                use_context_provider(|| Ctx {
                    app,
                    live,
                    on_load_chat: EventHandler::new(|_| {}),
                    on_close: EventHandler::new(|_| {}),
                    notice,
                    popover,
                });
                rsx! { Needs { rows, count: 3, now: 600, quiet: "2 running".to_string() } }
            },
            rows,
        );
        dom.rebuild_in_place();
        dioxus::ssr::render(&dom)
    }

    #[test]
    fn dashboard_rows_carry_their_band_headers_and_actions() {
        let html = render(vec![
            need(
                "a",
                Band::Waiting,
                Act::BotAsk { ask_id: "q".into() },
                "git push origin main",
            ),
            need(
                "b",
                Band::Waiting,
                Act::Choice {
                    question_id: "q2".into(),
                    options: vec!["2025".into(), "2026".into()],
                    other: true,
                },
                "Which split?",
            ),
            need(
                "c",
                Band::Upkeep,
                Act::SignIn,
                "Needs sign-in. Runs on it fail.",
            ),
        ]);
        assert!(html.contains("Needs you"), "{html}");
        assert!(
            html.contains(">Waiting<") && html.contains(">Upkeep<"),
            "two bands, two headers"
        );
        assert!(html.contains("<code"), "an approval shows its command");
        assert!(html.contains("Allow…"), "unmeasured commands count as cut");
        assert!(html.contains(">2025<") && html.contains("Other…"));
        assert!(html.contains("Sign in"));
        assert!(html.contains("10 min"), "age of a waiting row");
        assert_eq!(
            html.matches("need-age").count(),
            2,
            "upkeep rows carry no age"
        );
        assert!(!html.contains("dash-more"), "three rows never fold");
    }

    #[test]
    fn dashboard_empty_needs_says_so_and_folds_long_lists() {
        let empty = render(Vec::new());
        assert!(empty.contains("Nothing needs you."));
        assert!(empty.contains("2 running"));
        let many: Vec<_> = (0..11)
            .map(|index| {
                need(
                    &format!("r{index}"),
                    Band::Broken,
                    Act::Failed {
                        event_id: format!("e{index}"),
                    },
                    "Failed.",
                )
            })
            .collect();
        let html = render(many);
        assert!(html.contains("3 more"), "{html}");
        assert!(!html.contains("dash-band"), "one band, no header");
        assert_eq!(html.matches("class=\"need\"").count(), FOLD);
    }
}
