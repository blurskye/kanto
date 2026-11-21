use super::*;
use crate::connection::Session;
use crate::tui::events::TabId;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use kanto_client::{connection::ResourceContext, http::HttpConnection};

pub(super) fn session() -> Session {
    Session::new(
        HttpConnection::new("http://127.0.0.1:1", "disposable-fixture")
            .unwrap()
            .into(),
        ResourceContext {
            runtime_id: "runtime".into(),
            principal_id: "principal".into(),
            project_directory_id: Some("project".into()),
        },
    )
}
pub(super) fn pin() -> ModelPin {
    ModelPin {
        provider_id: "openai".into(),
        account_id: "fixture-account".into(),
        model_id: "fixture-model".into(),
        catalog_revision: 3,
        protocol: kanto_contracts::providers::catalog::ModelProtocol::OpenAiResponses,
    }
}
pub(super) fn view(target: ModelSettingsTarget, revision: i64) -> ModelSettingsView {
    ModelSettingsView {
        target,
        revision,
        model_default: Default::default(),
        inheritance: Default::default(),
        chat_override: None,
        effective: Default::default(),
        capabilities: ModelSettingsCapabilities {
            max_output_tokens: Some(100),
            temperature: Some(NumericControl {
                min: 0.into(),
                max: 2.into(),
                default_hint: Some(1.into()),
            }),
            top_p: Some(NumericControl {
                min: 0.into(),
                max: 1.into(),
                default_hint: None,
            }),
            stop_limit: Some(2),
            verbosity: vec![Verbosity::Low, Verbosity::High],
            text: true,
            json_schema: true,
            ..Default::default()
        },
    }
}
impl SettingsOwner {
    pub(super) fn model_form(&self) -> &Form {
        self.form.as_ref().unwrap()
    }
    pub(super) fn model_form_mut(&mut self) -> &mut Form {
        self.form.as_mut().unwrap()
    }
}

fn loaded(chat: i64) -> (SettingsOwner, Session) {
    let session = session();
    let mut owner = SettingsOwner::default();
    let job = owner
        .begin(RequestOwner::capture(TabId(1), &session, 1, 1, chat), pin())
        .unwrap();
    let result = view(job.ticket.target.clone(), 4);
    assert!(owner.accept(
        Outcome {
            ticket: job.ticket,
            saving: false,
            result: Ok(result)
        },
        Some(&pin()),
        chat
    ));
    (owner, session)
}
fn key(owner: &mut SettingsOwner, code: KeyCode, mods: KeyModifiers) -> Option<input::Action> {
    owner.input(&Event::Key(KeyEvent::new(code, mods)))
}
#[test]
fn hints_do_not_set_values_zero_reset_and_inheritance_have_different_wire_intent() {
    let (mut owner, _) = loaded(7);
    let form = owner.model_form_mut();
    let caps = &form.view.as_ref().unwrap().capabilities;
    assert_eq!(form.draft().settings(caps).unwrap(), None);
    let mut explicit = Draft::empty();
    assert_eq!(
        explicit.settings(caps).unwrap(),
        Some(ModelSettings::default())
    );
    explicit.values[Field::Temperature.index()] = "0".into();
    assert_eq!(
        explicit.settings(caps).unwrap().unwrap().temperature,
        Some(0.into())
    );
    explicit.reset(Field::Temperature);
    assert_eq!(
        explicit.settings(caps).unwrap(),
        Some(ModelSettings::default())
    );
}
#[test]
fn descriptors_own_fields_bounds_choices_and_unsupported_retained_values_can_reset() {
    let caps = view(target(&pin(), 7), 0).capabilities;
    let mut draft = Draft::empty();
    assert_eq!(
        draft::choices(Field::Verbosity, &caps).unwrap(),
        ["", "low", "high"]
    );
    assert_eq!(
        draft::choices(Field::Format, &caps).unwrap(),
        ["", "text", "schema"]
    );
    assert!(!draft::fields(&caps, &draft).contains(&Field::Frequency));
    draft.values[Field::Frequency.index()] = "0.5".into();
    assert!(draft::fields(&caps, &draft).contains(&Field::Frequency));
    assert!(draft.settings(&caps).is_err());
    draft.reset(Field::Frequency);
    for value in ["0", "101", "1.5", "NaN"] {
        draft.values[Field::Output.index()] = value.into();
        assert_eq!(
            draft.settings(&caps).unwrap_err(),
            "Output limit: Use a number in the shown range."
        );
        assert_eq!(draft.values[Field::Output.index()], value);
    }
    draft.values[Field::Output.index()] = "100".into();
    assert!(draft.settings(&caps).is_ok());
    assert!(draft::detail(Field::Temperature, &caps).contains("0–2"));
    for value in ["medium", "other"] {
        draft.values[Field::Verbosity.index()] = value.into();
        assert_eq!(
            draft.settings(&caps).unwrap_err(),
            "Verbosity: Choose a supported value."
        );
    }
}
#[test]
fn contract_rejects_temperature_with_top_p_stop_duplicates_and_schema_references() {
    let caps = view(target(&pin(), 7), 0).capabilities;
    let mut draft = Draft::empty();
    draft.values[Field::Temperature.index()] = "1".into();
    draft.values[Field::TopP.index()] = "0.5".into();
    assert!(draft.settings(&caps).unwrap_err().contains("not both"));
    draft = Draft::empty();
    draft.values[Field::Stop.index()] = r#"[" x "," x "]"#.into();
    assert!(draft.settings(&caps).is_err());
    draft.values[Field::Stop.index()] = r#"[" x "]"#.into();
    assert_eq!(
        draft.settings(&caps).unwrap().unwrap().stop.unwrap(),
        [" x "]
    );
    draft.values[Field::Format.index()] = "schema".into();
    draft.values[Field::SchemaName.index()] = "answer".into();
    draft.values[Field::Schema.index()] = "{".into();
    assert_eq!(draft.settings(&caps).unwrap_err(), "Check the schema text.");
    draft.values[Field::Schema.index()] = r#"{"$ref":"https://example.invalid/schema"}"#.into();
    assert!(draft.settings(&caps).is_err());
    draft.values[Field::Schema.index()] =
        r#"{"type":"object","properties":{},"required":[],"additionalProperties":false}"#.into();
    assert!(draft.settings(&caps).is_ok());
}
#[test]
fn schema_size_is_checked_on_the_value_not_pretty_printed_whitespace() {
    let caps = view(target(&pin(), 7), 0).capabilities;
    let properties: serde_json::Map<String, serde_json::Value> = (0..128)
        .map(|i| {
            (
                format!("prop{i:04}"),
                serde_json::json!({
                    "type": "string", "description": "x".repeat(60)
                }),
            )
        })
        .collect();
    let required: Vec<_> = properties.keys().cloned().collect();
    let schema = serde_json::json!({
        "type": "object", "properties": properties,
        "required": required, "additionalProperties": false
    });
    assert!(serde_json::to_vec(&schema).unwrap().len() < 16 * 1024);
    assert!(serde_json::to_string_pretty(&schema).unwrap().len() > 16 * 1024);
    let settings = ModelSettings {
        format: Some(OutputFormat::JsonSchema {
            name: "answer".into(),
            schema,
        }),
        ..Default::default()
    };
    let mut draft = Draft::from_settings(&settings, false);
    assert_eq!(draft.settings(&caps).unwrap(), Some(settings.clone()));
    draft.values[Field::Output.index()] = "23".into();
    assert_eq!(
        draft.settings(&caps).unwrap().unwrap().format,
        settings.format
    );
    draft.values[Field::Schema.index()] = serde_json::to_string(&serde_json::json!({
        "type": "object", "description": "x".repeat(16 * 1024),
        "properties": {}, "required": [], "additionalProperties": false
    }))
    .unwrap();
    assert!(draft.settings(&caps).is_err());
}

#[test]
fn stop_sequences_round_trip_exactly_when_an_unrelated_field_changes() {
    let caps = view(target(&pin(), 7), 0).capabilities;
    for stops in [vec!["a\nb", "\n\nHuman:"], vec!["\n", "ends\n"]] {
        let settings = ModelSettings {
            stop: Some(stops.into_iter().map(str::to_owned).collect()),
            ..Default::default()
        };
        let mut draft = Draft::from_settings(&settings, false);
        assert_eq!(draft.settings(&caps).unwrap(), Some(settings.clone()));
        draft.values[Field::Output.index()] = "23".into();
        assert_eq!(draft.settings(&caps).unwrap().unwrap().stop, settings.stop);
    }
}

#[test]
fn search_keyboard_edit_cancel_reset_and_scope_switch_keep_independent_unsaved_values() {
    let (mut owner, _) = loaded(7);
    key(&mut owner, KeyCode::Char('i'), KeyModifiers::CONTROL);
    for c in "temperature".chars() {
        key(&mut owner, KeyCode::Char(c), KeyModifiers::NONE);
    }
    assert_eq!(owner.model_form().fields(), [Field::Temperature]);
    key(&mut owner, KeyCode::Enter, KeyModifiers::NONE);
    owner.input(&Event::Paste("0.7".into()));
    key(&mut owner, KeyCode::Esc, KeyModifiers::NONE);
    assert!(
        owner.model_form().draft().values[1].is_empty(),
        "cancel never commits edit"
    );
    key(&mut owner, KeyCode::Enter, KeyModifiers::NONE);
    owner.input(&Event::Paste("0.7".into()));
    key(&mut owner, KeyCode::Enter, KeyModifiers::NONE);
    key(&mut owner, KeyCode::Tab, KeyModifiers::NONE);
    assert!(owner.model_form().draft().values[1].is_empty());
    key(&mut owner, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(owner.model_form().draft().values[1], "0.7");
    key(&mut owner, KeyCode::Char('r'), KeyModifiers::CONTROL);
    assert!(owner.model_form().draft().values[1].is_empty());
}
#[test]
fn cancel_requires_deliberate_discard_or_retains_local_drafts_without_writing() {
    let (mut owner, _) = loaded(0);
    owner.model_form_mut().draft_mut().values[0] = "23".into();
    key(&mut owner, KeyCode::Esc, KeyModifiers::NONE);
    assert!(owner.visible());
    assert!(matches!(
        key(&mut owner, KeyCode::Char('h'), KeyModifiers::NONE),
        Some(input::Action::Closed)
    ));
    assert!(owner.blockers().dirty);
    owner.retained();
    key(&mut owner, KeyCode::Esc, KeyModifiers::NONE);
    key(&mut owner, KeyCode::Char('d'), KeyModifiers::NONE);
    assert!(!owner.blockers().dirty);
    assert!(owner.model_form().pending.is_none());
}
#[test]
fn unknown_write_is_not_discarded_or_replayed_and_late_ack_resolves_origin() {
    let (mut owner, session) = loaded(0);
    owner.model_form_mut().draft_mut().values[0] = "23".into();
    let request = RequestOwner::capture(TabId(1), &session, 1, 2, 0);
    let job = owner.begin_save(request.clone(), Some(&pin())).unwrap();
    assert!(!owner.accept(
        Outcome {
            ticket: job.ticket.clone(),
            saving: true,
            result: Err(ClientError::Offline)
        },
        Some(&pin()),
        0
    ));
    assert!(owner.blockers().pending_effect);
    assert!(owner.begin_save(request.clone(), Some(&pin())).is_err());
    key(&mut owner, KeyCode::Esc, KeyModifiers::NONE);
    key(&mut owner, KeyCode::Char('d'), KeyModifiers::NONE);
    assert!(owner.visible());
    key(&mut owner, KeyCode::Char('h'), KeyModifiers::NONE);
    assert!(!owner.visible());
    let mut saved = view(job.ticket.target.clone(), 5);
    saved.model_default.max_output_tokens = Some(23);
    assert!(owner.accept(
        Outcome {
            ticket: job.ticket,
            saving: true,
            result: Ok(saved)
        },
        None,
        999
    ));
    assert!(!owner.blockers().pending_effect);
    assert!(!owner.blockers().dirty);
}
fn lost_write() -> (SettingsOwner, Session, Job) {
    let (mut owner, session) = loaded(0);
    owner.model_form_mut().draft_mut().values[0] = "23".into();
    let job = owner
        .begin_save(
            RequestOwner::capture(TabId(1), &session, 1, 2, 0),
            Some(&pin()),
        )
        .unwrap();
    assert!(!owner.accept(
        Outcome {
            ticket: job.ticket.clone(),
            saving: true,
            result: Err(ClientError::Offline)
        },
        Some(&pin()),
        0
    ));
    (owner, session, job)
}
fn review(
    owner: &mut SettingsOwner,
    session: &Session,
    generation: u64,
    result: Result<ModelSettingsView, ClientError>,
) -> bool {
    let job = owner
        .begin_reload(
            RequestOwner::capture(TabId(1), session, 1, generation, 0),
            Some(&pin()),
        )
        .unwrap();
    owner.accept(
        Outcome {
            ticket: job.ticket,
            saving: false,
            result,
        },
        Some(&pin()),
        0,
    )
}
#[test]
fn f5_reads_a_lost_write_while_a_write_in_flight_still_ignores_it() {
    let (mut owner, session) = loaded(0);
    owner.model_form_mut().draft_mut().values[0] = "23".into();
    let request = RequestOwner::capture(TabId(1), &session, 1, 2, 0);
    let job = owner.begin_save(request.clone(), Some(&pin())).unwrap();
    assert!(key(&mut owner, KeyCode::F(5), KeyModifiers::NONE).is_none());
    assert!(owner.begin_reload(request, Some(&pin())).is_err());
    assert!(!owner.accept(
        Outcome {
            ticket: job.ticket,
            saving: true,
            result: Err(ClientError::Offline)
        },
        Some(&pin()),
        0
    ));
    assert!(key(&mut owner, KeyCode::Char('s'), KeyModifiers::CONTROL).is_none());
    assert!(matches!(
        key(&mut owner, KeyCode::F(5), KeyModifiers::NONE),
        Some(input::Action::Reload)
    ));
}
#[test]
fn newer_revision_prevents_a_lost_write_committing_and_keeps_edits_for_review() {
    let (mut owner, session, lost) = lost_write();
    let read = Ok(view(lost.ticket.target.clone(), 5));
    assert!(review(&mut owner, &session, 3, read));
    assert_eq!(owner.take_settled().unwrap().request_generation, 2);
    assert!(!owner.blockers().pending_effect);
    assert!(owner.blockers().dirty);
    assert_eq!(owner.model_form().draft().values[0], "23");
    let again = owner
        .begin_save(
            RequestOwner::capture(TabId(1), &session, 1, 4, 0),
            Some(&pin()),
        )
        .unwrap();
    let Operation::Save(request) = &again.operation else {
        panic!()
    };
    assert_eq!(request.expected_revision, 5);
    assert_eq!(
        request.settings.as_ref().unwrap().max_output_tokens,
        Some(23)
    );
}
#[test]
fn unchanged_review_keeps_the_lost_write_pending_until_its_late_acknowledgement() {
    let (mut owner, session, lost) = lost_write();
    key(&mut owner, KeyCode::Esc, KeyModifiers::NONE);
    key(&mut owner, KeyCode::Char('d'), KeyModifiers::NONE);
    assert!(
        owner.blockers().pending_effect,
        "nothing is discarded before the write is settled"
    );
    key(&mut owner, KeyCode::Esc, KeyModifiers::NONE);
    let read = Ok(view(lost.ticket.target.clone(), 4));
    assert!(review(&mut owner, &session, 3, read));
    key(&mut owner, KeyCode::Esc, KeyModifiers::NONE);
    assert!(key(&mut owner, KeyCode::Char('d'), KeyModifiers::NONE).is_none());
    assert!(owner.blockers().pending_effect);
    assert!(owner.take_settled().is_none());
    let mut saved = view(lost.ticket.target.clone(), 5);
    saved.model_default.max_output_tokens = Some(23);
    assert!(owner.accept(
        Outcome {
            ticket: lost.ticket,
            saving: true,
            result: Ok(saved)
        },
        Some(&pin()),
        0
    ));
    assert!(!owner.blockers().pending_effect);
    assert!(!owner.blockers().dirty);
    assert_eq!(owner.model_form().draft().values[0], "23");
}
#[test]
fn review_that_finds_the_lost_write_settles_it_as_saved() {
    let (mut owner, session, lost) = lost_write();
    let mut saved = view(lost.ticket.target.clone(), 5);
    saved.model_default.max_output_tokens = Some(23);
    assert!(review(&mut owner, &session, 3, Ok(saved)));
    assert!(owner.take_settled().is_some());
    assert!(!owner.blockers().pending_effect);
    assert!(!owner.blockers().dirty);
    let form = owner.model_form();
    assert!(form.status.starts_with("Saved"));
    assert_eq!(form.view.as_ref().unwrap().revision, 5);
}
#[test]
fn catalog_refresh_does_not_block_reconciling_a_lost_write() {
    let (mut owner, session, lost) = lost_write();
    let mut fresh_pin = pin();
    fresh_pin.catalog_revision += 1;
    let job = owner
        .begin_reload(
            RequestOwner::capture(TabId(1), &session, 2, 3, 0),
            Some(&fresh_pin),
        )
        .unwrap();
    assert_eq!(
        job.ticket.target.catalog_revision,
        fresh_pin.catalog_revision
    );
    let mut saved = view(job.ticket.target.clone(), 5);
    saved.model_default.max_output_tokens = Some(23);
    assert!(owner.accept(
        Outcome {
            ticket: job.ticket,
            saving: false,
            result: Ok(saved)
        },
        Some(&fresh_pin),
        0
    ));
    assert!(!owner.blockers().pending_effect);
    assert_eq!(
        owner.take_settled().unwrap().request_generation,
        lost.ticket.owner.request_generation
    );
}

#[test]
fn reload_refreshes_only_clean_scopes_before_saving_another_field() {
    for dirty in [0, 1] {
        let (mut owner, session) = loaded(7);
        let clean = 1 - dirty;
        owner.model_form_mut().drafts[dirty].inherit = false;
        owner.model_form_mut().drafts[dirty].values[0] = "23".into();
        let job = owner
            .begin_reload(
                RequestOwner::capture(TabId(1), &session, 1, 2, 7),
                Some(&pin()),
            )
            .unwrap();
        let mut fresh = view(job.ticket.target.clone(), 5);
        if clean == 0 {
            fresh.model_default.max_output_tokens = Some(37);
        } else {
            fresh.chat_override = Some(ModelSettings {
                max_output_tokens: Some(37),
                ..Default::default()
            });
        }
        assert!(owner.accept(
            Outcome {
                ticket: job.ticket,
                saving: false,
                result: Ok(fresh)
            },
            Some(&pin()),
            7
        ));
        assert_eq!(owner.model_form().drafts[dirty].values[0], "23");
        assert_eq!(owner.model_form().drafts[clean].values[0], "37");
        let form = owner.model_form_mut();
        form.scope = if clean == 0 {
            SettingsScope::ModelDefault
        } else {
            SettingsScope::Chat
        };
        form.draft_mut().values[Field::Temperature.index()] = "1".into();
        let save = owner
            .begin_save(
                RequestOwner::capture(TabId(1), &session, 1, 3, 7),
                Some(&pin()),
            )
            .unwrap();
        let Operation::Save(request) = save.operation else {
            panic!()
        };
        assert_eq!(request.expected_revision, 5);
        assert_eq!(request.settings.unwrap().max_output_tokens, Some(37));
    }
}

#[test]
fn save_failures_show_one_dialog_line_and_keep_edits_without_replay() {
    for (name, error, unknown) in [
        (
            "rejected",
            ClientError::Refused {
                status: 403,
                message: "RAW_SERVER_MARKER".into(),
            },
            false,
        ),
        ("unknown", ClientError::InvalidResponse, true),
    ] {
        let (mut owner, session) = loaded(0);
        owner.model_form_mut().draft_mut().values[0] = "23".into();
        let request = RequestOwner::capture(TabId(1), &session, 1, 2, 0);
        let job = owner.begin_save(request.clone(), Some(&pin())).unwrap();
        assert_eq!(
            owner.accept(
                Outcome {
                    ticket: job.ticket,
                    saving: true,
                    result: Err(error)
                },
                Some(&pin()),
                0
            ),
            !unknown
        );
        assert_eq!(
            owner.model_form().error.as_deref(),
            Some(SAVE_NOT_CONFIRMED)
        );
        assert!(owner.model_form().status.is_empty());
        assert_eq!(owner.model_form().draft().values[0], "23");
        assert_eq!(owner.blockers().pending_effect, unknown);
        for width in [120, 80] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 40)).unwrap();
            terminal
                .draw(|frame| {
                    draw(
                        frame,
                        frame.area(),
                        &owner,
                        Default::default(),
                        Some(&pin()),
                        0,
                        false,
                    )
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let text = buffer
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert_eq!(text.matches(SAVE_NOT_CONFIRMED).count(), 1);
            assert!(!text.contains("RAW_SERVER_MARKER"));
            println!(
                "MODEL_FRAME {name}-{width} {width} {}",
                serde_json::to_string(
                    &buffer
                        .content
                        .iter()
                        .map(|cell| (
                            cell.symbol(),
                            format!("{:?}", cell.fg),
                            format!("{:?}", cell.bg)
                        ))
                        .collect::<Vec<_>>()
                )
                .unwrap()
            );
        }
        if unknown {
            assert!(owner.begin_save(request, Some(&pin())).is_err());
            assert!(review(
                &mut owner,
                &session,
                3,
                Ok(view(target(&pin(), 0), 4))
            ));
            assert!(owner.blockers().pending_effect);
            assert!(owner.model_form().status.is_empty());
            assert!(review(
                &mut owner,
                &session,
                4,
                Ok(view(target(&pin(), 0), 5))
            ));
        } else {
            assert!(owner.begin_save(request, Some(&pin())).is_ok());
        }
    }
}

#[test]
fn model_settings_labels_omit_account_scope_and_unknown_default_prose() {
    let (mut owner, _) = loaded(7);
    for scope in [SettingsScope::Chat, SettingsScope::ModelDefault] {
        owner.model_form_mut().scope = scope;
        for width in [120, 80] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 40)).unwrap();
            terminal
                .draw(|frame| {
                    draw(
                        frame,
                        frame.area(),
                        &owner,
                        Default::default(),
                        Some(&pin()),
                        7,
                        false,
                    )
                })
                .unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            assert!(text.contains("Apply to:"));
            assert!(text.contains("fixture-model · OpenAI"));
            for hidden in [
                "fixture-account",
                "scope",
                "unknown",
                "not an override",
                "/context-settings",
            ] {
                assert!(!text.contains(hidden), "{hidden}");
            }
        }
    }
}

#[test]
fn load_failure_and_recovery_keep_the_view_drafts_and_undo_quietly() {
    let (mut owner, session) = loaded(0);
    owner.model_form_mut().draft_mut().values[0] = "23".into();
    let mut editor = Editor::default();
    editor.set("2");
    editor.insert("3");
    owner.model_form_mut().editing = Some(FieldEdit {
        field: Field::Output,
        editor,
        original: String::new(),
    });
    let known = owner.model_form().view.clone();
    let drafts = owner.model_form().drafts.clone();
    let baseline = owner.model_form().baseline.clone();
    assert!(review(&mut owner, &session, 3, Err(ClientError::Offline)));
    assert_eq!(owner.model_form().view, known);
    assert_eq!(owner.model_form().drafts, drafts);
    assert_eq!(owner.model_form().baseline, baseline);
    assert!(owner.model_form().error.is_none());
    assert!(owner.model_form().status.is_empty());
    for width in [120, 80] {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 40)).unwrap();
        terminal
            .draw(|frame| {
                draw(
                    frame,
                    frame.area(),
                    &owner,
                    Default::default(),
                    Some(&pin()),
                    0,
                    false,
                )
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        println!(
            "MODEL_FRAME quiet-{width} {width} {}",
            serde_json::to_string(
                &buffer
                    .content
                    .iter()
                    .map(|cell| (
                        cell.symbol(),
                        format!("{:?}", cell.fg),
                        format!("{:?}", cell.bg)
                    ))
                    .collect::<Vec<_>>()
            )
            .unwrap()
        );
    }
    assert!(review(
        &mut owner,
        &session,
        4,
        Ok(view(target(&pin(), 0), 3))
    ));
    assert_eq!(owner.model_form().view, known);
    assert!(review(&mut owner, &session, 5, Ok(known.clone().unwrap())));
    assert_eq!(owner.model_form().view, known);
    assert_eq!(owner.model_form().drafts, drafts);
    assert_eq!(owner.model_form().baseline, baseline);
    assert!(owner.model_form().error.is_none());
    let edit = owner.model_form_mut().editing.as_mut().unwrap();
    assert_eq!(edit.editor.text(), "23");
    edit.editor.undo();
    assert_eq!(edit.editor.text(), "2");
}

#[test]
fn failed_review_leaves_the_write_unknown_and_f5_available_to_retry() {
    let (mut owner, session, _) = lost_write();
    assert!(review(&mut owner, &session, 3, Err(ClientError::Offline)));
    assert_eq!(
        owner.model_form().error.as_deref(),
        Some(SAVE_NOT_CONFIRMED)
    );
    assert!(owner.model_form().status.is_empty());
    assert!(owner.take_settled().is_none());
    assert!(owner.blockers().pending_effect);
    assert_eq!(owner.model_form().draft().values[0], "23");
    assert!(matches!(
        key(&mut owner, KeyCode::F(5), KeyModifiers::NONE),
        Some(input::Action::Reload)
    ));
}
#[test]
fn save_one_scope_preserves_other_unsaved_scope_and_revision_updates_without_mutating_run() {
    let (mut owner, session) = loaded(7);
    let form = owner.model_form_mut();
    form.drafts[0].values[0] = "17".into();
    form.drafts[1].inherit = false;
    form.drafts[1].values[0] = "19".into();
    let job = owner
        .begin_save(
            RequestOwner::capture(TabId(1), &session, 1, 2, 7),
            Some(&pin()),
        )
        .unwrap();
    let Operation::Save(request) = &job.operation else {
        panic!()
    };
    assert_eq!(request.scope, SettingsScope::Chat);
    assert_eq!(request.expected_revision, 4);
    let mut saved = view(job.ticket.target.clone(), 5);
    saved.chat_override = Some(ModelSettings {
        max_output_tokens: Some(19),
        ..Default::default()
    });
    assert!(owner.accept(
        Outcome {
            ticket: job.ticket,
            saving: true,
            result: Ok(saved)
        },
        Some(&pin()),
        7
    ));
    assert_eq!(owner.model_form().drafts[0].values[0], "17");
    assert!(owner.blockers().dirty);
    assert_eq!(owner.model_form().view.as_ref().unwrap().revision, 5);
}
#[test]
fn stale_load_epoch_target_model_aba_and_malformed_save_ack_fail_closed() {
    let session = session();
    let mut owner = SettingsOwner::default();
    let job = owner
        .begin(RequestOwner::capture(TabId(1), &session, 1, 1, 7), pin())
        .unwrap();
    owner.selection_changed();
    assert!(!owner.accept(
        Outcome {
            ticket: job.ticket.clone(),
            saving: false,
            result: Ok(view(job.ticket.target, 4))
        },
        Some(&pin()),
        7
    ));
    let (mut owner, session) = loaded(7);
    owner.model_form_mut().draft_mut().inherit = false;
    let job = owner
        .begin_save(
            RequestOwner::capture(TabId(1), &session, 1, 2, 7),
            Some(&pin()),
        )
        .unwrap();
    let mut wrong_ticket = job.ticket.clone();
    wrong_ticket.owner.session =
        Session::new(session.connection().clone(), session.context().clone());
    assert!(!owner.accept(
        Outcome {
            ticket: wrong_ticket,
            saving: true,
            result: Ok(view(job.ticket.target.clone(), 5))
        },
        Some(&pin()),
        7
    ));
    assert!(!owner.accept(
        Outcome {
            ticket: job.ticket.clone(),
            saving: true,
            result: Ok(view(job.ticket.target, 99))
        },
        Some(&pin()),
        7
    ));
    assert!(owner.model_form().pending.as_ref().unwrap().unknown);
}
#[test]
fn inherited_model_values_become_explicit_only_by_choice_and_provider_defaults_are_distinct() {
    let mut view = view(target(&pin(), 7), 4);
    view.model_default.max_output_tokens = Some(31);
    view.effective = view.model_default.clone();
    let mut draft = drafts(&view)[1].clone();
    assert!(draft.inherit);
    assert_eq!(draft.settings(&view.capabilities).unwrap(), None);
    draft.inherit = false;
    assert_eq!(
        draft
            .settings(&view.capabilities)
            .unwrap()
            .unwrap()
            .max_output_tokens,
        Some(31)
    );
    assert_eq!(
        Draft::empty().settings(&view.capabilities).unwrap(),
        Some(ModelSettings::default())
    );
}
#[test]
fn dirty_form_cannot_issue_reads_or_writes_under_a_new_session_epoch_or_tab() {
    let (mut owner, session) = loaded(0);
    owner.model_form_mut().draft_mut().values[0] = "23".into();
    let new_epoch = Session::new(session.connection().clone(), session.context().clone());
    let wrong_epoch = RequestOwner::capture(TabId(1), &new_epoch, 1, 2, 0);
    assert!(owner.begin_save(wrong_epoch.clone(), Some(&pin())).is_err());
    assert!(owner.begin_reload(wrong_epoch, Some(&pin())).is_err());
    let wrong_tab = RequestOwner::capture(TabId(2), &session, 1, 2, 0);
    assert!(owner.begin_save(wrong_tab.clone(), Some(&pin())).is_err());
    assert!(owner.begin_reload(wrong_tab, Some(&pin())).is_err());
    assert!(owner.blockers().dirty);
    assert!(owner.model_form().pending.is_none());
}
#[test]
fn matching_target_revision_but_wrong_saved_value_is_not_an_acknowledgement() {
    let (mut owner, session) = loaded(0);
    owner.model_form_mut().draft_mut().values[0] = "23".into();
    let job = owner
        .begin_save(
            RequestOwner::capture(TabId(1), &session, 1, 2, 0),
            Some(&pin()),
        )
        .unwrap();
    assert!(!owner.accept(
        Outcome {
            ticket: job.ticket.clone(),
            saving: true,
            result: Ok(view(job.ticket.target, 5))
        },
        Some(&pin()),
        0
    ));
    assert!(owner.model_form().pending.as_ref().unwrap().unknown);
    assert_eq!(owner.model_form().draft().values[0], "23");
}
#[test]
fn definite_conflict_retains_edits_and_explicit_reload_does_not_overwrite_them() {
    let (mut owner, session) = loaded(0);
    owner.model_form_mut().draft_mut().values[0] = "23".into();
    let request = RequestOwner::capture(TabId(1), &session, 1, 2, 0);
    let job = owner.begin_save(request.clone(), Some(&pin())).unwrap();
    assert!(owner.accept(
        Outcome {
            ticket: job.ticket,
            saving: true,
            result: Err(ClientError::Conflict)
        },
        Some(&pin()),
        0
    ));
    assert!(!owner.blockers().pending_effect);
    assert!(owner.blockers().dirty);
    let load = owner.begin_reload(request, Some(&pin())).unwrap();
    let mut observed = view(load.ticket.target.clone(), 8);
    observed.model_default.max_output_tokens = Some(30);
    assert!(owner.accept(
        Outcome {
            ticket: load.ticket,
            saving: false,
            result: Ok(observed)
        },
        Some(&pin()),
        0
    ));
    assert_eq!(owner.model_form().draft().values[0], "23");
    assert_eq!(owner.model_form().baseline[0].values[0], "30");
}

#[test]
fn pv2c_saved_thinking_survives_other_settings_edits() {
    let caps = ModelSettingsCapabilities {
        max_output_tokens: Some(100),
        thinking_enabled: true,
        thinking_budget_tokens: Some(NumericControl {
            min: 1.into(),
            max: 8192.into(),
            default_hint: None,
        }),
        ..Default::default()
    };
    for (thinking_enabled, thinking_budget_tokens) in
        [(Some(true), Some(2048)), (Some(false), None), (None, None)]
    {
        let mut saved = ModelSettings {
            thinking_enabled,
            thinking_budget_tokens,
            ..Default::default()
        };
        let mut draft = Draft::from_settings(&saved, false);
        draft.values[Field::Output.index()] = "42".into();
        saved.max_output_tokens = Some(42);
        assert_eq!(draft.settings(&caps).unwrap(), Some(saved));
    }
}
