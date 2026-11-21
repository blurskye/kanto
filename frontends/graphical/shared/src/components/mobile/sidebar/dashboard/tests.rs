//! The phone dashboard's states, rendered as the phone draws them.
use super::timeline::{axis, lane, PhoneTimeline, RunSheet};
use super::*;
use crate::features::{
    attention::needs::Band,
    workspace::timeline::{Ghost, TimelineView, HOUR, MINUTE},
};
use kanto_contracts::{
    bots::BotChangeTarget,
    runs::history::{RunKind, RunOrigin},
};
use std::rc::Rc;

/// 2026-11-15 20:10 UTC.
const NOW: f64 = 1_794_773_400_000.0;

fn need(id: &str, band: Band, act: Act, detail: &str) -> Need {
    Need {
        id: id.into(),
        band,
        actor: Actor::Agent(None),
        bot_id: None,
        headline: format!("Who {id}"),
        meta: "Kanto".into(),
        detail: detail.into(),
        diff: None,
        since: 0,
        chat_id: Some(4),
        act,
    }
}

fn run(id: &str, title: &str, from: f64, to: Option<f64>, status: RunLifecycleState) -> RunRecord {
    RunRecord {
        run_id: id.into(),
        chat_id: 3,
        parent_run_id: None,
        kind: RunKind::Chat,
        title: title.into(),
        agent_id: None,
        model: None,
        project_id: None,
        bot_id: None,
        origin: RunOrigin::Session,
        created_at: ((NOW + from) / 1000.0) as i64,
        settled_at: to.map(|to| ((NOW + to) / 1000.0) as i64),
        status,
        worker_count: 0,
        step: None,
        report: None,
    }
}

fn ghost(id: &str, at: f64) -> Ghost {
    Ghost {
        id: id.into(),
        title: format!("Digest {id}"),
        bot: None,
        at: NOW + at,
    }
}

#[derive(Clone)]
struct Case(Rc<dyn Fn() -> Element>);

/// Renders `case` inside the dashboard's context, as the phone mounts it.
fn render(case: impl Fn() -> Element + 'static) -> String {
    let mut dom = mount(case, None);
    dom.rebuild_in_place();
    dioxus::ssr::render(&dom)
}

fn mount(
    case: impl Fn() -> Element + 'static,
    endpoint: Option<crate::features::session::Endpoint>,
) -> VirtualDom {
    VirtualDom::new_with_props(
        |(case, endpoint): (Case, Option<crate::features::session::Endpoint>)| {
            let mut app = use_context_provider(|| Signal::new(AppState::default()));
            let relay = crate::features::authority_retirement::provide();
            crate::features::authority_retirement::provide_root_authority(&relay.capture());
            use_hook(|| {
                if let Some(endpoint) = endpoint {
                    app.write().auth.binding = Some(kanto_contracts::identity::SessionBinding {
                        runtime_id: "a".repeat(32),
                        principal_id: "owner".into(),
                        session_id: "b".repeat(64),
                    });
                    provide_context(crate::features::session::Connection {
                        endpoint: Ok(endpoint),
                        owner: dioxus::core::current_scope_id(),
                        run_observer: Default::default(),
                    });
                }
            });
            let board = use_board(app, true);
            let notice = use_signal(|| None::<String>);
            let scheduled = use_signal(|| false);
            use_context_provider(|| Ctx {
                app,
                board,
                on_load_chat: EventHandler::new(|_| {}),
                on_close: EventHandler::new(|_| {}),
                notice,
                scheduled,
            });
            (case.0)()
        },
        (Case(Rc::new(case)), endpoint),
    )
}

fn needs_html(rows: Vec<Need>, quiet: &str) -> String {
    let quiet = quiet.to_owned();
    render(move || rsx! { Needs { rows: rows.clone(), now: 0, quiet: quiet.clone() } })
}

#[test]
fn phone_dashboard_header_has_back_title_and_no_count_until_read() {
    let mut dom = VirtualDom::new(|| {
        let mut app = use_context_provider(|| Signal::new(AppState::default()));
        rsx! { Dashboard { app, on_close: |_| {}, on_load_chat: |_| {} } }
    });
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    assert!(
        html.contains("aria-label=\"Back from dashboard\""),
        "{html}"
    );
    assert!(html.contains("<h1>Dashboard</h1>"), "{html}");
    assert!(
        !html.contains("need you"),
        "no count while the list is unknown: {html}"
    );
    // The day row names the day the window is mostly on, between its arrows.
    assert!(html.contains("aria-label=\"Earlier day\""));
    assert!(html.contains("aria-label=\"Later day\""));
    assert!(html.contains("<h2 class=\"pd-title\">"), "{html}");
}

#[test]
fn phone_dashboard_rows_have_three_lines_and_their_actions() {
    let rows = vec![
        need(
            "a",
            Band::Waiting,
            Act::BotAsk {
                ask_id: "q1".into(),
            },
            "git status",
        ),
        need(
            "b",
            Band::Waiting,
            Act::BotAsk {
                ask_id: "q2".into(),
            },
            "cargo test --locked -p kanto-ui --lib -- dashboard mobile",
        ),
        need(
            "c",
            Band::Changes,
            Act::Changes {
                target: BotChangeTarget {
                    bot_id: "kanto".into(),
                    project_id: "1".into(),
                },
                merge: false,
            },
            "4 files",
        ),
    ];
    let html = needs_html(rows, "");
    assert_eq!(html.matches("class=\"pd-need\"").count(), 3, "{html}");
    assert_eq!(html.matches("class=\"pd-line\"").count(), 3);
    assert_eq!(html.matches("class=\"pd-foot\"").count(), 3);
    assert!(
        html.contains("<strong>Who a</strong><span> · Kanto</span>"),
        "{html}"
    );
    assert!(
        html.contains("class=\"pd-detail code\""),
        "an approval's command is code"
    );
    assert!(html.contains(">Deny</button>"));
    assert!(
        html.contains(">Allow</button>"),
        "a short command is allowed inline"
    );
    assert!(
        html.contains(">Allow…</button>"),
        "a cut-off command can be expanded before allowing"
    );
    assert!(html.contains(">Discard</button>") && html.contains(">Review</button>"));
    assert!(
        !html.contains(">Merge</button>"),
        "a plain copy never offers Merge"
    );
    assert!(
        html.contains("<h2 class=\"pd-band\">Waiting</h2>"),
        "two bands get headers: {html}"
    );
}

#[test]
fn phone_dashboard_merge_shows_only_when_allowed() {
    let rows = vec![need(
        "c",
        Band::Changes,
        Act::Changes {
            target: BotChangeTarget {
                bot_id: "kanto".into(),
                project_id: "1".into(),
            },
            merge: true,
        },
        "4 files",
    )];
    let html = needs_html(rows, "");
    assert!(html.contains(">Merge</button>"), "{html}");
    assert!(!html.contains("pd-band"), "one band, no header");
}

#[test]
fn phone_dashboard_folds_past_four_rows() {
    let rows = |count: usize| -> Vec<Need> {
        (0..count)
            .map(|index| need(&index.to_string(), Band::Waiting, Act::Answer, "Which one?"))
            .collect()
    };
    let html = needs_html(rows(6), "");
    assert_eq!(html.matches("class=\"pd-need\"").count(), 4, "{html}");
    assert!(html.contains("2 more"), "{html}");
    assert!(html.contains("aria-expanded=\"false\""));

    let html = needs_html(rows(5), "");
    assert_eq!(
        html.matches("class=\"pd-need\"").count(),
        5,
        "hiding one row is not worth a fold"
    );
    assert!(!html.contains("pd-more"));
}

#[test]
fn phone_dashboard_empty_says_nothing_needs_you_and_whats_on() {
    let html = needs_html(Vec::new(), "1 running · next: Digest at 09:00");
    assert!(html.contains("Nothing needs you."), "{html}");
    assert!(html.contains("1 running · next: Digest at 09:00"));
    assert!(!html.contains("pd-need"));
}

#[test]
fn phone_dashboard_answer_sheet_lists_options_and_other() {
    let sheet = |other: bool| {
        render(move || {
            rsx! {
                AnswerSheet { who: "Ada".to_string(), question: "Which branch?".to_string(),
                    options: vec!["main".to_string(), "dev".to_string()], other,
                    on_close: |_| {}, on_answer: |_| {}, on_other: |_| {} }
            }
        })
    };
    let html = sheet(true);
    assert!(html.contains("data-variant=\"dashboard\""), "{html}");
    assert!(html.contains("aria-label=\"Ada asked\""));
    assert!(html.contains("<h2 class=\"pd-sheet-title\">Which branch?</h2>"));
    assert!(html.contains(">main</button>") && html.contains(">dev</button>"));
    assert!(html.contains("Other…"), "{html}");
    assert!(
        !sheet(false).contains("Other…"),
        "no typed answer, no Other…"
    );
}

#[test]
fn phone_dashboard_timeline_lane_packs_rows_and_lists_later() {
    use RunLifecycleState::*;
    let view = TimelineView::new(NOW, 0);
    let runs = vec![
        run("a", "Long one", -2.0 * HOUR, None, Running),
        run(
            "b",
            "Overlap",
            -90.0 * MINUTE,
            Some(-30.0 * MINUTE),
            Completed,
        ),
    ];
    let ghosts = vec![ghost("near", HOUR), ghost("far", 3.0 * HOUR)];
    let (drawn, later) = lane(&view, &runs, &ghosts, 351.0);
    let drawn = drawn.expect("a machine with runs has a lane");
    assert_eq!(drawn.rows.iter().filter(|row| !row.is_empty()).count(), 2);
    assert_eq!(drawn.counts, "1 running · 1 done");
    assert_eq!(drawn.near.len(), 1);
    assert!(drawn.labelled.contains("near"));
    assert!(
        (drawn.height - (3.0 * 21.6 + 5.4)).abs() < 1e-9,
        "two rows and the ghost row"
    );
    assert_eq!(
        later
            .iter()
            .map(|ghost| ghost.id.as_str())
            .collect::<Vec<_>>(),
        ["far"]
    );

    let (none, later) = lane(&view, &[], &[], 351.0);
    assert!(none.is_none(), "no runs and nothing due: no lane");
    assert!(later.is_empty());
}

#[test]
fn phone_dashboard_axis_labels_every_other_tick_and_clears_the_now_tag() {
    let mut view = TimelineView::new(NOW, 0);
    view.span = 8.0 * HOUR;
    view.start = NOW - view.span * 0.78;
    let width = 351.0;
    let ticks = view.ticks();
    assert!(ticks.len() > 6, "an 8 h window has eight hourly ticks");
    let labelled = axis(&view, width);
    let midnights = view.midnights();
    for (tick, day, _) in &labelled {
        let index = ticks.iter().position(|other| other == tick).unwrap();
        assert!(*day || index % 2 == 0, "odd ticks stay quiet on a phone");
        assert_eq!(*day, midnights.contains(tick));
        let gap = (view.at(*tick) - view.at(NOW)).abs() / 100.0 * width;
        assert!(
            gap >= if *day { 57.6 } else { 30.6 },
            "no label under the now tag"
        );
    }
    assert!(!labelled.is_empty());
}

#[test]
fn phone_dashboard_timeline_draws_the_machine_lane_bars_and_now_tag() {
    use RunLifecycleState::*;
    let timeline = |runs: Vec<RunRecord>| {
        render(move || {
            let view = use_signal(|| TimelineView::new(NOW, 0));
            rsx! {
                PhoneTimeline { view, runs: runs.clone(), ghosts: Vec::new(), machine: "desync".to_string(),
                    groups: Groups::default(), offset: 0 }
            }
        })
    };
    let mut live = run("live", "Fix the build", -40.0 * MINUTE, None, Running);
    live.bot_id = Some("kanto".into());
    let html = timeline(vec![
        live,
        run(
            "done",
            "Write notes",
            -3.0 * HOUR,
            Some(-2.0 * HOUR),
            Completed,
        ),
        run("bad", "Deploy", -4.0 * HOUR, Some(-3.5 * HOUR), Failed),
    ]);
    assert!(html.contains("<strong>desync</strong>"), "{html}");
    assert!(html.contains("class=\"pt-bar live\""), "{html}");
    assert!(html.contains("class=\"pt-bar failed\""), "{html}");
    assert!(
        html.contains("class=\"pt-bar\""),
        "a finished run is a plain bar"
    );
    assert!(
        html.contains("aria-label=\"Fix the build, Chat, Running, 40m 00s\""),
        "{html}"
    );
    assert!(html.contains("pt-now-tag"));
    assert!(html.contains("aria-label=\"Timeline. Swipe to pan, pinch to zoom.\""));
    assert!(!html.contains("pt-quiet"));

    let html = timeline(Vec::new());
    assert!(html.contains("Nothing has run yet."), "{html}");
    assert!(!html.contains("pt-lane"), "no machine lane without data");
}

#[test]
fn phone_dashboard_run_sheet_has_facts_open_chat_and_stop() {
    use RunLifecycleState::*;
    let sheet = |record: RunRecord| {
        render(move || {
            rsx! {
                RunSheet { run: record.clone(), groups: Groups::default(), now: NOW, offset: 0,
                    on_close: |_| {} }
            }
        })
    };
    let mut live = run("live", "Fix the build", -40.0 * MINUTE, None, Running);
    live.step = Some("Running tests".into());
    let html = sheet(live);
    assert!(
        html.contains("<h2 class=\"pd-sheet-title\">Fix the build</h2>"),
        "{html}"
    );
    assert!(html.contains("<dt>Chat</dt>"), "{html}");
    assert!(html.contains("<dt>Time</dt>"));
    assert!(html.contains("–now · 40m 00s"), "{html}");
    assert!(
        html.contains("<dt>Running</dt><dd>Running tests</dd>"),
        "{html}"
    );
    assert!(html.contains("Open chat"));
    assert!(html.contains("Stop"), "a live run can be stopped");

    let mut done = run(
        "done",
        "Write notes",
        -3.0 * HOUR,
        Some(-2.0 * HOUR),
        Completed,
    );
    done.report = Some("Notes saved".into());
    let html = sheet(done);
    assert!(html.contains("<dt>Done</dt><dd>Notes saved</dd>"), "{html}");
    assert!(!html.contains("Stop"), "a finished run has no Stop");
}

#[test]
fn phone_dashboard_page_shows_the_day_running_and_done() {
    use RunLifecycleState::*;
    let live = run("live", "Fix the build", -40.0 * MINUTE, None, Running);
    let mut done = run(
        "done",
        "Write notes",
        -3.0 * HOUR,
        Some(-2.0 * HOUR),
        Completed,
    );
    done.report = Some("Notes saved".into());
    let snapshot = Snapshot {
        now: (NOW / 1000.0) as i64,
        offset: 0,
        list: Some(Vec::new()),
        count: None,
        groups: Groups::default(),
        ghosts: Vec::new(),
        all_runs: vec![live.clone(), done.clone()],
        running: vec![live],
        today_view: true,
        day_name: "Today".into(),
        finished: vec![done],
        stopped: 0,
        summary: "1 running · 1 done".into(),
        quiet: String::new(),
        loaded: true,
        none: "Nothing finished yet today.".into(),
        machine: "desync".into(),
    };
    let html = render(move || rsx! { Page { snapshot: snapshot.clone() } });
    assert!(html.contains("Nothing needs you."), "{html}");
    assert!(
        html.contains("<p class=\"pd-summary\">1 running · 1 done</p>"),
        "{html}"
    );
    assert!(html.contains("aria-label=\"Running\""));
    assert!(html.contains("aria-label=\"Stop Fix the build\""), "{html}");
    assert!(html.contains("aria-label=\"Done\""));
    assert!(html.contains("<small>Notes saved</small>"), "{html}");
    assert!(
        html.contains("<h3 class=\"pd-band\">Other · 1 done</h3>"),
        "{html}"
    );
    assert!(!html.contains("pd-now"), "following the clock, no Now chip");
    assert!(!html.contains("Nothing finished yet today."));
}

#[cfg(all(
    target_os = "linux",
    any(feature = "server", not(feature = "desktop-client"))
))]
mod resets {
    use super::*;
    use kanto_client::in_process::{InProcessBody, InProcessConnection};
    use serde_json::json;

    fn connection() -> InProcessConnection {
        InProcessConnection::from_dispatch(move |path, body, _| {
            let now = crate::platform::clock::now_seconds();
            let result = match path {
                "/api/auth/status" => {
                    json!({"has_password":true, "setup_required":false, "authenticated":true,
                    "principal_id":"owner", "username":null, "runtime_id":"a".repeat(32),
                    "binding":{"runtime_id":"a".repeat(32), "principal_id":"owner", "session_id":"b".repeat(64)}})
                }
                "/api/provider/usage/accounts" => {
                    json!([{"account_id":"exact", "provider_id":"openai", "label":"Same", "enabled":true,
                    "plan":null, "cached_usage":null, "unpriced_credit_quantity":null,
                    "reset_support":{"status":"supported", "protocol":"test"}, "latest_reset":null,
                    "quota":{"provider_id":"openai", "account_id":"exact", "verified_subject":null,
                        "revision":7, "observed_at":now - 1, "fresh_until":now + 3600, "source":"test",
                        "ordinary_usage_allowed":false, "available_reset_count":1,
                        "windows":[{"window":{"id":"weekly", "label":"Weekly", "kind":"requests", "period":{"kind":"weekly"}},
                            "unit":"requests", "semantics":"test", "model_ids":[], "operation":null}],
                        "benefits":[{"id":"benefit", "expires_at":4_000_000_000_i64, "affected_windows":["weekly"], "available":true}]}}])
                }
                "/api/attention/list" => {
                    let rows = [json!(
                    {"event_id":"quota:q", "kind":{"kind":"quota_low", "account_id":"exact", "window":"Weekly", "used_percent":100, "resets_at":null}}), json!(
                    {"event_id":"reset:r", "kind":{"kind":"reset_expiring", "account_id":"exact", "benefit_id":"benefit", "expires_at":4_000_000_000_i64}}), json!(
                    {"event_id":"quota:bad", "kind":{"kind":"quota_low", "account_id":"other", "window":"Weekly", "used_percent":100, "resets_at":null}})
                    ].map(|mut row| { row["seen"] = json!(false); row["since"] = json!(0); row });
                    json!({"count":3, "rows":rows})
                }
                _ => {
                    return Box::pin(async {
                        Err(kanto_client::connection::ClientError::Incompatible)
                    })
                }
            };
            Box::pin(async move {
                Ok(InProcessBody::from_bytes(
                    serde_json::to_vec(&result).unwrap(),
                ))
            })
        })
    }

    #[test]
    fn compact_reset_action_order_and_exact_eligibility() {
        let mut dom = mount(
            || {
                rsx! { Needs { rows: vec![
                    need("quota:q", Band::Upkeep, Act::Quota, "quota"),
                    need("reset:r", Band::Upkeep, Act::Reset { event_id: "reset:r".into() }, "reset"),
                    need("quota:bad", Band::Upkeep, Act::Quota, "other"),
                ], now: crate::platform::clock::now_seconds(), quiet: String::new() } }
            },
            Some(connection()),
        );
        dom.rebuild_in_place();
        for _ in 0..16 {
            dom.render_immediate_to_vec();
        }
        let html = dioxus::ssr::render(&dom);
        let footers: Vec<_> = html
            .split("class=\"pd-actions\"")
            .skip(1)
            .map(|part| part.split("</span>").next().unwrap())
            .collect();
        assert!(
            footers[0].find(">Usage</button>").expect(&html)
                < footers[0].find(">Use reset</button>").expect(&html),
            "{html}"
        );
        assert!(
            footers[1].find(">Ignore</button>").expect(&html)
                < footers[1].find(">Use reset</button>").expect(&html),
            "{html}"
        );
        assert!(!footers[2].contains("Use reset"), "{html}");
    }
}
