//! How the panel is drawn: the tabs with their live counts, the search, the rows (a running one
//! ends in the square Stop), an opened shell's or script's detail, and the keys in the footer.
use super::*;
use crate::composer::input;

/// A key's cap in the footer.
fn kbd(label: &'static str, theme: Theme) -> gpui::Div {
    div()
        .flex_none()
        .min_w(px(16.))
        .h(px(17.))
        .mr(px(2.))
        .px(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(theme.line)
        .bg(theme.hover)
        .text_size(px(10.))
        .line_height(px(15.))
        .text_color(theme.muted)
        .child(label)
}

/// The square Stop at a running row's end: the mouse's Ctrl+D.
fn stop_square(id: impl Into<gpui::ElementId>, theme: Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(22.))
        .ml(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .border_1()
        .border_color(theme.line)
        .text_color(theme.secondary)
        .hover(move |style| style.bg(theme.hover))
        .cursor_pointer()
        .child(
            div()
                .size(px(14. / 24. * 10.))
                .rounded(px(1.))
                .bg(theme.secondary),
        )
        .tooltip(crate::tooltip::text("Stop"))
}

fn source_line(number: usize, tokens: &[(Option<Syntax>, String)], theme: Theme) -> AnyElement {
    let text: String = tokens.iter().map(|(_, text)| text.as_str()).collect();
    let runs = tokens
        .iter()
        .map(|(kind, text)| {
            let mut face = gpui::font(theme.mono);
            let color = match kind {
                Some(Syntax::Keyword | Syntax::Type) => theme.purple,
                Some(Syntax::String | Syntax::Number) => theme.warning,
                Some(Syntax::Function) => {
                    face.weight = FontWeight::MEDIUM;
                    theme.text
                }
                Some(Syntax::Comment) => theme.muted,
                None => theme.secondary,
            };
            TextRun {
                len: text.len(),
                font: face,
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }
        })
        .collect::<Vec<_>>();
    div()
        .flex()
        .min_h(px(19.))
        .child(
            div()
                .flex_none()
                .w(px(22.))
                .text_color(theme.muted)
                .child(number.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(StyledText::new(SharedString::from(text)).with_runs(runs)),
        )
        .into_any_element()
}

/// A detail's code or output block.
fn block(id: &'static str, theme: Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .max_h(px(BLOCK_MAX))
        .overflow_y_scroll()
        .py(px(8.))
        .px(px(10.))
        .rounded(px(6.))
        .bg(theme.input)
        .text_color(theme.secondary)
        .font_family(theme.mono)
        .text_size(px(12.))
        .line_height(px(19.))
}

fn label(text: impl Into<SharedString>, note: impl Into<SharedString>, theme: Theme) -> gpui::Div {
    div()
        .flex()
        .gap(px(8.))
        .mt(px(10.))
        .mb(px(4.))
        .text_size(px(12.))
        .text_color(theme.secondary)
        .child(text.into())
        .child(div().text_color(theme.muted).child(note.into()))
}

impl BackgroundPanel {
    fn head(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let counts = self.counts();
        let tabs = TABS.iter().zip(counts).map(|((tab, name), count)| {
            let tab = *tab;
            let selected = self.tab == tab;
            div()
                .id(SharedString::from(format!("background-tab-{name}")))
                .h(px(26.))
                .px(px(9.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(7.))
                .border_1()
                .border_color(if selected {
                    theme.line
                } else {
                    gpui::transparent_black()
                })
                .when(selected, |tab| tab.bg(theme.content))
                .text_size(px(12.5))
                .text_color(if selected {
                    theme.text
                } else {
                    theme.secondary
                })
                .cursor_pointer()
                .child(*name)
                .children((count > 0).then(|| {
                    div()
                        .min_w(px(16.))
                        .px(px(4.))
                        .rounded(px(8.))
                        .bg(theme.selected)
                        .text_color(theme.secondary)
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .flex()
                        .justify_center()
                        .child(count.to_string())
                }))
                .on_click(cx.listener(move |panel, _: &ClickEvent, window, cx| {
                    panel.set_tab(tab, cx);
                    window.focus(&panel.focus);
                }))
        });
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded(px(9.))
                    .bg(theme.hover)
                    .children(tabs),
            )
            .child(
                div()
                    .id("background-esc")
                    .ml_auto()
                    .h(px(22.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .border_1()
                    .border_color(theme.line)
                    .bg(theme.hover)
                    .text_size(px(11.))
                    .text_color(theme.muted)
                    .cursor_pointer()
                    .child("esc")
                    .on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(BackgroundEvent::Close)),
                    ),
            )
    }

    fn search_row(&self, theme: Theme) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(30.))
            .mt(px(8.))
            .mb(px(4.))
            .px(px(10.))
            .border_1()
            .border_color(theme.line)
            .rounded(px(8.))
            .child(icons::icon(icons::SEARCH, px(14.), theme.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.))
                    .text_color(theme.text)
                    .child(self.search.clone()),
            )
    }

    fn row(&self, index: usize, row: Row, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let selected = index == self.selected;
        let mark = match (&row.kind, row.running()) {
            (RowKind::Main, _) => {
                Some(icons::icon(icons::CHAT, px(14.), theme.muted).into_any_element())
            }
            (RowKind::More { .. }, _) => None,
            (_, true) => Some(crate::motion::spinner(
                SharedString::from(format!("background-spin-{index}")),
                theme.secondary,
                theme.motion,
            )),
            (RowKind::Agent { .. }, false) => {
                Some(icons::icon(icons::AGENT, px(14.), theme.muted).into_any_element())
            }
            (RowKind::Shell { .. }, false) => {
                Some(icons::icon(icons::LU_TERMINAL, px(14.), theme.muted).into_any_element())
            }
            (RowKind::Script(_), false) => {
                Some(icons::icon(icons::CODE, px(14.), theme.muted).into_any_element())
            }
        };
        let name_color = if row.current {
            theme.accent
        } else {
            theme.text
        };
        let text = match &row.kind {
            RowKind::More { .. } => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(theme.muted)
                .child(row.title.clone()),
            RowKind::Shell { .. } => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(theme.mono)
                .text_size(px(12.))
                .text_color(theme.text)
                .child(row.title.clone()),
            _ => div()
                .flex_1()
                .min_w_0()
                .flex()
                .overflow_hidden()
                .child(
                    div()
                        .flex_none()
                        .max_w_full()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(name_color)
                        .child(row.title.clone()),
                )
                .children(
                    (!row.detail.is_empty() || row.kind == RowKind::Main).then(|| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .whitespace_nowrap()
                            .text_color(theme.muted)
                            .child(format!(
                                "\u{a0}· {}",
                                if row.detail.is_empty() {
                                    "New chat"
                                } else {
                                    row.detail.as_str()
                                }
                            ))
                    }),
                ),
        };
        let state = row.state_label();
        let failed = row.state == Some(JobState::Failed);
        let stoppable = row.running()
            && match &row.kind {
                RowKind::Agent { run_id, .. } => run_id.is_some(),
                RowKind::Shell { .. } | RowKind::Script(_) => true,
                _ => false,
            };
        let stopping = match &row.kind {
            RowKind::Agent {
                run_id: Some(run_id),
                ..
            } => self.stopping.contains(run_id),
            RowKind::Shell { id, .. } => self.stopping.contains(id),
            RowKind::Script(request) => self.stopping.contains(&request.call_id),
            _ => false,
        };
        let stop_row = row.clone();
        let open_row = row.clone();
        div()
            .id(("background-row", index))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(32.))
            .pl(px(if self.tab == BackgroundTab::Subagents {
                10. + row.depth as f32 * 18.
            } else {
                8.
            }))
            .pr(px(8.))
            .rounded(px(7.))
            .when(selected, |row| row.bg(theme.hover))
            .cursor_pointer()
            .on_hover(cx.listener(move |panel, hovered: &bool, _, cx| {
                if *hovered && panel.selected != index {
                    panel.selected = index;
                    cx.notify();
                }
            }))
            .on_click(
                cx.listener(move |panel, _: &ClickEvent, _, cx| {
                    panel.open_row(open_row.clone(), cx)
                }),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(16.))
                    .flex()
                    .justify_center()
                    .children(mark),
            )
            .child(text)
            .children((!state.is_empty()).then(|| {
                div()
                    .flex_none()
                    .font_family(theme.mono)
                    .text_size(px(11.))
                    .text_color(if failed {
                        theme.danger
                    } else if row.running() {
                        theme.text
                    } else {
                        theme.muted
                    })
                    .child(state)
            }))
            .children((stoppable && !stopping).then(|| {
                stop_square(("background-stop", index), theme)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |panel, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        panel.stop_row(&stop_row, cx);
                    }))
            }))
            .into_any_element()
    }

    fn list(&mut self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows();
        if self.selected >= rows.len() {
            self.selected = rows.len().saturating_sub(1);
        }
        if std::mem::take(&mut self.reveal) && !rows.is_empty() {
            self.scroll.scroll_to_item(self.selected);
        }
        let empty = rows.is_empty().then(|| {
            div().py(px(10.)).px(px(8.)).text_color(theme.muted).child(
                if !self.query.trim().is_empty() {
                    "Nothing matches."
                } else if self.retired {
                    "Nothing here yet."
                } else if self.tab == BackgroundTab::Shells {
                    "No commands running."
                } else {
                    "No scripts running."
                },
            )
        });
        let rows = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| self.row(index, row, theme, cx))
            .collect::<Vec<_>>();
        div()
            .id("background-rows")
            .debug_selector(|| "background-rows".into())
            .flex()
            .flex_col()
            .max_h(px(ROWS_MAX))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(rows)
            .children(empty)
    }

    fn detail(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let detail = self.detail.as_ref()?;
        let row = self.detail_row();
        let title = row
            .as_ref()
            .map(|row| row.title.clone())
            .unwrap_or_default();
        let running = row.as_ref().is_some_and(Row::running);
        let state = row.as_ref().and_then(|row| row.state).map(|state| {
            let mut label = state.label().to_owned();
            if let Some(seconds) = row.as_ref().and_then(|row| row.seconds).filter(|_| running) {
                label.push_str(" · ");
                label.push_str(&elapsed(seconds));
            }
            label
        });
        let stopping = match detail {
            Detail::Shell(output) => self.stopping.contains(&output.id),
            Detail::Script { request, .. } => self.stopping.contains(&request.call_id),
        };
        let stop_row = row.clone();
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(30.))
            .child(
                div()
                    .id("background-back")
                    .flex_none()
                    .h(px(24.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .text_color(theme.secondary)
                    .hover(move |style| style.bg(theme.hover))
                    .cursor_pointer()
                    .child(icons::icon(icons::SET_BACK, px(13.), theme.secondary))
                    .child("Back")
                    .on_click(cx.listener(|panel, _: &ClickEvent, window, cx| {
                        panel.close_detail(window, cx)
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .children(state.map(|state| {
                div()
                    .flex_none()
                    .font_family(theme.mono)
                    .text_size(px(11.))
                    .text_color(match row.as_ref().and_then(|row| row.state) {
                        Some(JobState::Running) => theme.text,
                        Some(JobState::Failed) => theme.danger,
                        _ => theme.muted,
                    })
                    .child(state)
            }))
            .children((running && !stopping).then(|| {
                crate::settings::layout::outline_button("background-detail-stop", "Stop", theme)
                    .on_click(cx.listener(move |panel, _: &ClickEvent, _, cx| {
                        if let Some(row) = &stop_row {
                            panel.stop_row(row, cx);
                        }
                    }))
            }));
        let body =
            match detail {
                Detail::Script { request, source } => {
                    let script = self
                        .scripts
                        .iter()
                        .find(|script| script.call_id == request.call_id);
                    let mut out = Vec::new();
                    for call in script
                        .map(|script| script.calls.as_slice())
                        .unwrap_or_default()
                    {
                        let failed = call.ok == Some(false);
                        let mark = match call.ok {
                            Some(true) => "✓",
                            Some(false) => "✕",
                            None => "…",
                        };
                        let target = call.target.as_deref().unwrap_or_default();
                        let result = call
                            .result
                            .as_deref()
                            .map(|result| format!(" → {result}"))
                            .unwrap_or_default();
                        out.push(
                            div()
                                .when(failed, |line| line.text_color(theme.danger))
                                .child(format!("{mark} {}({target}){result}", call.method))
                                .into_any_element(),
                        );
                    }
                    if let Some(result) = script
                        .filter(|_| !running)
                        .and_then(|script| script.result.clone())
                    {
                        out.push(div().child(result).into_any_element());
                    }
                    div()
                        .flex()
                        .flex_col()
                        .when(!source.is_empty(), |body| {
                            body.child(label("Source", format!("{RUNTIME} · read-only"), theme))
                                .child(block("background-source", theme).children(
                                    source.iter().enumerate().map(|(index, tokens)| {
                                        source_line(index + 1, tokens, theme)
                                    }),
                                ))
                        })
                        .child(label(
                            if running { "Output so far" } else { "Result" },
                            "",
                            theme,
                        ))
                        .child(block("background-result", theme).children(out))
                        .into_any_element()
                }
                Detail::Shell(output) => {
                    let job = self.shells.iter().find(|job| job.id == output.id);
                    let note = if output.missing {
                        String::new()
                    } else if output.status == "running" {
                        "live".to_owned()
                    } else {
                        output
                            .exit_code
                            .map_or_else(String::new, |code| format!("exit {code}"))
                    };
                    let mut text = format!(
                        "$ {}",
                        job.map(|job| job.command.as_str()).unwrap_or_default()
                    );
                    if output.missing {
                        text.push('\n');
                        text.push_str(OUTPUT_GONE);
                    } else {
                        for line in &output.lines {
                            text.push('\n');
                            text.push_str(line);
                        }
                        while text.ends_with('\n') {
                            text.pop();
                        }
                    }
                    div()
                        .flex()
                        .flex_col()
                        .child(label(
                            job.map(|job| job.cwd.clone()).unwrap_or_default(),
                            note,
                            theme,
                        ))
                        .child(
                            block("background-output", theme)
                                .track_scroll(&self.output_scroll)
                                .child(text),
                        )
                        .into_any_element()
                }
            };
        Some(
            div()
                .flex()
                .flex_col()
                .min_h_0()
                .child(head)
                .child(body)
                .into_any_element(),
        )
    }

    fn foot(&self, theme: Theme) -> impl IntoElement {
        let hint = |keys: &[&'static str], word: &'static str| {
            div()
                .mr(px(10.))
                .flex()
                .items_center()
                .children(keys.iter().map(|key| kbd(key, theme)))
                .child(div().ml(px(2.)).child(word))
        };
        div()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .mt(px(8.))
            .pt(px(8.))
            .border_t_1()
            .border_color(theme.line)
            .text_size(px(11.5))
            .text_color(theme.muted)
            .child(hint(&["↑", "↓"], "select"))
            .child(hint(&["↑"], "at the top: back to message"))
            .child(hint(&["←", "→"], "tabs"))
            .child(hint(&["Enter"], "open"))
            .child(hint(&["Ctrl", "D"], "stop"))
            .child(
                hint(
                    &["Ctrl", "A"],
                    if self.retired {
                        "hide retired"
                    } else {
                        "show retired"
                    },
                )
                .when(self.retired, |hint| hint.text_color(theme.text)),
            )
            .child(hint(&["Esc"], "back"))
    }
}

impl Render for BackgroundPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let content = match self.detail(theme, cx) {
            Some(detail) => detail,
            None => div()
                .flex()
                .flex_col()
                .child(self.head(theme, cx))
                .child(self.search_row(theme))
                .child(self.list(theme, cx))
                .into_any_element(),
        };
        div()
            .id("background-work")
            .debug_selector(|| "background-work".into())
            .track_focus(&self.focus)
            .key_context("BackgroundWork")
            .flex()
            .flex_col()
            .min_h_0()
            .text_size(px(13.))
            .text_color(theme.text)
            .capture_key_down(cx.listener(Self::on_key))
            .capture_action(cx.listener(|panel, _: &input::MoveDown, window, cx| {
                panel.capture_key(PanelKey::Down, window, cx)
            }))
            .capture_action(cx.listener(|panel, _: &input::MoveUp, window, cx| {
                panel.capture_key(PanelKey::Up, window, cx)
            }))
            .capture_action(cx.listener(|panel, _: &input::MoveLeft, window, cx| {
                panel.capture_key(PanelKey::Left, window, cx)
            }))
            .capture_action(cx.listener(|panel, _: &input::MoveRight, window, cx| {
                panel.capture_key(PanelKey::Right, window, cx)
            }))
            .capture_action(cx.listener(|panel, _: &input::Submit, window, cx| {
                panel.capture_key(PanelKey::Open, window, cx)
            }))
            .capture_action(cx.listener(|panel, _: &input::SelectAllText, window, cx| {
                panel.capture_key(PanelKey::Retired, window, cx)
            }))
            .child(content)
            .child(self.foot(theme))
    }
}
