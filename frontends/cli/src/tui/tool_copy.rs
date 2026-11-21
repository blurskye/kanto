//! Explicit call + source clipboard targeting. No first-tool fallback, no
//! clipboard effect from rendering, and no retargeting after a stream revision.
use super::transcript::BlockTarget;
use super::*;
use crate::render::{display_text, ToolState};
use kanto_contracts::tools::project::ProjectToolDetails;

pub(super) struct CopyMenu {
    tab: TabId,
    target: ToolTarget,
    pub title: String,
    pub choices: Vec<Choice>,
    pub selected: usize,
    pub action_error: Option<&'static str>,
}
pub(super) struct Choice {
    pub label: String,
    pub detail: String,
    pub available: bool,
    source: ToolSource,
    refusal: Option<&'static str>,
}
pub(super) struct ClipboardRequest {
    pub text: String,
    pub label: String,
}
const COPY_LIMIT: usize = 1024 * 1024;
const COPY_PARTIAL: &str = "Couldn't copy. Try again.";
const COPY_LARGE: &str = "That's too much text to copy.";

impl CopyMenu {
    pub fn rows(&self) -> Vec<OverlayRow<'_>> {
        self.choices
            .iter()
            .map(|choice| OverlayRow {
                label: &choice.label,
                detail: &choice.detail,
                available: choice.available,
                group: "",
                trailing: "",
            })
            .collect()
    }
    pub fn capture(&self, tab: TabId) -> Option<(ToolTarget, ToolSource)> {
        self.belongs_to(tab)
            .then(|| (self.target.clone(), self.choices[self.selected].source))
    }
    pub fn belongs_to(&self, tab: TabId) -> bool {
        self.tab == tab
    }
}
impl TuiApp {
    /// Copy only the captured public source. Paging uses the same authorized
    /// client read as transcript history, never provider replay or display text.
    pub(super) fn copy_block(
        &mut self,
        target: BlockTarget,
        label: &'static str,
    ) -> anyhow::Result<()> {
        if !self.clipboard_copy
            || self
                .selected()
                .transcript
                .transcript
                .block_target(target.block)
                .as_ref()
                != Some(&target)
        {
            return Ok(());
        }
        if let Some(request) = self
            .selected()
            .transcript
            .transcript
            .next_content_request(target.block)
        {
            let Some(runtime) = self.state.runtime.clone() else {
                return Ok(());
            };
            let owner = self
                .sessions
                .capture_request(self.selected_id(), RequestKind::View)?;
            let sender = self.sender.clone();
            runtime.spawn(async move {
                let result = owner
                    .session
                    .connection()
                    .content_page(request.clone())
                    .await;
                let _ = sender.send(Completion::CopyContent(
                    owner, target, label, request, result,
                ));
            });
        } else if let Ok(ActionResult::Copy(text)) = self
            .selected()
            .transcript
            .transcript
            .action(TranscriptAction::CopyBlock(target))
        {
            if text.len() <= COPY_LIMIT {
                self.clipboard_request = Some(ClipboardRequest {
                    text,
                    label: label.into(),
                });
            }
        }
        Ok(())
    }

    pub(super) fn open_tool_copy(
        &mut self,
        target: ToolTarget,
        preferred: Option<ToolSource>,
    ) -> anyhow::Result<()> {
        if !self.clipboard_copy {
            return Ok(());
        }
        let ActionResult::Inspect(view) = self
            .selected()
            .transcript
            .transcript
            .action(TranscriptAction::InspectTool(target.clone()))?
        else {
            return Ok(());
        };
        let mut choices = Vec::new();
        let mut add = |source, label: String, bytes: usize, available: bool| {
            let refusal = if bytes > COPY_LIMIT {
                Some(COPY_LARGE)
            } else if !available {
                Some(COPY_PARTIAL)
            } else {
                None
            };
            choices.push(Choice {
                source,
                label: display_text(&label),
                detail: if refusal.is_none() {
                    format!("Full source · {bytes} bytes")
                } else {
                    String::new()
                },
                available: refusal.is_none(),
                refusal,
            });
        };
        let p = &view.presentation;
        let path = p.target.as_deref().unwrap_or("file");
        if let Some(ProjectToolDetails::FileEdits { files, .. }) = &p.project_details {
            for (index, file) in files.iter().enumerate() {
                add(
                    ToolSource::FileAfter(index),
                    format!("Applied file · {}", file.path),
                    file.after.len(),
                    !view.presentation_deferred,
                );
                add(
                    ToolSource::FileBefore(index),
                    format!("Before edit · {}", file.path),
                    file.before.len(),
                    !view.presentation_deferred,
                );
            }
        } else {
            if let Some(after) = &p.after {
                add(
                    ToolSource::After,
                    format!(
                        "{} · {path}",
                        if view.state == ToolState::Succeeded {
                            "After"
                        } else {
                            "Requested change · result unknown"
                        }
                    ),
                    after.len(),
                    !view.presentation_deferred,
                );
            }
            if let Some(before) = &p.before {
                add(
                    ToolSource::Before,
                    format!("Before · {path}"),
                    before.len(),
                    !view.presentation_deferred,
                );
            }
        }
        add(
            ToolSource::Output,
            "Recorded output".into(),
            view.output.len(),
            view.next_content.is_none(),
        );
        if !view.arguments.is_empty() {
            add(
                ToolSource::Arguments,
                "Arguments".into(),
                view.arguments.len(),
                !view.presentation_deferred && view.arguments_complete,
            );
        }
        let selected = preferred
            .and_then(|source| choices.iter().position(|choice| choice.source == source))
            .unwrap_or(0);
        self.copy_menu = Some(CopyMenu {
            tab: self.selected_id(),
            target,
            title: format!("Copy from {}", display_text(&view.title)),
            choices,
            selected,
            action_error: None,
        });
        self.prefetch_content(self.selected_id())?;
        Ok(())
    }
    pub(super) fn tool_copy_event(&mut self, event: &Event) -> anyhow::Result<bool> {
        let Some(mut menu) = self.copy_menu.take() else {
            return Ok(false);
        };
        if menu.tab != self.selected_id()
            || self
                .selected()
                .transcript
                .transcript
                .tool_target(menu.target.block)
                .as_ref()
                != Some(&menu.target)
        {
            return Ok(true);
        }
        let Event::Key(key) = event else {
            self.copy_menu = Some(menu);
            return Ok(true);
        };
        match key.code {
            KeyCode::Esc => {}
            KeyCode::Up => {
                menu.selected = menu.selected.saturating_sub(1);
                menu.action_error = None;
                self.copy_menu = Some(menu);
            }
            KeyCode::Down => {
                menu.selected = (menu.selected + 1).min(menu.choices.len().saturating_sub(1));
                menu.action_error = None;
                self.copy_menu = Some(menu);
            }
            KeyCode::Enter => {
                if !self.clipboard_copy {
                    return Ok(true);
                }
                let choice = &menu.choices[menu.selected];
                if let Some(refusal) = choice.refusal {
                    menu.action_error = Some(refusal);
                    self.copy_menu = Some(menu);
                    return Ok(true);
                }
                let ActionResult::Copy(text) =
                    self.selected()
                        .transcript
                        .transcript
                        .action(TranscriptAction::CopyTool {
                            target: menu.target.clone(),
                            source: choice.source,
                        })?
                else {
                    return Ok(true);
                };
                if text.len() > COPY_LIMIT {
                    menu.action_error = Some(COPY_LARGE);
                    self.copy_menu = Some(menu);
                    return Ok(true);
                }
                self.clipboard_request = Some(ClipboardRequest {
                    text,
                    label: format!("{} — {}", menu.title, choice.label),
                });
            }
            _ => {
                self.copy_menu = Some(menu);
            }
        }
        Ok(true)
    }
}
