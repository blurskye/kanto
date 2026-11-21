//! View-scoped captured evidence readers and pure UTF-8 span painting.
use crate::{
    features::{draft::Edit, run_view},
    models::AppState,
};
use dioxus::prelude::*;
use kanto_client::captured_syntax::CapturedSyntaxConnection;
use kanto_contracts::{
    conversations::captured_syntax::*,
    identity::SessionBinding,
    projects::language::{ByteRange, SyntaxSpan, SyntaxSupport},
};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EvidenceContext {
    pub message_id: i64,
    pub history_epoch: u64,
}
#[derive(Clone, Debug, PartialEq)]
struct Identity {
    binding: SessionBinding,
    account: Edit,
    runtime: Edit,
    project: Option<String>,
    chat_epoch: u64,
    history_epoch: u64,
    evidence: CapturedEvidence,
}
impl Identity {
    fn capture(
        app: &AppState,
        context: &EvidenceContext,
        evidence: CapturedEvidence,
    ) -> Option<Self> {
        if !evidence.valid()
            || evidence.message_id != context.message_id
            || evidence.chat_id != app.chat.selected_chat as i64
            || app.chat.history.chat != evidence.chat_id
            || app.chat.history.epoch != context.history_epoch
            || !app
                .chat
                .history
                .entries
                .contains_key(&(context.message_id as usize))
            || app.chat.loading_chat
        {
            return None;
        }
        Some(Self {
            binding: app.auth.binding.clone()?,
            account: app.auth.selection_epoch.clone(),
            runtime: app.runtime.selection_epoch.clone(),
            project: app.projects.selected_id.clone(),
            chat_epoch: app.chat.attachment_epoch,
            history_epoch: context.history_epoch,
            evidence,
        })
    }
}
#[derive(Clone)]
struct Ticket {
    identity: Identity,
    text: String,
    generation: u64,
    request: CapturedSyntaxRequest,
}
#[derive(Default)]
struct Reader {
    identity: Option<Identity>,
    text: String,
    active: bool,
    generation: u64,
    attempted: bool,
    paint: Option<Rc<SyntaxPaint>>,
    error: bool,
}
impl Reader {
    fn select(&mut self, identity: Option<Identity>, text: String, active: bool) {
        if self.identity != identity || self.text != text || self.active != active {
            self.generation = self.generation.wrapping_add(1);
            self.identity = identity;
            self.text = text;
            self.active = active;
            self.attempted = false;
            self.paint = None;
            self.error = false;
        }
    }
    fn plan(&mut self) -> Option<Ticket> {
        if !self.active || self.attempted {
            return None;
        }
        let identity = self.identity.clone()?;
        if self.text.len() != identity.evidence.source_bytes as usize
            || self.text.len() > MAX_SOURCE_BYTES as usize
            || kanto_client::captured_syntax::source_digest(&self.text)
                != identity.evidence.source_digest
        {
            self.attempted = true;
            self.error = true;
            return None;
        }
        let mut end = self.text.len().min(MAX_QUERY_BYTES as usize);
        while !self.text.is_char_boundary(end) {
            end -= 1;
        }
        let request = CapturedSyntaxRequest {
            runtime_id: identity.binding.runtime_id.clone(),
            client_epoch: format!(
                "{}-{}-{}",
                identity.chat_epoch, identity.history_epoch, self.generation
            ),
            evidence: identity.evidence.clone(),
            range: ByteRange {
                start: 0,
                end: end as u32,
            },
        };
        self.attempted = true;
        Some(Ticket {
            identity,
            text: self.text.clone(),
            generation: self.generation,
            request,
        })
    }
    fn owns(&self, ticket: &Ticket) -> bool {
        self.active
            && self.generation == ticket.generation
            && self.identity.as_ref() == Some(&ticket.identity)
            && self.text == ticket.text
    }
    fn accept(&mut self, ticket: &Ticket, view: CapturedSyntaxView) -> bool {
        if !self.owns(ticket)
            || !view.valid_for(&ticket.request)
            || ticket
                .text
                .get(ticket.request.range.start as usize..ticket.request.range.end as usize)
                != Some(view.queried_text.as_str())
        {
            return false;
        }
        self.paint = Some(Rc::new(SyntaxPaint::new(view, &ticket.text)));
        true
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SyntaxPaint {
    pub view: CapturedSyntaxView,
    lines: Vec<usize>,
}
impl SyntaxPaint {
    fn new(view: CapturedSyntaxView, text: &str) -> Self {
        let mut lines = vec![0];
        lines.extend(
            text.bytes()
                .take(view.request.range.end as usize)
                .enumerate()
                .filter_map(|(i, b)| (b == b'\n').then_some(i + 1)),
        );
        Self { view, lines }
    }
    fn offset(&self, line: usize) -> Option<usize> {
        self.lines.get(line.checked_sub(1)?).copied()
    }
}

pub(crate) fn metadata(
    tool: &crate::features::conversations::state::ToolCallDisplay,
) -> Vec<CapturedEvidence> {
    let metadata = tool
        .presentation_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<CapturedMetadata>(s).ok())
        .unwrap_or_default();
    if metadata.captured_evidence.len() > MAX_EVIDENCE {
        return vec![];
    }
    metadata
        .captured_evidence
        .into_iter()
        .filter(CapturedEvidence::valid)
        .collect()
}
pub(crate) fn for_file(evidence: &[CapturedEvidence], file: EvidenceFile) -> Vec<CapturedEvidence> {
    evidence
        .iter()
        .filter(|e| e.file == file)
        .cloned()
        .collect()
}

/// Called once per side in the retained evidence component. Hidden/collapsed
/// readers never issue requests. Initial SSR/hydration output is plain text.
pub(crate) fn use_syntax(
    text: String,
    evidence: Option<CapturedEvidence>,
    context: Option<EvidenceContext>,
    visible: bool,
) -> (Option<Rc<SyntaxPaint>>, bool) {
    let app = try_consume_context::<Signal<AppState>>();
    let router = use_hook(|| try_consume_context::<dioxus::router::RouterContext>());
    let route_active = router.is_none_or(|r| {
        matches!(
            r.current::<crate::routes::AppRoute>(),
            crate::routes::AppRoute::Chat {}
        )
    });
    let identity = app.and_then(|a| {
        context.as_ref().and_then(|c| {
            evidence
                .clone()
                .and_then(|e| Identity::capture(&a.read(), c, e))
        })
    });
    let active = visible && route_active && identity.is_some();
    let source = app.map(run_view::capture);
    let mut reader = use_signal(Reader::default);
    use_effect(use_reactive(
        (&identity, &text, &active),
        move |(identity, text, active)| {
            let ticket = {
                let mut state = reader.write();
                state.select(identity, text, active);
                state.plan()
            };
            let (Some(ticket), Some(source)) = (ticket, source.clone()) else {
                return;
            };
            spawn(async move {
                let result = match source.connection.endpoint.clone() {
                    Ok(endpoint) => endpoint.captured_tool_syntax(ticket.request.clone()).await,
                    Err(error) => Err(error),
                };
                if !source.current()
                    || !source.app.try_peek().is_ok_and(|s| {
                        s.chat.history.epoch == ticket.identity.history_epoch
                            && s.chat.history.chat == ticket.identity.evidence.chat_id
                            && s.chat
                                .history
                                .entries
                                .contains_key(&(ticket.identity.evidence.message_id as usize))
                    })
                {
                    return;
                }
                // Recheck route/reader generation after await, including A→B→A.
                if router.is_some_and(|r| {
                    !matches!(
                        r.current::<crate::routes::AppRoute>(),
                        crate::routes::AppRoute::Chat {}
                    )
                }) {
                    return;
                }
                if let Ok(mut state) = reader.try_write() {
                    match result {
                        Ok(view) => {
                            if state.owns(&ticket) && !state.accept(&ticket, view) {
                                state.error = true;
                            }
                        }
                        Err(_) => {
                            if state.owns(&ticket) {
                                state.error = true;
                            }
                        }
                    }
                }
            });
        },
    ));
    let state = reader.read();
    if active && state.identity == identity && state.text == text && state.active {
        (state.paint.clone(), state.error)
    } else {
        (None, false)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Part {
    pub text: String,
    pub class: &'static str,
    pub changed: bool,
}
/// Intersect whole-source captures with a displayed line, then independently
/// intersect the existing word-change range. Narrowest overlapping capture wins,
/// matching editor presentation; no tokenization or source reconstruction.
pub(crate) fn parts(
    text: &str,
    offset: usize,
    spans: &[SyntaxSpan],
    changed: Option<std::ops::Range<usize>>,
) -> Vec<Part> {
    let end = offset + text.len();
    let mut spans: Vec<_> = spans
        .iter()
        .filter(|s| {
            s.range.start < s.range.end
                && (s.range.start as usize) < end
                && (s.range.end as usize) > offset
                && text.is_char_boundary(
                    (s.range.start as usize)
                        .saturating_sub(offset)
                        .min(text.len()),
                )
                && text.is_char_boundary(
                    (s.range.end as usize)
                        .saturating_sub(offset)
                        .min(text.len()),
                )
        })
        .collect();
    // A pathological single line must not multiply thousands of overlapping
    // captures into quadratic paint work. Exact text/change marks still render.
    if spans.len() > 256 {
        spans.clear();
    }
    let mut cuts = vec![0, text.len()];
    for s in &spans {
        cuts.push(
            (s.range.start as usize)
                .saturating_sub(offset)
                .min(text.len()),
        );
        cuts.push(
            (s.range.end as usize)
                .saturating_sub(offset)
                .min(text.len()),
        );
    }
    if let Some(c) = &changed {
        cuts.push(c.start.min(text.len()));
        cuts.push(c.end.min(text.len()));
    }
    cuts.retain(|i| text.is_char_boundary(*i));
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .map(|pair| {
            let (start, end) = (pair[0], pair[1]);
            let capture = spans
                .iter()
                .filter(|s| {
                    s.range.start as usize <= offset + start && s.range.end as usize >= offset + end
                })
                .min_by(|a, b| {
                    (a.range.end - a.range.start, &a.capture)
                        .cmp(&(b.range.end - b.range.start, &b.capture))
                });
            Part {
                text: text[start..end].into(),
                class: capture.map_or("", |s| theme_class(&s.capture)),
                changed: changed
                    .as_ref()
                    .is_some_and(|c| c.start <= start && c.end >= end),
            }
        })
        .collect()
}
fn theme_class(capture: &str) -> &'static str {
    match capture.split('.').next().unwrap_or("") {
        "comment" => "text-kanto-muted",
        "string" | "character" => "text-kanto-success",
        "number" | "constant" | "boolean" => "text-kanto-warning",
        "keyword" | "operator" => "text-kanto-accent",
        "type" | "constructor" | "function" => "text-kanto-accent",
        _ => "",
    }
}
#[component]
pub(crate) fn PaintedLine(
    text: String,
    line: usize,
    #[props(default)] syntax: Option<Rc<SyntaxPaint>>,
    #[props(default)] changed: Option<std::ops::Range<usize>>,
) -> Element {
    let offset = syntax.as_ref().and_then(|p| p.offset(line));
    let spans = syntax
        .as_ref()
        .filter(|p| {
            offset.is_some_and(|start| {
                let range = p.view.request.range;
                start >= range.start as usize
                    && start + text.len() <= range.end as usize
                    && p.view.queried_text.get(
                        start - range.start as usize..start - range.start as usize + text.len(),
                    ) == Some(text.as_str())
            })
        })
        .map(|p| p.view.highlights.as_slice())
        .unwrap_or(&[]);
    let parts = parts(&text, offset.unwrap_or(0), spans, changed);
    rsx! {
        for part in parts {
            if part.changed { mark { class: "rounded-sm bg-kanto-primary/12 px-0 text-inherit", span { class: part.class, "{part.text}" } } }
            else if part.class.is_empty() { "{part.text}" }
            else { span { class: part.class, "{part.text}" } }
        }
    }
}
#[component]
pub(crate) fn SyntaxNote(
    before: Option<Rc<SyntaxPaint>>,
    after: Option<Rc<SyntaxPaint>>,
    failed: bool,
) -> Element {
    // Highlighted source needs no note; only say when some text is plain.
    let view = after.as_ref().or(before.as_ref()).map(|p| &p.view);
    let label = match view {
        Some(view) if view.support == SyntaxSupport::TreeSitter => {
            if view.request.range.end < view.request.evidence.source_bytes {
                "The rest of the file is shown as plain text"
            } else if failed {
                "The other side is shown as plain text"
            } else {
                return rsx! {};
            }
        }
        Some(_) => "Plain text (language not supported)",
        None if failed => "Plain text (highlighting unavailable)",
        None => return rsx! {},
    };
    rsx! { p { class: "m-0 px-3 py-1 text-[11px] text-kanto-muted", "{label}" } }
}
#[cfg(test)]
mod tests;
