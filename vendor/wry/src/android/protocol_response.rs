//! A cancelled or slow protocol request is an HTTP failure, never a JNI panic.
use std::{borrow::Cow, time::Duration};
use std::sync::mpsc::{Receiver, Sender};
use http::{Response, StatusCode};

type Reply = Response<Cow<'static, [u8]>>;

pub(super) fn complete(tx: Sender<Reply>, response: Reply) {
  if tx.send(response).is_err() {
    eprintln!("KantoWebView: protocol response discarded after receiver closed");
  }
}

pub(super) fn wait(rx: Receiver<Reply>, timeout: Duration) -> Reply {
  match rx.recv_timeout(timeout) {
    Ok(response) => response,
    Err(error) => {
      eprintln!("KantoWebView: protocol request failed: {error}");
      let mut response = Response::new(Cow::Borrowed(&[][..]));
      *response.status_mut() = StatusCode::GATEWAY_TIMEOUT;
      response.headers_mut().insert("cache-control", "no-store".parse().unwrap());
      response
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::sync::mpsc::channel;

  #[test]
  fn completed_request_preserves_response() {
    let (tx, rx) = channel();
    complete(tx, Response::new(Cow::Borrowed(&b"video"[..])));
    let response = wait(rx, Duration::ZERO);
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.body().as_ref(), b"video");
  }

  #[test]
  fn timeout_and_late_completion_do_not_abort() {
    let (tx, rx) = channel();
    let response = wait(rx, Duration::ZERO);
    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(response.headers()["cache-control"], "no-store");
    complete(tx, Response::new(Cow::Borrowed(&[][..])));
  }

  #[test]
  fn dropped_responder_settles_with_http_error() {
    let (tx, rx) = channel();
    drop(tx);
    assert_eq!(wait(rx, Duration::ZERO).status(), StatusCode::GATEWAY_TIMEOUT);
  }
}
