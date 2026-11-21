use super::*;
use crate::connection::{GoalConnection, RunEvents};
use crate::service::{frame_size, Deadline, FramedEvents};
use kanto_contracts::runs::SequencedAgentEvent;
use serde_json::json;

#[cfg(feature = "native-client")]
mod admission;

#[test]
fn connection_rejects_unsafe_origins_and_credentials() {
    for origin in [
        "http://example.com",
        "https://user:pass@example.com",
        "https://example.com/path",
        "https://example.com/?query",
        "file:///tmp",
    ] {
        assert!(matches!(
            HttpConnection::new(origin, "fixture"),
            Err(ClientError::InvalidRequest)
        ));
    }
    for token in ["", "secret\r\ninjected", "secret with spaces"] {
        assert!(HttpConnection::new("http://127.0.0.1:8192", token).is_err());
    }
    assert!(HttpConnection::new("http://[::1]:8192", "fixture").is_ok());
}

#[test]
fn framing_matches_pinned_dioxus_and_checks_lengths_before_bodies() {
    use dioxus::fullstack::{encode_stream_frame, JsonEncoding};
    use kanto_contracts::runs::AgentEvent;
    for size in [1, 200, 70000] {
        let event = SequencedAgentEvent {
            sequence: 1,
            event: AgentEvent::AssistantDelta {
                text: "x".repeat(size),
            },
        };
        let encoded = encode_stream_frame::<_, JsonEncoding>(&event).unwrap();
        let (header, length) = frame_size(&encoded).unwrap().unwrap();
        for cut in 0..header {
            assert_eq!(frame_size(&encoded[..cut]).unwrap(), None);
        }
        assert_eq!(encoded.len(), header + length);
        assert_eq!(
            serde_json::from_slice::<SequencedAgentEvent>(&encoded[header..]).unwrap(),
            event
        );
    }
    assert_eq!(
        frame_size(&[0x82, 127, 255, 255, 255, 255, 255, 255, 255, 255]),
        Err(ClientError::ResponseTooLarge)
    );
    assert_eq!(frame_size(&[0x82, 128]), Err(ClientError::InvalidResponse));
}

#[cfg(feature = "native-client")]
#[tokio::test]
async fn fragmented_stream_and_transport_failures_are_not_successful_events() {
    use dioxus::fullstack::{encode_stream_frame, JsonEncoding};
    use dioxus::server::axum::{
        body::Body, response::Response as AxumResponse, routing::post, Router,
    };
    use kanto_contracts::runs::AgentEvent;
    let event = SequencedAgentEvent {
        sequence: 1,
        event: AgentEvent::AssistantDelta {
            text: "界".repeat(90),
        },
    };
    let encoded = encode_stream_frame::<_, JsonEncoding>(&event).unwrap();
    let fragmented = encoded.clone();
    let truncated = encoded.slice(..encoded.len() - 1);
    let router = Router::new()
        .route(
            "/api/conversations/goal",
            post(|| async {
                dioxus::server::axum::Json(json!({"chat_id":999,"revision":0,"value":null}))
            }),
        )
        .route(
            "/fragmented",
            post(move || {
                let bytes = fragmented.clone();
                async move {
                    let pieces = bytes
                        .iter()
                        .map(|b| Ok::<_, std::io::Error>(vec![*b]))
                        .collect::<Vec<_>>();
                    AxumResponse::builder()
                        .header("content-type", "application/stream+json")
                        .body(Body::from_stream(futures_util::stream::iter(pieces)))
                        .unwrap()
                }
            }),
        )
        .route(
            "/truncated",
            post(move || {
                let bytes = truncated.clone();
                async move {
                    AxumResponse::builder()
                        .header("content-type", "application/stream+json")
                        .body(Body::from(bytes))
                        .unwrap()
                }
            }),
        )
        .route(
            "/redirect",
            post(|| async {
                AxumResponse::builder()
                    .status(307)
                    .header("location", "/fragmented")
                    .body(Body::empty())
                    .unwrap()
            }),
        )
        .route("/wrong-type", post(|| async { "not an event stream" }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        dioxus::server::axum::serve(listener, router).await.unwrap();
    });
    let connection = HttpConnection::new(&origin, "synthetic-fixture").unwrap();
    assert_eq!(connection.goal(1).await, Err(ClientError::InvalidResponse));
    let response = connection
        .0
        .post("/fragmented", json!({}), Deadline::Stream)
        .await
        .unwrap();
    let mut stream = FramedEvents::new(response);
    assert_eq!(stream.next().await.unwrap(), Some(event));
    assert!(stream.next().await.unwrap().is_none());
    let response = connection
        .0
        .post("/truncated", json!({}), Deadline::Stream)
        .await
        .unwrap();
    let mut stream = FramedEvents::new(response);
    assert_eq!(stream.next().await, Err(ClientError::InvalidResponse));
    assert!(stream.next().await.unwrap().is_none());
    assert!(matches!(
        connection
            .0
            .post("/redirect", json!({}), Deadline::Stream)
            .await,
        Err(ClientError::Rejected(307))
    ));
    assert!(matches!(
        connection
            .0
            .post("/wrong-type", json!({}), Deadline::Stream)
            .await,
        Err(ClientError::InvalidResponse)
    ));
    task.abort();
    let _ = task.await;
    assert_eq!(connection.goal(1).await, Err(ClientError::Offline));
}

#[cfg(feature = "native-client")]
#[tokio::test]
async fn a_quiet_stream_stays_open_past_the_old_read_timeout() {
    // The daemon sends nothing while a run waits on a tool or an approval, so
    // the stream must stay open until its next event.
    use dioxus::fullstack::{encode_stream_frame, JsonEncoding};
    use dioxus::server::axum::{
        body::Body, response::Response as AxumResponse, routing::post, Router,
    };
    use futures_util::StreamExt;
    use kanto_contracts::runs::AgentEvent;
    let event = |sequence| SequencedAgentEvent {
        sequence,
        event: AgentEvent::AssistantDelta {
            text: format!("step {sequence}"),
        },
    };
    let first = encode_stream_frame::<_, JsonEncoding>(&event(1)).unwrap();
    let second = encode_stream_frame::<_, JsonEncoding>(&event(2)).unwrap();
    let router = Router::new().route(
        "/quiet",
        post(move || {
            let (first, second) = (first.clone(), second.clone());
            async move {
                let frames =
                    futures_util::stream::once(async move { Ok::<_, std::io::Error>(first) })
                        .chain(futures_util::stream::once(async move {
                            tokio::time::sleep(std::time::Duration::from_secs(31)).await;
                            Ok(second)
                        }));
                AxumResponse::builder()
                    .header("content-type", "application/stream+json")
                    .body(Body::from_stream(frames))
                    .unwrap()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        dioxus::server::axum::serve(listener, router).await.unwrap();
    });
    let connection = HttpConnection::new(&origin, "synthetic-fixture").unwrap();
    let response = connection
        .0
        .post("/quiet", json!({}), Deadline::Stream)
        .await
        .unwrap();
    let mut stream = FramedEvents::new(response);
    assert_eq!(stream.next().await.unwrap(), Some(event(1)));
    assert_eq!(stream.next().await.unwrap(), Some(event(2)));
    task.abort();
    let _ = task.await;
}

#[cfg(feature = "native-client")]
#[tokio::test]
async fn unary_calls_honor_their_own_deadline() {
    use crate::service::MAX_RESPONSE;
    use dioxus::server::axum::{routing::post, Json, Router};
    let router = Router::new().route(
        "/slow",
        post(|| async {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            Json(json!({}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        dioxus::server::axum::serve(listener, router).await.unwrap();
    });
    let connection = HttpConnection::new(&origin, "synthetic-fixture").unwrap();
    let short = connection
        .json_with::<Value>(
            "/slow",
            json!({}),
            Deadline::Unary(std::time::Duration::from_millis(200)),
            MAX_RESPONSE,
        )
        .await;
    assert_eq!(short, Err(ClientError::Offline));
    let long = connection
        .json_with::<Value>(
            "/slow",
            json!({}),
            Deadline::Unary(std::time::Duration::from_secs(10)),
            MAX_RESPONSE,
        )
        .await;
    assert_eq!(long, Ok(json!({})));
    task.abort();
    let _ = task.await;
}
