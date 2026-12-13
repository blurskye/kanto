//! Compact work summaries shared by transcript renderers.

use super::run_projection::ToolCall;
use crate::presentation::tool_views;
use kanto_contracts::tools::ToolPresentationKind;
use std::collections::HashSet;

/// Count the work itself, never the number of reasoning fragments or script wrappers.
#[derive(Default)]
pub struct WorkCounts {
    reads: usize,
    searches: usize,
    edits: usize,
    tools: usize,
    failed: usize,
}

impl WorkCounts {
    pub fn add(&mut self, kind: ToolPresentationKind, failed: bool) {
        match kind {
            ToolPresentationKind::Read => self.reads += 1,
            ToolPresentationKind::Search => self.searches += 1,
            ToolPresentationKind::Edit | ToolPresentationKind::Write => self.edits += 1,
            _ => self.tools += 1,
        }
        self.failed += usize::from(failed);
    }

    pub fn label(&self, thinking: bool) -> String {
        let mut parts = Vec::new();
        for (count, singular, plural) in [
            (self.reads, "read", "reads"),
            (self.searches, "search", "searches"),
            (self.edits, "edit", "edits"),
            (self.tools, "tool", "tools"),
        ] {
            if count != 0 {
                let noun = if count == 1 { singular } else { plural };
                parts.push(format!("{count} {noun}"));
            }
        }
        if parts.is_empty() {
            return if thinking { "Thinking…" } else { "Thought" }.into();
        }
        let mut label = parts.join(", ");
        if self.failed > 0 {
            label.push_str(&format!(" · {} failed", self.failed));
        }
        label
    }
}

/// Each script contributes its nested calls. Some children also have a
/// standalone card, so use their canonical call IDs to avoid counting twice.
pub fn work_label<'a>(calls: impl IntoIterator<Item = &'a ToolCall>, thinking: bool) -> String {
    let mut counts = WorkCounts::default();
    let mut seen = HashSet::new();
    for call in calls {
        if !call.id.is_empty() && !seen.insert(call.id.as_str()) {
            continue;
        }
        let kind = tool_views::presentation(call).map_or(ToolPresentationKind::Other, |p| p.kind);
        counts.add(kind, tool_views::failed(call.status));
    }
    counts.label(thinking)
}

pub fn duration(milliseconds: u64) -> String {
    let whole = (milliseconds.saturating_add(500) / 1000).max(1);
    let (minutes, seconds) = (whole / 60, whole % 60);
    match (minutes, seconds) {
        (0, _) => format!("{seconds}s"),
        (1..=59, 0) => format!("{minutes}m"),
        (1..=59, _) => format!("{minutes}m {seconds}s"),
        _ => format!("{}h {}m", minutes / 60, minutes % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_counts_are_ordered_and_never_count_reasoning_as_a_call() {
        let mut counts = WorkCounts::default();
        assert_eq!(counts.label(true), "Thinking…");
        assert_eq!(counts.label(false), "Thought");
        counts.add(ToolPresentationKind::Command, false);
        counts.add(ToolPresentationKind::Read, false);
        counts.add(ToolPresentationKind::Read, false);
        assert_eq!(counts.label(false), "2 reads, 1 tool");
        counts.add(ToolPresentationKind::Write, false);
        counts.add(ToolPresentationKind::Edit, true);
        counts.add(ToolPresentationKind::Search, false);
        counts.add(ToolPresentationKind::Search, false);
        assert_eq!(
            counts.label(false),
            "2 reads, 2 searches, 2 edits, 1 tool · 1 failed"
        );
    }
}
