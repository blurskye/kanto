//! Slash command dispatch and scoped, read-only command output.
use super::settings::hub::Section;
use super::*;

pub(super) const JOB_STOP_UNCONFIRMED: &str = "The command may not have stopped. Check /jobs.";

pub(super) fn consume_command(chat: &mut Chat, revision: u64) {
    if chat.editor.revision() == revision {
        chat.editor.replace_range(0..chat.editor.text().len(), "");
    }
}

pub(super) fn command_finished(chat: &mut Chat, generation: u64, success: bool) {
    if let Some((request, revision)) = chat.transcript.command_draft {
        if request == generation {
            chat.transcript.command_draft = None;
            if success {
                consume_command(chat, revision);
            }
        }
    }
}

impl TuiApp {
    pub(super) fn remember_command(&mut self, owner: &RequestOwner, text: &str) {
        let chat = self.sessions.get_mut(owner.tab).unwrap();
        if chat.editor.text().trim() == text {
            chat.transcript.command_draft =
                Some((owner.request_generation, chat.editor.revision()));
        }
    }
    pub(super) fn read_command(&mut self, text: String) -> anyhow::Result<()> {
        let stopping = text.starts_with("/jobs stop ");
        let notice = if stopping {
            "Couldn't stop the command. Try again."
        } else if text == "/jobs" {
            "Couldn't load the commands. Try again."
        } else if text.starts_with("/memory ") {
            "Couldn't load the memories. Try again."
        } else if text.starts_with("/accounts ") {
            "Couldn't load the accounts. Try again."
        } else if text.starts_with("/models ") {
            "Couldn't load the models. Try again."
        } else {
            "Couldn't run the command. Try again."
        };
        let Some(runtime) = self.state.runtime.clone() else {
            self.status(notice);
            return Ok(());
        };
        let owner = self.sessions.capture_request(
            self.selected_id(),
            if stopping {
                RequestKind::Mutation
            } else {
                RequestKind::View
            },
        )?;
        self.remember_command(&owner, &text);
        let sender = self.sender.clone();
        runtime.spawn(async move {
            let result = async {
                let connection = owner.session.connection();
                if let Some(query) = text.strip_prefix("/memory ") {
                    if owner.source_chat <= 0 {
                        return Ok("Open a saved chat to see its memories.".into());
                    }
                    let page = connection
                        .inspect_context_memories(owner.source_chat, query.into(), None)
                        .await?;
                    let more = if page.more {
                        "\n\nMore memories match; narrow the search."
                    } else {
                        ""
                    };
                    return Ok(format!(
                        "{}{more}",
                        crate::app::format_memories(&page.records)
                    ));
                }
                if text == "/jobs" {
                    if owner.source_chat <= 0 {
                        return Ok("Send a message first to create a chat.".into());
                    }
                    let jobs = connection.background_jobs(owner.source_chat).await?;
                    return Ok(if jobs.is_empty() {
                        "No background commands.".into()
                    } else {
                        jobs.iter()
                            .map(|job| {
                                format!(
                                    "{} · {} · {}\n  {}",
                                    job.id,
                                    job.status,
                                    job.exit_code.map_or("—".into(), |code| code.to_string()),
                                    job.command
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    });
                }
                if let Some(id) = text.strip_prefix("/jobs stop ") {
                    let result = connection
                        .stop_background_job(owner.source_chat, id.trim())
                        .await?;
                    return Ok(format!(
                        "{} · {}\n{}",
                        result.job_id, result.status, result.output
                    ));
                }
                if let Some(provider) = text.strip_prefix("/accounts ") {
                    return connection
                        .list_provider_accounts(provider.trim().into())
                        .await
                        .map(|rows| {
                            rows.into_iter()
                                .map(|row| {
                                    format!(
                                        "{} · {} · {}",
                                        row.id,
                                        row.label,
                                        if row.claim_required {
                                            "Claim required"
                                        } else if row.enabled {
                                            "Enabled"
                                        } else {
                                            "Disabled"
                                        }
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join("\n")
                        });
                }
                if let Some(args) = text.strip_prefix("/models ") {
                    let (provider, account) = args
                        .trim()
                        .split_once(' ')
                        .ok_or(ClientError::InvalidRequest)?;
                    return connection
                        .list_provider_models(provider.into(), account.trim().into())
                        .await
                        .map(|catalog| {
                            catalog
                                .models
                                .into_iter()
                                .map(|model| {
                                    format!(
                                        "{} · {}{}",
                                        model.id,
                                        model.label,
                                        model
                                            .selection_notice
                                            .map_or(String::new(), |notice| format!(" · {notice}"))
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join("\n")
                        });
                }
                Err(ClientError::InvalidRequest)
            }
            .await
            .map_err(|error| {
                log::debug!("{error} (running a chat command)");
                if stopping && !error.definitely_rejected() {
                    JOB_STOP_UNCONFIRMED.into()
                } else {
                    notice.into()
                }
            });
            let payload = RuntimeEvent::CommandResult(owner.request_generation, result);
            let _ = sender.send(Completion::Runtime(RuntimeEnvelope { owner, payload }));
        });
        Ok(())
    }
    pub(super) fn handle_command(&mut self, text: &str) -> anyhow::Result<bool> {
        if text.starts_with("/memory ") || text == "/jobs" || text.starts_with("/jobs stop ") {
            self.read_command(text.into())?;
            return Ok(true);
        }
        if let Some(command) = kanto_frontend_shared::commands::goal::parse(text) {
            let Some(runtime) = self.state.runtime.clone() else {
                self.status("Not connected; goal unchanged");
                return Ok(true);
            };
            let reconcile = matches!(
                command,
                kanto_frontend_shared::commands::goal::GoalCommand::Show
            ) && self.selected().chat_id() > 0
                && self.selected().transcript.unknown_goal.is_some();
            if (self.selected().transcript.goal_pending && !reconcile)
                || self.selected().pending().is_some()
            {
                self.status("The earlier goal change is still in progress");
                return Ok(true);
            }
            let plan_after = match &command {
                kanto_frontend_shared::commands::goal::GoalCommand::Set(value) => {
                    Some(value.clone())
                }
                _ => None,
            };
            let id = self.selected_id();
            // Only a write can leave an unknown effect behind; a read blocks nothing.
            let write = !matches!(
                command,
                kanto_frontend_shared::commands::goal::GoalCommand::Show
            );
            let owner = if reconcile {
                self.selected().transcript.unknown_goal.clone().unwrap()
            } else {
                self.sessions.capture_request(
                    id,
                    if write {
                        RequestKind::Mutation
                    } else {
                        RequestKind::View
                    },
                )?
            };
            if write {
                self.selected_mut().transcript.goal_pending = true;
                self.selected_mut().transcript.goal_context = Some(self.selected().context.clone());
            }
            self.remember_command(&owner, text);
            let sender = self.sender.clone();
            runtime.spawn(async move {
                let result = owner
                    .session
                    .apply_goal(owner.source_chat, command, None)
                    .await
                    .into_current(&owner.session)
                    .map_err(|error| {
                        (
                            crate::connection::definitely_refused(&error)
                                || matches!(error, kanto_client::connection::ClientError::Conflict),
                            error.to_string(),
                        )
                    });
                let payload = RuntimeEvent::GoalResult {
                    generation: owner.request_generation,
                    source_chat: owner.source_chat,
                    write,
                    result,
                    plan_after,
                };
                let _ = sender.send(Completion::Runtime(RuntimeEnvelope { owner, payload }));
            });
            return Ok(true);
        }
        let tab = self.selected_id();
        let source = (self.selected().editor.text().trim() == text)
            .then_some(self.selected().editor.revision());
        let mut ran = true;
        let settings_blocked = self.selected().transcript.settings.blockers();
        match text {
            "/new" => self.dispatch_intent(UiIntent::NewDraft)?,
            "/commands" => self.open_picker(PickerKind::Commands.into(), false)?,
            "/sidebar" => self.toggle_sidebar()?,
            "/bots" => self.open_sidebar(Some(PickerScope::Bots))?,
            "/chats" => self.open_picker(PickerKind::Chats.into(), true)?,
            "/projects" => self.open_picker(PickerKind::Projects.into(), true)?,
            "/project" => self.open_picker(PickerKind::Projects.into(), false)?,
            "/agents" => self.open_picker(PickerKind::Agents.into(), false)?,
            "/models" => self.open_picker(PickerKind::Models.into(), false)?,
            "/effort" => self.open_picker(PickerKind::Effort.into(), false)?,
            "/model-options" => self.open_model_settings()?,
            "/mcp" => self.open_settings_hub(Section::Mcp)?,
            "/skills" => self.open_settings_hub(Section::Skills)?,
            "/memory" => self.open_settings_hub(Section::Memory)?,
            "/reconcile" => self.reconnect_run()?,
            "/settings" => self.open_settings_hub(Section::General)?,
            "/context-settings" => self.open_settings_hub(Section::Context)?,
            "/account" => self.open_settings_hub(Section::Accounts)?,
            "/access" => self.open_picker(PickerKind::Access.into(), false)?,
            "/attachments" => self.open_picker(PickerKind::Attachments.into(), false)?,
            "/remote" => self.open_picker(PickerKind::Machines.into(), false)?,
            "/editor" => self.dispatch_intent(UiIntent::OpenWorkbench(WorkbenchSection::Editor))?,
            "/editor-settings" => self.open_settings_hub(Section::Editor)?,
            "/editor-vim on" => {
                self.load_editor_preferences(Some(editor_preferences::Toggle::Vim(true)))?
            }
            "/editor-vim off" => {
                self.load_editor_preferences(Some(editor_preferences::Toggle::Vim(false)))?
            }
            "/code-tools on" => {
                self.load_editor_preferences(Some(editor_preferences::Toggle::CodeTools(true)))?
            }
            "/code-tools off" => {
                self.load_editor_preferences(Some(editor_preferences::Toggle::CodeTools(false)))?
            }
            "/format-edits on" => self.load_editor_preferences(Some(
                editor_preferences::Toggle::FormatAfterEdits(true),
            ))?,
            "/format-edits off" => self.load_editor_preferences(Some(
                editor_preferences::Toggle::FormatAfterEdits(false),
            ))?,
            "/editor-external" => self.request_external_editor()?,
            "/terminal" => {
                self.dispatch_intent(UiIntent::OpenWorkbench(WorkbenchSection::Terminal))?
            }
            "/subagents" => {
                self.dispatch_intent(UiIntent::OpenWorkbench(WorkbenchSection::Subagents))?
            }
            "/stop" => {
                self.request_cancel()?;
                return Ok(true);
            }
            "/help" | "/shortcuts" => self.handle_shortcut(ShortcutAction::ShowShortcuts)?,
            value if value.starts_with("/resume ") => match value[8..].trim().parse::<i64>() {
                Ok(id) if id > 0 => self.open_chat(id)?,
                _ => {
                    self.status("Use /resume CHAT_ID");
                    ran = false;
                }
            },
            value if value.starts_with("/access ") => match crate::access::parse(value[8..].trim())
            {
                Ok(scope) => self.selected_mut().context.selected_access = Some(scope),
                Err(error) => {
                    self.status(error);
                    ran = false;
                }
            },
            value if value.starts_with("/agent ") => {
                self.selected_mut().context.agent = Some(value[7..].trim().to_owned())
            }
            value if value.starts_with("/account ") => {
                let chat = self.selected_mut();
                chat.transcript.settings.selection_changed();
                chat.context.account = Some(value[9..].trim().to_owned());
                chat.transcript.model_pin = None;
            }
            value if value.starts_with("/model ") => match value[7..].trim().split_once('/') {
                Some((provider, model)) if !provider.is_empty() && !model.is_empty() => {
                    let chat = self.selected_mut();
                    chat.select_model(provider.into(), model.into(), None);
                }
                _ => {
                    self.status("Use /model PROVIDER/MODEL");
                    ran = false;
                }
            },
            value if value.starts_with("/thinking ") => {
                match ThinkingVariant::from_wire(value[10..].trim()).or_else(|| {
                    (value[10..].trim() == "default").then_some(ThinkingVariant::Default)
                }) {
                    Some(effort) => self.selected_mut().context.thinking = Some(effort),
                    None => {
                        self.status("Unknown thinking variant");
                        ran = false;
                    }
                }
            }
            value if value.starts_with("/attach ") => {
                let id = value[8..].trim();
                if !id.is_empty()
                    && id.len() <= 80
                    && !self
                        .selected()
                        .context
                        .attachments
                        .iter()
                        .any(|pin| pin == id)
                {
                    self.selected_mut().context.attachments.push(id.into());
                } else {
                    ran = false;
                }
            }
            value if value.starts_with("/detach ") => self
                .selected_mut()
                .context
                .attachments
                .retain(|pin| pin != value[8..].trim()),
            value if value.starts_with("/accounts ") || value.starts_with("/models ") => {
                self.read_command(value.into())?;
                return Ok(true);
            }
            "/clear" => {
                self.selected_mut().transcript.history_visible = false;
                self.status("History hidden; /show brings it back. Nothing was deleted");
            }
            "/show" => self.selected_mut().transcript.history_visible = true,
            "/reload-content" => {
                self.selected_mut().transcript.content_error = false;
                self.prefetch_content(self.selected_id())?;
            }
            "/search" => self.selected_mut().transcript.search = None,
            value if value.starts_with("/search ") => {
                self.selected_mut().transcript.search = Some(value[8..].trim().to_lowercase())
            }
            "/runtime" | "/status" => self.status(format!(
                "{} · {} extensions",
                self.machine_label, self.state.extension_count
            )),
            value if value.starts_with('/') => {
                self.status(format!("Unknown command: {value}"));
                ran = false;
            }
            _ => return Ok(false),
        }
        let settings_command = matches!(
            text,
            "/settings"
                | "/model-options"
                | "/mcp"
                | "/skills"
                | "/memory"
                | "/context-settings"
                | "/account"
                | "/editor-settings"
        );
        if settings_command
            && (settings_blocked.dirty
                || settings_blocked.pending_effect
                || !self
                    .sessions
                    .get(tab)
                    .unwrap()
                    .transcript
                    .settings
                    .visible())
        {
            ran = false;
        }
        let workbench_section = match text {
            "/editor" => Some(WorkbenchSection::Editor),
            "/terminal" => Some(WorkbenchSection::Terminal),
            "/subagents" => Some(WorkbenchSection::Subagents),
            _ => None,
        };
        if let Some(section) = workbench_section {
            let workbench = &self.sessions.get(tab).unwrap().workbench;
            ran = workbench.pane.as_ref().is_some_and(|pane| {
                let projection = pane.projection();
                projection.open && projection.section == section
            }) || (section == WorkbenchSection::Subagents
                && workbench.projectless_subagents_open);
        }
        // Preference writes are consumed only when their save is acknowledged.
        if text.starts_with("/editor-vim ")
            || text.starts_with("/code-tools ")
            || text.starts_with("/format-edits ")
        {
            ran = false;
        }
        if ran {
            if let Some(revision) = source {
                consume_command(self.sessions.get_mut(tab).unwrap(), revision);
            }
        }
        Ok(true)
    }
}
