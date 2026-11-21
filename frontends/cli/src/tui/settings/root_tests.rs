//! Mounted feature fixtures: synthetic public descriptors and disposable loopback.
//! No provider, installed daemon, database, production clipboard or host PTY.
use super::tests;
use super::*;
use crate::tui::test_support::screen;
use crate::tui::*;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use kanto_client::connection::ResourceContext;
use ratatui::{backend::TestBackend, Terminal};
use std::{
    io::{Read, Write},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

fn app() -> TuiApp {
    TuiApp::new(TuiState {
        connection: tests::session(),
        runtime: None,
        no_color: false,
        access: None,
        codemode: kanto_contracts::configuration::Codemode::Only,
        extension_count: 0,
    })
}
impl TuiApp {
    fn model_form(&self) -> &Form {
        self.selected().transcript.settings.model_form()
    }
    fn model_form_mut(&mut self) -> &mut Form {
        self.selected_mut().transcript.settings.model_form_mut()
    }
}

fn select_model(app: &mut TuiApp) {
    let pin = tests::pin();
    let chat = app.selected_mut();
    chat.context.provider = Some(pin.provider_id.clone());
    chat.context.account = Some(pin.account_id.clone());
    chat.context.model = Some(pin.model_id.clone());
    chat.transcript.model_pin = Some(pin);
}
fn key(app: &mut TuiApp, code: KeyCode, modifiers: KeyModifiers) -> bool {
    app.handle_event(Event::Key(KeyEvent::new(code, modifiers)))
        .unwrap()
}
fn load_fixture(app: &mut TuiApp) {
    let ticket = app.model_form().load.as_ref().unwrap().clone();
    let view = tests::view(ticket.target.clone(), 4);
    app.apply_completion(Completion::Settings(Outcome {
        ticket,
        saving: false,
        result: Ok(view),
    }))
    .unwrap();
}
#[test]
fn explicit_command_requires_real_catalog_pin_and_never_changes_composer_or_attachments() {
    let mut app = app();
    app.handle_paste("draft 👩‍💻".into()).unwrap();
    app.selected_mut()
        .context
        .attachments
        .push("saved-input".into());
    let address = &app.selected().editor as *const _;
    let revision = app.selected().editor.revision();
    app.handle_command("/model-options").unwrap();
    assert!(!app.selected().transcript.settings.visible());
    assert!(app.selected().transcript.status.contains("/models"));
    select_model(&mut app);
    app.handle_command("/model-options").unwrap();
    load_fixture(&mut app);
    assert!(screen(&mut app, 120, 40).contains("Model settings"));
    assert!(!screen(&mut app, 70, 28).contains("Simulation"));
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    app.handle_paste("13".into()).unwrap();
    key(&mut app, KeyCode::Char('z'), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(&app.selected().editor as *const _, address);
    assert_eq!(app.selected().editor.revision(), revision);
    assert_eq!(app.selected().editor.text(), "draft 👩‍💻");
    assert_eq!(app.selected().context.attachments, ["saved-input"]);
    key(&mut app, KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert!(app.selected().editor.is_empty());
}
#[test]
fn palette_entry_is_discoverable_and_mounted_without_claiming_global_settings() {
    let mut app = app();
    select_model(&mut app);
    key(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
    for c in "model options".chars() {
        key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
    }
    assert!(screen(&mut app, 120, 40).contains("Model options"));
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.selected().transcript.settings.visible());
    load_fixture(&mut app);
    let rendered = screen(&mut app, 120, 40);
    assert!(rendered.contains("Ctrl+S save"));
    assert!(rendered.contains("Apply to: Model default"));
    assert!(!rendered.contains("save scope") && !rendered.contains("/context-settings"));
    assert_eq!(app.model_form().origin.target.catalog_revision, 3);
}
#[test]
fn settings_modal_dims_background_and_places_cursor_in_its_search_field() {
    let mut app = app();
    select_model(&mut app);
    app.open_model_settings().unwrap();
    load_fixture(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    crate::tui::terminal::draw(&mut terminal, &mut app).unwrap();
    let cursor = terminal.get_cursor_position().unwrap();
    let buffer = terminal.backend().buffer();
    assert!(buffer[(0, 0)]
        .modifier
        .contains(ratatui::style::Modifier::DIM));
    assert!(!buffer[(cursor.x, cursor.y)]
        .modifier
        .contains(ratatui::style::Modifier::DIM));
    let row = (0..120)
        .map(|x| buffer[(x, cursor.y)].symbol())
        .collect::<String>();
    assert!(
        row.contains("Search fields:"),
        "cursor belongs to the modal search, not the retained composer"
    );
}
#[test]
fn tab_switch_invalidates_load_aba_and_retains_dirty_form_and_actual_editor() {
    let mut app = app();
    select_model(&mut app);
    app.handle_paste("composer unchanged".into()).unwrap();
    let first = app.selected_id();
    let address = &app.selected().editor as *const _;
    app.open_model_settings().unwrap();
    let stale = app.model_form().load.as_ref().unwrap().clone();
    let session = app.state.connection.clone();
    let second = app
        .sessions
        .fresh_draft(
            &session,
            (ChatView::new(&session, false), WorkbenchOwner::default()),
        )
        .unwrap();
    app.dispatch_intent(UiIntent::ActivateTab(first)).unwrap();
    app.apply_completion(Completion::Settings(Outcome {
        ticket: stale.clone(),
        saving: false,
        result: Ok(tests::view(stale.target, 4)),
    }))
    .unwrap();
    assert!(app.model_form().view.is_none());
    app.open_model_settings().unwrap();
    load_fixture(&mut app);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    app.handle_paste("27".into()).unwrap();
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(settings::resources(&app.selected().transcript, &app.selected().workbench).dirty);
    app.dispatch_intent(UiIntent::ActivateTab(second)).unwrap();
    app.handle_paste("second composer".into()).unwrap();
    app.dispatch_intent(UiIntent::ActivateTab(first)).unwrap();
    assert_eq!(app.model_form().draft().values[0], "27");
    assert_eq!(&app.selected().editor as *const _, address);
    assert_eq!(app.selected().editor.text(), "composer unchanged");
    key(&mut app, KeyCode::Char('q'), KeyModifiers::CONTROL);
    assert!(app.selected().transcript.status.contains("Can't quit yet"));
}
#[test]
fn model_account_aba_cannot_install_a_delayed_load_and_dirty_edits_cannot_retarget() {
    let mut app = app();
    select_model(&mut app);
    app.open_model_settings().unwrap();
    let stale = app.model_form().load.as_ref().unwrap().clone();
    app.handle_command("/account other").unwrap();
    app.handle_command("/account fixture-account").unwrap();
    app.apply_completion(Completion::Settings(Outcome {
        ticket: stale.clone(),
        saving: false,
        result: Ok(tests::view(stale.target, 4)),
    }))
    .unwrap();
    assert!(app.model_form().view.is_none());
    assert!(app.selected().transcript.model_pin.is_none());
    // Returning to the old account does not restore its catalog pin implicitly.
    select_model(&mut app);
    app.open_model_settings().unwrap();
    load_fixture(&mut app);
    app.model_form_mut().draft_mut().values[0] = "21".into();
    app.handle_command("/account other").unwrap();
    let request = app
        .sessions
        .capture_request(app.selected_id(), RequestKind::Mutation)
        .unwrap();
    let pin = settings::current_pin(&app.selected().transcript, &app.selected().context);
    assert!(app
        .selected_mut()
        .transcript
        .settings
        .begin_save(request.clone(), pin.as_ref())
        .is_err());
    app.sessions.finish_request(&request).unwrap();
    assert_eq!(app.model_form().draft().values[0], "21");
}
#[test]
fn unknown_effect_guards_close_and_quit_and_late_ack_applies_only_to_closed_origin() {
    let mut app = app();
    select_model(&mut app);
    app.open_model_settings().unwrap();
    load_fixture(&mut app);
    let first = app.selected_id();
    app.model_form_mut().draft_mut().values[0] = "21".into();
    let owner = app
        .sessions
        .capture_request(first, RequestKind::Mutation)
        .unwrap();
    let job = app
        .selected_mut()
        .transcript
        .settings
        .begin_save(owner.clone(), Some(&tests::pin()))
        .unwrap();
    app.apply_completion(Completion::Settings(Outcome {
        ticket: job.ticket.clone(),
        saving: true,
        result: Err(ClientError::InvalidResponse),
    }))
    .unwrap();
    app.dispatch_intent(UiIntent::CloseTab(first)).unwrap();
    assert_eq!(app.close_confirmation, Some(first));
    key(&mut app, KeyCode::Char('r'), KeyModifiers::NONE);
    assert!(app.sessions.get(first).unwrap().is_closed());
    app.handle_paste("selected new owner".into()).unwrap();
    assert!(!app.guarded_quit());
    let mut saved = tests::view(job.ticket.target.clone(), 5);
    saved.model_default.max_output_tokens = Some(21);
    app.apply_completion(Completion::Settings(Outcome {
        ticket: job.ticket,
        saving: true,
        result: Ok(saved),
    }))
    .unwrap();
    assert!(
        !app.sessions
            .get(first)
            .unwrap()
            .transcript
            .settings
            .blockers()
            .pending_effect
    );
    assert!(app.sessions.with_request(&owner, |_| ()).is_none());
    assert_eq!(app.selected().editor.text(), "selected new owner");
    assert!(app.selected().transcript.settings.form.is_none());
    app.dispatch_intent(UiIntent::ReopenTab).unwrap();
    assert_eq!(app.selected_id(), first);
    assert!(app.model_form().status.starts_with("Saved"));
}

pub(in crate::tui) struct Loopback {
    pub(in crate::tui) origin: String,
    pub(in crate::tui) requests: Arc<Mutex<Vec<(String, serde_json::Value)>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Drop for Loopback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}
impl Loopback {
    pub(in crate::tui) fn new(
        script: impl Fn(&str, &serde_json::Value) -> (u16, Vec<u8>) + Send + 'static,
    ) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::spawn(move || {
            while !stopped.load(Ordering::SeqCst) {
                let (mut stream, _) = match listener.accept() {
                    Ok(value) => value,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                        continue;
                    }
                    Err(error) => panic!("{error}"),
                };
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                    .unwrap();
                let mut bytes = Vec::new();
                let mut chunk = [0; 4096];
                let end = loop {
                    let count = stream.read(&mut chunk).unwrap();
                    if count == 0 && bytes.is_empty() {
                        break None; // A pooled connection can close without sending a request.
                    }
                    assert!(count > 0);
                    bytes.extend_from_slice(&chunk[..count]);
                    if let Some(index) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                        break Some(index + 4);
                    }
                };
                let Some(end) = end else { continue };
                let headers = String::from_utf8_lossy(&bytes[..end]);
                let route = headers
                    .lines()
                    .next()
                    .unwrap()
                    .split_whitespace()
                    .nth(1)
                    .unwrap()
                    .to_owned();
                let length: usize = headers
                    .lines()
                    .find_map(|line| {
                        line.split_once(':')
                            .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                            .map(|(_, value)| value.trim().parse().unwrap())
                    })
                    .unwrap();
                while bytes.len() < end + length {
                    let count = stream.read(&mut chunk).unwrap();
                    assert!(count > 0);
                    bytes.extend_from_slice(&chunk[..count]);
                }
                let request: serde_json::Value =
                    serde_json::from_slice(&bytes[end..end + length]).unwrap();
                recorded
                    .lock()
                    .unwrap()
                    .push((route.clone(), request.clone()));
                let (status, body) = script(&route, &request);
                if status == 0 {
                    continue;
                } // write accepted by fixture, response deliberately lost
                let content_type = if route == kanto_contracts::daemon::observation::RUN_EVENTS {
                    "application/stream+json"
                } else {
                    "application/json"
                };
                let headers = format!("HTTP/1.1 {status} fixture\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                stream.write_all(headers.as_bytes()).unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        Self {
            origin,
            requests,
            stop,
            thread: Some(thread),
        }
    }
    pub(in crate::tui) fn app(&self, runtime: &tokio::runtime::Runtime) -> TuiApp {
        TuiApp::new(TuiState {
            connection: Session::new(
                HttpConnection::new(&self.origin, "fixture-only")
                    .unwrap()
                    .into(),
                ResourceContext {
                    runtime_id: "1234567890abcdef1234567890abcdef".into(),
                    principal_id: "principal".into(),
                    project_directory_id: Some("project".into()),
                },
            ),
            runtime: Some(runtime.handle().clone()),
            no_color: false,
            access: None,
            codemode: kanto_contracts::configuration::Codemode::Only,
            extension_count: 0,
        })
    }
}
pub(in crate::tui) fn pump(app: &mut TuiApp, done: impl Fn(&TuiApp) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    while !done(app) {
        app.drain_runtime_events().unwrap();
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}
#[test]
fn typed_loopback_load_and_keyboard_save_send_exact_model_chat_catalog_scope_and_revision() {
    let daemon = Loopback::new(|path, body| {
        let value = match path {
            "/api/app/model-settings/load" => {
                tests::view(serde_json::from_value(body["target"].clone()).unwrap(), 4)
            }
            "/api/app/model-settings/save" => {
                let request: SaveModelSettings =
                    serde_json::from_value(body["request"].clone()).unwrap();
                let mut view = tests::view(request.target, request.expected_revision + 1);
                view.chat_override = request.settings;
                view
            }
            _ => panic!("unexpected operation {path}"),
        };
        (200, serde_json::to_vec(&value).unwrap())
    });
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let mut app = daemon.app(&runtime);
    let session = app.state.connection.clone();
    app.sessions
        .open_chat(&session, 7, || {
            (ChatView::new(&session, false), WorkbenchOwner::default())
        })
        .unwrap();
    select_model(&mut app);
    app.handle_paste("original composer".into()).unwrap();
    let address = &app.selected().editor as *const _;
    let revision = app.selected().editor.revision();
    app.handle_command("/model-options").unwrap();
    pump(&mut app, |app| app.model_form().view.is_some());
    key(&mut app, KeyCode::Char('i'), KeyModifiers::CONTROL); // explicit, not inherited
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    app.handle_paste("19".into()).unwrap();
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    pump(&mut app, |app| app.model_form().status.starts_with("Saved"));
    let records = daemon.requests.lock().unwrap();
    assert_eq!(records.len(), 2);
    let saved: SaveModelSettings = serde_json::from_value(records[1].1["request"].clone()).unwrap();
    assert_eq!(saved.target, target(&tests::pin(), 7));
    assert_eq!(saved.expected_revision, 4);
    assert_eq!(saved.scope, SettingsScope::Chat);
    assert_eq!(saved.settings.unwrap().max_output_tokens, Some(19));
    assert_eq!(&app.selected().editor as *const _, address);
    assert_eq!(app.selected().editor.revision(), revision);
    assert_eq!(app.selected().editor.text(), "original composer");
}
#[test]
fn typed_loopback_lost_save_ack_is_never_replayed_but_f5_reads_it_and_the_user_reapplies() {
    let writes = AtomicUsize::new(0);
    let revision = Arc::new(AtomicUsize::new(4));
    let saved_revision = revision.clone();
    let daemon = Loopback::new(move |path, body| match path {
        "/api/app/model-settings/load" => (
            200,
            serde_json::to_vec(&tests::view(
                serde_json::from_value(body["target"].clone()).unwrap(),
                saved_revision.load(Ordering::SeqCst) as i64,
            ))
            .unwrap(),
        ),
        "/api/app/model-settings/save" => {
            // Only the first write loses its response; the later one is acknowledged.
            if writes.fetch_add(1, Ordering::SeqCst) == 0 {
                return (0, Vec::new());
            }
            let request: SaveModelSettings =
                serde_json::from_value(body["request"].clone()).unwrap();
            assert_eq!(request.expected_revision, 5);
            assert_eq!(request.scope, SettingsScope::ModelDefault);
            assert_eq!(
                request.settings.as_ref().unwrap().max_output_tokens,
                Some(19)
            );
            let mut view = tests::view(request.target, request.expected_revision + 1);
            view.model_default = request.settings.unwrap();
            (200, serde_json::to_vec(&view).unwrap())
        }
        _ => panic!("unexpected {path}"),
    });
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let mut app = daemon.app(&runtime);
    select_model(&mut app);
    app.open_model_settings().unwrap();
    pump(&mut app, |app| app.model_form().view.is_some());
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    app.handle_paste("19".into()).unwrap();
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    pump(&mut app, |app| {
        app.model_form()
            .pending
            .as_ref()
            .is_some_and(|save| save.unknown)
    });
    let count = |route: &str| {
        daemon
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path.ends_with(route))
            .count()
    };
    let pending_effect = |app: &TuiApp| {
        let chat = app.selected();
        chat.blockers(settings::resources(&chat.transcript, &chat.workbench))
            .pending_effect
    };
    for _ in 0..3 {
        key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    }
    app.drain_runtime_events().unwrap();
    assert_eq!(count("/save"), 1);
    assert!(!app.guarded_quit());
    assert!(pending_effect(&app));
    // Wait for the automatic confirmation read before asking for another one.
    pump(&mut app, |app| app.model_form().load.is_none());
    assert_eq!((count("/save"), count("/load")), (1, 2));
    // An unchanged read cannot rule out the original write arriving late.
    key(&mut app, KeyCode::F(5), KeyModifiers::NONE);
    pump(&mut app, |app| app.model_form().load.is_none());
    assert_eq!((count("/save"), count("/load")), (1, 3));
    assert!(pending_effect(&app));
    assert!(app.model_form().pending.as_ref().unwrap().unknown);
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(count("/save"), 1);
    // A different writer advances the revision without applying our edit.
    // That prevents the lost write from committing against revision 4.
    revision.store(5, Ordering::SeqCst);
    key(&mut app, KeyCode::F(5), KeyModifiers::NONE);
    pump(&mut app, |app| app.model_form().pending.is_none());
    assert_eq!((count("/save"), count("/load")), (1, 4));
    assert!(!pending_effect(&app));
    assert_eq!(app.model_form().draft().values[Field::Output.index()], "19");
    // Re-applying is the user's explicit choice, against the revision just read.
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    pump(&mut app, |app| app.model_form().status.starts_with("Saved"));
    assert_eq!(count("/save"), 2);
    assert!(!pending_effect(&app));
}

#[test]
fn model_and_account_changes_clear_dependent_choices() {
    let mut app = app();
    app.selected_mut().context.thinking = Some(ThinkingVariant::XHigh);
    let pin = tests::pin();
    app.selected_mut().select_model(
        pin.provider_id.clone(),
        pin.model_id.clone(),
        Some(pin.clone()),
    );
    assert_eq!(
        app.selected().context.thinking,
        Some(ThinkingVariant::Default)
    );
    app.handle_command("/model other-provider/other-model")
        .unwrap();
    assert_eq!(
        app.selected().context.provider.as_deref(),
        Some("other-provider")
    );
    assert_eq!(app.selected().context.model.as_deref(), Some("other-model"));
    assert_eq!(app.selected().context.account, None);
    assert_eq!(
        app.selected().context.thinking,
        Some(ThinkingVariant::Default)
    );
    assert!(app.picker_context(false).model.is_none());
    app.selected_mut()
        .select_model(pin.provider_id.clone(), pin.model_id.clone(), Some(pin));
    app.handle_command("/account replacement").unwrap();
    assert_eq!(
        app.selected().context.account.as_deref(),
        Some("replacement")
    );
    assert!(app.picker_context(false).model.is_none());
}
