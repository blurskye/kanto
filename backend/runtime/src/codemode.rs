//! Isolated QuickJS calls. Only the supplied host callback can do I/O.
use anyhow::{ensure, Result};
use futures_util::{stream::FuturesUnordered, StreamExt};
use rquickjs::{Context, Ctx, Function, Runtime, Value as JsValue};
use serde_json::Value;
use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

pub const MAX_CALLS: usize = 512;
pub const MAX_CODE: usize = 128 * 1024;
pub const MAX_OUTPUT: usize = 30_000;
const MEMORY: usize = 256 * 1024 * 1024;
const CPU: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub struct Output {
    pub result: Value,
    pub stdout: String,
}
#[derive(Debug)]
pub struct Unsettled;
impl std::fmt::Display for Unsettled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Tool outcome could not be recorded; script stopped without repeating work.")
    }
}
impl std::error::Error for Unsettled {}

struct Host {
    name: String,
    args: Value,
    reply: std::sync::mpsc::Sender<(usize, Result<Value, String>)>,
    id: usize,
}
struct Turn {
    code: String,
    tools: Vec<String>,
    inputs: Vec<(String, Value)>,
    host_only: bool,
    host: tokio::sync::mpsc::UnboundedSender<Host>,
    done: tokio::sync::oneshot::Sender<Result<Output>>,
    stopped: Arc<AtomicBool>,
    cpu: Duration,
}
fn js_error(ctx: &Ctx<'_>, error: rquickjs::Error) -> anyhow::Error {
    if error.is_exception() {
        let value = ctx.catch();
        if let Some(object) = value.as_object() {
            let message = object.get::<_, String>("message").unwrap_or_default();
            let stack = object.get::<_, String>("stack").unwrap_or_default();
            return anyhow::anyhow!("{message}\n{stack}");
        }
        return anyhow::anyhow!("JavaScript error: {value:?}");
    }
    anyhow::anyhow!("{error}")
}

fn evaluate(rt: &Runtime, context: &Context, turn: &Turn) -> Result<Output> {
    let clock = Arc::new(Mutex::new((Instant::now(), Duration::ZERO)));
    let timer = clock.clone();
    let stopped = turn.stopped.clone();
    let cpu = turn.cpu;
    rt.set_interrupt_handler(Some(Box::new(move || {
        let (start, waiting) = *timer.lock().unwrap();
        stopped.load(Ordering::Relaxed) || start.elapsed().saturating_sub(waiting) >= cpu
    })));
    let result = context.with(|ctx| -> Result<Output> {
        let printed = Arc::new(Mutex::new(String::new()));
        let sink = printed.clone();
        ctx.globals().set("__print", Function::new(ctx.clone(), move |text: String| {
            let mut output = sink.lock().unwrap();
            if output.chars().count() < MAX_OUTPUT { output.extend(text.chars().take(MAX_OUTPUT)); output.push('\n'); }
        })?)?;
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        let host = turn.host.clone();
        let calls = std::cell::Cell::new(0usize);
        ctx.globals().set("__host", Function::new(ctx.clone(), move |name: String, args: String| -> rquickjs::Result<usize> {
            let id = calls.get(); calls.set(id + 1);
            if id >= MAX_CALLS || args.len() > 1024 * 1024 { return Err(rquickjs::Error::Unknown); }
            let args = serde_json::from_str(&args).map_err(|_| rquickjs::Error::Unknown)?;
            host.send(Host { name, args, reply: reply_tx.clone(), id }).map_err(|_| rquickjs::Error::Unknown)?;
            Ok(id)
        })?)?;
        let mut setup = String::from(r#"
            globalThis.__pending = new Map();
            globalThis.__call = (name, args = {}) => new Promise((resolve, reject) => {
                const id = __host(name, JSON.stringify(args)); __pending.set(id, {resolve, reject});
            });
            globalThis.__reply = (id, ok, text) => {
                const p = __pending.get(id); __pending.delete(id);
                if (ok) p.resolve(JSON.parse(text)); else p.reject(new Error(text));
            };
            globalThis.console = Object.freeze(Object.fromEntries(['log','error','warn'].map(k => [k, (...args) =>
                __print(args.map(v => typeof v === 'string' ? v : JSON.stringify(v)).join(' '))])));
        "#);
        if turn.host_only {
            for name in &turn.tools { setup.push_str(&format!("globalThis[{0}] = (args = {{}}) => __call({0}, args);\n", serde_json::to_string(name)?)); }
        } else {
            for ns in crate::tools::namespaces::NAMES { setup.push_str(&format!("globalThis.{ns} = {{}};\n")); }
            for m in crate::tools::namespaces::METHODS {
                let target = crate::tools::namespaces::target(m, &turn.tools);
                // Bot-only namespaces exist only when the run was offered their tools.
                if crate::tools::namespaces::bot_only(m.namespace) && !turn.tools.contains(&target) {
                    continue;
                }
                let primary = m.positional.first().copied().unwrap_or("");
                if m.tool == "call_tool" {
                    setup.push_str("tools.call = async (name, args = {}) => __call(name, args);\n");
                } else {
                    setup.push_str(&format!("{}.{} = async (args = {{}}) => __call({}, typeof args === 'string' ? {{[{}]: args}} : args);\n", m.namespace, m.method, serde_json::to_string(&target)?, serde_json::to_string(primary)?));
                }
            }
            // Plain question shorthand uses the same question store and UI as JSON calls.
            setup.push_str("user.ask = async (args) => __call('ask_user', typeof args === 'string' ? {questions:[{question:args,options:[{label:'Continue'},{label:'Stop'}]}]} : args);\n");
        }
        for (name, value) in &turn.inputs { setup.push_str(&format!("globalThis[{}] = {};\n", serde_json::to_string(name)?, value)); }
        ctx.eval::<(), _>(setup).map_err(|e| js_error(&ctx, e))?;
        let promise = ctx.eval_promise(turn.code.as_bytes()).map_err(|e| js_error(&ctx, e))?;
        loop {
            if turn.stopped.load(Ordering::Relaxed) { anyhow::bail!("JavaScript interrupted; completed work was retained."); }
            if let Some(value) = promise.result::<JsValue>() {
                let value = value.map_err(|e| js_error(&ctx, e))?;
                // Async global evaluation returns {value: completionValue}.
                let value = value.as_object().and_then(|o| o.get::<_, JsValue>("value").ok()).unwrap_or(value);
                let result = if value.is_undefined() { Value::Null }
                    else if let Some(text) = value.as_string() { Value::String(text.to_string()?) }
                    else { let text = ctx.json_stringify(value)?.map(|s| s.to_string()).transpose()?.unwrap_or_else(|| "null".into()); serde_json::from_str(&text)? };
                let stdout = printed.lock().unwrap().clone();
                return Ok(Output { result, stdout });
            }
            if ctx.execute_pending_job() { continue; }
            let waiting = Instant::now();
            let reply = reply_rx.recv_timeout(Duration::from_millis(10));
            clock.lock().unwrap().1 += waiting.elapsed();
            if let Ok((id, result)) = reply {
                let reply: Function = ctx.globals().get("__reply")?;
                let ok = result.is_ok();
                let text = match result { Ok(v) => serde_json::to_string(&v)?, Err(e) => e };
                reply.call::<_, ()>((id, ok, text)).map_err(|e| js_error(&ctx, e))?;
            }
        }
    });
    rt.set_interrupt_handler(None);
    result
}

#[derive(Clone)]
pub(crate) struct Deadline {
    state: Arc<Mutex<DeadlineState>>,
    changed: Arc<tokio::sync::Notify>,
}

struct DeadlineState {
    end: tokio::time::Instant,
    waiting: Option<(tokio::time::Instant, usize)>,
}

impl From<tokio::time::Instant> for Deadline {
    fn from(end: tokio::time::Instant) -> Self {
        Self {
            state: Arc::new(Mutex::new(DeadlineState { end, waiting: None })),
            changed: Arc::new(tokio::sync::Notify::new()),
        }
    }
}

impl Deadline {
    pub(crate) fn expired(&self) -> bool {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state
            .waiting
            .map_or_else(tokio::time::Instant::now, |(start, _)| start)
            >= state.end
    }

    async fn wait(&self) {
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let end = {
                let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
                state.waiting.is_none().then_some(state.end)
            };
            if let Some(end) = end {
                tokio::select! {
                    _ = &mut changed => {},
                    _ = tokio::time::sleep_until(end) => {
                        if self.expired() { return; }
                    }
                }
            } else {
                changed.await;
            }
        }
    }
}

tokio::task_local! { static SCRIPT_DEADLINES: Vec<Deadline>; }

pub(crate) fn script_deadlines() -> Vec<Deadline> {
    SCRIPT_DEADLINES.try_with(Clone::clone).unwrap_or_default()
}

pub(crate) async fn with_script_deadlines<T>(
    clocks: Vec<Deadline>,
    future: impl Future<Output = T>,
) -> T {
    SCRIPT_DEADLINES.scope(clocks, future).await
}

pub(crate) struct BotAskPause(Deadline);

pub(crate) fn pause_for_bot_ask() -> Vec<BotAskPause> {
    script_deadlines()
        .into_iter()
        .map(|deadline| {
            let mut state = deadline
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let (_, count) = state
                .waiting
                .get_or_insert_with(|| (tokio::time::Instant::now(), 0));
            *count += 1;
            deadline.changed.notify_waiters();
            drop(state);
            BotAskPause(deadline)
        })
        .collect()
}

impl Drop for BotAskPause {
    fn drop(&mut self) {
        let mut state = self
            .0
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some((start, count)) = &mut state.waiting {
            *count -= 1;
            if *count == 0 {
                let waited = start.elapsed();
                state.end = state.end.checked_add(waited).unwrap_or(state.end);
                state.waiting = None;
            }
        }
        self.0.changed.notify_waiters();
    }
}

struct Stop(Arc<AtomicBool>);
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub(crate) async fn run<F, Fut>(
    code: &str,
    tools: &[String],
    deadline: impl Into<Deadline>,
    mut call: F,
    cancelled: impl Future<Output = Result<()>>,
) -> Result<Output>
where
    F: FnMut(String, Value) -> Fut,
    Fut: Future<Output = Result<String>>,
{
    drive(
        code,
        tools,
        Vec::new(),
        deadline,
        move |name, args| {
            let future = call(name, args);
            async move { future.await.map(Value::String) }
        },
        cancelled,
        false,
        CPU,
    )
    .await
}

pub(crate) async fn run_values<F, Fut>(
    code: &str,
    tools: &[String],
    inputs: Vec<(String, Value)>,
    deadline: tokio::time::Instant,
    call: F,
    cancelled: impl Future<Output = Result<()>>,
    host_only: bool,
) -> Result<Output>
where
    F: FnMut(String, Value) -> Fut,
    Fut: Future<Output = Result<Value>>,
{
    drive(
        code, tools, inputs, deadline, call, cancelled, host_only, CPU,
    )
    .await
}

async fn drive<F, Fut>(
    code: &str,
    tools: &[String],
    inputs: Vec<(String, Value)>,
    deadline: impl Into<Deadline>,
    mut call: F,
    cancelled: impl Future<Output = Result<()>>,
    host_only: bool,
    cpu: Duration,
) -> Result<Output>
where
    F: FnMut(String, Value) -> Fut,
    Fut: Future<Output = Result<Value>>,
{
    ensure!(
        !code.is_empty() && code.len() <= MAX_CODE,
        "JavaScript code must contain 1–131072 bytes."
    );
    let stopped = Arc::new(AtomicBool::new(false));
    let _stop = Stop(stopped.clone());
    let (host, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let (done, mut output) = tokio::sync::oneshot::channel();
    let turn = Turn {
        code: code.into(),
        tools: tools.into(),
        inputs,
        host_only,
        host,
        done,
        stopped,
        cpu,
    };
    std::thread::spawn(move || {
        let result = (|| {
            let rt = Runtime::new()?;
            rt.set_memory_limit(MEMORY);
            rt.set_max_stack_size(1024 * 1024);
            let context = Context::full(&rt)?;
            evaluate(&rt, &context, &turn)
        })();
        let _ = turn.done.send(result);
    });
    let deadline = deadline.into();
    let mut clocks = script_deadlines();
    clocks.push(deadline.clone());
    let mut active = FuturesUnordered::new();
    tokio::pin!(cancelled);
    loop {
        tokio::select! {
            biased;
            stopped = &mut cancelled => { stopped?; anyhow::bail!("JavaScript cancelled; completed work was retained."); }
            _ = deadline.wait() => anyhow::bail!("JavaScript deadline expired."),
            Some(host) = requests.recv() => {
                let future = call(host.name, host.args);
                let clocks = clocks.clone();
                active.push(async move {
                    let result = with_script_deadlines(clocks, future).await;
                    (host.reply, host.id, result)
                });
            }
            Some((reply, id, result)) = active.next(), if !active.is_empty() => {
                if result.as_ref().is_err_and(|e| e.is::<Unsettled>()) { return Err(Unsettled.into()); }
                let _ = reply.send((id, result.map_err(|e| format!("{e:#}"))));
            }
            result = &mut output, if active.is_empty() => return result.map_err(|_| anyhow::anyhow!("JavaScript context stopped."))?,
        }
    }
}

pub fn text(output: Output) -> String {
    let value = match output.result {
        Value::String(s) => s,
        Value::Null => String::new(),
        value => value.to_string(),
    };
    let text = format!("{}{value}", output.stdout);
    if text.chars().count() > MAX_OUTPUT {
        format!(
            "{}\n(output cut at 30000 characters)",
            text.chars().take(MAX_OUTPUT).collect::<String>()
        )
    } else {
        text
    }
}

#[cfg(test)]
mod tests;
