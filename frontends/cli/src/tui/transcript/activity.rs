//! One activity fold per turn. Individual tool/thought views still apply inside it.
use super::*;
use kanto_contracts::tools::ToolPresentationKind;

pub(super) struct ActivityFold {
    start: usize,
    end: usize,
    steps: usize,
    live: bool,
    duration_ms: u64,
}

impl ActivityFold {
    fn open(&self, t: &Transcript) -> bool {
        t.open_activity
            .get(&t.blocks[self.start].id)
            .copied()
            .unwrap_or(t.tool_calls == ToolCallView::Full)
    }

    pub(super) fn start(&self) -> usize {
        self.start
    }
    pub(super) fn end(&self) -> usize {
        self.end
    }

    pub(super) fn covers(&self, index: usize) -> bool {
        (self.start..self.end).contains(&index)
    }

    pub(super) fn visible(&self, t: &Transcript, block: &Block) -> bool {
        if self.open(t) {
            return true;
        }
        match block.kind {
            Kind::Reasoning => self.live && block.streaming && t.reasoning_shown(block),
            Kind::Tool => {
                matches!(
                    block.fold,
                    Fold::Head { pinned: true, .. } | Fold::Member { pinned: true, .. }
                ) || block
                    .tool
                    .as_ref()
                    .is_some_and(|tool| pinned_tool(tool, self.live))
            }
            _ => true,
        }
    }

    pub(super) fn live(&self) -> bool {
        self.live
    }

    fn current_step(&self, t: &Transcript) -> String {
        t.blocks[self.start..self.end]
            .iter()
            .rev()
            .find_map(|block| {
                if block.kind == Kind::Reasoning && block.streaming {
                    return Some("Thinking".into());
                }
                let tool = block
                    .tool
                    .as_ref()
                    .filter(|tool| tool.state == ToolState::Running)?;
                let p = tool.presentation();
                if p.kind == ToolPresentationKind::Command
                    || p.bot_asks.iter().any(|ask| ask.answer.is_none())
                {
                    return None;
                }
                if p.kind == ToolPresentationKind::Delegate {
                    let name = block
                        .child_label
                        .as_ref()
                        .map(|(name, _)| name.as_str())
                        .or(p.target.as_deref())
                        .unwrap_or("agent");
                    return Some(format!(
                        "Waiting for {}",
                        name.split(" — ").next().unwrap_or(name)
                    ));
                }
                if tool.name == "exec" {
                    return None;
                }
                Some(match &p.target {
                    Some(target) if !target.is_empty() => format!("{} {target}", p.title),
                    _ => p.title.clone(),
                })
            })
            .unwrap_or_else(|| "Working".into())
    }

    fn target(&self, t: &Transcript) -> BlockId {
        // Separate from the first step's ID: Enter on the header toggles the
        // turn, while Enter on that first step still opens the tool or thought.
        BlockId(u64::MAX - t.blocks[self.start].id.0)
    }

    pub(super) fn row(&self, t: &Transcript, spinner: &str) -> SourceLine {
        let steps = if self.steps == 1 {
            "1 step".into()
        } else {
            format!("{} steps", self.steps)
        };
        let marker = if self.open(t) { "▾" } else { "▸" };
        let label = if self.live {
            if let Some(retry) = &t.retry_activity {
                format!("↻ {retry}")
            } else {
                format!("{spinner} {}", self.current_step(t))
            }
        } else if self.duration_ms > 0 {
            format!("Worked for {} · {steps}", duration(self.duration_ms))
        } else {
            format!("Worked · {steps}")
        };
        let id = self.target(t);
        let color = if t.focused_activity == Some(id) {
            theme::ACCENT
        } else {
            MUTED
        };
        SourceLine {
            anchor: SourceAnchor {
                block: id.0,
                line: usize::MAX,
                byte: 0,
            },
            line: Line::styled(
                format!("{marker} {}", display_text(&label)),
                style(color, t.no_color),
            ),
            layout: SourceLayout::Plain,
        }
    }
}

pub(super) fn pinned_tool(tool: &ToolDisplay, live: bool) -> bool {
    let p = tool.presentation();
    p.kind == ToolPresentationKind::Delegate
        || !tool.presentation_known()
        || kanto_frontend_shared::tool_fold::visible(p)
        || tool::failed(tool)
        || tool.state == ToolState::Unknown
        || (!live && tool.state == ToolState::Running)
}

fn duration(ms: u64) -> String {
    let seconds = (ms.saturating_add(500) / 1_000).max(1);
    match seconds {
        1..=59 => format!("{seconds}s"),
        60..=3599 if seconds % 60 == 0 => format!("{}m", seconds / 60),
        60..=3599 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ => format!("{}h {}m", seconds / 3600, seconds / 60 % 60),
    }
}

impl Transcript {
    pub(super) fn activity_folds(&self, running: bool) -> impl Iterator<Item = ActivityFold> + '_ {
        let mut start = 0;
        std::iter::from_fn(move || {
            while start < self.blocks.len() {
                let mut run = None;
                let mut next = start;
                let mut first = None;
                let mut last = start;
                let mut steps = 0;
                let mut tools = 0;
                let mut duration_ms = 0u64;
                for (i, block) in self.blocks.iter().enumerate().skip(start) {
                    next = i + 1;
                    if matches!(block.kind, Kind::User | Kind::Error) {
                        break;
                    }
                    if let Some(id) = block.run_id.as_deref() {
                        if run.is_some_and(|old| old != id) {
                            next = i;
                            break;
                        }
                        run = Some(id);
                    }
                    if !matches!(block.kind, Kind::Reasoning | Kind::Tool) {
                        continue;
                    }
                    first.get_or_insert(i);
                    last = i;
                    if let Some(tool) = &block.tool {
                        if tool.name != "exec" {
                            tools += 1;
                            steps += 1;
                            duration_ms =
                                duration_ms.saturating_add(tool.duration_ms().unwrap_or(0));
                        }
                    } else if !block.source().trim().is_empty() {
                        steps += 1;
                        duration_ms = duration_ms.saturating_add(
                            block
                                .thought_duration
                                .map_or(0, |d| d.as_millis().try_into().unwrap_or(u64::MAX)),
                        );
                    }
                }
                start = next;
                let live = running
                    && next == self.blocks.len()
                    && !matches!(self.blocks[next - 1].kind, Kind::User | Kind::Error)
                    && run.is_some_and(|id| {
                        self.run.as_ref().is_some_and(|ticket| ticket.run_id == id)
                    });
                if let Some(start) = first.filter(|_| tools > 0 || live) {
                    return Some(ActivityFold {
                        start,
                        end: last + 1,
                        steps,
                        live,
                        duration_ms,
                    });
                }
            }
            None
        })
    }

    pub(in crate::tui) fn toggle_activity(&mut self, id: BlockId, running: bool) -> bool {
        let Some(fold) = self
            .activity_folds(running)
            .find(|fold| fold.target(self) == id)
        else {
            return false;
        };
        let open = !fold.open(self);
        self.open_activity.insert(self.blocks[fold.start].id, open);
        self.focused_activity = Some(id);
        true
    }

    pub(in crate::tui) fn focus_activity(&mut self, id: Option<BlockId>) {
        self.focused_activity = id;
    }

    pub(in crate::tui) fn reading_targets(&self, running: bool) -> Vec<BlockId> {
        let mut folds = self.activity_folds(running).peekable();
        let mut targets = Vec::new();
        for (index, block) in self.blocks.iter().enumerate() {
            while folds.peek().is_some_and(|fold| fold.end <= index) {
                folds.next();
            }
            if let Some(fold) = folds.peek().filter(|fold| fold.covers(index)) {
                if fold.start == index {
                    targets.push(fold.target(self));
                }
                if !fold.visible(self, block) {
                    continue;
                }
            }
            if (block.kind == Kind::Tool && block.len > 0)
                || self.reasoning_target(block.id).is_some()
            {
                targets.push(block.id);
            }
        }
        targets
    }
}
