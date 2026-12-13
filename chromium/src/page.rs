//! Page commands are scoped to the caller's target session, including input.
//! The named isolated world lives with the document; no tab lookup or activation
//! is needed here.
mod keyboard;

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use tokio::time::{sleep, timeout};

use crate::cdp::Cdp;

const TEXT_LIMIT: usize = 32 * 1024;
const SELECTION_LIMIT: usize = 4096;

struct Page<'a> {
    cdp: &'a Cdp,
    session: &'a str,
}

pub async fn execute(cdp: &Cdp, session: &str, request: &Value) -> Result<Value> {
    let page = Page { cdp, session };
    let op = string(request, "op")?;
    match op {
        "snapshot" | "read" => return page_text(page.dom(request, TEXT_LIMIT).await?),
        "read_selection" => return selection(page.dom(request, SELECTION_LIMIT).await?),
        "wait_for" => {
            wait_condition(request)?;
            return timeout(Duration::from_secs(5), page.wait(request))
                .await
                .context("wait timed out")?;
        }
        "press" => page.press(string(request, "key")?).await?,
        "type" => {
            let text = string(request, "text")?;
            ensure!(!text.is_empty(), "Missing text to type");
            page.call("Input.insertText", json!({"text":text})).await?;
        }
        "fill" | "select" => {
            string(request, "selector")?;
            string(request, if op == "fill" { "text" } else { "value" })?;
            page.dom(request, 0).await?;
        }
        "click" | "hover" => {
            string(request, "selector")?;
            let point = page.dom(request, 0).await?;
            page.pointer(&point, op == "click").await?;
        }
        "click_at" => page.pointer(request, true).await?,
        "wheel" => {
            let dx = number(request, "dx")?;
            let dy = number(request, "dy")?;
            // Chromium waits for a compositor frame before dispatching a native
            // wheel. A hidden target can go indefinitely without one.
            let point = page.dom(request, 0).await?;
            page.call(
                "Input.dispatchMouseEvent",
                json!({"type":"mouseWheel", "x":number(&point, "x")?, "y":number(&point, "y")?,
                           "deltaX":dx, "deltaY":dy}),
            )
            .await?;
        }
        _ => bail!("Unknown page operation: {op}"),
    }
    Ok(json!({}))
}

impl Page<'_> {
    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        self.cdp.call(Some(self.session), method, params).await
    }

    async fn world(&self) -> Result<i64> {
        let tree = self.call("Page.getFrameTree", json!({})).await?;
        let frame = tree["frameTree"]["frame"]["id"]
            .as_str()
            .context("Missing main frame")?;
        let world = self
            .call(
                "Page.createIsolatedWorld",
                json!({"frameId":frame, "worldName":"kanto.page"}),
            )
            .await?;
        world["executionContextId"]
            .as_i64()
            .context("Missing page execution context")
    }

    async fn dom(&self, request: &Value, limit: usize) -> Result<Value> {
        self.in_world(self.world().await?, request, limit).await
    }

    async fn in_world(&self, world: i64, request: &Value, limit: usize) -> Result<Value> {
        // Reserve a separate range for new refs on every snapshot. Resetting
        // a document-local counter to 1 could alias an old ref after navigation
        // or dispatch it to the same-position control on another worker's tab.
        static SNAPSHOTS: AtomicU64 = AtomicU64::new(1);
        let namespace = (request["op"] == "snapshot")
            .then(|| SNAPSHOTS.fetch_add(1, Ordering::Relaxed).to_string());
        // Pass user data as CDP arguments, never as executable source.
        let reply = self
            .call(
                "Runtime.callFunctionOn",
                json!({
                    "executionContextId": world,
                    "functionDeclaration": include_str!("page/dom.js"),
                    "arguments": [{"value":request}, {"value":limit}, {"value":namespace}],
                    "returnByValue": true,
                    "silent": true,
                }),
            )
            .await?;
        dom_result(reply)
    }

    async fn wait(&self, request: &Value) -> Result<Value> {
        // Poll on the host, independent of throttled page timers and other
        // commands. A new tab may still be replacing its initial document.
        let mut world = None;
        loop {
            let probe = async {
                let id = match world {
                    Some(id) => id,
                    None => self.world().await?,
                };
                world = Some(id);
                self.in_world(id, request, 0).await
            }
            .await;
            match probe {
                Ok(Value::Bool(true)) => return Ok(json!({"ready":true})),
                Ok(Value::Bool(false)) => {}
                Ok(_) => bail!("Invalid page wait result"),
                Err(error) if context_changed(&error) => world = None,
                Err(error) => return Err(error),
            }
            sleep(Duration::from_millis(100)).await;
        }
    }

    async fn pointer(&self, point: &Value, click: bool) -> Result<()> {
        let x = number(point, "x")?;
        let y = number(point, "y")?;
        ensure!(x >= 0.0 && y >= 0.0, "Invalid click coordinates");
        self.call(
            "Input.dispatchMouseEvent",
            json!({"type":"mouseMoved","x":x,"y":y}),
        )
        .await?;
        if click {
            for (kind, buttons) in [("mousePressed", 1), ("mouseReleased", 0)] {
                self.call(
                    "Input.dispatchMouseEvent",
                    json!({"type":kind, "x":x, "y":y, "button":"left", "buttons":buttons, "clickCount":1}),
                )
                .await?;
            }
        }
        Ok(())
    }
}

fn string<'a>(request: &'a Value, field: &str) -> Result<&'a str> {
    request[field]
        .as_str()
        .with_context(|| format!("Expected string: {field}"))
}

fn number(request: &Value, field: &str) -> Result<f64> {
    request[field]
        .as_f64()
        .with_context(|| format!("Expected number: {field}"))
}

fn wait_condition(request: &Value) -> Result<()> {
    let condition = match (&request["selector"], &request["text"]) {
        (Value::String(selector), Value::Null) => selector,
        (Value::Null, Value::String(text)) => text,
        _ => bail!("Specify either a selector or text"),
    };
    ensure!(!condition.is_empty(), "Empty wait condition");
    Ok(())
}

fn context_changed(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        let message = cause.to_string();
        [
            "Cannot find context",
            "Execution context was destroyed",
            "Inspected target navigated",
            "No frame for given id",
            "Agent needs to be enabled first",
        ]
        .iter()
        .any(|part| message.contains(part))
    })
}

fn dom_result(mut reply: Value) -> Result<Value> {
    if let Some(details) = reply.get("exceptionDetails") {
        let message = details["exception"]["description"]
            .as_str()
            .or_else(|| details["text"].as_str())
            .unwrap_or("Page command failed");
        bail!("{}", message.lines().next().unwrap_or(message));
    }
    let value = reply
        .get_mut("result")
        .and_then(|result| result.get_mut("value"))
        .context("Missing page command result")?;
    Ok(value.take())
}

fn page_text(result: Value) -> Result<Value> {
    let Value::String(mut text) = result else {
        bail!("Could not read page text")
    };
    if text.len() > TEXT_LIMIT {
        let suffix = "\n[truncated]";
        text.truncate(text.floor_char_boundary(TEXT_LIMIT - suffix.len()));
        text.push_str(suffix);
    }
    Ok(json!({"text":text}))
}

fn selection(result: Value) -> Result<Value> {
    match result {
        Value::String(text) if text.len() <= SELECTION_LIMIT => Ok(json!({"selection":text})),
        Value::String(_) | Value::Null => Ok(json!({"selection_too_large":true})),
        _ => bail!("Could not read page selection"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_output_is_bounded_in_bytes_without_splitting_unicode_or_quotes() {
        let text = "🦀".repeat(TEXT_LIMIT / 4 + 1);
        let page = page_text(json!(text)).unwrap();
        let printed = page["text"].as_str().unwrap();
        assert!(printed.len() <= TEXT_LIMIT);
        assert!(printed.ends_with("🦀\n[truncated]"));
        let quote = "é".repeat(SELECTION_LIMIT / 2);
        assert_eq!(selection(json!(quote)).unwrap()["selection"], quote);
        for large in [json!(format!("{quote}x")), Value::Null] {
            assert_eq!(
                selection(large).unwrap(),
                json!({"selection_too_large":true})
            );
        }
    }

    #[test]
    fn waits_require_one_condition_and_only_retry_lost_contexts() {
        assert!(wait_condition(&json!({"selector":"#ready","text":null})).is_ok());
        assert!(wait_condition(&json!({"text":"Saved"})).is_ok());
        assert!(wait_condition(&json!({"selector":"a","text":"b"})).is_err());
        assert!(wait_condition(&json!({"text":""})).is_err());
        let gone = anyhow::anyhow!("Cannot find context with specified id").context("CDP");
        assert!(context_changed(&gone));
        let error = dom_result(json!({
            "result":{"value":false},
            "exceptionDetails":{"exception":{"description":"SyntaxError: invalid CSS\n    at querySelector"}}
        })).unwrap_err();
        assert_eq!(error.to_string(), "SyntaxError: invalid CSS");
        assert!(!context_changed(&error));
        assert!(!context_changed(&anyhow::anyhow!("Target closed")));
    }
}
