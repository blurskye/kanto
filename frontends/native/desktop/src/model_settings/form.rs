//! The dialog's content: the heading, the form and its footer. Each control calls one
//! of the dialog's actions, which check the state again, so a disabled control that is
//! still clicked changes nothing.

use super::{
    draft::{number_controls, offers_settings, Field, Format},
    ModelSettingsDialog, ModelSettingsEvent,
};
use crate::theme::px;
use crate::{composer::input::TextInput, icons, theme::Theme};
use gpui::{
    div, prelude::*, App, ClickEvent, Context, Div, ElementId, Entity, FontWeight, IntoElement,
    SharedString, Stateful, Window,
};
use kanto_contracts::providers::model_settings::{
    ModelSettingsCapabilities, NumericControl, Verbosity,
};

/// The numeric fields' labels, in `Field::Number` order.
const NUMBER_LABELS: [&str; 5] = [
    "Output limit",
    "Temperature",
    "Top P",
    "Presence penalty",
    "Frequency penalty",
];

/// The title row. Back closes the dialog without saving.
pub(super) fn heading(theme: Theme, cx: &mut Context<ModelSettingsDialog>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .mb(px(12.))
        .child(flat_button(
            theme,
            "model-settings-back",
            "Back",
            false,
            true,
            13.,
            cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ModelSettingsEvent::Close)),
        ))
        .child(
            div()
                .text_size(px(16.))
                .line_height(px(22.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child("Advanced model settings"),
        )
}

impl ModelSettingsDialog {
    /// Keep the body empty until the settings arrive.
    pub(super) fn body(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let Some(view) = self.view.as_ref() else {
            return div();
        };
        let chat_id = view.target.chat_id;
        let scope_default = self.draft.scope_default;
        let can_edit = self.can_edit(cx);
        let editable = self.form_editable(cx);
        let scope = segments(theme)
            .child(flat_button(
                theme,
                "model-settings-scope-chat",
                "This chat",
                !scope_default,
                can_edit && chat_id.is_some(),
                13.,
                cx.listener(|this, _: &ClickEvent, _, cx| this.choose_scope(false, cx)),
            ))
            .child(flat_button(
                theme,
                "model-settings-scope-default",
                "Model default",
                scope_default,
                can_edit,
                13.,
                cx.listener(|this, _: &ClickEvent, _, cx| this.choose_scope(true, cx)),
            ));
        let mut body = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .mb(px(12.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(theme.secondary)
                    .child(self.model_label.clone()),
            )
            .child(setting_line(theme, "Apply to", scope));
        if chat_id.is_none() {
            body = body.child(note(theme, "Send a message first to customize this chat."));
        } else if !scope_default {
            let inherit = self.draft.inherit;
            body = body.child(setting_line(
                theme,
                "Use saved model default",
                switch(
                    theme,
                    inherit,
                    can_edit,
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.set_inherit(!inherit, cx)),
                ),
            ));
        } else {
            body = body.child(note(theme, "For chats using this model's defaults."));
        }
        if !offers_settings(&view.capabilities) {
            body = body.child(note(theme, "This model has no advanced settings."));
        }
        body = body.child(self.controls(&view.capabilities, theme, editable, cx));
        body = body.child(self.details(theme, cx));
        if self.stale(cx) {
            body = body.child(alert(theme, "The model changed. Your edits weren't saved."));
        } else if let Some(message) = &self.save_error {
            body = body.child(alert(theme, message.clone()));
        }
        body
    }

    /// The controls the model supports. They dim while the form cannot be edited.
    fn controls(
        &self,
        caps: &ModelSettingsCapabilities,
        theme: Theme,
        editable: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut controls = div()
            .flex()
            .flex_col()
            .when(!editable, |controls| controls.opacity(0.6));
        let mut numbers = div().flex().flex_wrap().gap(px(8.));
        for (index, control) in number_controls(caps).iter().enumerate() {
            if let Some(control) = control {
                numbers = numbers.child(self.number_cell(index, control, editable, theme, cx));
            }
        }
        controls = controls.child(numbers);
        if !caps.verbosity.is_empty() {
            let mut choices = segments(theme).child(flat_button(
                theme,
                "model-settings-verbosity-default",
                "Default",
                self.draft.verbosity.is_none(),
                editable,
                13.,
                cx.listener(|this, _: &ClickEvent, _, cx| this.set_verbosity(None, cx)),
            ));
            for &choice in &caps.verbosity {
                choices = choices.child(flat_button(
                    theme,
                    SharedString::from(format!("model-settings-verbosity-{choice:?}")),
                    verbosity_label(choice),
                    self.draft.verbosity == Some(choice),
                    editable,
                    13.,
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_verbosity(Some(choice), cx)
                    }),
                ));
            }
            controls = controls.child(setting_line(theme, "Verbosity", choices));
        }
        if caps.text || caps.json || caps.json_schema {
            let mut formats = segments(theme).child(self.format_choice(
                theme,
                Format::Default,
                "Default",
                editable,
                cx,
            ));
            if caps.text {
                formats =
                    formats.child(self.format_choice(theme, Format::Text, "Text", editable, cx));
            }
            if caps.json {
                formats =
                    formats.child(self.format_choice(theme, Format::Json, "JSON", editable, cx));
            }
            if caps.json_schema {
                formats = formats.child(self.format_choice(
                    theme,
                    Format::Schema,
                    "Schema",
                    editable,
                    cx,
                ));
            }
            controls = controls.child(setting_line(theme, "Output format", formats));
            if self.draft.format == Format::Schema {
                controls = controls
                    .child(text_field(
                        theme,
                        "Schema name",
                        self.input(Field::SchemaName),
                        32.,
                    ))
                    .child(text_field(
                        theme,
                        "JSON schema",
                        self.input(Field::Schema),
                        84.,
                    ));
            }
        }
        if let Some(limit) = caps.stop_limit {
            let reset = flat_button(
                theme,
                "model-settings-stops-reset",
                "Reset",
                false,
                editable && !self.draft.stops.is_empty(),
                11.,
                cx.listener(|this, _: &ClickEvent, _, cx| this.clear_field(Field::Stops, cx)),
            );
            let label = div()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(theme.secondary)
                .child(format!("Stop sequences · one per line, up to {limit}"));
            controls = controls.child(
                div()
                    .py(px(4.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(label)
                            .child(reset),
                    )
                    .child(input_box(theme, self.input(Field::Stops), 52.)),
            );
        }
        controls
    }

    /// One numeric field: its name and Default or Reset, then the value and the range
    /// the model accepts.
    fn number_cell(
        &self,
        index: usize,
        control: &NumericControl,
        editable: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let field = Field::Number(index);
        let empty = self.draft.text(field).is_empty();
        let range = format!("{}–{}", control.min, control.max);
        let caption = match &control.default_hint {
            Some(hint) => format!("{range} · default {hint}"),
            None => range,
        };
        let cell = if index == 0 {
            div().w_full()
        } else {
            div().flex_1().min_w(px(210.))
        };
        cell.flex()
            .flex_col()
            .gap(px(6.))
            .pt(px(4.))
            .pb(px(8.))
            .border_b_1()
            .border_color(theme.line)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(theme.text)
                            .child(NUMBER_LABELS[index]),
                    )
                    .child(flat_button(
                        theme,
                        SharedString::from(format!("model-settings-clear-{index}")),
                        if empty { "Default" } else { "Reset" },
                        false,
                        editable && !empty,
                        11.,
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.clear_field(field, cx)),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .w(px(120.))
                            .child(input_box(theme, self.input(field), 32.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(theme.muted)
                            .child(caption),
                    ),
            )
    }

    fn format_choice(
        &self,
        theme: Theme,
        choice: Format,
        label: &'static str,
        editable: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        flat_button(
            theme,
            SharedString::from(format!("model-settings-format-{label}")),
            label,
            self.draft.format == choice,
            editable,
            13.,
            cx.listener(move |this, _: &ClickEvent, _, cx| this.set_format(choice, cx)),
        )
    }

    /// "Control details": the two rules the form enforces, shown on request.
    fn details(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let open = self.details_open;
        let summary = div()
            .id("model-settings-details")
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .child(icons::icon(
                if open {
                    icons::CHEVRON_DOWN
                } else {
                    icons::CHEVRON_RIGHT
                },
                px(12.),
                theme.muted,
            ))
            .child("Control details")
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.details_open = !this.details_open;
                cx.notify();
            }));
        let mut details = div()
            .mt(px(12.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(theme.muted)
            .child(summary);
        if open {
            details = details
                .child(div().child(
                    "Only settings this model supports are shown. Changes apply to new runs.",
                ))
                .child(div().child("Set Temperature or Top P, not both."));
        }
        details
    }

    /// The actions under the form. While the settings load, only Cancel is offered.
    pub(super) fn footer(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let cancel = flat_button(
            theme,
            "model-settings-cancel",
            "Cancel",
            false,
            !self.pending,
            13.,
            cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ModelSettingsEvent::Close)),
        );
        let row = div()
            .mt(px(12.))
            .pt(px(10.))
            .border_t_1()
            .border_color(theme.line)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.));
        if self.view.is_none() {
            return row.child(cancel);
        }
        let can_edit = self.can_edit(cx);
        let save_label = if self.pending { "Saving…" } else { "Save" };
        let save = save_button(
            theme,
            save_label,
            can_edit,
            cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx)),
        );
        row.child(flat_button(
            theme,
            "model-settings-reset-all",
            "Reset all",
            false,
            can_edit,
            13.,
            cx.listener(|this, _: &ClickEvent, _, cx| this.reset_all(cx)),
        ))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(cancel)
                .child(save),
        )
    }
}

fn verbosity_label(choice: Verbosity) -> &'static str {
    match choice {
        Verbosity::Low => "Concise",
        Verbosity::Medium => "Balanced",
        Verbosity::High => "Detailed",
    }
}

/// A text button or a segment. A disabled one is dimmed; its action checks the state.
fn flat_button(
    theme: Theme,
    id: impl Into<ElementId>,
    label: &'static str,
    selected: bool,
    enabled: bool,
    size: f32,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .min_h(px(32.))
        .px(px(9.))
        .py(px(5.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size))
        .line_height(px(size + 5.))
        .text_color(if selected {
            theme.text
        } else {
            theme.secondary
        })
        .when(selected, |button| button.bg(theme.selected))
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(move |style| style.bg(theme.hover).text_color(theme.text))
        })
        .when(!enabled, |button| button.opacity(0.6))
        .on_click(on_click)
        .child(label)
}

/// The filled primary button that saves.
fn save_button(
    theme: Theme,
    label: &'static str,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id("model-settings-save")
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .text_size(px(13.))
        .bg(theme.primary)
        .text_color(theme.on_primary)
        .when(enabled, |button| button.cursor_pointer())
        .when(!enabled, |button| button.opacity(0.6))
        .on_click(on_click)
        .child(label)
}

/// The switch for "Use saved model default": a pill whose knob sits right when it is on.
fn switch(
    theme: Theme,
    on: bool,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id("model-settings-inherit")
        .w(px(32.))
        .h(px(18.))
        .px(px(2.))
        .rounded(px(9.))
        .flex()
        .items_center()
        .bg(if on { theme.secondary } else { theme.line })
        .when(on, |track| track.justify_end())
        .when(enabled, |track| track.cursor_pointer())
        .when(!enabled, |track| track.opacity(0.6))
        .on_click(on_click)
        .child(div().w(px(14.)).h(px(14.)).rounded(px(7.)).bg(theme.raised))
}

/// The bordered group a set of segments sits in.
fn segments(theme: Theme) -> Div {
    div()
        .flex()
        .flex_wrap()
        .gap(px(2.))
        .p(px(3.))
        .rounded(px(9.))
        .border_1()
        .border_color(theme.line)
        .bg(theme.input)
}

/// A label on the left and its control on the right, as the web's setting rows.
fn setting_line(theme: Theme, label: &'static str, control: impl IntoElement) -> impl IntoElement {
    div()
        .min_h(px(40.))
        .py(px(6.))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(
            div()
                .text_size(px(13.))
                .line_height(px(18.))
                .text_color(theme.text)
                .child(label),
        )
        .child(control)
}

fn note(theme: Theme, text: impl IntoElement) -> impl IntoElement {
    div()
        .py(px(4.))
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(theme.muted)
        .child(text)
}

fn alert(theme: Theme, text: impl IntoElement) -> impl IntoElement {
    div()
        .mt(px(8.))
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(theme.danger)
        .child(text)
}

/// A labelled text input, as the web's schema and stop fields.
fn text_field(
    theme: Theme,
    label: &'static str,
    input: Entity<TextInput>,
    min_height: f32,
) -> impl IntoElement {
    div()
        .py(px(4.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(theme.secondary)
                .child(label),
        )
        .child(input_box(theme, input, min_height))
}

/// The bordered box a text input sits in.
fn input_box(theme: Theme, input: Entity<TextInput>, min_height: f32) -> impl IntoElement {
    div()
        .min_h(px(min_height))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(7.))
        .border_1()
        .border_color(theme.line)
        .bg(theme.input)
        .child(input)
}
