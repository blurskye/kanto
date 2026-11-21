//! Inline questions use the same captured chat connection as run controls. One card
//! answers `ask_user` questions and the choices and forms from the `show` tool.
use crate::{
    features::run_view,
    models::AppState,
    primitives::controls::{Button, Input},
};
use dioxus::prelude::*;
use kanto_contracts::runs::questions::{
    AnswerQuestion, PendingQuestion, QuestionKind, QuestionStatus,
};
use kanto_frontend_shared::conversations::questions::AnswerDraft;

#[component]
pub(super) fn RequestRow(question: PendingQuestion) -> Element {
    let pending = question.status == QuestionStatus::Pending;
    let lead = match question.status {
        QuestionStatus::Pending => "Waiting for your answer",
        QuestionStatus::Answered => "Answered",
        QuestionStatus::Dismissed => "Dismissed",
        QuestionStatus::Cancelled => "Not answered, the run stopped",
    };
    let detail = if let Some(answers) = &question.answers {
        answers
            .iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(" · ")
    } else {
        question
            .questions
            .first()
            .map(|item| item.question.clone())
            .unwrap_or_default()
    };
    rsx! {
        div { class: "request-row", role: "status", "data-state": if pending { "waiting" } else if question.status == QuestionStatus::Answered { "answered" } else { "closed" },
            span { class: "request-row-icon", aria_hidden: "true",
                svg { view_box: "0 0 24 24", width: "13", height: "13", fill: "none", stroke: "currentColor", stroke_width: "2", stroke_linecap: "round", stroke_linejoin: "round",
                    if pending { path { d: "M20 11a8 8 0 1 0-8 9" } }
                    else if question.status == QuestionStatus::Answered { path { d: "m5 12 4 4L19 6" } }
                    else { path { d: "m7 7 10 10M17 7 7 17" } }
                }
            }
            span { class: "request-row-lead", "{lead}" }
            span { class: "request-row-detail", "{detail}" }
        }
    }
}

#[component]
pub(crate) fn QuestionCard(
    question: PendingQuestion,
    #[props(default)] title: Option<String>,
) -> Element {
    let app = use_context::<Signal<AppState>>();
    let mut draft = use_signal(|| AnswerDraft::new(&question.questions));
    let mut answered = use_signal(|| None::<PendingQuestion>);
    let mut submitting = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let question = answered().unwrap_or(question);
    let pending = question.status == QuestionStatus::Pending;
    let disabled = !pending || submitting();
    let source = run_view::capture(app);
    let submit_question = question.clone();
    rsx! {
        article { class: "tool-message min-w-0 space-y-3 rounded-lg border border-kanto-border p-3", aria_label: "Question from assistant",
            if let Some(title) = title {
                p { class: "text-sm font-medium text-kanto-primary [overflow-wrap:anywhere]", "{title}" }
            }
            for (index, item) in question.questions.iter().enumerate() {
                fieldset { class: "min-w-0 space-y-2 border-0 p-0", disabled,
                    legend { class: if pending { "mb-2 whitespace-pre-wrap text-sm text-kanto-primary [overflow-wrap:anywhere]" } else { "mb-0.5 whitespace-pre-wrap text-xs text-kanto-secondary [overflow-wrap:anywhere]" },
                        if let Some(header) = &item.header {
                            span { class: "mr-2 inline-block rounded bg-kanto-hover px-2 py-1 text-xs text-kanto-secondary", "{header}" }
                        }
                        "{item.question}"
                    }
                    if pending {
                        match item.kind {
                            QuestionKind::Choice => rsx! {
                                for (option_index, option) in item.options.iter().enumerate() {
                                    label { class: "flex min-h-11 cursor-pointer items-start gap-2 rounded-md border border-kanto-border p-2 text-sm text-kanto-primary focus-within:outline-2 focus-within:outline-kanto-accent",
                                        Input {
                                            r#type: if item.multi_select { "checkbox" } else { "radio" },
                                            style: "accent-color:var(--kanto-text-primary);width:16px;height:16px;flex:none;margin:2px 0 0",
                                            name: "question-{question.id}-{index}",
                                            aria_label: option.label.clone(),
                                            checked: draft.read().other[index].trim().is_empty() && draft.read().selected[index].contains(&option_index),
                                            disabled,
                                            onchange: {
                                                let questions = question.questions.clone();
                                                move |_| draft.write().choose(&questions, index, option_index)
                                            },
                                        }
                                        span { class: "min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere]",
                                            "{option.label}"
                                            if let Some(description) = &option.description {
                                                span { class: "block text-xs text-kanto-secondary", "{description}" }
                                            }
                                        }
                                    }
                                }
                                if item.allow_other {
                                    label { class: "block text-sm text-kanto-secondary", "Other"
                                        Input { class: "kanto-field mt-1 w-full", aria_label: format!("Other answer: {}", item.question),
                                            value: draft.read().other[index].clone(), disabled,
                                            oninput: move |event: FormEvent| draft.write().other[index] = event.value(),
                                        }
                                    }
                                }
                            },
                            QuestionKind::Text => rsx! {
                                Input { class: "kanto-field w-full max-[768px]:h-11", aria_label: item.question.clone(), r#type: "text",
                                    value: draft.read().other[index].clone(), disabled,
                                    oninput: move |event: FormEvent| draft.write().other[index] = event.value(),
                                }
                            },
                            QuestionKind::Number => rsx! {
                                Input { class: "kanto-field w-full max-[768px]:h-11", aria_label: item.question.clone(), r#type: "number", step: "any", inputmode: "decimal",
                                    value: draft.read().other[index].clone(), disabled,
                                    oninput: move |event: FormEvent| draft.write().other[index] = event.value(),
                                }
                            },
                            QuestionKind::Checkbox => rsx! {
                                label { class: "flex min-h-11 cursor-pointer items-center gap-2 text-sm text-kanto-primary focus-within:outline-2 focus-within:outline-kanto-accent",
                                    Input { r#type: "checkbox", aria_label: item.question.clone(), checked: draft.read().is_checked(index), disabled,
                                        onchange: move |event: FormEvent| draft.write().set_checked(index, event.checked()),
                                    }
                                    "Yes"
                                }
                            },
                        }
                    } else if let Some(answers) = question.answers.as_ref().and_then(|answers| answers.get(index)) {
                        p { class: "whitespace-pre-wrap text-sm text-kanto-primary [overflow-wrap:anywhere]", {answers.join(", ")} }
                    }
                }
            }
            if pending {
                Button { r#type: "button", class: "min-h-11 rounded-md bg-kanto-primary px-4 text-kanto-canvas focus-visible:outline-2 focus-visible:outline-kanto-accent", disabled,
                    onclick: move |_| {
                        let answers = match draft.peek().answers(&submit_question.questions) {
                            Ok(answers) => answers,
                            Err(message) => { error.set(Some(message.into())); return; }
                        };
                        let source = source.clone();
                        let request = AnswerQuestion { question_id: submit_question.id.clone(), answers };
                        submitting.set(true);
                        error.set(None);
                        spawn(async move {
                            let result = async {
                                source.revalidate().await?;
                                source.endpoint()?.answer_question(request).await
                            }.await;
                            if !source.current() { return; }
                            submitting.set(false);
                            match result {
                                Ok(question) => answered.set(Some(question)),
                                Err(failure) => error.set(Some(format!("Couldn't send the answer: {failure}"))),
                            }
                        });
                    },
                    if submitting() { "Submitting…" } else { "Submit" }
                }
            } else {
                p { class: "text-xs text-kanto-muted", role: "status",
                    if question.status == QuestionStatus::Answered { "Answered" } else { "Question closed." }
                }
            }
            if let Some(message) = error() { p { class: "text-sm text-kanto-danger", role: "alert", "{message}" } }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn request_row_shows_one_lead_for_each_question_outcome() {
        for (status, lead) in [
            (QuestionStatus::Pending, "Waiting for your answer"),
            (QuestionStatus::Answered, "Answered"),
            (QuestionStatus::Dismissed, "Dismissed"),
            (QuestionStatus::Cancelled, "Not answered, the run stopped"),
        ] {
            let question: PendingQuestion = serde_json::from_value(serde_json::json!({
                "id":"q", "run_id":"run", "chat_id":1, "tool_call_id":"call", "created_at":1,
                "status":status, "answers": if status == QuestionStatus::Answered { Some(vec![vec!["Green"]]) } else { None },
                "questions":[{"question":"Which color?", "options":[{"label":"Red"},{"label":"Blue"}]}]
            })).unwrap();
            let mut dom = VirtualDom::new_with_props(
                |question: PendingQuestion| rsx! { RequestRow { question } },
                question,
            );
            dom.rebuild_in_place();
            let html = dioxus::ssr::render(&dom);
            assert!(html.contains(lead));
            assert_eq!(html.matches("request-row-lead").count(), 1);
        }
    }

    fn render(status: QuestionStatus) -> String {
        let mut dom = VirtualDom::new_with_props(
            |status: QuestionStatus| {
                use_context_provider(|| Signal::new(AppState::default()));
                let question = serde_json::from_value(serde_json::json!({
                "id":"q", "run_id":"run", "chat_id":1, "tool_call_id":"call", "created_at":1,
                "status":status, "answers": if status == QuestionStatus::Answered { Some(vec![vec!["Green"]]) } else { None },
                "questions":[{"question":"Which color?", "header":"Color", "options":[{"label":"Red","description":"Warm"},{"label":"Blue"}]}]
            })).unwrap();
                rsx! { QuestionCard { question } }
            },
            status,
        );
        dom.rebuild_in_place();
        dioxus::ssr::render(&dom)
    }
    fn render_form(status: QuestionStatus) -> String {
        let mut dom = VirtualDom::new_with_props(
            |status: QuestionStatus| {
                use_context_provider(|| Signal::new(AppState::default()));
                let question = serde_json::from_value(serde_json::json!({
                "id":"f", "run_id":"run", "chat_id":1, "tool_call_id":"call", "created_at":1,
                "status":status, "answers": if status == QuestionStatus::Answered { Some(vec![vec!["Ada"], vec!["36"], vec!["yes"], vec!["Pro"]]) } else { None },
                "questions":[
                    {"question":"Your name","kind":"text"},
                    {"question":"Your age","kind":"number"},
                    {"question":"Send news","kind":"checkbox"},
                    {"question":"Plan","options":[{"label":"Free"},{"label":"Pro"}],"allow_other":false}
                ]
            })).unwrap();
                rsx! { QuestionCard { question, title: Some("Sign up".to_owned()) } }
            },
            status,
        );
        dom.rebuild_in_place();
        dioxus::ssr::render(&dom)
    }
    #[test]
    fn form_card_renders_each_field_kind_and_no_typed_answer_for_a_select() {
        let pending = render_form(QuestionStatus::Pending);
        for text in [
            "Sign up",
            "Your name",
            "type=\"text\"",
            "type=\"number\"",
            "step=\"any\"",
            "Send news",
            "type=\"checkbox\"",
            "Free",
            "type=\"radio\"",
            "Submit",
        ] {
            assert!(pending.contains(text), "{pending}");
        }
        assert!(!pending.contains("Other"), "{pending}");
        let answered = render_form(QuestionStatus::Answered);
        assert!(answered.contains("Ada") && answered.contains("36") && answered.contains("Pro"));
        assert!(!answered.contains("<input") && !answered.contains("Submit"));
    }
    #[test]
    fn question_card_renders_accessible_choices_and_read_only_answer() {
        let pending = render(QuestionStatus::Pending);
        for text in [
            "Which color?",
            "Color",
            "Red",
            "Warm",
            "Blue",
            "Other",
            "Submit",
            "type=\"radio\"",
        ] {
            assert!(pending.contains(text), "{pending}");
        }
        let answered = render(QuestionStatus::Answered);
        assert!(answered.contains("Green") && answered.contains("Answered"));
        assert!(!answered.contains("<input") && !answered.contains("Submit"));
        let cancelled = render(QuestionStatus::Cancelled);
        assert!(cancelled.contains("Question closed."));
        assert!(!cancelled.contains("user stopped"));
        assert!(!cancelled.contains("<input"));
    }
}
