//! Settings › Chat: the composer, and how a transcript shows tool calls, thinking and
//! codemode scripts, over a preview drawn by the chat's own row code.

use super::{
    general::with_feedback,
    layout::{card, group, page, row, row_text, segment, segments, switch},
    prefs, Settings,
};
use crate::chat::transcript::tool_preview;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, ClickEvent, Context, Div};
use kanto_contracts::device_preferences::{
    CodemodeCallView, SendShortcut, ThinkingView, ToolCallView,
};
use kanto_contracts::tools::{ToolPresentation, ToolPresentationKind};
use kanto_frontend_shared::conversations::run_projection::{ToolCall, ToolStatus};

const SAVE_ERROR: &str = "Couldn't save the chat settings. Try again.";

pub fn render(settings: &Settings, theme: Theme, cx: &mut Context<Settings>) -> impl IntoElement {
    let current = prefs::current();
    let feedback = &settings.preference_feedback;
    let send = choices(
        "send-with",
        &[
            (SendShortcut::Enter, "Enter"),
            (SendShortcut::ControlEnter, "Ctrl+Enter"),
        ],
        current.send_shortcut,
        |prefs, value| prefs.send_shortcut = value,
        theme,
        cx,
    );
    let composer =
        card(theme)
            .child(with_feedback(
                false,
                row(theme, false)
                    .child(row_text("Send with", "", theme))
                    .child(send),
                feedback,
                "send-with",
                theme,
            ))
            .when(crate::composer::clipboard_files::available(), |card| {
                card.child(with_feedback(
                    false,
                    row(theme, false)
                        .child(row_text("Paste files as attachments", "", theme))
                        .child(switch("paste-files", current.paste_files, theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                let mut next = prefs::current();
                                next.paste_files = !next.paste_files;
                                this.save_preference("paste-files", SAVE_ERROR, next, cx);
                            }),
                        )),
                    feedback,
                    "paste-files",
                    theme,
                ))
            })
            .child(composer_toggle(
                "composer-bottom",
                "Composer at the bottom",
                "Also in empty chats",
                current.composer_bottom,
                |prefs| &mut prefs.composer_bottom,
                theme,
                cx,
            ))
            .child(composer_toggle(
                "composer-motion",
                "Composer motion",
                "",
                current.composer_motion,
                |prefs| &mut prefs.composer_motion,
                theme,
                cx,
            ))
            .child(with_feedback(
                true,
                row(theme, true)
                    .child(row_text("Copy buttons", "", theme))
                    .child(switch("copy-actions", current.allow_copy, theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            let current = prefs::current();
                            this.save_preference(
                                "copy-actions",
                                SAVE_ERROR,
                                prefs::Prefs {
                                    allow_copy: !current.allow_copy,
                                    ..current
                                },
                                cx,
                            );
                        }),
                    )),
                feedback,
                "copy-actions",
                theme,
            ));
    let tools = choices(
        "tool-calls",
        &[
            (ToolCallView::Full, "Full"),
            (ToolCallView::Minimal, "Minimal"),
            (ToolCallView::Compressed, "Compressed"),
        ],
        current.tool_calls,
        |prefs, value| prefs.tool_calls = value,
        theme,
        cx,
    );
    let thinking = choices(
        "thinking",
        &[
            (ThinkingView::Compressed, "Compressed"),
            (ThinkingView::Compact, "Compact"),
            (ThinkingView::Full, "Full"),
        ],
        current.thinking,
        |prefs, value| prefs.thinking = value,
        theme,
        cx,
    );
    let codemode = choices(
        "codemode-calls",
        &[
            (CodemodeCallView::Tools, "Tools"),
            (CodemodeCallView::Script, "Script"),
        ],
        current.codemode_calls,
        |prefs, value| prefs.codemode_calls = value,
        theme,
        cx,
    );
    let transcript = card(theme)
        .child(with_feedback(
            false,
            row(theme, false)
                .child(row_text("Tool calls", "", theme))
                .child(tools),
            feedback,
            "tool-calls",
            theme,
        ))
        .child(with_feedback(
            false,
            row(theme, false)
                .child(row_text("Thinking", "", theme))
                .child(thinking),
            feedback,
            "thinking",
            theme,
        ))
        .child(with_feedback(
            true,
            row(theme, true)
                .child(row_text("Codemode calls", "", theme))
                .child(codemode),
            feedback,
            "codemode-calls",
            theme,
        ))
        .child(
            div()
                .px(px(14.))
                .pt(px(8.))
                .pb(px(12.))
                .border_t_1()
                .border_color(theme.line)
                .child(tool_preview(
                    theme,
                    current.tool_calls,
                    current.codemode_calls,
                    preview_calls(),
                )),
        );
    page()
        .child(group("Composer", composer))
        .child(group("Transcript", transcript))
}

fn composer_toggle(
    id: &'static str,
    label: &'static str,
    caption: &'static str,
    enabled: bool,
    field: fn(&mut prefs::Prefs) -> &mut bool,
    theme: Theme,
    cx: &mut Context<Settings>,
) -> Div {
    row(theme, false)
        .child(row_text(label, caption, theme))
        .child(switch(id, enabled, theme).on_click(cx.listener(
            move |this, _: &ClickEvent, _, cx| {
                let mut next = prefs::current();
                let value = field(&mut next);
                *value = !*value;
                this.save_preference(id, SAVE_ERROR, next, cx);
            },
        )))
}

/// A segmented choice that saves the picked value.
fn choices<V: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(V, &'static str)],
    selected: V,
    set: fn(&mut prefs::Prefs, V),
    theme: Theme,
    cx: &mut Context<Settings>,
) -> Div {
    let mut group = segments(theme);
    for (index, (value, label)) in options.iter().copied().enumerate() {
        group = group.child(
            segment((id, index), label, value == selected, theme).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    let mut next = prefs::current();
                    set(&mut next, value);
                    this.save_preference(id, SAVE_ERROR, next, cx);
                },
            )),
        );
    }
    group
}

// Preview samples for Settings only: a read, a patch and a test run, and the script that
// made them. They are the only sample rows in the app.
const PREVIEW_PATH: &str = "research/pipeline.py";
const PREVIEW_BEFORE: &str = "def window(rows):\n    return rows[-7:]\n";
const PREVIEW_AFTER: &str = "def window(rows):\n    if len(rows) < 7:\n        raise ValueError(\"incomplete window\")\n    return rows[-7:]\n";
const PREVIEW_TEST: &str = "bun test v1.3.4\n\ntests/pipeline.test.ts:\n✓ keeps the last seven rows\n✓ rejects an incomplete window\n✓ keeps citations with each claim\n✓ lists both sources when they disagree\n\n 4 pass\n 0 fail\nRan 4 tests across 1 file. [182ms]";
const PREVIEW_SCRIPT: &str = "const source = await file.read(\"research/pipeline.py\");\nawait file.patch(\"research/pipeline.py\", guard(source));\nreturn (await shell.execute(\"bun test\")).summary;";
const PREVIEW_EXEC: &str = "preview";

fn preview_call(
    id: &str,
    name: &str,
    presentation: ToolPresentation,
    details: String,
    duration_ms: u64,
) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        title: presentation.title.clone(),
        target: presentation.target.clone(),
        presentation_json: serde_json::to_string(&ToolPresentation {
            duration_ms: Some(duration_ms),
            ..presentation
        })
        .ok(),
        arguments_json: "{}".into(),
        details,
        success: true,
        status: ToolStatus::Succeeded,
        duration_ms: Some(duration_ms),
    }
}

/// The script, then the three calls it made. The codemode view shows one or the other.
pub(super) fn preview_calls() -> Vec<ToolCall> {
    let made = |kind, title: &str, target: &str, method: &str| ToolPresentation {
        kind,
        title: title.into(),
        target: Some(target.into()),
        parent_call_id: Some(PREVIEW_EXEC.into()),
        script_method: Some(method.into()),
        ..Default::default()
    };
    // The read is recorded as file_read records it, so Full shows the file panel.
    let read = format!(
        "Read file, lines 1-{}. EOF.\n{}",
        PREVIEW_BEFORE.lines().count(),
        PREVIEW_BEFORE
            .lines()
            .enumerate()
            .map(|(index, line)| format!("{}: {line}\n", index + 1))
            .collect::<String>()
    );
    let audit = serde_json::json!({
        "version": 1,
        "code": PREVIEW_SCRIPT,
        "model": { "text": "4 pass, 0 fail" },
        "calls": [],
    });
    vec![
        preview_call(
            PREVIEW_EXEC,
            "exec",
            ToolPresentation {
                kind: ToolPresentationKind::Command,
                title: "Run code".into(),
                target: PREVIEW_SCRIPT.lines().next().map(str::to_owned),
                ..Default::default()
            },
            audit.to_string(),
            1800,
        ),
        preview_call(
            "preview:js:1",
            "file_read",
            made(
                ToolPresentationKind::Read,
                "Read",
                PREVIEW_PATH,
                "file.read",
            ),
            read,
            100,
        ),
        preview_call(
            "preview:js:2",
            "file_patch",
            ToolPresentation {
                before: Some(PREVIEW_BEFORE.into()),
                after: Some(PREVIEW_AFTER.into()),
                ..made(
                    ToolPresentationKind::Edit,
                    "Edit",
                    PREVIEW_PATH,
                    "file.patch",
                )
            },
            String::new(),
            200,
        ),
        preview_call(
            "preview:js:3",
            "command_run",
            made(
                ToolPresentationKind::Command,
                "Run",
                "bun test",
                "shell.execute",
            ),
            PREVIEW_TEST.into(),
            1400,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_frontend_shared::presentation::{tool_output, tool_views};

    #[test]
    fn the_preview_read_is_recorded_as_a_real_read_page() {
        let calls = preview_calls();
        let page = tool_output::read_page(&calls[1].details).expect("a file_read page");
        assert_eq!(page.first_line, 1);
        assert_eq!(page.source, PREVIEW_BEFORE);
        assert!(!page.more);
    }

    #[test]
    fn the_preview_script_lists_the_methods_its_calls_used() {
        let calls = preview_calls();
        let script = tool_views::script(&calls[0], &calls[1..]);
        assert_eq!(script.code, PREVIEW_SCRIPT);
        assert_eq!(script.output, "4 pass, 0 fail");
        let names: Vec<_> = script.calls.iter().map(|call| call.name.as_str()).collect();
        assert_eq!(names, ["file.read", "file.patch", "shell.execute"]);
        assert!(calls[1..]
            .iter()
            .all(|call| tool_views::parent_call_id(call).as_deref() == Some(PREVIEW_EXEC)));
    }
}
