use super::packaging;
use super::super::codec::Codec;
use crate::providers::session::{Command, OpenedSession, SessionControl, SessionOpen};
use anyhow::{ensure, Context, Result};
use serde_json::json;
use std::time::Duration;
use tokio::sync::mpsc;

#[cfg(unix)]
pub(super) async fn open(request: SessionOpen) -> Result<OpenedSession> {
    use crate::execution::json_process::Process;
    let python = packaging::interpreter(&request.helper_root)?;
    ensure!(!request.credential.is_empty(), "Sign in to use this connection method.");
    let folder = request.config_dir.to_string_lossy().into_owned();
    let mut environment = request.environment.clone();
    environment.extend([
        ("PATH", "/usr/bin:/bin".into()),
        // The private session folder only; the runtime's own home and login are never inherited.
        ("HOME", folder.clone()),
        ("CLAUDE_CONFIG_DIR", folder),
        // The account's own sign-in, in the child environment only.
        ("CLAUDE_CODE_OAUTH_TOKEN", request.credential.clone()),
        ("PYTHONNOUSERSITE", "1".into()),
        ("PYTHONDONTWRITEBYTECODE", "1".into()),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1".into()),
        ("DISABLE_AUTOUPDATER", "1".into()),
    ]);
    let mut process = Process::start(&python,
        &[request.helper_root.join("bridge.py").to_string_lossy().into_owned()], &request.cwd, &environment)?;
    // No credentials survive in a diagnostic struct or command-line argument.
    drop(environment);
    let frame = tokio::time::timeout(Duration::from_secs(15), process.next_frame()).await
        .context("SDK helper startup timed out.")?.context("SDK helper exited before readiness.")??;
    ensure!(frame["type"] == "ready" && frame["protocol"] == 1 && frame["sdk_version"] == packaging::SDK_VERSION && frame["cli_version"] == packaging::CLI_VERSION,
        "SDK helper/runtime version mismatch; reinstall the matching official wheel.");
    process.send(&json!({"type":"open", "model":request.model,
        "cwd":request.cwd, "config_dir":request.config_dir, "system_prompt":request.system_prompt,
        "resume":request.resume.then_some(&request.session_id),
        "session_id":request.session_id, "max_turns":request.max_turns,
        "tools":request.tools,
        "mcp":{"url":request.endpoint,"token":request.token},
    })).await?;
    let frame = tokio::time::timeout(Duration::from_secs(75), process.next_frame()).await
        .context("SDK official runtime initialization timed out.")?.context("SDK helper exited during open.")??;
    ensure!(frame["type"] == "opened", "SDK could not open the admitted session. Check retained session files, API-key binding and helper readiness.");
    serve(request, process, false)
}

#[cfg(unix)]
pub(in crate::providers::adapters::claude) fn serve(request: SessionOpen, mut process: crate::execution::json_process::Process, cli: bool) -> Result<OpenedSession> {
    let (commands, mut controls) = mpsc::channel(8);
    let (events, received) = mpsc::channel(64);
    let mut codec = Codec::new(request.session_id, request.model, request.tools);
    let physical_owner = request.physical_owner;
    let _actor = request.lifecycle.spawn(crate::resources::OwnedWork::ProviderStream, Some(request.run_id), async move {
        let _physical_owner = physical_owner;
        let mut pending = std::collections::VecDeque::new();
        let mut close_reply = None;
        let mut deadline = None;
        let mut ended = false;
        let mut clean_close = false;
        loop {
            if ended && pending.is_empty() { break; }
            // Controls remain responsive even when event delivery is backpressured.
            tokio::select! {
                biased;
                command = controls.recv(), if deadline.is_none() => match command {
                    Some(Command::Send(content, reply)) => {
                        let _ = reply.send(process.send(&if cli { json!({"type":"user","client_composed":true,"session_id":codec.session_id(),"message":{"role":"user","content":content},"parent_tool_use_id":null}) } else { json!({"type":"send","content":content}) }).await);
                    },
                    Some(Command::Interrupt(reply)) => {
                        let _ = reply.send(process.send(&if cli { json!({"type":"control_request","request_id":"interrupt","request":{"subtype":"interrupt"}}) } else { json!({"type":"interrupt"}) }).await);
                    },
                    Some(Command::Close(reply)) => {
                        if cli { process.close_input(); } else { let _ = process.send(&json!({"type":"close"})).await; }
                        close_reply = Some(reply);
                        deadline = Some(tokio::time::Instant::now() + Duration::from_secs(5));
                    },
                    None => {
                        if cli { process.close_input(); } else { let _ = process.send(&json!({"type":"close"})).await; }
                        deadline = Some(tokio::time::Instant::now() + Duration::from_secs(5));
                    },
                },
                _ = tokio::time::sleep_until(deadline.unwrap_or_else(|| tokio::time::Instant::now() + Duration::from_secs(3600))), if deadline.is_some() && !ended => {
                    // Kill once, then drain every already parsed Process frame.
                    // Neither a killed leader nor EOF is a successful result.
                    process.shutdown(Duration::ZERO).await;
                    deadline = None;
                    ended = true;
                    while let Some(frame) = process.next_frame().await {
                        if let Ok(frame) = frame {
                            if frame["type"] != "closed" {
                                match codec.receive(frame) {
                                    Ok(decoded) => pending.extend(decoded.into_iter().map(Ok)),
                                    Err(error) => pending.push_back(Err(error)),
                                }
                            }
                        }
                    }
                },
                permit = events.reserve(), if !pending.is_empty() => match permit {
                    Ok(permit) => permit.send(pending.pop_front().expect("pending event")),
                    Err(_) => break,
                },
                frame = process.next_frame(), if pending.is_empty() && !ended => {
                    match frame {
                        Some(Ok(frame)) if frame["type"] == "closed" && deadline.is_some() => { clean_close = true; ended = true; },
                        Some(Ok(frame)) => match if cli { super::super::claude_code::incoming(&mut process, &mut codec, frame).await } else { codec.receive(frame) } {
                            Ok(decoded) => pending.extend(decoded.into_iter().map(Ok)),
                            Err(error) => { pending.push_back(Err(error)); ended = true; },
                        },
                        Some(Err(_)) => {
                            pending.push_back(Err(anyhow::anyhow!("SDK private transport is invalid; outcome may be unknown.")));
                            ended = true;
                        },
                        None => {
                            if cli && deadline.is_some() { clean_close = true; }
                            if deadline.is_none() {
                                pending.push_back(Err(anyhow::anyhow!("SDK exited without an explicit terminal result; EOF is not success.")));
                            }
                            ended = true;
                        },
                    }
                },

                _ = events.closed() => break,
            }
        }
        if cli { process.close_input(); } else { let _ = process.send(&json!({"type":"close"})).await; }
        process.shutdown(Duration::from_secs(1)).await;
        if let Some(reply) = close_reply {
            let _ = reply.send(if clean_close { Ok(()) } else {
                Err(anyhow::anyhow!("SDK helper did not confirm a clean close. Its protected session is interrupted; no automatic resume or fresh-session substitution is allowed."))
            });
        }
    }).context("Runtime stopped before SDK process actor ownership registered.")?;
    Ok(OpenedSession { control: SessionControl(commands), events: received })
}
#[cfg(not(unix))]
pub(super) async fn open(_request: SessionOpen) -> Result<OpenedSession> {
    anyhow::bail!("Claude Agent SDK requires supported Linux process supervision.")
}
