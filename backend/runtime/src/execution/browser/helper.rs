//! The Chromium helper's JSON-lines connection. Replies are matched by ID so live
//! input and media signaling do not wait for an agent navigation to finish.
use crate::execution::json_process::Process;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path, time::Duration};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};

const ERROR_LIMIT: usize = 400;

#[derive(Debug)]
pub(crate) struct Refused(pub(crate) String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Refused {}

enum Request {
    Call(Value, oneshot::Sender<Result<Value>>),
    Input(Value),
    Stop(Duration, oneshot::Sender<()>),
}

#[derive(Clone)]
pub(crate) struct Caller(mpsc::Sender<Request>);

impl Caller {
    /// Ordered live input has no reply; a later call can still act as a barrier.
    pub(crate) async fn input(&self, arguments: Value) -> Result<()> {
        let mut arguments = arguments;
        arguments["op"] = json!("input");
        self.0
            .send(Request::Input(arguments))
            .await
            .context("The browser helper stopped.")
    }

    pub(crate) async fn call(
        &self,
        operation: &str,
        mut arguments: Value,
        deadline: Duration,
    ) -> Result<Value> {
        arguments["op"] = json!(operation);
        let (reply, answer) = oneshot::channel();
        tokio::time::timeout(deadline, async {
            self.0
                .send(Request::Call(arguments, reply))
                .await
                .context("The browser helper stopped.")?;
            answer
                .await
                .context("The browser helper stopped; the browser state is unknown.")?
        })
        .await
        .context("The browser did not answer in time.")?
    }
}

pub(crate) struct Helper {
    caller: Caller,
    events: mpsc::Receiver<Result<Value>>,
    task: JoinHandle<()>,
}

impl Helper {
    pub(crate) fn start(
        cage: &Path,
        python: &Path,
        script: &Path,
        cwd: &Path,
        environment: &[(&str, String)],
    ) -> Result<Self> {
        let arguments = [
            "--".to_owned(),
            python.to_string_lossy().into_owned(),
            "-I".to_owned(),
            script.to_string_lossy().into_owned(),
        ];
        let mut process = Process::start(cage, &arguments, cwd, environment)?;
        let (requests, mut inbox) = mpsc::channel(256);
        let (events, receiver) = mpsc::channel(128);
        let task = tokio::spawn(async move {
            let mut next_id = 1u64;
            let mut pending = HashMap::new();
            loop {
                tokio::select! {
                    request = inbox.recv() => match request {
                        Some(Request::Call(mut value, reply)) => {
                            let id = next_id;
                            next_id += 1;
                            value["id"] = json!(id);
                            match process.send(&value).await {
                                Ok(()) => { pending.insert(id, reply); }
                                Err(error) => { let _ = reply.send(Err(error)); break; }
                            }
                        }
                        Some(Request::Input(value)) => {
                            if let Err(error) = process.send(&value).await {
                                let _ = events.send(Err(error)).await;
                                break;
                            }
                        }
                        Some(Request::Stop(grace, reply)) => {
                            process.shutdown(grace).await;
                            let _ = reply.send(());
                            break;
                        }
                        None => break,
                    },
                    frame = process.next_frame() => match frame {
                        Some(Ok(value)) if value.get("event").is_some() => {
                            if events.send(Ok(value)).await.is_err() { break; }
                        }
                        Some(Ok(value)) => {
                            if let Some(reply) = value.get("id").and_then(Value::as_u64).and_then(|id| pending.remove(&id)) {
                                let result = if value.get("ok") == Some(&Value::Bool(true)) {
                                    Ok(value.get("result").cloned().unwrap_or(Value::Null))
                                } else {
                                    let message = value.get("error").and_then(Value::as_str).unwrap_or("The browser helper failed.");
                                    Err(anyhow::Error::new(Refused(message.chars().take(ERROR_LIMIT).collect())))
                                };
                                let _ = reply.send(result);
                            }
                        }
                        Some(Err(error)) => { let _ = events.send(Err(error)).await; break; }
                        None => break,
                    }
                }
            }
        });
        Ok(Self {
            caller: Caller(requests),
            events: receiver,
            task,
        })
    }

    pub(crate) fn stopped(&self) -> bool {
        self.events.is_closed()
    }

    pub(crate) fn caller(&self) -> Caller {
        self.caller.clone()
    }

    pub(crate) async fn call(
        &mut self,
        operation: &str,
        arguments: Value,
        deadline: Duration,
        on_event: &mut impl FnMut(Value) -> Result<()>,
    ) -> Result<Value> {
        let caller = self.caller.clone();
        let answer = caller.call(operation, arguments, deadline);
        tokio::pin!(answer);
        loop {
            tokio::select! {
                reply = &mut answer => return reply,
                event = self.events.recv() => match event {
                    Some(event) => on_event(event?)?,
                    None => bail!("The browser helper stopped; the browser state is unknown."),
                }
            }
        }
    }

    pub(crate) async fn next_event(&mut self) -> Option<Result<Value>> {
        self.events.recv().await
    }

    pub(crate) async fn shutdown(&mut self, grace: Duration) {
        let (reply, answer) = oneshot::channel();
        let _ = self.caller.0.send(Request::Stop(grace, reply)).await;
        // Keep draining events while the child closes its output pipe.
        tokio::pin!(answer);
        loop {
            tokio::select! {
                _ = &mut answer => break,
                event = self.events.recv() => if event.is_none() { break; },
            }
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn live_input_is_one_way_and_keeps_order_with_calls() {
        let (sender, mut requests) = mpsc::channel(4);
        let caller = Caller(sender);
        caller
            .input(json!({"event": {"kind": "move"}}))
            .await
            .unwrap();
        caller
            .input(json!({"event": {"kind": "wheel"}}))
            .await
            .unwrap();
        for kind in ["move", "wheel"] {
            let Some(Request::Input(value)) = requests.recv().await else {
                panic!("expected one-way input")
            };
            assert_eq!(value["op"], "input");
            assert_eq!(value["event"]["kind"], kind);
            assert!(value.get("id").is_none());
        }
        let call = tokio::spawn(async move {
            caller
                .call(
                    "input",
                    json!({"event": {"kind": "release"}}),
                    Duration::from_secs(1),
                )
                .await
        });
        let Some(Request::Call(value, reply)) = requests.recv().await else {
            panic!("expected a reply barrier")
        };
        assert_eq!(value["event"]["kind"], "release");
        reply.send(Ok(json!({}))).unwrap();
        assert_eq!(call.await.unwrap().unwrap(), json!({}));
    }

    #[tokio::test]
    async fn live_input_reports_a_stopped_helper() {
        let (sender, requests) = mpsc::channel(1);
        drop(requests);
        assert!(Caller(sender).input(json!({})).await.is_err());
    }
}
