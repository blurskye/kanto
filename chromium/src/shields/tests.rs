use super::filters::{Block, Matcher};
use super::*;

fn page(url: &str) -> fetch::Page {
    fetch::Page::new(&json!({"frame":{"id":"root","loaderId":"a","url":url}}), "").unwrap()
}

fn request(frame: &str, kind: &str, url: &str) -> Value {
    json!({"frameId":frame,"resourceType":kind,"request":{"url":url}})
}

#[test]
fn profile_sites_tab_precedence_and_live_replacement() {
    let settings = json!({
        "adblock":"off",
        "adblock_annoyances":true,
        "adblock_sites":{
            "example.com":{"level":"aggressive","annoyances":false},
            "other.org":{"level":null,"annoyances":true}
        }
    });
    let mut state = State::default();
    state.settings(Policy::parse(&settings).unwrap(), Ok(Default::default()));
    for (id, host) in [
        ("a", "www.EXAMPLE.com.:8443"),
        ("b", "example.com"),
        ("c", "sub.example.com"),
    ] {
        state
            .pages
            .insert(id.into(), page(&format!("https://{host}/path")));
    }
    let read =
        |state: &mut State, id| state.command(id, &json!({})).unwrap()["shields"]["level"].clone();
    assert_eq!(read(&mut state, "a"), "aggressive");
    assert!(!state.policy.effective(&state.pages["a"]).1);
    assert_eq!(read(&mut state, "c"), "off");
    state
        .command("a", &json!({"scope":"tab","level":"off"}))
        .unwrap();
    state
        .command("b", &json!({"scope":"site","level":"standard"}))
        .unwrap();
    assert_eq!(read(&mut state, "a"), "off");
    assert_eq!(read(&mut state, "b"), "standard");
    state.command("a", &json!({"level":"inherit"})).unwrap();
    assert_eq!(read(&mut state, "a"), "standard");
    state
        .command("b", &json!({"scope":"site","level":"inherit"}))
        .unwrap();
    assert_eq!(read(&mut state, "a"), "aggressive");
    state.settings(
        Policy::parse(&json!({"adblock":"standard","adblock_sites":{}})).unwrap(),
        Ok(Default::default()),
    );
    assert_eq!(read(&mut state, "b"), "standard");
    assert!(state.policy.effective(&state.pages["a"]).1);
}

#[test]
fn brave_filters_enforce_party_types_exceptions_important_and_annoyances() {
    let sources = lists::sources(&json!([
        {"url":"https://example.com/ads"},
        {"url":"https://example.com/privacy","tracker":true},
        {"url":"https://example.com/annoyances","annoyance_only":true}
    ]))
    .unwrap();
    let rules = [
        "||example.com/banner.js$script\n||ads.org^$script\n||forced.net^$important\n@@||let.it^",
        "||tracker.org^$xmlhttprequest\n||ads.org^$script",
        "||popups.org^",
    ];
    let mut matcher = Matcher::default();
    matcher.apply(filters::Updates {
        lists: Some(
            filters::compile(
                sources
                    .into_iter()
                    .zip(rules.map(|s| Arc::new(s.to_owned())))
                    .collect(),
            )
            .unwrap(),
        ),
        custom: Some(
            filters::custom(&json!([
                "@@||ads.org/allowed.js",
                "@@||forced.net^",
                "||example.com/manual.js",
                "||let.it^"
            ]))
            .unwrap()
            .network,
        ),
    });
    let check = |level, url, kind, annoyances| {
        matcher.check(level, annoyances, url, "https://www.example.com/", kind)
    };
    use Level::{Aggressive, Off, Standard};
    assert_eq!(
        check(
            Standard,
            "https://cdn.example.com/banner.js",
            "script",
            true
        ),
        None
    );
    assert_eq!(
        check(
            Aggressive,
            "https://cdn.example.com/banner.js",
            "script",
            true
        ),
        Some(Block::Ad)
    );
    assert_eq!(
        check(Standard, "https://example.com/manual.js", "script", true),
        Some(Block::Ad)
    );
    assert_eq!(
        check(Off, "https://example.com/manual.js", "script", true),
        None
    );
    assert_eq!(
        check(Standard, "https://ads.org/ad.js", "script", true),
        Some(Block::Tracker)
    );
    assert_eq!(
        check(Standard, "https://ads.org/allowed.js", "script", true),
        None
    );
    assert_eq!(
        check(Standard, "https://tracker.org/x", "image", true),
        None
    );
    assert_eq!(
        check(Standard, "https://tracker.org/x", "xmlhttprequest", true),
        Some(Block::Tracker)
    );
    assert_eq!(
        check(Standard, "https://forced.net/", "image", true),
        Some(Block::Ad)
    );
    assert_eq!(check(Standard, "https://let.it/", "script", true), None);
    assert_eq!(
        check(Standard, "https://popups.org/", "script", false),
        None
    );
    assert_eq!(
        check(Standard, "https://popups.org/", "script", true),
        Some(Block::Ad)
    );
}

#[test]
fn page_commit_isolates_late_replies_and_child_requests_use_their_own_origin() {
    let shared = Shared::default();
    let mut matcher = Matcher::default();
    let mut state = shared.lock();
    state.settings(
        Policy::parse(&json!({"adblock":"standard"})).unwrap(),
        filters::custom(&json!([
            "||ads.org^$script,domain=child.org",
            "||child.org^$subdocument,domain=example.com"
        ])),
    );
    let mut root = page("https://example.com/");
    root.frame(
        "Page.frameAttached",
        &json!({"frameId":"child","parentFrameId":"root"}),
    );
    state.pages.insert("a".into(), root);
    state.pages.insert("b".into(), page("https://example.com/"));
    drop(state);
    let doc = request("root", "Document", "https://child.org/");
    assert!(fetch::decide(&shared, &mut matcher, "a", &doc).is_none());
    let sub = request("child", "Document", "https://child.org/");
    assert!(fetch::decide(&shared, &mut matcher, "a", &sub).is_some());
    shared.lock().pages.get_mut("a").unwrap().frame(
        "Page.frameNavigated",
        &json!({
            "frame":{"id":"child","parentId":"root","url":"https://child.org/path"}
        }),
    );
    let script = request("child", "Script", "https://ads.org/file.js");
    let (counts, hit) = fetch::decide(&shared, &mut matcher, "a", &script).unwrap();
    counts.record(hit);
    let mut state = shared.lock();
    let blocked = |state: &mut State, id| {
        state.command(id, &json!({})).unwrap()["shields"]["blocked"].clone()
    };
    assert_eq!(blocked(&mut state, "a"), 1);
    assert_eq!(blocked(&mut state, "b"), 0);
    state
        .pages
        .get_mut("a")
        .unwrap()
        .frame("Page.navigatedWithinDocument", &json!({"frameId":"root"}));
    assert_eq!(blocked(&mut state, "a"), 1);
    state.pages.get_mut("a").unwrap().frame(
        "Page.frameNavigated",
        &json!({
            "frame":{"id":"root","loaderId":"b","url":"https://next.com/"}
        }),
    );
    counts.record(hit);
    assert_eq!(blocked(&mut state, "a"), 0);
    assert_eq!(state.pages["a"].site.as_deref(), Some("next.com"));
}

#[test]
fn custom_replacement_is_atomic_and_empty_clears_it() {
    let shared = Shared::default();
    shared
        .lock()
        .pages
        .insert("a".into(), page("https://example.com"));
    let mut matcher = Matcher::default();
    let script = request("root", "Script", "https://ads.org/file.js");
    for (rules, rejected, blocked) in [
        (json!(["||ads.org^"]), false, true),
        (json!(["@@||ads.org^", "bad\nrule"]), true, true),
        (json!([]), false, false),
    ] {
        let policy = Policy::parse(&json!({"adblock":"standard"})).unwrap();
        shared.lock().settings(policy, filters::custom(&rules));
        assert_eq!(shared.lock().rules_rejected, rejected);
        assert_eq!(
            fetch::decide(&shared, &mut matcher, "a", &script).is_some(),
            blocked
        );
    }
    assert!(filters::custom(&json!(vec!["||ads.org^"; 513])).is_err());
    assert!(filters::custom(&json!(["a".repeat(2049)])).is_err());
    assert!(filters::custom(&json!(vec!["a".repeat(1024); 65])).is_err());
}

#[test]
fn subscription_input_is_bounded_and_web_only() {
    assert!(lists::sources(&json!([{"url":"file:///tmp/list"}])).is_err());
    assert!(lists::sources(&json!([{"url":"https://person@example.com/list"}])).is_err());
    assert!(lists::sources(&json!(vec![json!({"url":"https://example.com/"}); 33])).is_err());
    assert!(lists::validated(b"<html>Not a filter list</html>".to_vec()).is_none());
    assert!(lists::validated(b"[Adblock Plus 2.0]\n||ads.org^".to_vec()).is_some());
    assert!(lists::validated(format!("!{}", "a".repeat(8 * 1024 * 1024)).into_bytes()).is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn navigation_waits_for_the_independent_fetch_worker_and_drop_disables_it() {
    use crate::cdp::Browser;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::time::Duration;
    use std::{fs, process};
    use tokio::time::timeout;

    // Real CDP pipes, but a deterministic peer. Hold the navigation response
    // until the child has resumed and all pauses have been answered.
    let dir = std::env::temp_dir().join(format!("kanto-shields-{}", process::id()));
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let file = dir.join("peer");
    fs::write(&file, r#"#!/bin/sh
if [ -z "${BASH_VERSION:-}" ]; then exec bash "$0" "$@"; fi
set -eu
recv() {
    IFS= read -r -d '' packet <&3
    [[ $packet == *"\"method\":\"$1\""* && $packet == *"\"sessionId\":\"${2:-tab}\""* ]]
}
send() { printf '%s\000' "$1" >&4; }
recv Page.getFrameTree
send '{"id":1,"result":{"frameTree":{"frame":{"id":"top","url":"about:blank"}}}}'
recv Fetch.enable
send '{"id":2,"result":{}}'
recv Target.setAutoAttach
[[ $packet == *'"autoAttach":true'* && $packet == *'"filter":[{"type":"iframe"},{"type":"worker"},{"type":"worklet"}]'* ]]
send '{"id":3,"result":{}}'
recv Page.navigate
send '{"method":"Fetch.requestPaused","sessionId":"tab","params":{"frameId":"top","requestId":"doc","resourceType":"Document","request":{"url":"https://example.com/"}}}'
recv Fetch.continueRequest
[[ $packet == *'"requestId":"doc"'* ]]
send '{"id":5,"result":{}}'
send '{"method":"Page.frameNavigated","sessionId":"tab","params":{"frame":{"id":"top","loaderId":"new","url":"https://example.com/"}}}'
send '{"method":"Fetch.requestPaused","sessionId":"tab","params":{"frameId":"top","requestId":"ad","resourceType":"Script","request":{"url":"https://ads.org/ad.js"}}}'
recv Fetch.failRequest
[[ $packet == *'"requestId":"ad"'* && $packet == *'"errorReason":"BlockedByClient"'* ]]
send '{"id":6,"result":{}}'
send '{"method":"Target.attachedToTarget","sessionId":"tab","params":{"sessionId":"child","waitingForDebugger":true,"targetInfo":{"type":"iframe","targetId":"remote","url":"https://video.test/"}}}'
recv Fetch.enable child
send '{"id":7,"result":{}}'
recv Page.enable child
send '{"id":8,"result":{}}'
recv Target.setAutoAttach child
send '{"id":9,"result":{}}'
recv Runtime.runIfWaitingForDebugger child
send '{"id":10,"result":{}}'
send '{"method":"Target.attachedToTarget","sessionId":"child","params":{"sessionId":"worker","waitingForDebugger":true,"targetInfo":{"type":"worker","targetId":"thread","url":"https://video.test/script.js"}}}'
recv Runtime.runIfWaitingForDebugger worker
send '{"id":11,"result":{}}'
recv Target.detachFromTarget child
[[ $packet == *'"params":{"sessionId":"worker"}'* ]]
send '{"id":12,"result":{}}'
send '{"method":"Target.detachedFromTarget","sessionId":"child","params":{"sessionId":"worker"}}'
send '{"method":"Fetch.requestPaused","sessionId":"child","params":{"frameId":"remote","requestId":"worker-fetch","resourceType":"Fetch","request":{"url":"https://ads.org/data"}}}'
recv Fetch.failRequest child
[[ $packet == *'"requestId":"worker-fetch"'* ]]
send '{"id":13,"result":{}}'
send '{"method":"Target.detachedFromTarget","sessionId":"tab","params":{"sessionId":"child"}}'
send '{"id":4,"result":{}}'
recv Target.setAutoAttach
[[ $packet == *'"autoAttach":false'* ]]
send '{"id":14,"result":{}}'
recv Fetch.disable
send '{"id":15,"result":{}}'
send '{"method":"Test.disabled"}'
exec cat <&3 >/dev/null
"#).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    let browser = Browser::launch(&file, &[]).await.unwrap();
    let cdp = browser.cdp.clone();
    let mut events = cdp.events();
    let outcome = timeout(Duration::from_secs(5), async {
        let mut shields = Shields::new(
            cdp.clone(),
            &json!({
                "adblock":"standard", "adblock_lists":[], "adblock_rules":[
                    "||ads.org^$script", "||ads.org^$xmlhttprequest,domain=video.test"
                ]
            }),
        )?;
        shields.attach("tab", "about:blank").await?;
        cdp.call(
            Some("tab"),
            "Page.navigate",
            json!({"url":"https://example.com/"}),
        )
        .await?;
        loop {
            let reply = shields.command("tab", &json!({"op":"adblock"})).await?;
            if reply["shields"]["blocked"] == 2 {
                break;
            }
            tokio::task::yield_now().await;
        }
        drop(shields);
        while events.recv().await?["method"] != "Test.disabled" {}
        Ok::<_, anyhow::Error>(())
    })
    .await;
    drop(browser);
    fs::remove_file(file).unwrap();
    fs::remove_dir(dir).unwrap();
    outcome.unwrap().unwrap();
}

#[tokio::test]
async fn off_bypasses_interception_until_a_destination_can_use_it() -> Result<()> {
    use crate::cdp::tests::{pipes, request, send};
    let (cdp, mut calls, mut replies) = pipes();
    let peer = tokio::task::spawn_blocking(move || {
        let expected = [
            ("Page.getFrameTree", None),
            ("Test.off", None),
            ("Fetch.enable", None),
            ("Target.setAutoAttach", Some(true)),
            ("Test.enabled", None),
            ("Target.setAutoAttach", Some(false)),
            ("Fetch.disable", None),
            ("Test.bypassed", None),
            ("Fetch.enable", None),
            ("Target.setAutoAttach", Some(true)),
            ("Test.restored", None),
        ];
        for (method, attach) in expected {
            let call = request(&mut calls);
            assert_eq!(call["method"], method);
            assert_eq!(call["params"]["autoAttach"].as_bool(), attach);
            let result = if method == "Page.getFrameTree" {
                json!({"frameTree":{"frame":{"id":"top","url":"https://unfiltered.test/"}}})
            } else {
                json!({})
            };
            send(&mut replies, json!({"id":call["id"],"result":result}));
        }
    });
    let mut shields = Shields::new(cdp.clone(), &json!({"adblock":"off"}))?;
    shields.attach("tab", "").await?;
    cdp.call(None, "Test.off", json!({})).await?;
    let settings = json!({"op":"adblock_settings", "adblock":"off",
        "adblock_sites":{"filtered.test":{"level":"standard"}}});
    shields.command("tab", &settings).await?;
    shields.command("tab", &settings).await?;
    cdp.call(None, "Test.enabled", json!({})).await?;
    shields
        .command("tab", &json!({"op":"adblock","level":"off"}))
        .await?;
    shields.command("tab", &settings).await?;
    cdp.call(None, "Test.bypassed", json!({})).await?;
    shields
        .command("tab", &json!({"op":"adblock","level":"inherit"}))
        .await?;
    cdp.call(None, "Test.restored", json!({})).await?;
    peer.await?;
    Ok(())
}
