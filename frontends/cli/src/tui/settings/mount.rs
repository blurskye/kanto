//! Root coordination only: existing request ledger, runtime and retained slots.
use super::*;
use crate::tui::{ChatView, Completion, FocusTarget, RequestKind, TuiApp, WorkbenchOwner};
use crossterm::event::{Event, KeyCode, KeyModifiers};

pub(in crate::tui) fn resources(view: &ChatView, workbench: &WorkbenchOwner) -> ResourceBlockers {
    let mut resources = workbench.blockers();
    let settings = view.settings.blockers();
    resources.dirty |= settings.dirty;
    resources.pending_effect |= settings.pending_effect || view.transcript.retry_pending();
    resources
}
/// The model problem line. It is only true while the chat has no model chosen.
pub(in crate::tui) const NO_MODEL_STATUS: &str = "Choose a model with /models first.";
pub(in crate::tui) fn current_pin(
    view: &ChatView,
    context: &crate::tui::ComposerContext,
) -> Option<ModelPin> {
    view.model_pin
        .as_ref()
        .filter(|pin| {
            context.provider.as_deref() == Some(pin.provider_id.as_str())
                && context.account.as_deref() == Some(pin.account_id.as_str())
                && context.model.as_deref() == Some(pin.model_id.as_str())
        })
        .cloned()
}
#[derive(Clone, Copy)]
pub(super) enum Panel {
    Model,
    Hub,
}

impl TuiApp {
    pub(super) fn prepare_settings(&mut self, panel: Panel) -> bool {
        self.close_picker();
        self.invalidate_settings_reads();
        let chat = self.selected_mut();
        if chat.transcript.focus != FocusTarget::Overlay {
            chat.transcript.restore_focus = chat.transcript.focus;
        }
        chat.transcript.focus = FocusTarget::Overlay;
        let settings = &mut chat.transcript.settings;
        let blockers = settings.blockers();
        if blockers.dirty || blockers.pending_effect {
            settings.retained();
            return false;
        }
        settings.hide_all();
        match panel {
            Panel::Model => settings.visible = true,
            Panel::Hub => settings.hub.visible = true,
        }
        true
    }

    fn invalidate_settings_reads(&mut self) {
        let chat = self.selected_mut();
        let pin = current_pin(&chat.transcript, &chat.context);
        let session = chat.session().clone();
        let selection = chat.selection_generation();
        let chat_id = chat.chat_id();
        let settings = &mut chat.transcript.settings;
        settings.invalidate_load(&session, selection, pin.as_ref(), chat_id);
        settings.hub.follow_selection(selection);
        settings.context.invalidate_load(&session, selection);
        settings.mcp.invalidate_read(&session, selection);
        settings.memory.invalidate_read(&session, selection);
        settings.skills.invalidate_read(&session, selection);
    }

    pub(in crate::tui) fn open_model_settings(&mut self) -> anyhow::Result<()> {
        if !self.prepare_settings(Panel::Model) {
            return Ok(());
        }
        let chat = self.selected();
        let Some(pin) = current_pin(&chat.transcript, &chat.context) else {
            let chat = self.selected_mut();
            chat.transcript.settings.visible = false;
            chat.transcript.focus = chat.transcript.restore_focus;
            self.status(NO_MODEL_STATUS);
            return Ok(());
        };
        let owner = self
            .sessions
            .capture_request(self.selected_id(), RequestKind::View)?;
        let job = match self
            .selected_mut()
            .transcript
            .settings
            .begin(owner.clone(), pin)
        {
            Ok(job) => job,
            Err(_) => {
                let _ = self.sessions.finish_request(&owner);
                return Ok(());
            }
        };
        self.selected_mut().transcript.focus = FocusTarget::Overlay;
        self.spawn_settings(job);
        Ok(())
    }
    fn spawn_settings(&self, job: Job) {
        let sender = self.sender.clone();
        if let Some(runtime) = self.state.runtime.clone() {
            runtime.spawn(async move {
                let _ = sender.send(Completion::Settings(job.execute().await));
            });
        } else {
            let _ = sender.send(Completion::Settings(Outcome {
                ticket: job.ticket,
                saving: false,
                result: Err(ClientError::Offline),
            }));
        }
    }
    pub(in crate::tui) fn settings_event(&mut self, event: &Event) -> anyhow::Result<Option<bool>> {
        if !self.selected().transcript.settings.visible() {
            return Ok(None);
        }
        if matches!(event, Event::Key(key) if (key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::PageUp | KeyCode::PageDown))
            || (key.modifiers.contains(KeyModifiers::ALT) && matches!(key.code, KeyCode::Char('w' | 'r' | 'm'))))
        {
            return Ok(None);
        }
        self.invalidate_settings_reads();
        if self.selected().transcript.settings.hub.visible {
            return self.hub_event(event);
        }
        if self.selected().transcript.settings.skills.visible {
            return self.skills_settings_event(event);
        }
        if self.selected().transcript.settings.mcp.visible {
            return self.mcp_settings_event(event);
        }
        if self.selected().transcript.settings.memory.visible {
            return self.memory_settings_event(event);
        }
        if self.selected().transcript.settings.context.visible {
            return self.context_settings_event(event);
        }
        let chat = self.selected_mut();
        let pin = current_pin(&chat.transcript, &chat.context);
        let action = chat.transcript.settings.input(event);
        match action {
            Some(input::Action::Closed) => {
                let chat = self.selected_mut();
                chat.transcript.focus = chat.transcript.restore_focus;
            }
            Some(input::Action::Quit) => return Ok(Some(self.guarded_quit())),
            Some(action @ (input::Action::Save | input::Action::Reload)) => {
                let saving = matches!(action, input::Action::Save);
                if saving && self.state.runtime.is_none() {
                    if let Some(form) = self.selected_mut().transcript.settings.form.as_mut() {
                        form.status.clear();
                        form.error = Some(SAVE_NOT_CONFIRMED.into());
                    }
                    return Ok(Some(false));
                }
                let owner = self.sessions.capture_request(
                    self.selected_id(),
                    if saving {
                        RequestKind::Mutation
                    } else {
                        RequestKind::View
                    },
                )?;
                let job = if saving {
                    self.selected_mut()
                        .transcript
                        .settings
                        .begin_save(owner.clone(), pin.as_ref())
                } else {
                    self.selected_mut()
                        .transcript
                        .settings
                        .begin_reload(owner.clone(), pin.as_ref())
                };
                match job {
                    Ok(job) => self.spawn_settings(job),
                    Err(_) => {
                        let _ = self.sessions.finish_request(&owner);
                        if saving {
                            if let Some(form) =
                                self.selected_mut().transcript.settings.form.as_mut()
                            {
                                if form.error.is_none() {
                                    form.status.clear();
                                    form.error = Some(SAVE_NOT_CONFIRMED.into());
                                }
                            }
                        }
                    }
                }
            }
            None => {}
        }
        Ok(Some(false))
    }
    pub(in crate::tui) fn settings_completion(&mut self, outcome: Outcome) {
        let owner = outcome.ticket.owner.clone();
        let saving = outcome.saving;
        let (resolved, settled) = self
            .sessions
            .with_request(&owner, |chat| {
                let pin = current_pin(&chat.transcript, &chat.context);
                let chat_id = chat.chat_id();
                let settings = &mut chat.transcript.settings;
                let resolved = settings.accept(outcome, pin.as_ref(), chat_id);
                (resolved, settings.take_settled())
            })
            .unwrap_or((false, None));
        if !saving || resolved {
            let _ = self.sessions.finish_request(&owner);
        }
        // A read that settled a lost write also retires the request that issued it.
        if let Some(lost) = settled {
            let _ = self.sessions.finish_request(&lost);
        }
        // Review an uncertain write once; only reads may be retried.
        if saving && !resolved && owner.tab == self.selected_id() {
            let chat = self.selected();
            let pin = current_pin(&chat.transcript, &chat.context);
            let unknown = chat.transcript.settings.form.as_ref().is_some_and(|form| {
                form.load.is_none()
                    && form.pending.as_ref().is_some_and(|pending| {
                        pending.unknown && matches_request(&pending.ticket.owner, &owner)
                    })
            });
            if unknown {
                if let Ok(read) = self
                    .sessions
                    .capture_request(self.selected_id(), RequestKind::View)
                {
                    match self
                        .selected_mut()
                        .transcript
                        .settings
                        .begin_reload(read.clone(), pin.as_ref())
                    {
                        Ok(job) => self.spawn_settings(job),
                        Err(_) => {
                            let _ = self.sessions.finish_request(&read);
                        }
                    }
                }
            }
        }
    }
}
