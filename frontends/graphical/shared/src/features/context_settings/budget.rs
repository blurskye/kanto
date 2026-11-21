//! Exact ordinary-chat limit choices inside the retained configuration draft.
use super::state::Draft;
use crate::primitives::controls::{Div, Input};
use dioxus::prelude::*;
use kanto_contracts::configuration::OrdinaryChatBudget;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct BudgetDraft {
    pub selected: bool,
    pub model_attempts: String,
    pub tool_calls: String,
    pub elapsed_seconds: String,
}
impl BudgetDraft {
    pub fn new(saved: Option<OrdinaryChatBudget>) -> Self {
        Self {
            selected: saved.is_some(),
            model_attempts: saved
                .map(|v| v.model_attempts.to_string())
                .unwrap_or_default(),
            tool_calls: saved.map(|v| v.tool_calls.to_string()).unwrap_or_default(),
            elapsed_seconds: saved
                .map(|v| v.elapsed_seconds.to_string())
                .unwrap_or_default(),
        }
    }
    pub fn same_choices(&self, other: &Self) -> bool {
        self.selected == other.selected && (!self.selected || self == other)
    }
    pub fn policy(&self) -> Result<Option<OrdinaryChatBudget>, ()> {
        if !self.selected {
            return Ok(None);
        }
        let value = OrdinaryChatBudget {
            model_attempts: integer(&self.model_attempts).ok_or(())?,
            tool_calls: integer(&self.tool_calls).ok_or(())?,
            elapsed_seconds: integer(&self.elapsed_seconds).ok_or(())?,
        };
        value.valid().then_some(Some(value)).ok_or(())
    }
}
fn integer(raw: &str) -> Option<u32> {
    // No sign, whitespace, decimal/exponent, Unicode digit conversion or clamp.
    if raw.is_empty() || !raw.bytes().all(|v| v.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok()
}

#[component]
pub(super) fn SavedChatBudget(saved: Option<OrdinaryChatBudget>) -> Element {
    rsx! {
        Div { role: "group", aria_label: "Saved ordinary chat budget",
            h4 { "Saved ordinary chat budget" }
            if let Some(limits) = saved {
                p { "Model attempts: {limits.model_attempts} · Tool calls, including hooks: {limits.tool_calls} · Elapsed time: {limits.elapsed_seconds} seconds" }
                if limits.tool_calls == 0 { p { "0 tool calls means none are allowed." } }
                if !limits.valid() { p { role: "status", "Saved limits are invalid, so new runs can't start. Save new limits." } }
            } else {
                p { "No limits saved. New chats run without limits." }
            }
        }
    }
}

#[component]
pub(super) fn ChatBudgetFields(mut draft: Signal<Option<Draft>>, allowed: bool) -> Element {
    let Some(value) = draft() else {
        return rsx! {};
    };
    let budget = value.chat_budget;
    let invalid = budget.selected && !value.composing && budget.policy().is_err();
    rsx! {
        Div { class: "grid gap-2", role: "group", aria_label: "Ordinary chat budget",
            h3 { "Ordinary chat budget" }
            p { class: "settings-release-help", "Limits apply to each new run and are shared with its workers and hooks." }
            label { class: "settings-release-switch-row",
                span { "Save limits for new ordinary chats" }
                Input { r#type: "checkbox", checked: budget.selected, disabled: !allowed || value.composing,
                    onchange: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d {
                        if !d.composing { d.chat_budget.selected = e.checked(); d.edited(); }
                    })
                }
            }
            p { class: "settings-release-help", "With no limits saved, chats run without limits. Uncheck to remove saved limits." }
            // Keep the same input owners mounted when the presence choice changes.
            // Text inputs avoid HTML number-value sanitization of partial drafts.
            label { "Model attempts (count)",
                Input { class: "kanto-field", r#type: "text", inputmode: "numeric", value: budget.model_attempts,
                    disabled: !budget.selected || !allowed, aria_invalid: invalid,
                    oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { d.chat_budget.model_attempts = e.value(); d.edited(); })
                }
            }
            label { "Tool calls, including hooks (0 = none)",
                Input { class: "kanto-field", r#type: "text", inputmode: "numeric", value: budget.tool_calls,
                    disabled: !budget.selected || !allowed, aria_invalid: invalid,
                    oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { d.chat_budget.tool_calls = e.value(); d.edited(); })
                }
            }
            label { "Elapsed time (seconds)",
                Input { class: "kanto-field", r#type: "text", inputmode: "numeric", value: budget.elapsed_seconds,
                    disabled: !budget.selected || !allowed, aria_invalid: invalid,
                    oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { d.chat_budget.elapsed_seconds = e.value(); d.edited(); })
                }
            }
            p { class: "settings-release-help", "Use whole numbers. Model attempts and seconds must be at least 1." }
            if invalid { p { role: "status", "Enter valid limits in all three fields before saving. Your entries were kept as typed." } }
            if !budget.selected { p { class: "settings-release-help", "No limits selected. Press Save context to apply." } }
        }
    }
}
