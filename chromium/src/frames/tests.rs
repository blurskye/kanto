use super::*;

fn view() -> View {
    View {
        session: "selected".into(),
        tab: 9,
        width: 640,
        height: 480,
    }
}

// Only the marker segments needed by the relay: a comment, a baseline
// 640x480 frame header and an end marker. The comment identifies the picture.
fn jpeg(tag: u8) -> String {
    STANDARD.encode([
        0xff, 0xd8, 0xff, 0xfe, 0, 3, tag, 0xff, 0xc0, 0, 11, 8, 1, 224, 2, 128, 1, 1, 0x11, 0,
        0xff, 0xd9,
    ])
}

fn frame(id: i32, data: String) -> Value {
    json!({
        "method": "Page.screencastFrame", "sessionId": "selected",
        "params": {"sessionId": id, "data": data},
    })
}

#[test]
fn rejects_old_size_and_broken_headers_without_relabelling_them() {
    let mut target = view();
    target.width = 800;
    assert!(picture(&target, json!(jpeg(1))).is_none());
    let truncated = STANDARD.encode([0xff, 0xd8, 0xff, 0xc0, 0, 11, 8, 1, 224, 2, 128, 0xff, 0xd9]);
    assert!(picture(&view(), json!(truncated)).is_none());
    assert!(picture(&view(), json!("not base64")).is_none());
    assert!(picture(&view(), Value::String("a".repeat(MAX_FRAME_DATA + 1))).is_none());
}

#[tokio::test]
async fn slow_writer_keeps_the_last_picture_and_never_blocks_acks() {
    let (events, receiver) = broadcast::channel(16);
    let (output, mut lines) = mpsc::channel(4);
    let (calls, mut commands) = mpsc::channel(16);
    let (ready, started) = oneshot::channel();
    let (stop, shutdown) = oneshot::channel();
    let send = |method, params| {
        calls.try_send((method, params)).unwrap();
        std::future::ready(Ok(Value::Null))
    };
    let target = view();
    let worker = screencast(&target, &output, receiver, send, Some(ready), shutdown);
    let viewer = async {
        started.await.unwrap();
        let (method, args) = commands.recv().await.unwrap();
        assert_eq!(method, "Page.startScreencast");
        assert_eq!(args["format"], "jpeg");
        assert_eq!(args["maxWidth"], 640);
        assert_eq!(args["maxHeight"], 480);
        let mut other = frame(11, jpeg(0));
        other["sessionId"] = json!("background");
        events.send(other).unwrap();
        events
            .send(json!({"method": "Page.loadEventFired", "sessionId": "selected"}))
            .unwrap();
        events.send(frame(12, jpeg(1))).unwrap();
        assert_eq!(
            commands.recv().await.unwrap(),
            ("Page.screencastFrameAck", json!({"sessionId": 12}))
        );
        assert_eq!(lines.len(), 1);
        // Fill every remaining slot with command replies.
        for id in 1..=3 {
            output.try_send(json!({"id": id, "ok": true})).unwrap();
        }
        events.send(frame(13, jpeg(2))).unwrap();
        events.send(frame(14, jpeg(3))).unwrap();
        events.send(frame(15, "bad".into())).unwrap();

        // Don't read the picture queue until every ACK has arrived.
        for id in 13..=15 {
            assert_eq!(
                commands.recv().await.unwrap(),
                ("Page.screencastFrameAck", json!({"sessionId": id}))
            );
        }
        assert_eq!(lines.len(), 4);
        assert_eq!(
            lines.recv().await.unwrap(),
            json!({
                "event": "frame", "tab": 9, "width": 640, "height": 480,
                "fallback": true, "data": jpeg(1),
            })
        );
        for id in 1..=3 {
            assert_eq!(lines.recv().await.unwrap(), json!({"id": id, "ok": true}));
        }
        // No more paint events: the retained latest picture must still arrive.
        assert_eq!(
            lines.recv().await.unwrap(),
            json!({
                "event": "frame", "tab": 9, "width": 640, "height": 480,
                "fallback": true, "data": jpeg(3), "dropped": 2,
            })
        );
        drop(stop);
        assert_eq!(commands.recv().await.unwrap().0, "Page.stopScreencast");
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        let (result, ()) = tokio::join!(worker, viewer);
        result.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn lost_credit_restarts_capture_and_output_close_stops_it() {
    let (events, receiver) = broadcast::channel(1);
    let (output, mut lines) = mpsc::channel(1);
    let (ready, started) = oneshot::channel();
    let (_stop, shutdown) = oneshot::channel();
    let (calls, mut commands) = mpsc::channel(8);
    let send = |method, _| {
        calls.try_send(method).unwrap();
        std::future::ready(Ok(Value::Null))
    };
    let target = view();
    let worker = screencast(&target, &output, receiver, send, Some(ready), shutdown);
    let viewer = async {
        started.await.unwrap();
        assert_eq!(commands.recv().await.unwrap(), "Page.startScreencast");
        events.send(frame(1, jpeg(1))).unwrap();
        events
            .send(json!({"method": "Page.loadEventFired"}))
            .unwrap();
        assert_eq!(commands.recv().await.unwrap(), "Page.stopScreencast");
        assert_eq!(commands.recv().await.unwrap(), "Page.startScreencast");
        events.send(frame(2, jpeg(2))).unwrap();
        assert_eq!(commands.recv().await.unwrap(), "Page.screencastFrameAck");
        assert_eq!(lines.recv().await.unwrap()["data"], jpeg(2));
        lines.close();
        assert_eq!(commands.recv().await.unwrap(), "Page.stopScreencast");
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        let (result, ()) = tokio::join!(worker, viewer);
        result.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn failed_ack_and_restart_recover_without_another_live_request() {
    let (events, receiver) = broadcast::channel(4);
    let (output, mut lines) = mpsc::channel(1);
    let (ready, started) = oneshot::channel();
    let (stop, shutdown) = oneshot::channel();
    let (calls, mut commands) = mpsc::channel(8);
    let failing = std::cell::Cell::new(false);
    let send = |method, params| {
        calls.try_send((method, params)).unwrap();
        std::future::ready(if failing.get() {
            Err(anyhow::anyhow!("CDP timeout"))
        } else {
            Ok(Value::Null)
        })
    };
    let target = view();
    let worker = screencast(&target, &output, receiver, send, Some(ready), shutdown);
    let viewer = async {
        started.await.unwrap();
        assert_eq!(commands.recv().await.unwrap().0, "Page.startScreencast");
        let failed_at = tokio::time::Instant::now();
        failing.set(true);
        events.send(frame(1, jpeg(1))).unwrap();
        assert_eq!(commands.recv().await.unwrap().0, "Page.screencastFrameAck");
        assert_eq!(commands.recv().await.unwrap().0, "Page.stopScreencast");
        assert_eq!(commands.recv().await.unwrap().0, "Page.startScreencast");
        assert_eq!(commands.recv().await.unwrap().0, "Page.stopScreencast");

        // A packet from the failed cast must not spend the new cast's credit.
        events.send(frame(2, jpeg(2))).unwrap();
        failing.set(false);
        let (method, params) = commands.recv().await.unwrap();
        assert_eq!(method, "Page.startScreencast");
        assert_eq!(params["format"], "jpeg");
        assert!(failed_at.elapsed() >= FIRST_RETRY * 3);
        events.send(frame(3, jpeg(3))).unwrap();
        assert_eq!(
            commands.recv().await.unwrap(),
            ("Page.screencastFrameAck", json!({"sessionId": 3}))
        );
        assert_eq!(lines.recv().await.unwrap()["data"], jpeg(3));
        drop(stop);
        assert_eq!(commands.recv().await.unwrap().0, "Page.stopScreencast");
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        let (result, ()) = tokio::join!(worker, viewer);
        result.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn first_start_refusal_is_reported_to_the_live_request() {
    let (_events, receiver) = broadcast::channel(1);
    let (output, _lines) = mpsc::channel(1);
    let (ready, started) = oneshot::channel();
    let (_stop, shutdown) = oneshot::channel();
    let send = |method, _| {
        std::future::ready(if method == "Page.startScreencast" {
            Err(anyhow::anyhow!("start refused"))
        } else {
            Ok(Value::Null)
        })
    };
    let target = view();
    let worker = screencast(&target, &output, receiver, send, Some(ready), shutdown);
    let error = tokio::time::timeout(Duration::from_secs(1), worker)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(error.root_cause().to_string(), "start refused");
    assert!(started.await.is_err());
}

#[tokio::test]
async fn resize_start_failure_waits_for_retry_and_shutdown_interrupts_it() {
    let (_events, receiver) = broadcast::channel(1);
    let (output, _lines) = mpsc::channel(1);
    let (stop, shutdown) = oneshot::channel();
    let (calls, mut commands) = mpsc::channel(2);
    let send = |method, _| {
        calls.try_send(method).unwrap();
        std::future::ready(Err(anyhow::anyhow!("CDP unavailable")))
    };
    let target = view();
    let worker = screencast(&target, &output, receiver, send, None, shutdown);
    tokio::pin!(worker);
    tokio::select! {
        result = &mut worker => panic!("replacement exited: {result:?}"),
        () = async {
            assert_eq!(commands.recv().await.unwrap(), "Page.startScreencast");
            assert_eq!(commands.recv().await.unwrap(), "Page.stopScreencast");
        } => {}
    }
    drop(stop);
    tokio::time::timeout(FIRST_RETRY / 2, worker)
        .await
        .unwrap()
        .unwrap();
    assert!(commands.try_recv().is_err());
}
