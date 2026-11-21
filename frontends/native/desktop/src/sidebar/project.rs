//! The sidebar's directory-backed project form. Creating never selects or moves a chat.
use super::*;
use crate::composer::input::{InputEvent, TextInput};
use crate::settings::layout::{input_box, primary_button_off};
use gpui::{FocusHandle, Focusable, KeyDownEvent};

pub(super) struct ProjectDraft {
    name: Entity<TextInput>,
    folder: Entity<TextInput>,
    busy: bool,
    failed: bool,
    focus_pending: bool,
    focus: FocusHandle,
    cancel: FocusHandle,
    create: FocusHandle,
    _changes: Vec<Subscription>,
}

pub(super) fn can_create(name: &str, folder: &str, busy: bool) -> bool {
    !busy && !name.trim().is_empty() && !folder.trim().is_empty()
}

impl Sidebar {
    pub(crate) fn new_project(&mut self, cx: &mut Context<Self>) {
        if self.creating.is_some() {
            return;
        }
        let name = cx.new(|cx| TextInput::new(cx, "", false, false));
        let folder = cx.new(|cx| TextInput::new(cx, "~/projects/kanto", false, false));
        let changes = [&name, &folder]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |sidebar, _, event: &InputEvent, cx| {
                    match event {
                        InputEvent::Changed => {
                            if let Some(draft) = &mut sidebar.creating {
                                draft.failed = false;
                            }
                        }
                        InputEvent::Submit => sidebar.create_project(cx),
                        _ => {}
                    }
                    cx.notify();
                })
            })
            .collect();
        self.creating = Some(ProjectDraft {
            name,
            folder,
            busy: false,
            failed: false,
            focus_pending: true,
            focus: cx.focus_handle(),
            cancel: cx.focus_handle(),
            create: cx.focus_handle(),
            _changes: changes,
        });
        cx.notify();
    }

    pub(crate) fn creating_project(&self) -> bool {
        self.creating.is_some()
    }

    fn close_project(&mut self, cx: &mut Context<Self>) {
        if self.creating.as_ref().is_some_and(|draft| draft.busy) {
            return;
        }
        self.creating = None;
        cx.notify();
    }

    fn create_project(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.creating else {
            return;
        };
        let name = draft.name.read(cx).text().trim().to_owned();
        let folder = draft.folder.read(cx).text().trim().to_owned();
        if !can_create(&name, &folder, draft.busy) {
            return;
        }
        draft.busy = true;
        draft.failed = false;
        let identity = draft.name.entity_id();
        let connection = self.session.connection.clone();
        net::run(
            cx,
            async move {
                connection
                    .create_project(name, Some(folder))
                    .await
                    .map_err(|error| error.to_string())
            },
            move |sidebar, result, cx| {
                let Some(draft) = sidebar
                    .creating
                    .as_mut()
                    .filter(|draft| draft.name.entity_id() == identity)
                else {
                    return;
                };
                draft.busy = false;
                if result.is_ok() {
                    sidebar.creating = None;
                    sidebar.reload(cx);
                } else {
                    draft.failed = true;
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    pub(super) fn project_dialog(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.creating.is_none() {
            if let Some(focus) = self.project_return_focus.take() {
                window.focus(&focus);
            }
            return None;
        }
        let draft = self.creating.as_mut().unwrap();
        if std::mem::take(&mut draft.focus_pending) {
            self.project_return_focus = window.focused(cx);
            window.focus(&draft.name.read(cx).focus_handle(cx));
        }
        let enabled = can_create(
            draft.name.read(cx).text(),
            draft.folder.read(cx).text(),
            draft.busy,
        );
        let mut stops = vec![
            draft.name.read(cx).focus_handle(cx),
            draft.folder.read(cx).focus_handle(cx),
            draft.cancel.clone(),
        ];
        if enabled {
            stops.push(draft.create.clone());
        }
        let cancel = draft.cancel.clone();
        let create = draft.create.clone();
        let mut body = div().flex().flex_col().gap(px(12.));
        for (label, input, mono) in [
            ("Name", draft.name.clone(), false),
            ("Folder", draft.folder.clone(), true),
        ] {
            let field_focus = input.read(cx).focus_handle(cx);
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.secondary)
                            .child(label),
                    )
                    .child(
                        input_box(input, theme)
                            .id(SharedString::from(format!("project-{label}")))
                            .when(field_focus.is_focused(window), |field| {
                                field.border_color(theme.secondary)
                            })
                            .cursor(gpui::CursorStyle::IBeam)
                            .on_mouse_down(gpui::MouseButton::Left, move |_, window, _| {
                                window.focus(&field_focus);
                            })
                            .when(mono, |field| field.font_family(theme.mono)),
                    ),
            );
        }
        if draft.failed {
            body = body.child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.danger)
                    .child("Couldn't save the project."),
            );
        }
        let create_button = if enabled {
            primary_button("sidebar-project-create", "Create project", theme)
                .track_focus(&draft.create)
                .focus(move |style| style.bg(theme.secondary))
                .on_click(cx.listener(|sidebar, _: &ClickEvent, _, cx| sidebar.create_project(cx)))
                .into_any_element()
        } else {
            primary_button_off("sidebar-project-create", "Create project", theme).into_any_element()
        };
        let footer = div()
            .flex()
            .flex_row()
            .justify_end()
            .gap(px(8.))
            .child(
                outline_button("sidebar-project-cancel", "Cancel", theme)
                    .track_focus(&draft.cancel)
                    .focus(move |style| style.bg(theme.hover))
                    .on_click(
                        cx.listener(|sidebar, _: &ClickEvent, _, cx| sidebar.close_project(cx)),
                    ),
            )
            .child(create_button);
        let focus = draft.focus.clone();
        let modal = crate::settings::modal::render(
            "Create project",
            body,
            footer,
            theme,
            window,
            cx,
            Self::close_project,
        );
        Some(
            div()
                .track_focus(&focus)
                .on_key_down(
                    cx.listener(move |sidebar, event: &KeyDownEvent, window, cx| {
                        match event.keystroke.key.as_str() {
                            "tab" => {
                                let current = stops
                                    .iter()
                                    .position(|focus| focus.is_focused(window))
                                    .unwrap_or(0);
                                let step = if event.keystroke.modifiers.shift {
                                    stops.len() - 1
                                } else {
                                    1
                                };
                                window.focus(&stops[(current + step) % stops.len()]);
                            }
                            "escape" => sidebar.close_project(cx),
                            "enter" | "space" if cancel.is_focused(window) => {
                                sidebar.close_project(cx)
                            }
                            "enter" | "space" if create.is_focused(window) => {
                                sidebar.create_project(cx)
                            }
                            _ => return,
                        }
                        cx.stop_propagation();
                    }),
                )
                .child(modal)
                .into_any_element(),
        )
    }
}
