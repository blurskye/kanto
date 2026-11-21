use super::{draft::Draft, read_model_settings};
use crate::{
    features::run_view,
    models::AppState,
    primitives::controls::{Button, Div, Input, Textarea},
};
use dioxus::prelude::*;
use kanto_client::{connection::ClientError, model_settings::ModelSettingsConnection};
use kanto_contracts::providers::model_settings::*;

#[component]
pub(crate) fn ModelSettingsForm(
    app: Signal<AppState>,
    view: ModelSettingsView,
    #[props(default = true)] active: bool,
    /// Opened from Settings (no chat): the modal names the model, and only the
    /// model default can be set, so the scope line is left out.
    #[props(default)]
    settings: bool,
    on_done: EventHandler<()>,
) -> Element {
    let initial = view.clone();
    let mut draft = use_signal(move || Draft::new(&initial));
    let source = use_hook(move || run_view::capture(app));
    let mut uncertain = use_signal(|| None::<SaveModelSettings>);
    let is_active = use_callback(move |()| active);
    crate::features::back::use_back_handler(move || {
        if !active {
            return false;
        }
        if !draft().composing {
            on_done.call(());
        }
        true
    });
    let _scope = {
        let s = app.read();
        (
            s.chat.selected_chat,
            s.chat.attachment_epoch,
            s.auth.selection_epoch.clone(),
            s.runtime.selection_epoch.clone(),
            s.projects.selected_id.clone(),
        )
    };
    let model_label = app
        .read()
        .model_catalogs()
        .get(&view.target.provider_id)
        .and_then(|models| models.iter().find(|model| model.id == view.target.model_id))
        .map(|model| model.label.clone())
        .unwrap_or_else(|| "Model".to_owned());
    let stale = !source.current();
    let caps = view.capabilities.clone();
    let fields: Vec<_> = [
        caps.max_output_tokens.map(|max| NumericControl {
            min: 1.into(),
            max: max.into(),
            default_hint: None,
        }),
        caps.temperature.clone(),
        caps.top_p.clone(),
        caps.presence_penalty.clone(),
        caps.frequency_penalty.clone(),
    ]
    .into_iter()
    .enumerate()
    .filter_map(|(index, control)| control.map(|c| (index, c)))
    .collect();
    let unsupported = fields.is_empty()
        && caps.verbosity.is_empty()
        && caps.stop_limit.is_none()
        && !caps.text
        && !caps.json
        && !caps.json_schema;
    let allow_input = active && !stale && !draft().pending && uncertain().is_none();
    let can_edit = allow_input && !draft().composing;
    let inherited = !draft().scope_default && draft().inherit;
    let save_view = view.clone();
    let mut save = move || {
        if !can_edit
            || !source.current()
            || draft.peek().pending
            || draft.peek().composing
            || uncertain.peek().is_some()
        {
            return;
        }
        let settings = match draft().settings(&save_view.capabilities) {
            Ok(settings) => settings,
            Err(error) => {
                draft.write().error = Some(error);
                return;
            }
        };
        let request = SaveModelSettings {
            target: save_view.target.clone(),
            expected_revision: save_view.revision,
            scope: if draft().scope_default {
                SettingsScope::ModelDefault
            } else {
                SettingsScope::Chat
            },
            settings,
        };
        draft.write().pending = true;
        draft.write().error = None;
        let captured = source.clone();
        captured.clone().spawn(async move {
            let result = match captured.endpoint() {
                Ok(endpoint) => endpoint.save_model_settings(request.clone()).await,
                Err(error) => Err(error),
            };
            if !captured.current() {
                return;
            }
            let Ok(mut state) = draft.try_write() else {
                return;
            };
            state.pending = false;
            match result {
                Ok(_) => {
                    drop(state);
                    on_done.call(());
                }
                Err(error) => {
                    let original = save_failure(&mut state, request, &error);
                    drop(state);
                    uncertain.set(original.clone());
                    let Some(original) = original else {
                        return;
                    };
                    let current = || {
                        uncertain
                            .try_peek()
                            .is_ok_and(|pending| pending.as_ref() == Some(&original))
                            && is_active.call(())
                    };
                    if let Some(saved) =
                        read_model_settings(&captured, &original.target, current).await
                    {
                        if saved.target == original.target
                            && saved.revision > original.expected_revision
                            && match original.scope {
                                SettingsScope::ModelDefault => {
                                    original.settings.as_ref() == Some(&saved.model_default)
                                }
                                SettingsScope::Chat => original.settings == saved.chat_override,
                            }
                        {
                            on_done.call(());
                        }
                    }
                }
            }
        });
    };
    let default_value = view.model_default.clone();
    let chat_value = view.effective.clone();
    let inherited_value = view.model_default.clone();
    let originally_inherited = view.chat_override.is_none();
    rsx! {
        style { {include_str!("../model_settings.css")} }
        Div { class: "advanced-model-settings min-w-0 text-[13px] leading-[1.5] [&_button]:min-h-[32px] [&_button]:cursor-pointer [&_button]:rounded-[7px] [&_button]:border-0 [&_button]:bg-transparent [&_button]:px-[9px] [&_button]:py-[5px] [&_button]:text-kanto-secondary [&_button:hover:not(:disabled)]:bg-kanto-hover [&_button:hover:not(:disabled)]:text-kanto-primary [&_button:disabled]:cursor-default [&_button:disabled]:opacity-60 max-[760px]:[&_button]:min-h-[44px] [&_.model-settings-save]:bg-kanto-primary [&_.model-settings-save]:text-kanto-input",
            oncompositionstart: move |_| draft.write().composing = true,
            oncompositionend: move |_| draft.write().composing = false,
            onkeydown: move |event: KeyboardEvent| {
                if matches!(event.key(), Key::Enter | Key::Escape) && (event.is_composing() || draft().composing) {
                    event.prevent_default(); event.stop_propagation();
                }
            },
            if !settings {
            p { class: "model-settings-identity m-0 mb-[12px] text-[12px] text-kanto-secondary [overflow-wrap:anywhere]", "{model_label}" }
            Div { class: "model-setting-line flex min-h-[40px] flex-wrap items-center justify-between gap-x-[12px] gap-y-[6px] py-[6px] max-[760px]:min-h-[44px]",
                span { "Apply to" }
                Div { class: "model-segments flex flex-wrap gap-[2px] rounded-[9px] border border-kanto-border bg-kanto-input p-[3px] [&_button[aria-pressed=true]]:bg-kanto-selected [&_button[aria-pressed=true]]:text-kanto-primary", role: "group", aria_label: "Settings scope",
                    Button { r#type: "button", disabled: !can_edit || view.target.chat_id.is_none(), aria_pressed: !draft().scope_default,
                        onclick: move |_| {
                            let mut d = draft.write();
                            if d.scope_default { d.scope_default = false; d.inherit = originally_inherited; d.load(&chat_value); }
                        }, "This chat" }
                    Button { r#type: "button", disabled: !can_edit, aria_pressed: draft().scope_default,
                        onclick: move |_| {
                            let mut d = draft.write();
                            if !d.scope_default { d.scope_default = true; d.load(&default_value); }
                        }, "Model default" }
                }
            }
            if view.target.chat_id.is_none() {
                p { class: "model-settings-note text-[12px] text-kanto-muted", "Send a message first to customize this chat." }
            } else if !draft().scope_default {
                label { class: "model-setting-line flex min-h-[40px] flex-wrap items-center justify-between gap-x-[12px] gap-y-[6px] py-[6px] max-[760px]:min-h-[44px]", span { "Use saved model default" }
                    Input { class: "h-[22px] w-[32px] accent-kanto-primary", r#type: "checkbox", role: "switch", checked: draft().inherit, disabled: !can_edit,
                        onchange: move |event: FormEvent| {
                            let mut d = draft.write(); d.inherit = event.checked();
                            if d.inherit { d.load(&inherited_value); }
                        }
                    }
                }
            } else {
                p { class: "model-settings-note text-[12px] text-kanto-muted", "For chats using this model's defaults." }
            }
            }
            if unsupported { p { class: "model-settings-note text-[12px] text-kanto-muted", "This model has no advanced settings." } }
            if inherited {
                p { class: "model-settings-note text-[12px] text-kanto-muted", "Turn off the saved default to change settings for this chat." }
            } else { fieldset { class: "mx-0 my-[4px] min-w-0 border-0 p-0 disabled:opacity-60", disabled: inherited || !allow_input,
                legend { class: "sr-only", "Supported model controls" }
                Div { class: "model-numeric-grid grid grid-cols-[repeat(auto-fit,minmax(min(100%,210px),1fr))] gap-x-[16px] gap-y-[8px]",
                    for (index, control) in fields {
                        NumericField { key: "{index}", draft, index, control }
                    }
                }
                if !caps.verbosity.is_empty() {
                    Div { class: "model-setting-line flex min-h-[40px] flex-wrap items-center justify-between gap-x-[12px] gap-y-[6px] py-[6px] max-[760px]:min-h-[44px]", span { "Verbosity" }
                        Div { class: "model-segments flex flex-wrap gap-[2px] rounded-[9px] border border-kanto-border bg-kanto-input p-[3px] [&_button[aria-pressed=true]]:bg-kanto-selected [&_button[aria-pressed=true]]:text-kanto-primary", role: "group", aria_label: "Verbosity",
                            Button { r#type: "button", disabled: draft().composing, aria_pressed: draft().verbosity.is_none(), onclick: move |_| draft.write().verbosity = None, "Default" }
                            for choice in caps.verbosity {
                                Button { key: "{choice:?}", r#type: "button", disabled: draft().composing, aria_pressed: draft().verbosity == Some(choice),
                                    onclick: move |_| draft.write().verbosity = Some(choice),
                                    {match choice { Verbosity::Low => "Concise", Verbosity::Medium => "Balanced", Verbosity::High => "Detailed" }}
                                }
                            }
                        }
                    }
                }
                if caps.text || caps.json || caps.json_schema {
                    Div { class: "model-setting-line flex min-h-[40px] flex-wrap items-center justify-between gap-x-[12px] gap-y-[6px] py-[6px] max-[760px]:min-h-[44px]", span { "Output format" }
                        Div { class: "model-segments flex flex-wrap gap-[2px] rounded-[9px] border border-kanto-border bg-kanto-input p-[3px] [&_button[aria-pressed=true]]:bg-kanto-selected [&_button[aria-pressed=true]]:text-kanto-primary", role: "group", aria_label: "Output format",
                            Button { r#type: "button", disabled: draft().composing, aria_pressed: draft().format == 0, onclick: move |_| draft.write().format = 0, "Default" }
                            if caps.text { Button { r#type: "button", disabled: draft().composing, aria_pressed: draft().format == 1, onclick: move |_| draft.write().format = 1, "Text" } }
                            if caps.json { Button { r#type: "button", disabled: draft().composing, aria_pressed: draft().format == 2, onclick: move |_| draft.write().format = 2, "JSON" } }
                            if caps.json_schema { Button { r#type: "button", disabled: draft().composing, aria_pressed: draft().format == 3, onclick: move |_| draft.write().format = 3, "Schema" } }
                        }
                    }
                    if draft().format == 3 {
                        label { class: "model-setting-field my-[8px] flex flex-col gap-[6px] text-[12px]", "Schema name"
                            Input { class: "box-border rounded-[7px] border border-kanto-border bg-kanto-input px-[8px] py-[6px] text-kanto-primary placeholder:text-kanto-muted placeholder:opacity-100 max-[760px]:min-h-[44px] max-[760px]:text-[16px]", r#type: "text", maxlength: "64", value: draft().schema_name, oninput: move |e: FormEvent| draft.write().schema_name = e.value() }
                        }
                        label { class: "model-setting-field my-[8px] flex flex-col gap-[6px] text-[12px]", "JSON schema"
                            Textarea { class: "box-border w-full min-w-0 resize-y rounded-[7px] border border-kanto-border bg-kanto-input px-[8px] py-[6px] [font-family:ui-monospace,monospace] text-kanto-primary placeholder:text-kanto-muted placeholder:opacity-100 max-[760px]:min-h-[44px] max-[760px]:text-[16px]", rows: "4", maxlength: "16384", spellcheck: "false", value: draft().schema, oninput: move |e: FormEvent| draft.write().schema = e.value() }
                        }
                    }
                }
                if let Some(limit) = caps.stop_limit {
                    label { class: "model-setting-field my-[8px] flex flex-col gap-[6px] text-[12px]",
                        Div { class: "model-numeric-heading flex items-center justify-between gap-[6px] [&_button]:text-[11px]", span { "Stop sequences · JSON array, up to {limit}" }
                            Button { r#type: "button", disabled: draft().composing || draft().stops.is_empty(), onclick: move |_| draft.write().stops.clear(), "Reset" }
                        }
                        Textarea { class: "box-border w-full min-w-0 resize-y rounded-[7px] border border-kanto-border bg-kanto-input px-[8px] py-[6px] [font-family:ui-monospace,monospace] text-kanto-primary placeholder:text-kanto-muted placeholder:opacity-100 max-[760px]:min-h-[44px] max-[760px]:text-[16px]", rows: "2", maxlength: "8192", spellcheck: "false", value: draft().stops, oninput: move |e: FormEvent| draft.write().stops = e.value() }
                    }
                }
            }
            }
            details { class: "model-settings-help mt-[12px] text-[12px] text-kanto-muted", summary { class: "cursor-pointer", "About these settings" }
                p { "Only settings this model supports are shown. Changes apply to new runs." }
                p { "Set Temperature or Top P, not both." }
            }
            if !stale {
                if let Some(error) = draft().error { p { class: "model-settings-error text-kanto-danger", style: "margin-top: 10px", role: "alert", "{error}" } }
            }
            Div { class: "model-settings-actions mt-[12px] flex flex-wrap items-center justify-between gap-[8px] border-t border-kanto-border pt-[10px]",
                Button { r#type: "button", disabled: !can_edit, onclick: move |_| {
                    let mut d = draft.write(); d.inherit = false; d.load(&ModelSettings::default());
                }, "Reset all" }
                Div { class: "ml-auto flex gap-[8px]",
                    Button { r#type: "button", autofocus: true, disabled: draft().pending || draft().composing, onclick: move |_| on_done.call(()), "Cancel" }
                    Button { r#type: "button", class: "model-settings-save", disabled: !can_edit, onclick: move |_| save(),
                        if draft().pending { "Saving…" } else { "Save" }
                    }
                }
            }
        }
    }
}

fn save_failure(
    draft: &mut Draft,
    request: SaveModelSettings,
    error: &ClientError,
) -> Option<SaveModelSettings> {
    if error.definitely_rejected() || matches!(error, ClientError::Conflict) {
        draft.error = Some("Couldn't save the model settings. Try again.".into());
        None
    } else {
        draft.error = Some("Couldn't confirm the save.".into());
        Some(request)
    }
}

#[component]
fn NumericField(mut draft: Signal<Draft>, index: usize, control: NumericControl) -> Element {
    let label = [
        "Output limit",
        "Temperature",
        "Top P",
        "Presence penalty",
        "Frequency penalty",
    ][index];
    let typed = draft().numbers[index].clone();
    let min = control.min.as_f64().unwrap_or(0.0);
    let max = control.max.as_f64().unwrap_or(min);
    // Unset thumb position is a preview only, not an authoritative default.
    let preview = typed
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .or_else(|| control.default_hint.as_ref().and_then(|n| n.as_f64()))
        .unwrap_or(min)
        .clamp(min, max);
    let hint = control
        .default_hint
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            if index == 0 {
                "Default".to_owned()
            } else {
                String::new()
            }
        });
    let value_text = if typed.is_empty() && control.default_hint.is_none() {
        "Unset; provider default not reported".to_owned()
    } else if typed.is_empty() {
        format!("{hint} (default hint)")
    } else {
        typed.clone()
    };
    rsx! {
        Div { class: if index == 0 { "model-numeric-field model-numeric-full col-span-full min-w-0 border-b border-kanto-border pb-[8px] pt-[4px]" } else { "model-numeric-field min-w-0 border-b border-kanto-border pb-[8px] pt-[4px]" },
            Div { class: "model-numeric-heading flex items-center justify-between gap-[6px] [&_button]:text-[11px]",
                label { r#for: "model-setting-number-{index}", "{label}" }
                if !typed.is_empty() {
                    Button { r#type: "button", disabled: draft().composing, onclick: move |_| draft.write().numbers[index].clear(), "Reset" }
                }
            }
            Div { class: "model-numeric-controls flex min-w-0 items-center gap-[12px]",
                if max > min { Input { class: "m-0 h-[32px] w-0 min-w-0 flex-1 accent-kanto-secondary max-[760px]:min-h-[44px]", r#type: "range", min: "{control.min}", max: "{control.max}", step: if index == 0 { "1" } else { "0.01" }, value: "{preview}",
                    aria_label: "{label} slider", aria_valuetext: value_text,
                    oninput: move |e: FormEvent| draft.write().numbers[index] = e.value()
                } }
                Input { class: "box-border min-h-[32px] w-[88px] min-w-0 flex-[0_0_88px] rounded-[7px] border border-kanto-border bg-kanto-input px-[8px] py-[6px] text-right text-kanto-primary tabular-nums placeholder:text-kanto-muted placeholder:opacity-100 max-[760px]:min-h-[44px] max-[760px]:text-[16px]", id: "model-setting-number-{index}", r#type: "number", min: "{control.min}", max: "{control.max}", step: if index == 0 { "1" } else { "any" },
                    value: typed, placeholder: hint, aria_label: label,
                    oninput: move |e: FormEvent| draft.write().numbers[index] = e.value()
                }
            }
        }
    }
}

#[cfg(test)]
mod style_tests {
    use super::*;

    #[test]
    fn save_failure_keeps_edits_and_only_uncertain_saves_keep_the_request() {
        let request = SaveModelSettings {
            target: ModelSettingsTarget {
                provider_id: "provider".into(),
                account_id: "account".into(),
                model_id: "model".into(),
                chat_id: None,
                catalog_revision: 2,
            },
            expected_revision: 3,
            scope: SettingsScope::ModelDefault,
            settings: Some(ModelSettings::default()),
        };
        let mut draft = Draft::default();
        draft.schema = "my draft".into();
        let refused = ClientError::Refused {
            status: 400,
            message: "private details".into(),
        };
        assert!(save_failure(&mut draft, request.clone(), &refused).is_none());
        assert_eq!(
            draft.error.as_deref(),
            Some("Couldn't save the model settings. Try again.")
        );
        assert_eq!(
            save_failure(&mut draft, request.clone(), &ClientError::Offline),
            Some(request)
        );
        assert_eq!(draft.schema, "my draft");
    }

    #[test]
    fn shared_form_layout_uses_scanned_utilities_without_runtime_apply() {
        let form = include_str!("form.rs")
            .split_once("#[cfg(test)]")
            .unwrap()
            .0;
        let css = include_str!("../model_settings.css");
        assert!(
            !css.contains("@apply"),
            "include_str CSS is not a Tailwind input"
        );
        for selector in [
            ".model-numeric-grid",
            ".model-numeric-controls",
            ".model-setting-line",
            ".model-settings-actions",
        ] {
            assert!(
                !css.contains(selector),
                "converted layout must not also live in CSS: {selector}"
            );
        }
        // Both presentations use this form, not a desktop-only surface ancestor.
        assert!(form.contains("grid-cols-[repeat(auto-fit,minmax(min(100%,210px),1fr))]"));
        assert!(form.contains("col-span-full"));
        assert!(form.contains("max-[760px]:min-h-[44px]"));
        assert!(form.contains("[&_button:disabled]:opacity-60"));
        assert!(css
            .contains(".advanced-model-settings :is(input,textarea,button,summary):focus-visible"));
        assert!(css.contains("@media(forced-colors:active)"));
    }
}
