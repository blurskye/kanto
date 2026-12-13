//! Kanto's per-profile Chromium controller. The daemon owns authorization and
//! input leases. Only this process owns the inherited browser control pipe.
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod audio;
mod cdp;
mod chooser;
mod favicon;
mod frames;
mod input;
#[cfg(target_os = "linux")]
mod native;
#[cfg(target_os = "macos")]
#[path = "mac.rs"]
mod native;
mod page;
mod shields;
#[cfg(target_os = "linux")]
mod store;
mod tabs;

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, Read};
use tabs::Tabs;
use tokio::{
    io::AsyncWriteExt,
    sync::{broadcast, mpsc},
    task::JoinSet,
};

type Output = mpsc::Sender<Value>;
const MAX_REQUEST: u64 = 4 * 1024 * 1024;
const MAX_WAITS: usize = 16;

fn input() -> mpsc::Receiver<Value> {
    let (tx, rx) = mpsc::channel(16);
    // A dedicated thread can be left blocked on stdin when the browser dies.
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        let mut line = Vec::new();
        loop {
            line.clear();
            let Ok(1..) = input
                .by_ref()
                .take(MAX_REQUEST + 1)
                .read_until(b'\n', &mut line)
            else {
                break;
            };
            if line.len() as u64 > MAX_REQUEST || line.last() != Some(&b'\n') {
                break;
            }
            let Ok(request) = serde_json::from_slice::<Value>(&line) else {
                break;
            };
            #[cfg(target_os = "linux")]
            if (request["op"] == "store" && !request["id"].is_u64())
                || ((request["op"] == "store" || request.get("store_approval").is_some())
                    && !store::unique_fields(&line, &request))
            {
                break;
            }
            if tx.blocking_send(request).is_err() {
                break;
            }
        }
    });
    rx
}

async fn reply(out: &Output, id: &Value, result: Result<Value>) -> Result<()> {
    let message = match result {
        Ok(value) => json!({"id":id, "ok":true, "result":value}),
        Err(error) => {
            let message: String = error.to_string().chars().take(400).collect();
            json!({"id":id, "ok":false, "error":message})
        }
    };
    out.send(message).await.context("Daemon disconnected")
}

async fn serve(mut input: mpsc::Receiver<Value>, out: Output) -> Result<()> {
    let Some(start) = input.recv().await else {
        return Ok(());
    };
    if start["op"] != "start" {
        return reply(
            &out,
            &start["id"],
            Err(anyhow::anyhow!("Start the browser first.")),
        )
        .await;
    }
    let mut tabs = match Tabs::start(&start, out.clone()).await {
        Ok(tabs) => tabs,
        Err(error) => return reply(&out, &start["id"], Err(error)).await,
    };
    reply(&out, &start["id"], Ok(tabs.state())).await?;
    let mut events = tabs.cdp().events();
    let mut waits = JoinSet::new();
    let mut closing = None;
    let result: Result<()> = async {
        loop {
            tokio::select! {
                biased;
                _ = out.closed() => break,
                _ = tabs.browser.wait() => bail!("Chromium exited."),
                _ = waits.join_next(), if !waits.is_empty() => (),
                request = input.recv() => {
                    let Some(request) = request else { break };
                    #[cfg(target_os = "linux")]
                    if request["op"] == "store" && input.is_closed() {
                        break;
                    }
                    let id = &request["id"];
                    #[cfg(target_os = "linux")]
                    if let Err(error) = tabs.store.guard(&request, waits.is_empty()) {
                        reply(&out, id, Err(error)).await?;
                        continue;
                    }
                    match request["op"].as_str() {
                        Some("close") => {
                            closing = Some(id.clone());
                            break;
                        }
                        Some("wait_for") if request["tab"].is_u64() => {
                            let session = match tabs.session(&request) {
                                Ok(session) if waits.len() < MAX_WAITS => session.to_owned(),
                                Ok(_) => {
                                    reply(&out, id, Err(anyhow::anyhow!("Too many outstanding waits."))).await?;
                                    continue;
                                }
                                Err(error) => {
                                    reply(&out, id, Err(error)).await?;
                                    continue;
                                }
                            };
                            let cdp = tabs.cdp().clone();
                            let out = out.clone();
                            waits.spawn(async move {
                                let result = page::execute(&cdp, &session, &request).await
                                    .map(|_| json!({"ready":true}));
                                let _ = reply(&out, &request["id"], result).await;
                            });
                        }
                        _ => reply(&out, id, tabs.command(&request).await).await?,
                    }
                }
                packet = events.recv() => match packet {
                    Ok(packet) => tabs.event(&packet).await?,
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        #[cfg(target_os = "linux")]
                        tabs.store.revoke();
                        tabs.sync().await?;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
        Ok(())
    }.await;
    #[cfg(target_os = "linux")]
    tabs.store.revoke();
    waits.shutdown().await;
    tabs.browser.shutdown().await;
    if let Some(id) = closing {
        reply(&out, &id, Ok(json!({}))).await?;
    }
    result
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    ensure!(
        std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("embed")),
        "Expected embed"
    );
    let (tx, mut rx) = mpsc::channel::<Value>(16);
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(packet) = rx.recv().await {
            let mut line = serde_json::to_vec(&packet)?;
            line.push(b'\n');
            stdout.write_all(&line).await?;
            stdout.flush().await?;
        }
        Ok::<_, anyhow::Error>(())
    });
    tx.send(json!({"hello":{"version":2,"pid":std::process::id(),"engine":"chromium"}}))
        .await?;
    let result = serve(input(), tx).await;
    writer.await??;
    result
}
