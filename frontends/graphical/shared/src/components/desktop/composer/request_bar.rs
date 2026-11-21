//! Keeps the chat editor mounted while the agent waits for an answer.
use crate::{
    components::shared::avatar::BotAvatar,
    features::{run_view, tool_message::parse_tool_presentation},
    models::AppState,
    primitives::controls::{Button, Div, Input},
};
use dioxus::prelude::*;
use kanto_contracts::runs::questions::{
    AnswerQuestion, AskUser, PendingQuestion, QuestionKind, QuestionStatus,
};
use kanto_frontend_shared::conversations::questions::AnswerDraft;
use std::time::Duration;

pub(super) fn pending(app: &AppState) -> Option<PendingQuestion> {
    app.chat
        .messages
        .iter()
        .filter_map(|row| {
            let tool = row
                .tool
                .as_ref()
                .filter(|tool| tool.name == "ask_user" && tool.status.is_running())?;
            parse_tool_presentation(tool)?.question
        })
        .filter(|question| {
            question.chat_id == app.chat.selected_chat as i64
                && question.status == QuestionStatus::Pending
                && !question.questions.is_empty()
        })
        .min_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)))
}

fn choice_key(key: &str, count: usize, allow_other: bool) -> Option<usize> {
    let [digit @ b'1'..=b'9'] = key.as_bytes() else {
        return None;
    };
    let index = usize::from(digit - b'1');
    (index < count || (index == count && allow_other)).then_some(index)
}

fn record(mut app: Signal<AppState>, result: PendingQuestion) {
    for row in &mut app.write().chat.messages {
        let Some(tool) = row
            .tool
            .as_mut()
            .filter(|tool| tool.id == result.tool_call_id)
        else {
            continue;
        };
        let Some(mut presentation) = parse_tool_presentation(tool) else {
            continue;
        };
        if presentation
            .question
            .as_ref()
            .is_some_and(|q| q.id == result.id && q.status == QuestionStatus::Pending)
        {
            presentation.question = Some(result.clone());
            tool.presentation_json = serde_json::to_string(&presentation).ok();
        }
    }
}

#[component]
pub(super) fn RequestBar(
    question: PendingQuestion,
    app: Signal<AppState>,
    phone: bool,
    on_hold: EventHandler<Option<PendingQuestion>>,
) -> Element {
    let mut draft = use_signal(|| AnswerDraft::new(&question.questions));
    let mut step = use_signal(|| 0usize);
    let mut other = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut composing = use_signal(|| false);
    let mut failure = use_signal(|| None::<&'static str>);
    let mut bar = use_signal(|| None::<std::rc::Rc<MountedData>>);
    let source = run_view::capture(app);
    let name = app
        .read()
        .active_agent()
        .map(|agent| agent.name.clone())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "Agent".to_owned());
    let submit_question = question.clone();
    let resolve = use_callback(move |answers: Option<Vec<Vec<String>>>| {
        if *busy.peek() || !source.current() {
            return;
        }
        busy.set(true);
        failure.set(None);
        on_hold.call(Some(submit_question.clone()));
        let source = source.clone();
        let question = submit_question.clone();
        let answering = answers.is_some();
        spawn(async move {
            let result = async {
                source.revalidate().await?;
                let endpoint = source.endpoint()?;
                if let Some(answers) = answers {
                    endpoint
                        .answer_question(AnswerQuestion {
                            question_id: question.id.clone(),
                            answers,
                        })
                        .await
                } else {
                    endpoint
                        .dismiss_question(&question.run_id, &question.id)
                        .await
                }
            }
            .await;
            if source.current() {
                match result {
                    Ok(result) => {
                        record(app, result);
                        if answering {
                            futures_timer::Delay::new(Duration::from_millis(1500)).await;
                        }
                    }
                    Err(_) => failure.set(Some(if answering {
                        "Couldn't send the answer. Try again."
                    } else {
                        "Couldn't dismiss the question. Try again."
                    })),
                }
            }
            busy.set(false);
            on_hold.call(None);
        });
    });

    let questions = question.questions.clone();
    let focus_bar = move || {
        if let Some(node) = bar.peek().clone() {
            spawn(async move {
                let _ = node.set_focus(true).await;
            });
        }
    };
    let kinds: Vec<_> = question.questions.iter().map(|item| item.kind).collect();
    let move_step = use_callback(move |index: usize| {
        let show =
            kinds[index] == QuestionKind::Choice && !draft.peek().other[index].trim().is_empty();
        step.set(index);
        other.set(show);
        failure.set(None);
        if !show {
            focus_bar();
        }
    });
    let advance = use_callback(move |()| {
        let index = *step.peek();
        if *busy.peek() || *composing.peek() {
            return;
        }
        let form = draft.peek();
        if *other.peek() && form.other[index].trim().is_empty() {
            return;
        }
        let current = AnswerDraft {
            selected: vec![form.selected[index].clone()],
            other: vec![form.other[index].clone()],
        };
        if current.answers(&questions[index..=index]).is_err() {
            return;
        }
        if index + 1 == questions.len() {
            if let Ok(answers) = form.answers(&questions) {
                resolve.call(Some(answers));
            }
        } else {
            move_step.call(index + 1);
        }
    });
    let options = question.questions.clone();
    let pick = use_callback(move |index: usize| {
        if *busy.peek() {
            return;
        }
        failure.set(None);
        let at = *step.peek();
        let q = &options[at];
        if index < q.options.len() {
            draft.write().choose(&options, at, index);
            if !q.multi_select {
                advance.call(());
            }
        } else if q.allow_other {
            other.set(true);
        }
    });

    let back = use_callback(move |()| {
        if *busy.peek() {
            return;
        }
        failure.set(None);
        let index = *step.peek();
        if *other.peek() {
            draft.write().other[index].clear();
            other.set(false);
            focus_bar();
        } else if index > 0 {
            move_step.call(index - 1);
        }
    });
    let index = step();
    let q = &question.questions[index];
    let typing = other() || matches!(q.kind, QuestionKind::Text | QuestionKind::Number);
    let disabled = busy();
    let has_answer = {
        let form = draft.read();
        let selected = if typing {
            vec![]
        } else {
            form.selected[index].clone()
        };
        let answer = if typing || q.kind == QuestionKind::Checkbox {
            form.other[index].clone()
        } else {
            String::new()
        };
        AskUser {
            questions: vec![q.clone()],
        }
        .validate_answers(&[if typing || q.kind == QuestionKind::Checkbox {
            vec![answer.trim().to_owned()]
        } else {
            selected
                .into_iter()
                .map(|i| q.options[i].label.clone())
                .collect()
        }])
        .is_ok()
    };
    let option_count = q.options.len();
    let allow_other = q.allow_other && q.kind == QuestionKind::Choice;
    let active_choices = q.kind == QuestionKind::Choice && !typing;
    let position = index + 1;
    let total = question.questions.len();
    rsx! {
        Div { class: if phone { "request-bar phone-request" } else { "request-bar" },
            tabindex: "0", role: "group", aria_label: format!("{name} asks"),
            onmounted: move |event: MountedEvent| {
                bar.set(Some(event.data()));
                if !phone { focus_bar(); }
            },
            onkeydown: move |event: KeyboardEvent| {
                if event.is_auto_repeating() || *composing.peek()
                    || event.modifiers().intersects(Modifiers::ALT | Modifiers::CONTROL | Modifiers::META) { return; }
                match event.key() {
                    Key::Escape if *other.peek() => {
                        event.prevent_default();
                        event.stop_propagation();
                        back.call(());
                    }
                    Key::Character(key) if active_choices => {
                        if let Some(index) = choice_key(&key, option_count, allow_other) {
                            event.prevent_default();
                            event.stop_propagation();
                            pick.call(index);
                        }
                    }
                    _ => {}
                }
            },
            div { class: "request-head",
                BotAvatar { name: name.clone(), size: if phone { 22 } else { 18 } }
                span { class: "request-who", "{name}" }
                span { class: "request-verb", "asks" }
                if total > 1 { span { class: "request-count", "· {position} of {total}" } }
                Button { class: "request-dismiss", r#type: "button", disabled,
                    onclick: move |_| resolve.call(None), "Dismiss" }
            }
            p { class: "request-question", {q.question.clone()} }
            if typing {
                div { class: "request-field",
                    Input {
                        r#type: if q.kind == QuestionKind::Number { "number" } else { "text" },
                        step: "any", maxlength: "500", placeholder: "Your answer", aria_label: "Your answer",
                        autofocus: true, disabled, value: draft.read().other[index].clone(),
                        oninput: move |event: FormEvent| {
                            let mut form = draft.write();
                            form.other[index] = event.value();
                            form.selected[index].clear();
                            failure.set(None);
                        },
                        oncompositionstart: move |_| composing.set(true),
                        oncompositionend: move |_| composing.set(false),
                        onkeydown: move |event: KeyboardEvent| {
                            if event.key() == Key::Enter && !event.is_auto_repeating() && !*composing.peek() {
                                event.prevent_default();
                                advance.call(());
                            }
                        },
                    }
                    div { class: "request-actions",
                        if other() || index > 0 {
                            Button { class: "request-action", r#type: "button", disabled, onclick: move |_| back.call(()), "Back" }
                        }
                        Button { class: "request-action primary", r#type: "button", disabled: disabled || !has_answer,
                            onclick: move |_| advance.call(()), "Send" }
                    }
                }
            } else {
                if q.kind == QuestionKind::Checkbox {
                    label { class: "request-option",
                        Input { r#type: "checkbox", checked: draft.read().is_checked(index), disabled,
                            onchange: move |event: FormEvent| draft.write().set_checked(index, event.checked()) }
                        "Yes"
                    }
                } else {
                    div { class: "request-options", role: "listbox", aria_label: q.question.clone(), aria_multiselectable: q.multi_select,
                        for (i, option) in q.options.iter().enumerate() {
                            Button { class: "request-option", r#type: "button", role: "option",
                                aria_selected: draft.read().selected[index].contains(&i), disabled,
                                onclick: move |_| pick.call(i),
                                if !phone { kbd { {(i + 1).to_string()} } }
                                span { {option.label.clone()}
                                    if let Some(description) = &option.description { small { "{description}" } }
                                }
                            }
                        }
                        if allow_other {
                            Button { class: "request-option", r#type: "button", role: "option", aria_selected: false,
                                disabled, onclick: move |_| pick.call(option_count),
                                if !phone { kbd { {(option_count + 1).to_string()} } }
                                "Other…"
                            }
                        }
                    }
                }
                if index > 0 || q.multi_select || q.kind == QuestionKind::Checkbox {
                    div { class: "request-actions",
                        if index > 0 {
                            Button { class: "request-back", r#type: "button", disabled, onclick: move |_| back.call(()),
                                svg { view_box: "0 0 24 24", width: "12", height: "12", fill: "none", stroke: "currentColor", stroke_width: "2", "aria-hidden": "true", path { d: "m11 17-5-5 5-5m-5 5h13" } }
                                "Back"
                            }
                        }
                        if q.multi_select || q.kind == QuestionKind::Checkbox {
                            Button { class: "request-action primary", r#type: "button", disabled: disabled || !has_answer,
                                onclick: move |_| advance.call(()), "Send" }
                        }
                    }
                }
            }
            if let Some(message) = failure() { p { class: "request-failure", role: "alert", "{message}" } }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_keys_pick_options_then_other_only_when_offered() {
        assert_eq!(choice_key("1", 2, true), Some(0));
        assert_eq!(choice_key("3", 2, true), Some(2));
        assert_eq!(choice_key("3", 2, false), None);
        assert_eq!(choice_key("9", 8, true), Some(8));
        assert_eq!(choice_key("0", 8, true), None);
    }
}
