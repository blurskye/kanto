//! Highlight only exact canonical captured tool evidence through the typed
//! authorized client. No local file read, editor-document request or parser.
use super::*;
use crate::connection::Session;
use kanto_client::{
    captured_syntax::{source_digest, CapturedSyntaxConnection},
    connection::Reply,
};
use kanto_contracts::conversations::captured_syntax::*;
use kanto_contracts::projects::language::{ByteRange, SyntaxSupport};
use ratatui::text::Span;

pub(crate) struct SyntaxTicket {
    pub target: ToolTarget,
    pub request: CapturedSyntaxRequest,
    session: Session,
    source: ToolSource,
}

/// Spawn against ticket.session, not whichever transport is selected later.
pub(crate) async fn read_captured_syntax(ticket: &SyntaxTicket) -> Reply<CapturedSyntaxView> {
    let result = ticket
        .session
        .connection()
        .captured_tool_syntax(ticket.request.clone())
        .await;
    ticket.session.reply(result)
}

impl Transcript {
    pub(crate) fn syntax_ticket(
        &self,
        session: &Session,
        target: &ToolTarget,
        source: ToolSource,
        range: ByteRange,
        client_epoch: String,
    ) -> anyhow::Result<SyntaxTicket> {
        anyhow::ensure!(
            self.current_tool(target) && target.origin.reply(Ok(())).into_current(session).is_ok(),
            "This tool call changed. Reload the chat."
        );
        let block = self.block(target.block).unwrap();
        let tool = block.tool.as_ref().unwrap();
        // Write presentations may capture requested after text before effects.
        // A stored field/argument alone is not a captured applied file result.
        anyhow::ensure!(
            !matches!(source, ToolSource::Before | ToolSource::After)
                || !matches!(
                    tool.presentation().kind,
                    kanto_contracts::tools::ToolPresentationKind::Write
                        | kanto_contracts::tools::ToolPresentationKind::Edit
                )
                || tool.state == ToolState::Succeeded,
            "Requested change (not confirmed)"
        );
        let raw = block
            .snapshot
            .as_ref()
            .and_then(|e| e.message.tool_presentation_json.as_deref())
            .ok_or_else(|| anyhow::anyhow!("Plain text (highlighting unavailable)"))?;
        let metadata: CapturedMetadata = serde_json::from_str(raw)?;
        let (file, side) = evidence_selection(source)?;
        let text = self.tool_source(target, source)?;
        let evidence = metadata
            .captured_evidence
            .into_iter()
            .find(|e| {
                e.chat_id == target.chat_id
                    && Some(e.message_id) == target.message_id
                    && e.file == file
                    && e.side == side
            })
            .ok_or_else(|| anyhow::anyhow!("Plain text (highlighting unavailable)"))?;
        anyhow::ensure!(
            text.len() == evidence.source_bytes as usize
                && source_digest(text) == evidence.source_digest,
            "Plain text (highlighting unavailable)"
        );
        let request = CapturedSyntaxRequest {
            runtime_id: session.context().runtime_id.clone(),
            client_epoch,
            evidence,
            range,
        };
        anyhow::ensure!(
            request.valid() && text.get(range.start as usize..range.end as usize).is_some(),
            "Plain text (highlighting unavailable)"
        );
        Ok(SyntaxTicket {
            target: target.clone(),
            request,
            session: session.clone(),
            source,
        })
    }

    pub(crate) fn accept_captured_syntax(
        &mut self,
        current: &Session,
        ticket: &SyntaxTicket,
        reply: Reply<CapturedSyntaxView>,
    ) -> bool {
        if !self.current_tool(&ticket.target)
            || ticket.session.reply(Ok(())).into_current(current).is_err()
        {
            return false;
        }
        let Ok(view) = reply.into_current(current) else {
            return false;
        };
        if !view.valid_for(&ticket.request) {
            return false;
        }
        let Ok(source) = self.tool_source(&ticket.target, ticket.source) else {
            return false;
        };
        let r = ticket.request.range;
        if source.get(r.start as usize..r.end as usize) != Some(view.queried_text.as_str())
            || source_digest(source) != ticket.request.evidence.source_digest
        {
            return false;
        }
        let i = self.index[&ticket.target.block];
        let cached = &mut self.blocks[i].syntax;
        cached.retain(|old| {
            old.request.evidence != view.request.evidence
                || old.request.range.end <= r.start
                || old.request.range.start >= r.end
        });
        cached.push(view);
        // Inline code/diff cells consume the same captured spans as inspection.
        // Repaint without changing source revision, selection or reading anchor.
        self.refresh(i);
        true
    }

    /// Full exact-source inspection uses the SAME SourceLine shell adapter.
    /// No artboard or independent wrapping. Copy is a separate exact-source action.
    pub(crate) fn tool_source_lines(
        &self,
        target: &ToolTarget,
        source: ToolSource,
    ) -> anyhow::Result<Vec<SourceLine>> {
        let raw = self.tool_source(target, source)?;
        let b = self.block(target.block).unwrap();
        let evidence = evidence_selection(source).ok();
        let mut highlights = b
            .syntax
            .iter()
            .filter(|view| {
                view.support == SyntaxSupport::TreeSitter
                    && evidence.is_some_and(|(file, side)| {
                        view.request.evidence.file == file && view.request.evidence.side == side
                    })
            })
            .flat_map(|view| view.highlights.iter())
            .collect::<Vec<_>>();
        highlights.sort_by_key(|s| s.range.start);
        let mut start = 0usize;
        let mut first_highlight = 0;
        let mut lines = Vec::new();
        for (line, text) in raw.split('\n').enumerate() {
            let end = start + text.len();
            while first_highlight < highlights.len()
                && highlights[first_highlight].range.end as usize <= start
            {
                first_highlight += 1;
            }
            // Highlights are sorted by start; only those touching this line matter.
            let touching: Vec<_> = highlights[first_highlight..]
                .iter()
                .take_while(|s| (s.range.start as usize) < end)
                .collect();
            let mut cuts = vec![start, end];
            for highlight in &touching {
                let from = (highlight.range.start as usize).max(start);
                let to = (highlight.range.end as usize).min(end);
                if from < to && raw.is_char_boundary(from) && raw.is_char_boundary(to) {
                    cuts.extend([from, to]);
                }
            }
            cuts.sort_unstable();
            cuts.dedup();
            let mut spans = Vec::new();
            for pair in cuts.windows(2) {
                let (from, to) = (pair[0], pair[1]);
                // Match the graphical painter: narrower captures win, then name.
                let capture = touching
                    .iter()
                    .filter(|s| s.range.start as usize <= from && s.range.end as usize >= to)
                    .min_by(|a, b| {
                        (a.range.end - a.range.start, &a.capture)
                            .cmp(&(b.range.end - b.range.start, &b.capture))
                    });
                spans.push(Span::styled(
                    display_text(&raw[from..to]),
                    style(
                        capture.map_or(TEXT, |s| capture_color(&s.capture)),
                        self.no_color,
                    ),
                ));
            }
            if spans.is_empty() {
                spans.push(Span::styled("", style(TEXT, self.no_color)));
            }
            lines.push(SourceLine {
                anchor: SourceAnchor {
                    block: b.id.0,
                    line,
                    byte: 0,
                },
                line: Line::from(spans),
                layout: SourceLayout::Plain,
            });
            start = end + 1;
        }
        Ok(lines)
    }
}
fn evidence_selection(source: ToolSource) -> anyhow::Result<(EvidenceFile, EvidenceSide)> {
    Ok(match source {
        ToolSource::Before => (EvidenceFile::Presentation, EvidenceSide::Before),
        ToolSource::After => (EvidenceFile::Presentation, EvidenceSide::After),
        ToolSource::FileBefore(index) => (
            EvidenceFile::FileEdit {
                index: u16::try_from(index)?,
            },
            EvidenceSide::Before,
        ),
        ToolSource::FileAfter(index) => (
            EvidenceFile::FileEdit {
                index: u16::try_from(index)?,
            },
            EvidenceSide::After,
        ),
        _ => anyhow::bail!("Plain text"),
    })
}
fn capture_color(capture: &str) -> ratatui::style::Color {
    match capture.split('.').next().unwrap_or("") {
        "keyword" | "operator" => theme::SYNTAX_KEYWORD,
        "string" | "character" => theme::SYNTAX_STRING,
        "function" => theme::SYNTAX_FUNCTION,
        "type" | "constructor" => theme::SYNTAX_TYPE,
        "constant" | "number" | "boolean" => theme::SYNTAX_NUMBER,
        "comment" => theme::SYNTAX_COMMENT,
        _ => TEXT,
    }
}
