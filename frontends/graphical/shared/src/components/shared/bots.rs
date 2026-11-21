//! The phone's bot editor. Wide layouts edit bots in Settings › Bots.
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::{bots, settings_controls::SettingsModal};
use crate::models::AppState;
use crate::primitives::controls::{Button, Div, Fieldset, Input, Section, Textarea};
use dioxus::prelude::*;

const CHOICE: &str = "flex w-full items-start gap-3 rounded-xl border border-kanto-border bg-kanto-panel px-3 py-2.5 text-left";

#[component]
pub(crate) fn BotPage(mut app: Signal<AppState>, on_close: EventHandler<()>) -> Element {
    let connection = try_consume_context::<crate::features::session::Connection>();
    let reload_connection = connection.clone();
    let snapshot = app.read();
    let editing = snapshot.bots.editing.is_some();
    let saving = snapshot.bots.saving;
    let reloading = snapshot.bots.reloading;
    let busy = saving || reloading;
    let conflict = snapshot.bots.save_conflict;
    let error = snapshot.bots.save_error.clone();
    let draft = snapshot.bots.draft.clone();
    let validation = bots::setup::validation(&snapshot);
    let invalid = validation.is_some();
    let agents = snapshot
        .configuration
        .iter()
        .flat_map(|configuration| &configuration.agents)
        .filter(|agent| agent.is_main_agent)
        .map(|agent| DropdownOption {
            value: agent.id.clone(),
            label: agent.name.clone(),
        })
        .collect();
    let title = snapshot
        .bots
        .editing
        .as_deref()
        .and_then(|id| snapshot.bots.by_id(id))
        .map_or_else(|| "New bot".to_owned(), |bot| bot.name.clone());
    rsx! {
        style { dangerous_inner_html: include_str!("../../../assets/settings-kit.css") }
        style { dangerous_inner_html: include_str!("bot-sheet.css") }
        Div { class: "settings-release kanto-bot-sheet",
            SettingsModal { title, open: true, compact: true, on_close,
                footer: rsx! {
                    Button { class: "bot-sheet-button", r#type: "button", disabled: busy, onclick: move |_| on_close.call(()), "Cancel" }
                    Button { class: "bot-sheet-button primary", r#type: "button", disabled: busy || invalid || conflict,
                        onclick: move |_| bots::save(app, connection.as_ref()),
                        if saving { "Saving…" } else if editing { "Save" } else { "Create bot" }
                    }
                },
                crate::components::shared::avatar::AvatarHost { class: "bot-sheet-form",
                    Fieldset { class: "bot-sheet-fields", aria_label: "Bot details", disabled: busy,
                        crate::features::avatars::AvatarEditor { key: "{snapshot.bots.draft_epoch}", app, value: draft.icon.clone(), disabled: busy,
                            on_change: move |value| if !app.peek().bots.saving && !app.peek().bots.reloading { app.write().bots.draft.icon = value; }
                        }
                        label { class: "bot-sheet-field", r#for: "bot-name", span { "Name" }
                            Input { id: "bot-name", class: "bot-sheet-input", value: "{draft.name}", placeholder: "Researcher",
                                oninput: move |event: FormEvent| if !app.peek().bots.saving && !app.peek().bots.reloading { app.write().bots.draft.name = event.value(); },
                            }
                        }
                        Div { class: "bot-sheet-field", span { "Agent" }
                            Dropdown { aria_label: "Bot agent", value: draft.agent_id.clone(), options: agents, placeholder: "Choose an agent".to_owned(),
                                on_change: move |id: String| app.with_mut(|state| bots::setup::select_agent(state, &id)),
                            }
                        }
                        bots::setup::BotModelSettings { app }
                        label { class: "bot-sheet-field", r#for: "bot-instructions", span { "Instructions" }
                            Textarea { id: "bot-instructions", class: "bot-sheet-input", rows: "6", value: "{draft.instructions}",
                                placeholder: "What this bot does and how it works.",
                                oninput: move |event: FormEvent| if !app.peek().bots.saving && !app.peek().bots.reloading { app.write().bots.draft.instructions = event.value(); },
                            }
                        }
                        if let Some(error) = error {
                            Div { class: "text-xs text-kanto-danger", role: "alert", "{error}"
                                if conflict {
                                    Button { class: "mt-2 min-h-11 underline", disabled: busy,
                                        onclick: move |_| bots::reload(app, reload_connection.as_ref()),
                                        "Reload saved bot (discard these edits)"
                                    }
                                }
                            }
                        } else if !draft.name.trim().is_empty() {
                            if let Some(message) = validation { p { class: "text-xs text-kanto-muted", role: "status", "{message}" } }
                        }
                        Section { class: "pt-4", aria_label: "Run commands",
                            h2 { class: "m-0 text-sm font-medium", "Run commands" }
                            for (ask, label) in [(false, "Allowed"), (true, "Ask first")] {
                                Button {
                                    class: CHOICE,
                                    aria_pressed: draft.ask_first.contains(&kanto_contracts::bots::BotScope::Commands) == ask,
                                    onclick: move |_| app.write().bots.draft.set_command_ask(ask),
                                    "{label}"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
