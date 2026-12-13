use super::*;

pub(crate) fn pipes() -> (Cdp, BufReader<io::PipeReader>, io::PipeWriter) {
    let (input, commands) = io::pipe().unwrap();
    let (events, output) = io::pipe().unwrap();
    (
        Cdp::connect(events, commands).unwrap(),
        BufReader::new(input),
        output,
    )
}

pub(crate) fn request(input: &mut impl BufRead) -> Value {
    let mut bytes = Vec::new();
    read_frame(input, &mut bytes, 4096).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

pub(crate) fn send(output: &mut io::PipeWriter, packet: Value) {
    let mut bytes = serde_json::to_vec(&packet).unwrap();
    bytes.push(0);
    output.write_all(&bytes).unwrap();
}

#[test]
fn framing_handles_fragmentation_coalescing_and_unterminated_input() {
    let mut input = BufReader::with_capacity(2, &b"abc\0x\0tail"[..]);
    let mut bytes = Vec::new();
    read_frame(&mut input, &mut bytes, 3).unwrap();
    assert_eq!(bytes, b"abc");
    read_frame(&mut input, &mut bytes, 3).unwrap();
    assert_eq!(bytes, b"x");
    assert!(read_frame(&mut input, &mut bytes, 4).is_err());
    let mut oversized = &b"abcdef\0"[..];
    assert!(read_frame(&mut oversized, &mut bytes, 3).is_err());
    assert_eq!(oversized, b"ef\0");
}

#[test]
fn refuses_competing_debug_transports_and_sandbox_overrides() {
    for flag in [
        "--remote-debugging-port=0",
        "-remote-debugging-pipe=cbor",
        "--remote-debugging-io-pipes=5,6",
        "--no-sandbox",
        "--disable-gpu-sandbox",
    ] {
        assert!(validate_args(&[flag.into()]).is_err(), "{flag}");
    }
    assert!(validate_args(&[
        "--user-data-dir=/tmp/a profile".into(),
        "about:blank".into()
    ])
    .is_ok());
}

#[tokio::test]
async fn routes_reversed_replies_and_broadcasts_complete_events() {
    let (cdp, mut input, mut output) = pipes();
    let mut events = cdp.events();
    let mut other = cdp.clone().events();
    let event =
        json!({"sessionId":"tab","method":"Page.loadEventFired","params":{"timestamp":1.5}});
    let expected = event.clone();
    let peer = tokio::task::spawn_blocking(move || {
        let root = request(&mut input);
        let tab = request(&mut input);
        assert_ne!(root["id"], tab["id"]);
        assert!(root.get("sessionId").is_none());
        assert_eq!(root["method"], "Browser.getVersion");
        assert_eq!(tab["sessionId"], "tab");
        assert_eq!(tab["params"]["text"], "a\0b");
        send(
            &mut output,
            json!({"id":tab["id"],"sessionId":"tab","error":{"code":-32000,"message":"rejected"}}),
        );
        send(&mut output, event);
        send(
            &mut output,
            json!({"id":root["id"],"result":{"product":"test"}}),
        );
    });
    let (root, tab) = tokio::join!(biased;
        cdp.call(None, "Browser.getVersion", json!({})),
        cdp.call(Some("tab"), "Input.insertText", json!({"text":"a\0b"})),
    );
    peer.await.unwrap();
    assert_eq!(root.unwrap(), json!({"product":"test"}));
    let error = tab.unwrap_err().to_string();
    assert!(error.contains("Input.insertText") && error.contains("rejected"));
    assert_eq!(events.recv().await.unwrap(), expected);
    assert_eq!(other.recv().await.unwrap(), expected);
}

#[tokio::test]
async fn cancellation_releases_slot_and_late_reply_is_ignored() {
    let (cdp, mut input, mut output) = pipes();
    let (seen, received) = oneshot::channel();
    let peer = tokio::task::spawn_blocking(move || {
        let old = request(&mut input);
        seen.send(()).unwrap();
        let new = request(&mut input);
        assert_ne!(old["id"], new["id"]);
        send(&mut output, json!({"id":old["id"],"result":{"late":true}}));
        send(&mut output, json!({"id":new["id"],"result":{"new":true}}));
    });
    tokio::select! {
        _ = cdp.call(None, "First", json!({})) => panic!("unexpected reply"),
        result = received => result.unwrap(),
    }
    assert!(cdp.state().pending.is_empty());
    let result = cdp.call(None, "Second", json!({})).await.unwrap();
    assert_eq!(result, json!({"new":true}));
    peer.await.unwrap();
}

#[tokio::test]
async fn truncated_pipe_fails_all_calls_and_closes_existing_and_new_subscriptions() {
    let (cdp, mut input, mut output) = pipes();
    let mut events = cdp.events();
    let peer = tokio::task::spawn_blocking(move || {
        request(&mut input);
        request(&mut input);
        output.write_all(b"{").unwrap();
    });
    let (a, b) = tokio::join!(
        cdp.call(None, "First", json!({})),
        cdp.call(None, "Second", json!({})),
    );
    peer.await.unwrap();
    for result in [a, b, cdp.call(None, "Third", json!({})).await] {
        assert!(result.unwrap_err().to_string().contains("truncated"));
    }
    assert!(events.recv().await.is_err());
    assert!(cdp.events().recv().await.is_err());
}

#[tokio::test]
async fn a_silent_peer_cannot_exhaust_reply_slots() {
    let (cdp, _input, _output) = pipes();
    let mut calls = Vec::new();
    for _ in 0..MAX_PENDING {
        let mut call = Box::pin(cdp.call(None, "Wait", json!({})));
        // Poll exactly once, leaving this request in flight without a reply.
        tokio::select! {
            biased;
            result = &mut call => panic!("unexpected completion: {result:?}"),
            _ = std::future::ready(()) => (),
        }
        calls.push(call);
    }
    let error = cdp.call(None, "Overflow", json!({})).await.unwrap_err();
    assert!(error.to_string().contains("too many pending"));
    drop(calls);
    assert!(cdp.state().pending.is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn browser_uses_private_descriptors_and_drop_reaps_the_child() {
    use std::fs;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    // A real exec exercises descriptor collisions, CLOEXEC and process ownership.
    let dir = std::env::temp_dir().join(format!("kanto-cdp-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let file = dir.join("fake chromium");
    fs::write(
        &file,
        r#"#!/bin/sh
test "$1" = "--remote-debugging-pipe" || exit 2
test "$2" = "profile path" || exit 3
first=$(dd bs=1 count=1 <&3 2>/dev/null)
test "$first" = '{' || exit 4
printf '{"id":1,"result":{"pid":%s}}\000' "$$" >&4
exec cat <&3 >/dev/null
"#,
    )
    .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    let browser = Browser::launch(&file, &["profile path".into()])
        .await
        .unwrap();
    let cdp = browser.cdp.clone();
    let result = timeout(
        Duration::from_secs(5),
        cdp.call(None, "Browser.getVersion", json!({})),
    )
    .await;
    fs::remove_file(&file).unwrap();
    fs::remove_dir(&dir).unwrap();
    let pid = result.unwrap().unwrap()["pid"].as_i64().unwrap() as libc::pid_t;
    drop(browser);
    assert!(cdp.call(None, "First", json!({})).await.is_err());
    assert_eq!(
        unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) },
        -1
    );
    assert_eq!(
        io::Error::last_os_error().raw_os_error(),
        Some(libc::ECHILD)
    );
}

#[tokio::test]
async fn page_activity_cannot_displace_picture_credits() {
    let (cdp, _input, mut output) = pipes();
    let mut control = cdp.events();
    let mut pictures = cdp.pictures();
    let peer = tokio::task::spawn_blocking(move || {
        send(
            &mut output,
            json!({"method":"Page.screencastFrame","params":{"sessionId":8}}),
        );
        for _ in 0..=EVENT_CAPACITY {
            send(&mut output, json!({"method":"Page.frameAttached"}));
        }
    });
    peer.await.unwrap();
    assert_eq!(pictures.recv().await.unwrap()["params"]["sessionId"], 8);
    assert!(pictures.recv().await.is_err());
    assert!(matches!(
        control.recv().await,
        Err(broadcast::error::RecvError::Lagged(1))
    ));
}

#[tokio::test]
async fn hidden_painting_releases_after_failure_and_never_retries_a_refusal() {
    let (cdp, mut input, mut output) = pipes();
    let peer = tokio::task::spawn_blocking(move || {
        for (enabled, refused) in [(true, false), (false, false), (true, true)] {
            let call = request(&mut input);
            assert_eq!(call["sessionId"], "background");
            assert_eq!(call["method"], "Page.setBackgroundPainting");
            assert_eq!(call["params"]["enabled"], enabled);
            let reply = if refused {
                json!({"id":call["id"], "error":{"code":-32000, "message":"inactive"}})
            } else {
                json!({"id":call["id"], "result":{}})
            };
            send(&mut output, reply);
        }
    });
    let result =
        crate::tabs::with_compositor(&cdp, "background", true, async { bail!("input failed") })
            .await;
    assert_eq!(result.unwrap_err().to_string(), "input failed");
    let denied = crate::tabs::with_compositor(&cdp, "background", true, async {
        panic!("input dispatched after refusal")
    })
    .await;
    assert!(denied.unwrap_err().to_string().contains("inactive"));
    peer.await.unwrap();
}

#[tokio::test]
async fn interception_bursts_preserve_navigation_order_without_displacing_control_events() {
    let (cdp, _commands, mut output) = pipes();
    let mut control = cdp.events();
    let mut fetch = cdp.interception();
    let navigation = json!({"method":"Page.frameNavigated","sessionId":"left",
                             "params":{"frame":{"id":"top","loaderId":"new"}}});
    let expected = navigation.clone();
    tokio::task::spawn_blocking(move || {
        send(&mut output, navigation);
        for id in 0..=EVENT_CAPACITY {
            send(&mut output, json!({"method":"Fetch.requestPaused","sessionId":"left",
                "params":{"requestId":id.to_string(),"resourceType":"Fetch","frameId":"top",
                          "request":{"url":"https://example.org/path","headers":{"X-Test":"private"},
                                     "postData":"not needed"},"networkId":"unused"}}));
        }
        send(&mut output, json!({"method":"Runtime.bindingCalled","params":{"payload":"tokens"}}));
        send(&mut output, json!({"method":"Page.loadEventFired","sessionId":"right"}));
    }).await.unwrap();
    assert_eq!(control.recv().await.unwrap(), expected);
    assert_eq!(control.recv().await.unwrap()["sessionId"], "right");
    assert_eq!(fetch.recv().await.unwrap(), expected);
    for id in 0..=EVENT_CAPACITY {
        let pause = fetch.recv().await.unwrap();
        assert_eq!(pause["sessionId"], "left");
        assert_eq!(
            pause["params"],
            json!({"requestId":id.to_string(),"resourceType":"Fetch",
                    "frameId":"top","request":{"url":"https://example.org/path"}})
        );
    }
    assert_eq!(
        fetch.recv().await.unwrap()["method"],
        "Runtime.bindingCalled"
    );
    assert!(fetch.recv().await.is_err());
    assert!(control.recv().await.is_err());
}
