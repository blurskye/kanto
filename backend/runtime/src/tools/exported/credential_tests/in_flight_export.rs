//! A provider adapter whose exported tool stays in flight until the test
//! releases it, and can return a rotated credential when it finishes. Everything
//! else is the real Custom Provider adapter; no network request is made.
use crate::providers::adapter::{
    ExportedToolContext, ExportedToolResult, HeaderPair, PreparedRequest, ProviderAdapter,
    ProviderFuture,
};
use crate::providers::adapters::custom::ADAPTER as CUSTOM;
use crate::providers::protocols::ProviderStreamParser;
use kanto_contracts::providers::metadata::{Model, Provider};
use kanto_contracts::providers::wire::{ChatRequest, ChatResponse, ToolDefinition};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use tokio::sync::Semaphore;

pub(super) struct InFlightExport {
    /// One permit for every call that reached the provider.
    pub(super) entered: Semaphore,
    /// One permit lets one in-flight call finish.
    pub(super) release: Semaphore,
    /// When set, the n-th finished call returns the rotated credential `{prefix}{n}`.
    rotate_with: Option<&'static str>,
    finished: AtomicUsize,
    /// The stored credential each call received, in call order.
    pub(super) seen: Mutex<Vec<String>>,
}

impl InFlightExport {
    pub(super) const fn new() -> Self {
        Self::build(None)
    }

    pub(super) const fn rotating(prefix: &'static str) -> Self {
        Self::build(Some(prefix))
    }

    const fn build(rotate_with: Option<&'static str>) -> Self {
        Self {
            entered: Semaphore::const_new(0),
            release: Semaphore::const_new(0),
            rotate_with,
            finished: AtomicUsize::new(0),
            seen: Mutex::new(Vec::new()),
        }
    }
}

impl ProviderAdapter for InFlightExport {
    fn spec(&self) -> &'static Provider {
        CUSTOM.spec()
    }

    fn prepare_request(
        &self,
        model: &Model,
        request: &ChatRequest,
        stream: bool,
    ) -> anyhow::Result<PreparedRequest> {
        CUSTOM.prepare_request(model, request, stream)
    }

    fn auth_headers(&self, model: &Model, credential: &str) -> anyhow::Result<Vec<HeaderPair>> {
        CUSTOM.auth_headers(model, credential)
    }

    fn parse_response(
        &self,
        model: &Model,
        raw: &Value,
        tools: &[ToolDefinition],
    ) -> anyhow::Result<ChatResponse> {
        CUSTOM.parse_response(model, raw, tools)
    }

    fn stream_parser(
        &self,
        model: &Model,
        tools: Vec<ToolDefinition>,
    ) -> Box<dyn ProviderStreamParser> {
        CUSTOM.stream_parser(model, tools)
    }

    fn execute_exported_tool<'a>(
        &'a self,
        _client: &'a crate::providers::data::AdapterClient,
        _tool_name: &'a str,
        _arguments: &'a Value,
        _context: ExportedToolContext,
        stored_credential: &'a str,
    ) -> ProviderFuture<'a, ExportedToolResult> {
        Box::pin(async move {
            self.seen.lock().unwrap().push(stored_credential.to_owned());
            self.entered.add_permits(1);
            self.release.acquire().await?.forget();
            let call = self.finished.fetch_add(1, Ordering::SeqCst) + 1;
            Ok(ExportedToolResult {
                ok: true,
                output: "done".into(),
                updated_credential: self.rotate_with.map(|prefix| format!("{prefix}{call}")),
                sources: None,
            })
        })
    }
}
