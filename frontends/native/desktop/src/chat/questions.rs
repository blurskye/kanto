//! A pending question takes the editor's place without touching its draft.

use crate::{
    avatar,
    chat::ChatView,
    composer::input::{InputEvent, TextInput},
    icons, motion, net,
    theme::{px, Theme},
};
use gpui::{
    div, prelude::*, transparent_black, AnyElement, ClickEvent, Context, Div, Entity, FocusHandle,
    Focusable, FontWeight, Hsla, KeyDownEvent, SharedString, Stateful, Subscription, Window,
};
use kanto_client::connection::ClientError;
use kanto_contracts::runs::questions::{
    AnswerQuestion, AskUser, PendingQuestion, Question, QuestionKind, QuestionStatus,
};
use kanto_frontend_shared::conversations::questions::AnswerDraft;
use std::time::Duration;

const ANSWER_HOLD: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChoiceKey {
    Option(usize),
    Other,
}

fn choice_key(question: &Question, key: &str) -> Option<ChoiceKey> {
    if question.kind != QuestionKind::Choice {
        return None;
    }
    let [digit @ b'1'..=b'9'] = key.as_bytes() else {
        return None;
    };
    let index = usize::from(digit - b'1');
    if index < question.options.len() {
        Some(ChoiceKey::Option(index))
    } else if index == question.options.len() && question.allow_other {
        Some(ChoiceKey::Other)
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Resolution {
    Answer,
    Dismiss,
}

pub(super) struct Form {
    draft: AnswerDraft,
    inputs: Vec<Entity<TextInput>>,
    focus: FocusHandle,
    step: usize,
    other: bool,
    sending: Option<Resolution>,
    held: bool,
    error: Option<&'static str>,
    _subscriptions: Vec<Subscription>,
}

impl Form {
    fn typing(&self, question: &Question) -> bool {
        self.other || matches!(question.kind, QuestionKind::Text | QuestionKind::Number)
    }

    fn can_advance(&self, question: &Question) -> bool {
        if self.sending.is_some() {
            return false;
        }
        let typed = self.draft.other[self.step].trim();
        let values = match question.kind {
            QuestionKind::Choice if !self.other => self.draft.selected[self.step]
                .iter()
                .filter_map(|&index| {
                    question
                        .options
                        .get(index)
                        .map(|option| option.label.clone())
                })
                .collect(),
            _ => vec![typed.to_owned()],
        };
        AskUser {
            questions: vec![question.clone()],
        }
        .validate_answers(&[values])
        .is_ok()
    }
}

impl ChatView {
    pub(super) fn remember_question_name(&mut self, question: &PendingQuestion) {
        if self.question_names.contains_key(&question.id) {
            return;
        }
        let Some(agents) = &self.agents else { return };
        let id = self
            .runtime
            .as_ref()
            .map(|runtime| runtime.agent_id.as_str())
            .filter(|id| !id.is_empty())
            .or_else(|| {
                kanto_contracts::configuration::default_main_agent_id(
                    agents
                        .iter()
                        .map(|agent| (agent.id.as_str(), agent.is_main_agent)),
                )
            });
        if let Some(agent) = agents.iter().find(|agent| Some(agent.id.as_str()) == id) {
            self.question_names
                .insert(question.id.clone(), agent.name.clone());
        }
    }

    pub(super) fn refresh_question_slot(&self, cx: &mut Context<Self>) {
        let focus = self.questions.first().and_then(|pending| {
            let form = self.forms.get(&pending.id)?;
            let question = pending.questions.get(form.step)?;
            Some(if form.typing(question) {
                form.inputs[form.step].read(cx).focus_handle(cx)
            } else {
                form.focus.clone()
            })
        });
        self.composer
            .update(cx, |composer, cx| composer.set_question_focus(focus, cx));
        cx.notify();
    }

    /// The same pushed update settles the form if the answer came from another window.
    pub(super) fn on_question_update(&mut self, question: PendingQuestion, cx: &mut Context<Self>) {
        let id = question.id.clone();
        if question.status != QuestionStatus::Pending {
            if let Some(form) = self.forms.get_mut(&id) {
                if form.held {
                    return;
                }
                if question.status == QuestionStatus::Answered
                    && form.sending == Some(Resolution::Answer)
                {
                    form.held = true;
                    let epoch = self.epoch;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(ANSWER_HOLD).await;
                        this.update(cx, |chat, cx| {
                            if chat.epoch == epoch {
                                chat.remove_question(&id, cx);
                            }
                        })
                        .ok();
                    })
                    .detach();
                    self.refresh_question_slot(cx);
                    return;
                }
                self.remove_question(&id, cx);
            }
            return;
        }
        if let Some(pending) = self.questions.iter_mut().find(|pending| pending.id == id) {
            *pending = question;
        } else if !question.questions.is_empty() {
            self.forms
                .insert(id, Self::new_question_form(&question, cx));
            self.questions.push(question);
        }
        self.refresh_question_slot(cx);
    }

    fn remove_question(&mut self, id: &str, cx: &mut Context<Self>) {
        self.questions.retain(|pending| pending.id != id);
        self.forms.remove(id);
        self.refresh_question_slot(cx);
    }

    fn new_question_form(pending: &PendingQuestion, cx: &mut Context<Self>) -> Form {
        let mut inputs = Vec::new();
        let mut subscriptions = Vec::new();
        for index in 0..pending.questions.len() {
            let input = cx.new(|cx| TextInput::new(cx, "Your answer", false, false));
            let id = pending.id.clone();
            subscriptions.push(cx.subscribe(
                &input,
                move |this: &mut Self, input, event: &InputEvent, cx| match event {
                    InputEvent::Changed => {
                        let text = input.read(cx).text().to_owned();
                        let Some(form) = this.forms.get_mut(&id) else {
                            return;
                        };
                        if form.sending.is_some() {
                            let held = form.draft.other[index].clone();
                            cx.defer(move |cx| {
                                input.update(cx, |input, cx| input.set_text(&held, cx))
                            });
                        } else {
                            form.draft.other[index] = text;
                            form.error = None;
                            this.refresh_question_slot(cx);
                        }
                    }
                    InputEvent::Submit => this.advance_question(&id, cx),
                    _ => {}
                },
            ));
            inputs.push(input);
        }
        Form {
            draft: AnswerDraft::new(&pending.questions),
            inputs,
            focus: cx.focus_handle(),
            step: 0,
            other: false,
            sending: None,
            held: false,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    fn choose_answer(&mut self, id: &str, choice: ChoiceKey, cx: &mut Context<Self>) {
        let (Some(pending), Some(form)) = (
            self.questions.first().filter(|pending| pending.id == id),
            self.forms.get_mut(id),
        ) else {
            return;
        };
        let question = &pending.questions[form.step];
        if form.sending.is_some() || form.typing(question) {
            return;
        }
        form.error = None;
        match choice {
            ChoiceKey::Other => form.other = true,
            ChoiceKey::Option(option) => {
                form.draft.choose(&pending.questions, form.step, option);
                form.inputs[form.step].update(cx, |input, cx| input.set_text("", cx));
                if !question.multi_select {
                    self.advance_question(id, cx);
                    return;
                }
            }
        }
        self.refresh_question_slot(cx);
    }

    fn back_question(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(form) = self.forms.get_mut(id).filter(|form| form.sending.is_none()) else {
            return;
        };
        if form.other {
            form.other = false;
            form.draft.other[form.step].clear();
            form.inputs[form.step].update(cx, |input, cx| input.set_text("", cx));
        } else {
            form.step = form.step.saturating_sub(1);
        }
        form.error = None;
        self.refresh_question_slot(cx);
    }

    fn advance_question(&mut self, id: &str, cx: &mut Context<Self>) {
        let (Some(pending), Some(form)) = (
            self.questions.first().filter(|pending| pending.id == id),
            self.forms.get_mut(id),
        ) else {
            return;
        };
        if !form.can_advance(&pending.questions[form.step]) {
            return;
        }
        if form.step + 1 < pending.questions.len() {
            form.step += 1;
            form.other = false;
            form.error = None;
            self.refresh_question_slot(cx);
        } else {
            self.resolve_question(id, Resolution::Answer, cx);
        }
    }

    fn resolve_question(&mut self, id: &str, resolution: Resolution, cx: &mut Context<Self>) {
        let (Some(pending), Some(form)) = (
            self.questions.first().filter(|pending| pending.id == id),
            self.forms.get_mut(id),
        ) else {
            return;
        };
        if form.sending.is_some() {
            return;
        }
        let answer = if resolution == Resolution::Answer {
            let Ok(answers) = form.draft.answers(&pending.questions) else {
                return;
            };
            Some(AnswerQuestion {
                question_id: id.to_owned(),
                answers,
            })
        } else {
            None
        };
        form.sending = Some(resolution);
        form.error = None;
        let connection = self.session.connection.clone();
        let run = pending.run_id.clone();
        let (id, epoch) = (id.to_owned(), self.epoch);
        let target = id.clone();
        let request = net::spawn(cx, async move {
            if let Some(answer) = answer {
                connection.answer_question(answer).await
            } else {
                connection.dismiss_question(&run, &target).await
            }
        });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                if chat.epoch != epoch {
                    return;
                }
                chat.on_question_resolution(&id, resolution, result, cx);
            })
            .ok();
        })
        .detach();
        self.refresh_question_slot(cx);
    }

    fn on_question_resolution(
        &mut self,
        id: &str,
        resolution: Resolution,
        result: Result<PendingQuestion, ClientError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(question) => self.on_question_update(question, cx),
            Err(_) => {
                if let Some(form) = self.forms.get_mut(id).filter(|form| !form.held) {
                    form.sending = None;
                    form.error = Some(match resolution {
                        Resolution::Answer => "Couldn't send your answer. Try again.",
                        Resolution::Dismiss => "Couldn't dismiss the question. Try again.",
                    });
                    self.refresh_question_slot(cx);
                }
            }
        }
    }

    fn question_key(&mut self, id: &str, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let (Some(pending), Some(form)) = (
            self.questions.first().filter(|pending| pending.id == id),
            self.forms.get(id),
        ) else {
            return;
        };
        let key = &event.keystroke;
        if key.modifiers.control
            || key.modifiers.alt
            || key.modifiers.platform
            || key.modifiers.shift
        {
            return;
        }
        if key.key == "escape" && form.other {
            cx.stop_propagation();
            self.back_question(id, cx);
        } else if !form.typing(&pending.questions[form.step]) {
            if let Some(choice) = choice_key(&pending.questions[form.step], &key.key) {
                cx.stop_propagation();
                if !event.is_held {
                    self.choose_answer(id, choice, cx);
                }
            }
        }
    }

    pub(super) fn render_question(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(pending) = self.questions.first() else {
            return div().into_any_element();
        };
        let form = &self.forms[&pending.id];
        let question = &pending.questions[form.step];
        let target = pending.id.clone();
        let enabled = form.sending.is_none();
        let step = form.step;
        let last = step + 1 == pending.questions.len();

        let mut header = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_h(px(20.))
            .text_size(px(12.))
            .text_color(theme.secondary);
        if let Some(name) = self.question_names.get(&pending.id) {
            header = header
                .child(avatar::agent::face(
                    name,
                    avatar::agent::profile(self.agents.as_deref().unwrap_or_default(), None, name),
                    18.,
                    false,
                    theme,
                ))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(name.clone()),
                )
                .child("asks");
        }
        let dismiss = button("question-dismiss", theme, false, enabled)
            .h(px(22.))
            .px(px(9.))
            .text_size(px(12.))
            .foreground(theme.secondary, theme.text, theme.text)
            .child("Dismiss")
            .on_click(cx.listener(move |chat, _: &ClickEvent, _, cx| {
                chat.resolve_question(&target, Resolution::Dismiss, cx)
            }));
        header = header
            .children((!last || step > 0).then(|| {
                div().text_color(theme.muted).child(format!(
                    "· {} of {}",
                    step + 1,
                    pending.questions.len()
                ))
            }))
            .child(div().flex_1())
            .children((self.questions.len() > 1).then(|| {
                div()
                    .text_color(theme.muted)
                    .child(format!("+{} more", self.questions.len() - 1))
            }))
            .child(div().mr(px(-6.)).child(dismiss));

        let target = pending.id.clone();
        let card = div()
            .id("question-bar")
            .track_focus(&form.focus)
            .debug_selector(|| "question-bar".into())
            .on_key_down(
                cx.listener(move |chat, event, _, cx| chat.question_key(&target, event, cx)),
            )
            .flex()
            .flex_col()
            .gap(px(8.))
            .pt(px(12.))
            .px(px(14.))
            .pb(px(4.))
            .text_size(px(13.))
            .line_height(px(20.))
            .text_color(theme.text)
            .child(header)
            .child(
                div()
                    .id("question-prompt")
                    .max_h(window.viewport_size().height * 0.18)
                    .overflow_y_scroll()
                    .children(question.header.as_ref().map(|header| {
                        div()
                            .text_color(theme.secondary)
                            .text_size(px(12.))
                            .child(header.clone())
                    }))
                    .child(question.question.clone()),
            );
        let advance = |cx: &mut Context<Self>| {
            let target = pending.id.clone();
            button("question-send", theme, true, form.can_advance(question))
                .h(px(28.))
                .px(px(10.))
                .text_size(px(12.))
                .child("Send")
                .on_click(cx.listener(move |chat, _: &ClickEvent, _, cx| {
                    chat.advance_question(&target, cx)
                }))
        };
        let back = |in_field, cx: &mut Context<Self>| {
            let target = pending.id.clone();
            button("question-back", theme, false, enabled)
                .h(px(if in_field { 28. } else { 22. }))
                .px(px(if in_field { 10. } else { 8. }))
                .text_size(px(12.))
                .when(in_field, |button| {
                    button.border_1().border_color(theme.line_strong)
                })
                .when(!in_field, |button| {
                    button
                        .foreground(theme.muted, theme.text, theme.text)
                        .gap(px(4.))
                        .colored_child(theme.muted, theme.text, theme.text, |ink| {
                            gpui::svg()
                                .path(icons::ARROW_DOWN)
                                .size(px(12.))
                                .text_color(ink)
                                .with_transformation(gpui::Transformation::rotate(
                                    gpui::percentage(0.25),
                                ))
                                .into_any_element()
                        })
                })
                .child("Back")
                .on_click(
                    cx.listener(move |chat, _: &ClickEvent, _, cx| chat.back_question(&target, cx)),
                )
        };
        let body = if form.typing(question) {
            let input = form.inputs[step].clone();
            let focused = input.read(cx).focus_handle(cx).is_focused(window);
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .h(px(28.))
                        .flex_1()
                        .min_w_0()
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .bg(theme.input)
                        .border_1()
                        .border_color(if focused {
                            motion::mix(theme.line_strong, theme.accent, 0.7)
                        } else {
                            theme.line_strong
                        })
                        .when(focused, |field| {
                            field.shadow(vec![gpui::BoxShadow {
                                color: theme.accent.opacity(0.18),
                                offset: gpui::point(px(0.), px(0.)),
                                blur_radius: px(0.),
                                spread_radius: px(3.),
                            }])
                        })
                        .child(div().w_full().min_w_0().child(input)),
                )
                .children((form.other || step > 0).then(|| back(true, cx)))
                .child(advance(cx))
                .into_any_element()
        } else {
            let mut options = div()
                .id("question-options")
                .flex()
                .flex_col()
                .mx(px(-6.))
                .min_w_0()
                .max_h(window.viewport_size().height * 0.35)
                .overflow_y_scroll();
            if question.kind == QuestionKind::Checkbox {
                let checked = form.draft.is_checked(step);
                let target = pending.id.clone();
                options = options.child(
                    option_row("question-check", theme, enabled, checked)
                        .child(
                            div()
                                .size(px(16.))
                                .rounded(px(3.))
                                .border_1()
                                .border_color(theme.line_strong)
                                .flex()
                                .items_center()
                                .justify_center()
                                .children(
                                    checked.then(|| icons::icon(icons::CHECK, px(12.), theme.text)),
                                ),
                        )
                        .child("Yes")
                        .on_click(cx.listener(move |chat, _: &ClickEvent, _, cx| {
                            if let Some(form) = chat
                                .forms
                                .get_mut(&target)
                                .filter(|form| form.sending.is_none())
                            {
                                form.draft.set_checked(step, !checked);
                                form.error = None;
                                chat.refresh_question_slot(cx);
                            }
                        })),
                );
            } else {
                for (index, option) in question.options.iter().enumerate() {
                    let target = pending.id.clone();
                    let selected = form.draft.selected[step].contains(&index)
                        && form.draft.other[step].is_empty();
                    options = options.child(
                        option_row(("question-option", index), theme, enabled, selected)
                            .child(number(index + 1, theme.text))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .child(option.label.clone())
                                    .children(option.description.clone().map(|description| {
                                        div()
                                            .text_size(px(12.))
                                            .text_color(theme.secondary)
                                            .child(description)
                                    })),
                            )
                            .on_click(cx.listener(move |chat, _: &ClickEvent, _, cx| {
                                chat.choose_answer(&target, ChoiceKey::Option(index), cx);
                            })),
                    );
                }
                if question.allow_other {
                    let target = pending.id.clone();
                    options = options.child(
                        option_row("question-other", theme, enabled, false)
                            .text_color(theme.secondary)
                            .child(number(question.options.len() + 1, theme.secondary))
                            .child("Other…")
                            .on_click(cx.listener(move |chat, _: &ClickEvent, _, cx| {
                                chat.choose_answer(&target, ChoiceKey::Other, cx);
                            })),
                    );
                }
            }
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(options)
                .children(
                    (step > 0 || question.multi_select || question.kind == QuestionKind::Checkbox)
                        .then(|| {
                            div()
                                .flex()
                                .items_center()
                                .children(
                                    (step > 0).then(|| div().ml(px(-8.)).child(back(false, cx))),
                                )
                                .child(div().flex_1())
                                .children(
                                    (question.multi_select
                                        || question.kind == QuestionKind::Checkbox)
                                        .then(|| advance(cx)),
                                )
                        }),
                )
                .into_any_element()
        };
        card.child(body)
            .children(form.error.map(|message| {
                div()
                    .text_size(px(12.))
                    .text_color(theme.danger)
                    .child(message)
            }))
            .into_any_element()
    }
}

fn button(id: &'static str, theme: Theme, primary: bool, enabled: bool) -> motion::Feedback {
    let (fill, hover, ink) = match (primary, enabled) {
        (true, false) => (theme.selected, theme.selected, theme.muted),
        (true, true) => (
            theme.text,
            motion::mix(theme.chrome, theme.text, 0.88),
            theme.chrome,
        ),
        (false, _) => (transparent_black(), theme.hover, theme.text),
    };
    motion::feedback(
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .when(enabled, |row| {
                row.cursor_pointer()
                    .hover(|style| style.cursor_pointer())
                    .active(|style| style.cursor_pointer())
            }),
        fill,
        hover,
        hover,
        enabled,
    )
    .text_color(ink)
    .when(enabled, |row| row.focus_outline(theme.accent))
    .when(!enabled && !primary, |row| row.opacity(0.45))
}

fn option_row(
    id: impl Into<gpui::ElementId>,
    theme: Theme,
    enabled: bool,
    selected: bool,
) -> motion::Feedback {
    motion::feedback(
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(6.))
            .min_h(px(28.))
            .rounded(px(4.))
            .when(enabled, |row| {
                row.cursor_pointer()
                    .hover(|style| style.cursor_pointer())
                    .active(|style| style.cursor_pointer())
            }),
        if selected {
            theme.hover
        } else {
            transparent_black()
        },
        theme.hover,
        theme.hover,
        enabled,
    )
    .when(enabled, |row| row.focus_hover())
}

fn number(index: usize, color: Hsla) -> Stateful<Div> {
    div()
        .id(("question-keycap", index))
        .flex_none()
        .h(px(16.))
        .min_w(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(color.opacity(0.25))
        .text_color(color)
        .text_size(px(11.))
        .line_height(px(14.))
        .opacity(0.7)
        .child(SharedString::from(index.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, TestAppContext};

    #[gpui::test]
    fn rejected_answer_keeps_draft_then_confirmation_holds_the_composer(cx: &mut TestAppContext) {
        let chat = cx.new(|cx| ChatView::new(super::super::tests::session(), cx));
        chat.update(cx, |chat, cx| {
            let mut question: PendingQuestion = serde_json::from_value(serde_json::json!({
                "id": "question", "chat_id": 7, "run_id": "run", "tool_call_id": "tool",
                "questions": [{"question": "Which name?", "kind": "text"}],
                "created_at": 0, "status": "pending"
            }))
            .unwrap();
            chat.on_question_update(question.clone(), cx);
            let form = chat.forms.get_mut("question").unwrap();
            form.draft.other[0] = "My answer".into();
            form.sending = Some(Resolution::Answer);
            chat.on_question_resolution(
                "question",
                Resolution::Answer,
                Err(ClientError::InvalidResponse),
                cx,
            );
            let form = chat.forms.get_mut("question").unwrap();
            assert_eq!(form.draft.other[0], "My answer");
            assert!(form.sending.is_none() && form.error.is_some());
            form.sending = Some(Resolution::Answer);
            question.status = QuestionStatus::Answered;
            chat.on_question_resolution("question", Resolution::Answer, Ok(question), cx);
            assert!(chat.forms["question"].held);
        });
        cx.run_until_parked();
        cx.executor()
            .advance_clock(ANSWER_HOLD - Duration::from_millis(1));
        chat.update(cx, |chat, _| assert!(chat.forms["question"].held));
        cx.executor().advance_clock(Duration::from_millis(1));
        cx.run_until_parked();
        chat.update(cx, |chat, _| {
            assert!(chat.forms.is_empty() && chat.questions.is_empty())
        });
    }

    #[test]
    fn digits_pick_options_and_other_only_when_offered() {
        let mut question: Question = serde_json::from_value(serde_json::json!({
            "question": "Which name?", "options": [{"label": "Ada"}, {"label": "Sam"}]
        }))
        .unwrap();
        assert!(matches!(
            choice_key(&question, "2"),
            Some(ChoiceKey::Option(1))
        ));
        assert!(matches!(choice_key(&question, "3"), Some(ChoiceKey::Other)));
        question.allow_other = false;
        assert!(choice_key(&question, "3").is_none());
    }
}
