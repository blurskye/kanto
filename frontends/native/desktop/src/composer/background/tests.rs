use super::*;
use crate::composer::Composer;
use gpui::{AppContext, TestAppContext};
use kanto_contracts::runs::RunPhase;
use std::sync::LazyLock;

static NETWORK: LazyLock<tokio::runtime::Runtime> =
    LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());

fn worker(
    run: &str,
    chat: i64,
    parent: Option<&str>,
    name: &str,
    status: RunLifecycleState,
) -> Worker {
    Worker {
        run_id: run.into(),
        root_run_id: "root".into(),
        chat_id: chat,
        parent_run_id: parent.map(Into::into),
        depth: if parent.is_some() { 1 } else { 0 },
        agent_id: None,
        name: name.into(),
        bot_id: None,
        provider_id: None,
        model_id: None,
        status,
        phase: RunPhase::Terminal,
        created_at: Some(100),
        started_at: Some(100),
        ended_at: None,
        assignment: format!("Task  of\n{name}"),
        assignment_truncated: false,
        error: None,
    }
}

/// Main chat 1 runs "root"; Atlas (chat 2) works and spawned Probe (chat 3); Sol (chat 4) is
/// done; five more finished agents fill the level past four.
fn tree() -> Vec<Worker> {
    use RunLifecycleState::*;
    let mut workers = vec![
        worker("root", 1, None, "Main", Running),
        worker("atlas", 2, Some("root"), "Atlas", Running),
        worker("probe", 3, Some("atlas"), "Probe", Running),
        worker("sol", 4, Some("root"), "Sol", Completed),
    ];
    for (index, status) in [Failed, Cancelled, Completed, Completed, Interrupted]
        .into_iter()
        .enumerate()
    {
        let mut done = worker(
            &format!("old{index}"),
            10 + index as i64,
            Some("root"),
            &format!("Old{index}"),
            status,
        );
        done.started_at = Some(10 + index as i64);
        workers.push(done);
    }
    workers
}

fn titles(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|row| format!("{}{}", "  ".repeat(row.depth), row.title))
        .collect()
}

#[test]
fn the_subagents_tab_is_a_tree_from_the_main_chat() {
    let rows = agent_rows(&tree(), 1, 1, false, "", &HashSet::new(), 160, "Review");
    assert_eq!(titles(&rows), ["Main chat", "  Atlas", "    Probe"]);
    assert!(rows[0].current, "the main chat on screen reads Viewing");
    assert_eq!(rows[0].state_label(), "Viewing");
    assert_eq!(rows[0].detail, "Review");
    assert_eq!(rows[1].detail, "Task of Atlas", "the task on one line");
    assert_eq!(rows[1].state_label(), "Running 1m");
    assert_eq!(
        rows[1].kind,
        RowKind::Agent {
            chat_id: 2,
            run_id: Some("atlas".into())
        }
    );
}

#[test]
fn show_retired_adds_finished_agents_and_a_level_ends_with_more() {
    let rows = agent_rows(&tree(), 1, 1, true, "", &HashSet::new(), 160, "");
    assert_eq!(
        titles(&rows),
        [
            "Main chat",
            "  Atlas",
            "    Probe",
            "  Sol",
            "  Old4",
            "  Old3",
            "  +3 more"
        ]
    );
    assert_eq!(rows[3].state_label(), "Done");
    assert_eq!(rows[4].state_label(), "Failed", "an interrupted run failed");
    let expanded = HashSet::from([1]);
    let rows = agent_rows(&tree(), 1, 1, true, "", &expanded, 160, "");
    assert_eq!(rows.len(), 1 + 3 + 5);
    assert!(rows
        .iter()
        .any(|row| row.title == "Old1" && row.state_label() == "Stopped"));
}

#[test]
fn a_finished_agent_on_the_way_to_the_chat_on_screen_stays_listed() {
    let mut workers = tree();
    workers[1].status = RunLifecycleState::Completed;
    let rows = agent_rows(&workers, 1, 3, false, "probe", &HashSet::new(), 160, "");
    assert_eq!(titles(&rows), ["Main chat", "  Atlas", "    Probe"]);
    assert_eq!(rows[1].state_label(), "Done");
    assert!(!rows[0].current);
    assert_eq!(rows[2].state_label(), "Viewing · Running 1m");
    let rows = agent_rows(&workers, 1, 1, false, "zzz", &HashSet::new(), 160, "");
    assert_eq!(
        titles(&rows),
        ["Main chat"],
        "the search filters the agents"
    );
}

#[test]
fn a_chat_continued_in_a_later_turn_is_one_row() {
    let mut workers = tree();
    let mut again = worker("sol2", 4, Some("root"), "Sol", RunLifecycleState::Running);
    again.started_at = Some(150);
    workers.push(again);
    let rows = agent_rows(&workers, 1, 1, false, "", &HashSet::new(), 160, "");
    assert_eq!(
        titles(&rows),
        ["Main chat", "  Sol", "  Atlas", "    Probe"]
    );
    assert_eq!(
        rows[1].kind,
        RowKind::Agent {
            chat_id: 4,
            run_id: Some("sol2".into())
        }
    );
}

fn job(id: &str, status: &str, exit: Option<i32>, started_at: i64) -> BackgroundJob {
    BackgroundJob {
        id: id.into(),
        chat_id: 7,
        started_by_run_id: "run".into(),
        command: format!("pytest {id}"),
        cwd: "/work/lab".into(),
        notify: Default::default(),
        status: status.into(),
        exit_code: exit,
        started_at,
        ended_at: (status != "running").then_some(started_at + 5),
    }
}

#[test]
fn shells_list_running_commands_and_retired_ones_on_request() {
    let jobs = [
        job("old", "running", None, 1),
        job("term", "stopped", Some(143), 2),
        job("ok", "exited", Some(0), 3),
        job("bad", "exited", Some(2), 4),
        job("new", "running", None, 5),
    ];
    let rows = shell_rows(&jobs, false, "", 65);
    assert_eq!(titles(&rows), ["pytest new", "pytest old"]);
    assert_eq!(rows[0].state_label(), "Running 1m");
    let rows = shell_rows(&jobs, true, "", 65);
    let states: Vec<_> = rows.iter().map(Row::state_label).collect();
    assert_eq!(
        states,
        ["Running 1m", "Running 1m 4s", "Failed", "Done", "Stopped"]
    );
    assert_eq!(shell_rows(&jobs, true, "TERM", 65).len(), 1);
    assert_eq!(
        shell_rows(&jobs, true, "/work", 65).len(),
        5,
        "the folder matches"
    );
}

fn script(call: &str, title: &str, state: ScriptState, started_at: i64) -> BackgroundScript {
    BackgroundScript {
        chat_id: 7,
        run_id: "run".into(),
        call_id: call.into(),
        title: title.into(),
        source: Some(format!("// {title}\nconst files = await tools.read();")),
        state,
        started_at,
        ended_at: (state != ScriptState::Running).then_some(started_at + 2),
        calls: Vec::new(),
        result: None,
    }
}

#[test]
fn scripts_search_their_source_too() {
    let scripts = [
        script("a", "Count the files", ScriptState::Running, 1),
        script("b", "Sum the sizes", ScriptState::Stopped, 2),
    ];
    let rows = script_rows(&scripts, false, "", 31);
    assert_eq!(titles(&rows), ["Count the files"]);
    assert_eq!(rows[0].detail, "QuickJS");
    assert_eq!(rows[0].state_label(), "Running 30s");
    let rows = script_rows(&scripts, true, "tools.read", 31);
    assert_eq!(titles(&rows), ["Count the files", "Sum the sizes"]);
    assert_eq!(rows[1].state_label(), "Stopped");
}

fn session() -> Session {
    Session {
        machine: None,
        runtime_id: "test".into(),
        connection: kanto_client::http::HttpConnection::new("http://localhost:9", "test-token")
            .unwrap()
            .into(),
    }
}

/// The text fields' bindings, as `main` binds them: they run before any key listener.
fn bind_input_keys(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.bind_keys(crate::composer::input::key_bindings());
        cx.set_global(net::Runtime(NETWORK.handle().clone()));
    });
}

#[gpui::test]
fn the_panels_keys_follow_the_mock(cx: &mut TestAppContext) {
    bind_input_keys(cx);
    let (panel, cx) = cx.add_window_view(|_, cx| BackgroundPanel::new(session(), cx));
    let events = Rc::new(std::cell::RefCell::new(Vec::new()));
    panel.update_in(cx, |panel, window, cx| {
        let seen = events.clone();
        cx.subscribe(&cx.entity(), move |_, _, event: &BackgroundEvent, _| {
            seen.borrow_mut().push(event.clone())
        })
        .detach();
        panel.opened(BackgroundTab::Subagents, cx);
        panel.set_tree(&session(), 1, 1, "Review".into(), &tree(), cx);
        window.focus(&panel.focus);
    });
    cx.run_until_parked();
    // Down stops at the last row.
    cx.simulate_keystrokes("down down down down");
    panel.update(cx, |panel, _| assert_eq!(panel.selected, 2));
    cx.simulate_keystrokes("ctrl-a");
    panel.update(cx, |panel, _| {
        assert!(panel.retired);
        assert_eq!(panel.selected, 0);
    });
    cx.simulate_keystrokes("right");
    panel.update(cx, |panel, _| assert_eq!(panel.tab, BackgroundTab::Shells));
    cx.simulate_keystrokes("left left");
    panel.update(cx, |panel, _| assert_eq!(panel.tab, BackgroundTab::Scripts));
    cx.simulate_keystrokes("right");
    // Typing goes to the search; then ←→ move its caret instead of the tabs.
    cx.simulate_keystrokes("p");
    panel.update_in(cx, |panel, window, cx| {
        assert_eq!(panel.query, "p");
        assert!(panel.search.read(cx).focus_handle(cx).is_focused(window));
    });
    // The search field has the keys now; the panel still takes the arrows, Enter and Ctrl+A.
    cx.simulate_keystrokes("left");
    panel.update(cx, |panel, _| {
        assert_eq!(panel.tab, BackgroundTab::Subagents)
    });
    cx.simulate_keystrokes("ctrl-a");
    panel.update(cx, |panel, _| assert!(!panel.retired));
    // "p" leaves Main chat alone: Atlas doesn't match, so Probe under it isn't reached.
    panel.update(cx, |panel, _| assert_eq!(panel.rows().len(), 1));
    cx.simulate_keystrokes("enter");
    assert_eq!(
        events.borrow().last(),
        Some(&BackgroundEvent::Open {
            chat_id: 1,
            name: String::new()
        })
    );
    // Up on the first row goes back to the message; so does Esc.
    cx.simulate_keystrokes("up");
    assert_eq!(events.borrow().last(), Some(&BackgroundEvent::Close));
    events.borrow_mut().clear();
    cx.simulate_keystrokes("escape");
    assert_eq!(events.borrow().as_slice(), [BackgroundEvent::Close]);
}

#[gpui::test]
fn the_open_panel_reads_once_then_refreshes_on_its_event_or_reconnect(cx: &mut TestAppContext) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let (origin, server) = NETWORK.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut scripts = 0;
            loop {
                let (socket, _) = listener.accept().await.unwrap();
                let mut socket = BufReader::new(socket);
                let mut header = String::new();
                socket.read_line(&mut header).await.unwrap();
                let is_scripts = header.starts_with("POST /api/conversations/scripts ");
                loop {
                    header.clear();
                    if socket.read_line(&mut header).await.unwrap() == 0 || header == "\r\n" {
                        break;
                    }
                }
                let body = if is_scripts {
                    scripts += 1;
                    let title = format!("Read {scripts}");
                    serde_json::json!({
                        "scripts": [script("call", &title, ScriptState::Running, 1)],
                        "next_before": null,
                    })
                    .to_string()
                } else {
                    "[]".into()
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.get_mut().write_all(response.as_bytes()).await;
            }
        });
        (origin, server)
    });
    cx.update(|cx| cx.set_global(net::Runtime(NETWORK.handle().clone())));
    let mut session = session();
    session.connection = kanto_client::http::HttpConnection::new(&origin, "test-token")
        .unwrap()
        .into();
    let panel = cx.new(|cx| BackgroundPanel::new(session.clone(), cx));
    panel.update(cx, |panel, cx| {
        panel.set_tree(&session, 1, 1, String::new(), &[], cx);
        panel.opened(BackgroundTab::Scripts, cx);
    });

    for (event, expected) in [(None, 1), (Some(Some(1)), 2), (Some(None), 3)] {
        if let Some(event) = event {
            panel.update(cx, |panel, cx| panel.background_changed(event, cx));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            cx.run_until_parked();
            if panel.update(cx, |panel, _| panel.reading.is_none()) {
                break;
            }
            assert!(Instant::now() < deadline, "the list did not finish loading");
            std::thread::sleep(Duration::from_millis(5));
        }
        panel.update(cx, |panel, cx| {
            assert_eq!(panel.scripts[0].title, format!("Read {expected}"));
            panel.background_changed(Some(2), cx);
            assert!(
                panel.reading.is_none(),
                "another chat cannot trigger a read"
            );
        });
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        panel.update(cx, |panel, _| {
            assert!(panel.reading.is_none(), "the panel must not poll");
            assert_eq!(panel.scripts[0].title, format!("Read {expected}"));
        });
    }
    panel.update(cx, |panel, cx| {
        panel.closed();
        panel.background_changed(Some(1), cx);
        assert!(panel.reading.is_none(), "the closed panel does not refresh");
    });
    server.abort();
}

#[gpui::test]
fn ctrl_d_stops_the_selected_agent_through_the_chat(cx: &mut TestAppContext) {
    bind_input_keys(cx);
    let (panel, cx) = cx.add_window_view(|_, cx| BackgroundPanel::new(session(), cx));
    let events = Rc::new(std::cell::RefCell::new(Vec::new()));
    panel.update_in(cx, |panel, window, cx| {
        let seen = events.clone();
        cx.subscribe(&cx.entity(), move |_, _, event: &BackgroundEvent, _| {
            seen.borrow_mut().push(event.clone())
        })
        .detach();
        panel.opened(BackgroundTab::Subagents, cx);
        panel.set_tree(&session(), 1, 1, String::new(), &tree(), cx);
        window.focus(&panel.focus);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("down ctrl-d ctrl-d");
    assert_eq!(
        events.borrow().as_slice(),
        [BackgroundEvent::StopAgent {
            run_id: "atlas".into()
        }],
        "a second Ctrl+D waits for the first"
    );
}

#[gpui::test]
fn down_on_the_last_line_turns_the_box_into_the_panel_and_back(cx: &mut TestAppContext) {
    bind_input_keys(cx);
    let (composer, cx) = cx.add_window_view(|_, cx| Composer::new(cx));
    composer.update_in(cx, |composer, window, cx| {
        let panel = cx.new(|cx| BackgroundPanel::new(session(), cx));
        composer.set_background_panel(panel, cx);
        composer.input.update(cx, |input, cx| {
            input.recall_prompt(true, ["first line\nsecond line"].into_iter(), cx)
        });
        composer.focus(window, cx);
    });
    cx.run_until_parked();
    // The caret is on the first line: Down moves it down a line; on the last line it opens the
    // panel.
    cx.simulate_keystrokes("down");
    composer.update(cx, |composer, cx| {
        assert!(!composer.background_open());
        assert!(composer.input.read(cx).caret_on_last_line());
    });
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    composer.update_in(cx, |composer, window, cx| {
        assert!(composer.background_open());
        let panel = composer.background_focus(cx).unwrap();
        assert!(panel.is_focused(window), "the panel has the keys");
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    composer.update_in(cx, |composer, window, cx| {
        assert!(!composer.background_open());
        assert_eq!(composer.text(cx), "first line\nsecond line");
        assert!(composer.input.read(cx).focus_handle(cx).is_focused(window));
        assert!(
            composer.input.read(cx).caret_on_last_line(),
            "the caret stays put"
        );
    });
}

#[gpui::test]
fn enter_opens_a_script_and_esc_goes_back_then_closes(cx: &mut TestAppContext) {
    bind_input_keys(cx);
    let (panel, cx) = cx.add_window_view(|_, cx| BackgroundPanel::new(session(), cx));
    let events = Rc::new(std::cell::RefCell::new(Vec::new()));
    panel.update_in(cx, |panel, window, cx| {
        let seen = events.clone();
        cx.subscribe(&cx.entity(), move |_, _, event: &BackgroundEvent, _| {
            seen.borrow_mut().push(event.clone())
        })
        .detach();
        panel.opened(BackgroundTab::Scripts, cx);
        panel.set_tree(&session(), 1, 1, String::new(), &tree(), cx);
        panel.scripts = vec![script("a", "Count the files", ScriptState::Done, 1)];
        window.focus(&panel.focus);
    });
    cx.run_until_parked();
    // Live items only at first: the finished script shows with Show retired.
    panel.update(cx, |panel, _| assert!(panel.rows().is_empty()));
    cx.simulate_keystrokes("ctrl-a enter");
    panel.update(cx, |panel, _| {
        let row = panel.detail_row().expect("the script is open");
        assert_eq!(row.title, "Count the files");
        assert_eq!(row.state_label(), "Done");
        let Some(Detail::Script { source, .. }) = &panel.detail else {
            panic!("a script's detail");
        };
        assert_eq!(source.len(), 2, "its source, coloured line by line");
    });
    // Ctrl+D on a finished script does nothing; Esc goes back to the list, then closes.
    cx.simulate_keystrokes("ctrl-d escape");
    panel.update(cx, |panel, _| assert!(panel.detail.is_none()));
    assert!(events.borrow().is_empty());
    cx.simulate_keystrokes("escape");
    assert_eq!(events.borrow().as_slice(), [BackgroundEvent::Close]);
}
