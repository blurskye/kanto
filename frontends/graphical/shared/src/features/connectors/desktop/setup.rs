//! Add connection: a three-step dialog over the bot's page.
use super::*;

/// Add connection: tokens, then who answers and how, then people.
#[component]
pub(super) fn ConnectionSetup(app: Signal<AppState>, connections: Connections) -> Element {
    let Some(step) = (connections.step)() else {
        return rsx! {};
    };
    let mut panel = connections.panel;
    let mut step_signal = connections.step;
    let (mut token, mut app_token, mut person) =
        (connections.token, connections.app_token, connections.person);
    let state = panel.read();
    let Some(editor) = state.editor.clone() else {
        return rsx! {};
    };
    let bots = state.bots.clone();
    let pending = state.pending;
    let error = state.error.clone();
    drop(state);
    let service = editor.draft.service;
    let slack = service == ConnectorService::Slack;
    let missing_token = token().trim().is_empty() || (slack && app_token().trim().is_empty());
    let (steps, link, placeholder) = match service {
        ConnectorService::Telegram => (
            [
                "Open BotFather",
                "Send /newbot and pick a name",
                "Copy the token it gives you",
            ],
            "https://t.me/BotFather",
            "123456789:AA…",
        ),
        ConnectorService::Discord => (
            [
                "Create an application",
                "Under Bot, reset and copy the token",
                "Invite the bot to your server",
            ],
            "https://discord.com/developers/applications",
            "MTA…",
        ),
        ConnectorService::Slack => (
            [
                "Create an app",
                "Turn on Socket Mode and copy the app token",
                "Install it and copy the bot token",
            ],
            "https://api.slack.com/apps",
            "xoxb-…",
        ),
    };
    let bot_options = bots
        .iter()
        .map(|bot| DropdownOption {
            value: bot.id.clone(),
            label: bot.name.clone(),
        })
        .collect::<Vec<_>>();
    let mention = editor.draft.access.response_mode == ResponseMode::MentionOrDirect;
    let all_messages = service != ConnectorService::Discord;
    let people = senders(&editor.senders);
    let footer = rsx! {
        if step > 1 { Button { r#type: "button", class: "sk-btn ghost", disabled: pending, onclick: move |_| step_signal.set(Some(step - 1)), "Back" } }
        span { class: "grow" }
        if step == 1 {
            Button { r#type: "button", class: "sk-btn primary", disabled: missing_token, onclick: move |_| step_signal.set(Some(2)), "Next" }
        } else if step == 2 {
            Button { r#type: "button", class: "sk-btn primary", disabled: editor.draft.bot_id.is_empty(), onclick: move |_| step_signal.set(Some(3)), "Next" }
        } else {
            Button { r#type: "button", class: "sk-btn primary", disabled: pending,
                onclick: move |_| controller::save(app, panel, token, app_token), if pending { "Adding…" } else { "Add" } }
        }
    };
    rsx! {
        crate::features::dialogs::SettingsDialog { title: format!("Connect {}", service.label()), subtitle: format!("Step {step} of 3"),
            desktop: true, blocked: pending, footer, on_close: move |_| connections.close(),
            div { class: "sk-form",
                oncompositionstart: move |_| panel.write().activity.composition(true),
                oncompositionend: move |_| panel.write().activity.composition(false),
                if step == 1 {
                    ol { class: "sk-steps",
                        for (index, text) in steps.into_iter().enumerate() {
                            li { key: "{index}",
                                span { class: "sk-step-n", "{index + 1}" }
                                div { class: "sk-step-body",
                                    if index == 0 {
                                        Anchor { class: "cs-link", href: link, target: "_blank", rel: "noopener noreferrer", "{text}" SkIcon { name: "external", size: 12 } }
                                    } else {
                                        span { class: "sk-step-text", "{text}" }
                                    }
                                }
                            }
                        }
                    }
                    if slack {
                        label { class: "sk-field", span { "App token" }
                            Input { class: "sk-input mono", r#type: "password", autocomplete: "new-password", placeholder: "xapp-…", value: app_token(),
                                oninput: move |event: FormEvent| { app_token.set(event.value()); panel.write().activity.edited(); } }
                        }
                    }
                    label { class: "sk-field", span { "Bot token" }
                        Input { class: "sk-input mono", r#type: "password", autocomplete: "new-password", placeholder: placeholder, value: token(),
                            oninput: move |event: FormEvent| { token.set(event.value()); panel.write().activity.edited(); } }
                    }
                } else if step == 2 {
                    div { class: "sk-field", span { "Which bot answers" }
                        Dropdown { aria_label: "Kanto bot", value: editor.draft.bot_id.clone(), options: bot_options,
                            on_change: move |id: String| {
                                let names = panel.peek().bots.iter().map(|bot| (bot.id.clone(), bot.name.clone())).collect::<Vec<_>>();
                                panel.write().edit(|editor| {
                                    let name = |id: &str| names.iter().find(|(bot, _)| bot == id).map(|(_, name)| name.clone());
                                    // The default name follows the bot; a name you typed stays.
                                    if name(&editor.draft.bot_id).is_some_and(|old| editor.draft.label == format!("{old} on {}", editor.draft.service.label())) {
                                        if let Some(new) = name(&id) { editor.draft.label = format!("{new} on {}", editor.draft.service.label()); }
                                    }
                                    editor.draft.bot_id = id;
                                });
                            } }
                    }
                    div { class: "sk-field", span { "Reply to" }
                        div { class: "sk-choices",
                            Button { r#type: "button", class: if mention { "sk-choice on" } else { "sk-choice" }, aria_pressed: mention.to_string(),
                                onclick: move |_| panel.write().edit(|editor| editor.draft.access.response_mode = ResponseMode::MentionOrDirect),
                                strong { "Mentions and DMs" } small { "Quiet in groups" } }
                            Button { r#type: "button", class: if mention { "sk-choice" } else { "sk-choice on" }, aria_pressed: (!mention).to_string(), disabled: !all_messages,
                                onclick: move |_| panel.write().edit(|editor| editor.draft.access.response_mode = ResponseMode::AllPermitted),
                                strong { "Every message" } small { if all_messages { "From allowed people" } else { "Not on {service.label()}" } } }
                        }
                    }
                } else {
                    div { class: "sk-field", span { "Who can message this bot" }
                        if people.is_empty() {
                            div { class: "sk-empty", "No people" }
                        } else {
                            SkCard {
                                for sender in people {
                                    SkRow { key: "{sender}", title: sender.clone(), icon: "users",
                                        end: rsx! { Button { r#type: "button", class: "sk-modal-close", aria_label: "Remove {sender}",
                                            onclick: { let sender = sender.clone(); move |_| panel.write().edit(|editor| editor.senders = senders(&editor.senders).into_iter().filter(|row| row != &sender).collect::<Vec<_>>().join("\n")) },
                                            SkIcon { name: "x" } } } }
                                }
                            }
                        }
                    }
                    Form { class: "sk-toolbar",
                        onsubmit: move |event: FormEvent| { event.prevent_default(); add_person(connections); },
                        Input { class: "sk-input mono", aria_label: "User ID", placeholder: "User ID", value: person(),
                            oninput: move |event: FormEvent| person.set(event.value()) }
                        Button { r#type: "submit", class: "sk-btn", disabled: person().trim().is_empty(), "Add" }
                    }
                }
                if let Some(error) = error { p { class: "sk-alert", role: "alert", "{error}" } }
            }
        }
    }
}
