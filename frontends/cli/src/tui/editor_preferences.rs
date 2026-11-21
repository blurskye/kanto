//! Machine editor settings are read or saved once; failures never replay a save.
use super::*;
use kanto_client::configuration::ConfigurationConnection;
use kanto_contracts::configuration::Configuration;

#[derive(Clone)]
pub(super) struct Ticket {
    pub session: Session,
    pub expected: Option<Configuration>,
    pub composer: Option<(TabId, u64)>,
}
pub(super) struct Outcome {
    pub ticket: Ticket,
    pub result: Result<Configuration, ClientError>,
}
/// One editor preference the person switches from the command line.
#[derive(Clone, Copy)]
pub(super) enum Toggle {
    Vim(bool),
    CodeTools(bool),
    FormatAfterEdits(bool),
}
#[derive(Default)]
pub(super) struct Preferences {
    session: Option<Session>,
    pending: bool,
    pub observed: Option<Configuration>,
}
impl Preferences {
    pub(super) fn blocks_retirement(&self) -> bool {
        self.pending
    }

    fn same(&self, session: &Session) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.reply(Ok(())).into_current(session).is_ok())
    }
    pub(super) fn acknowledged(&self, session: &Session) -> bool {
        self.same(session) && self.observed.is_some() && !self.pending
    }
    fn begin(&mut self, session: &Session, toggle: Option<Toggle>) -> Result<Ticket, ClientError> {
        if !self.same(session) {
            if toggle.is_some() {
                return Err(ClientError::StaleContext);
            }
            self.session = Some(session.clone());
            self.observed = None;
            self.pending = false;
        }
        if self.pending {
            return Err(ClientError::Conflict);
        }
        let expected = if let Some(toggle) = toggle {
            let mut request = self.observed.clone().ok_or(ClientError::InvalidRequest)?;
            match toggle {
                Toggle::Vim(on) => request.preferences.editor.vim_mode = on,
                Toggle::CodeTools(on) => request.preferences.editor.code_tools = on,
                Toggle::FormatAfterEdits(on) => request.preferences.editor.format_after_edits = on,
            }
            Some(request)
        } else {
            None
        };
        self.pending = true;
        Ok(Ticket {
            session: session.clone(),
            expected,
            composer: None,
        })
    }
    fn accept(&mut self, current: &Session, outcome: Outcome) -> Result<(), ClientError> {
        if !self.same(current)
            || outcome
                .ticket
                .session
                .reply(Ok(()))
                .into_current(current)
                .is_err()
            || !self.pending
        {
            return Err(ClientError::StaleContext);
        }
        let result = outcome.result.and_then(|saved| {
            if saved.revision < 1
                || !saved.preferences.editor.valid()
                || self
                    .observed
                    .as_ref()
                    .is_some_and(|base| saved.revision < base.revision)
            {
                return Err(ClientError::InvalidResponse);
            }
            if let Some(expected) = &outcome.ticket.expected {
                let mut ack = expected.clone();
                ack.revision = ack
                    .revision
                    .checked_add(1)
                    .ok_or(ClientError::InvalidRequest)?;
                if saved != ack {
                    return Err(ClientError::InvalidResponse);
                }
            }
            Ok(saved)
        });
        self.pending = false;
        match result {
            Ok(saved) => {
                self.observed = Some(saved);
                Ok(())
            }
            Err(error) => {
                // Read current settings before another save, including after a lost reply.
                self.observed = None;
                Err(error)
            }
        }
    }
}
const SAVE_INSTRUCTION: &str = "Couldn't save the editor setting. Try again.";

impl TuiApp {
    pub(super) fn load_editor_preferences(&mut self, toggle: Option<Toggle>) -> anyhow::Result<()> {
        let Some(runtime) = self.state.runtime.clone() else {
            if toggle.is_some() {
                terminal::action_toast(
                    self,
                    self.selected_id(),
                    SAVE_INSTRUCTION,
                    theme::RED,
                    std::time::Instant::now(),
                );
            }
            return Ok(());
        };
        let mut ticket = match self
            .editor_preferences
            .begin(&self.state.connection, toggle)
        {
            Ok(ticket) => ticket,
            Err(_) if toggle.is_some() => {
                terminal::action_toast(
                    self,
                    self.selected_id(),
                    SAVE_INSTRUCTION,
                    theme::RED,
                    std::time::Instant::now(),
                );
                if !self.editor_preferences.pending
                    && !self.editor_preferences.acknowledged(&self.state.connection)
                {
                    self.load_editor_preferences(None)?;
                }
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        if toggle.is_some()
            && matches!(
                self.selected().editor.text().trim(),
                "/editor-vim on"
                    | "/editor-vim off"
                    | "/code-tools on"
                    | "/code-tools off"
                    | "/format-edits on"
                    | "/format-edits off"
            )
        {
            ticket.composer = Some((self.selected_id(), self.selected().editor.revision()));
        }
        let sender = self.sender.clone();
        runtime.spawn(async move {
            let result = match &ticket.expected {
                Some(request) => {
                    ticket
                        .session
                        .connection()
                        .save_configuration(request.clone())
                        .await
                }
                None => ticket.session.connection().load_configuration().await,
            };
            let _ = sender.send(Completion::EditorPreferences(Outcome { ticket, result }));
        });
        Ok(())
    }
    pub(super) fn editor_preferences_completion(&mut self, outcome: Outcome) {
        let composer = outcome.ticket.composer;
        let explicit = outcome.ticket.expected.is_some();
        let rejected = outcome
            .result
            .as_ref()
            .is_err_and(ClientError::definitely_rejected);
        match self
            .editor_preferences
            .accept(&self.state.connection, outcome)
        {
            Ok(()) => {
                if let Some((tab, revision)) = composer {
                    if let Some(chat) = self.sessions.get_mut(tab) {
                        commands::consume_command(chat, revision);
                    }
                }
                self.apply_editor_preferences();
            }
            Err(ClientError::StaleContext) => {}
            Err(_) if explicit && rejected => {
                if let Some((tab, revision)) = composer {
                    if self
                        .sessions
                        .get_mut(tab)
                        .is_some_and(|chat| chat.editor.revision() == revision)
                    {
                        terminal::action_toast(
                            self,
                            tab,
                            SAVE_INSTRUCTION,
                            theme::RED,
                            std::time::Instant::now(),
                        );
                    }
                }
            }
            Err(_) => {}
        }
    }
    pub(super) fn apply_editor_preferences(&mut self) {
        if !self.editor_preferences.same(&self.state.connection) {
            return;
        }
        let Some(saved) = self.editor_preferences.observed.as_ref() else {
            return;
        };
        let preferences = saved.preferences.editor.clone();
        let ids: Vec<_> = self
            .sessions
            .states()
            .filter(|s| {
                s.session()
                    .reply(Ok(()))
                    .into_current(&self.state.connection)
                    .is_ok()
            })
            .map(|s| s.id())
            .collect();
        for id in ids {
            let chat = self.sessions.get_mut(id).expect("retained owner");
            if let Some(pane) = &mut chat.workbench.pane {
                // Files defers atomically across ALL its retained IME buffers.
                // Retry local application only; never repeat a save.
                let _ = pane.apply_editor_preferences(preferences.clone());
            }
        }
    }
    pub(super) fn poll_editor_preferences(&mut self) -> anyhow::Result<()> {
        if !self.editor_preferences.same(&self.state.connection) && self.state.runtime.is_some() {
            self.load_editor_preferences(None)?;
        }
        self.apply_editor_preferences();
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn session() -> Session {
        Session::new(
            HttpConnection::new("http://127.0.0.1:1", "fixture")
                .unwrap()
                .into(),
            kanto_client::connection::ResourceContext {
                runtime_id: "a".into(),
                principal_id: "owner".into(),
                project_directory_id: None,
            },
        )
    }
    #[test]
    fn matched_root_ack_defers_ime_then_applies_plain_vim_without_buffer_or_composer_loss() {
        use kanto_contracts::projects::editor::{FileRevision, FileSnapshot, FileTarget};
        let mut context = session().context().clone();
        context.project_directory_id = Some("project".into());
        let session = Session::new(
            HttpConnection::new("http://127.0.0.1:1", "fixture")
                .unwrap()
                .into(),
            context,
        );
        let mut app = TuiApp::new(TuiState {
            connection: session.clone(),
            runtime: None,
            extension_count: 0,
            no_color: false,
            access: None,
            codemode: kanto_contracts::configuration::Codemode::Only,
        });
        app.selected_mut().editor.insert("unsent 日本\r\n");
        app.selected_mut().transcript.status.clear();
        let mut pane = Workbench::new(session.clone(), 7, "fixture-epoch".into()).unwrap();
        let exact = "日本 e\u{301}\r\nlast\n";
        for path in ["a.rs", "b.rs"] {
            pane.seed_retained_editor_file(FileSnapshot {
                target: FileTarget {
                    project_directory_id: "project".into(),
                    path: path.into(),
                },
                revision: FileRevision("ab".repeat(32)),
                content: exact.into(),
            });
        }
        pane.fixture_retained_buffer(0).insert(0, "draft").unwrap();
        pane.fixture_retained_buffer(1).start_composition();
        pane.fixture_retained_buffer(1)
            .update_composition("編集中".into());
        app.selected_mut().workbench.pane = Some(pane);
        let ticket = app.editor_preferences.begin(&session, None).unwrap();
        let mut configuration = Configuration {
            revision: 3,
            ..Default::default()
        };
        configuration.preferences.editor.vim_mode = true;
        app.editor_preferences_completion(Outcome {
            ticket,
            result: Ok(configuration),
        });
        assert!(app.selected().transcript.status.is_empty());
        let pane = app.selected_mut().workbench.pane.as_mut().unwrap();
        assert_eq!(pane.fixture_retained_mode(0), "PLAIN");
        assert_eq!(pane.fixture_retained_buffer(1).preedit(), "編集中");
        pane.fixture_retained_buffer(1)
            .commit_composition("編集中")
            .unwrap();
        app.apply_editor_preferences();
        let pane = app.selected_mut().workbench.pane.as_mut().unwrap();
        assert_eq!(pane.fixture_retained_mode(0), "NORMAL");
        assert_eq!(pane.fixture_retained_mode(1), "NORMAL");
        let b = pane.fixture_retained_buffer(0);
        assert_eq!(b.source(), format!("draft{exact}"));
        b.undo(b.revision()).unwrap();
        assert_eq!(b.source(), exact);
        assert_eq!(app.selected().editor.text(), "unsent 日本\r\n");
    }
    #[test]
    fn the_code_tools_switch_changes_only_that_preference() {
        let a = session();
        let mut p = Preferences::default();
        let read = p.begin(&a, None).unwrap();
        let base = Configuration {
            revision: 4,
            ..Default::default()
        };
        p.accept(
            &a,
            Outcome {
                ticket: read,
                result: Ok(base.clone()),
            },
        )
        .unwrap();
        let ticket = p.begin(&a, Some(Toggle::CodeTools(true))).unwrap();
        let mut expected = base;
        expected.preferences.editor.code_tools = true;
        assert_eq!(ticket.expected, Some(expected));
    }
    #[test]
    fn the_format_switch_changes_only_that_preference() {
        let a = session();
        let mut p = Preferences::default();
        let read = p.begin(&a, None).unwrap();
        let base = Configuration {
            revision: 4,
            ..Default::default()
        };
        p.accept(
            &a,
            Outcome {
                ticket: read,
                result: Ok(base.clone()),
            },
        )
        .unwrap();
        let ticket = p.begin(&a, Some(Toggle::FormatAfterEdits(true))).unwrap();
        let mut expected = base;
        expected.preferences.editor.format_after_edits = true;
        assert_eq!(ticket.expected, Some(expected));
    }
    #[test]
    fn stale_session_and_invalid_save_require_a_fresh_read() {
        let a = session();
        let mut p = Preferences::default();
        let ticket = p.begin(&a, None).unwrap();
        let mut base = Configuration {
            revision: 4,
            ..Default::default()
        };
        base.preferences.custom_instructions = " 日本 e\u{301}\r\nlast\n".into();
        p.accept(
            &a,
            Outcome {
                ticket,
                result: Ok(base.clone()),
            },
        )
        .unwrap();
        let ticket = p.begin(&a, Some(Toggle::Vim(true))).unwrap();
        assert!(p.blocks_retirement(), "a pending write retains its machine");
        let mut saved = ticket.expected.clone().unwrap();
        saved.revision += 1;
        assert_eq!(
            saved.preferences.custom_instructions.as_bytes(),
            base.preferences.custom_instructions.as_bytes()
        );
        assert_eq!(
            p.accept(
                &session(),
                Outcome {
                    ticket: ticket.clone(),
                    result: Ok(saved.clone())
                }
            ),
            Err(ClientError::StaleContext)
        );
        let mut wrong = saved.clone();
        wrong.preferences.custom_instructions.push('x');
        assert_eq!(
            p.accept(
                &a,
                Outcome {
                    ticket,
                    result: Ok(wrong)
                }
            ),
            Err(ClientError::InvalidResponse)
        );
        assert!(p.observed.is_none());
        assert!(!p.blocks_retirement());
        assert!(
            p.begin(&a, Some(Toggle::Vim(true))).is_err(),
            "uncertain write cannot replay"
        );
        let read = p.begin(&a, None).unwrap();
        p.accept(
            &a,
            Outcome {
                ticket: read,
                result: Ok(saved),
            },
        )
        .unwrap();
        assert!(!p.blocks_retirement());
        assert!(p.observed.unwrap().preferences.editor.vim_mode);
    }
}
