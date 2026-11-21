//! Composer view of the same authorized chats used by Ctrl+X.
use crate::tui::{prompt::AgentPick, theme, TabId, TuiApp};
use kanto_contracts::runs::workers::WorkerTree;
use kanto_frontend_shared::presentation::{
    agent_face::{hue_index, initial, HUES},
    subagent_bar::{bar_agents, bar_label, BarAgent},
};
use ratatui::{
    layout::Rect,
    style::Color,
    text::{Line, Span},
    widgets::Paragraph,
    Frame,
};

pub(in crate::tui) struct Bar {
    agents: Vec<BarAgent>,
    label: String,
    pub open: bool,
}

impl Bar {
    pub fn height(&self) -> u16 {
        1 + if self.open {
            1 + self.agents.len().min(9) as u16
        } else {
            0
        }
    }
}

impl TuiApp {
    pub(in crate::tui) fn composer_agents(&self) -> Option<(TabId, AgentPick, Bar)> {
        let chat = self.selected();
        let current = chat.chat_id();
        self.sessions.states().find_map(|owner| {
            let pane = owner.workbench.subagents.as_ref()?;
            if !pane.is_current(chat.session()) {
                return None;
            }
            let (main, children) = pane.chat_targets()?;
            if children.is_empty() || (current != main && !children.contains(&current)) {
                return None;
            }
            let root = pane.root_run_id.clone()?;
            let workers = pane
                .nodes
                .values()
                .filter_map(|node| node.worker.as_ref())
                .filter(|worker| worker.root_run_id == root)
                .cloned()
                .collect::<Vec<_>>();
            let live = bar_agents(&WorkerTree {
                workers: workers.clone(),
                ..Default::default()
            });
            let agent_for = |id: i64| {
                if let Some(agent) = live.iter().find(|agent| agent.chat_id == id) {
                    return Some(agent.clone());
                }
                let worker = workers.iter().find(|worker| worker.chat_id == id)?;
                Some(BarAgent {
                    run_id: worker.run_id.clone(),
                    chat_id: id,
                    name: worker.name.clone(),
                    task: theme::task_line(&worker.assignment).into(),
                    live: worker.status.is_active(),
                })
            };
            let viewing = (current != main).then(|| agent_for(current)).flatten();
            if live.is_empty() && viewing.is_none() {
                return None;
            }
            let target_agents: Vec<_> = children
                .iter()
                .filter_map(|&id| {
                    agent_for(id).filter(|agent| {
                        live.iter().any(|x| x.chat_id == id) || viewing.is_some() || agent.live
                    })
                })
                .collect();
            let open = pane.composer_prefix.as_ref().is_some_and(|pick| {
                pick.tab == chat.id()
                    && pick.selection == chat.selection_generation()
                    && pick.root == root
            });
            let pick = AgentPick {
                tab: chat.id(),
                selection: chat.selection_generation(),
                root,
                main,
                children: target_agents.iter().map(|agent| agent.chat_id).collect(),
            };
            let bar = Bar {
                label: bar_label(&live, viewing.as_ref()),
                agents: target_agents,
                open,
            };
            Some((owner.id(), pick, bar))
        })
    }
}

fn face(agent: &BarAgent, no_color: bool) -> Span<'static> {
    let letter = initial(&agent.name).to_string();
    let bg = if agent.live {
        HUES[hue_index(&agent.name)]
            .parse::<Color>()
            .unwrap_or(theme::PANEL)
    } else {
        theme::PANEL
    };
    Span::styled(
        letter,
        theme::style(
            no_color,
            if agent.live { theme::BG } else { theme::MUTED },
            bg,
        ),
    )
}

pub(in crate::tui) fn draw(frame: &mut Frame<'_>, area: Rect, bar: &Bar, no_color: bool) {
    use super::shell::fit_text;
    use crate::tui::widgets::trailing_line;
    if area.is_empty() {
        return;
    }
    let quiet = theme::color(no_color, theme::MUTED);
    let muted = ratatui::style::Style::default().fg(quiet);
    let base = theme::style(no_color, theme::TEXT, theme::BG);
    let width = usize::from(area.width);
    let paint = |frame: &mut Frame<'_>, y, left, right| {
        frame.render_widget(
            Paragraph::new(trailing_line(left, &right, width, 2, " ")).style(base),
            Rect::new(area.x, y, area.width, 1),
        );
    };
    if bar.open && area.height > 1 {
        paint(
            frame,
            area.y,
            Line::styled("Main chat", base),
            Line::default(),
        );
        const DONE: &str = "Done";
        let status_width = if bar.agents.iter().any(|agent| !agent.live) {
            DONE.len()
        } else {
            0
        };
        for (index, agent) in bar
            .agents
            .iter()
            .take(usize::from(area.height) - 2)
            .enumerate()
        {
            let y = area.y + index as u16 + 1;
            let name = format!(
                "{} {}  ",
                index + 1,
                crate::render::display_text(&agent.name)
            );
            let reserve = if status_width > 0 && width >= status_width + 4 {
                status_width + 3
            } else {
                0
            };
            let body_width = width - reserve;
            let left = Line::from(vec![
                Span::styled(name, base),
                Span::styled(crate::render::display_text(&agent.task), muted),
            ]);
            frame.render_widget(
                Paragraph::new(trailing_line(left, &Line::default(), body_width, 0, " "))
                    .style(base),
                Rect::new(area.x, y, body_width as u16, 1),
            );
            if !agent.live && reserve > 0 {
                frame.render_widget(
                    Span::styled(DONE, muted),
                    Rect::new(
                        area.right() - status_width as u16,
                        y,
                        status_width as u16,
                        1,
                    ),
                );
            }
        }
    }
    let mut left = Vec::new();
    if width >= 17 {
        for agent in bar.agents.iter().take(3) {
            left.push(face(agent, no_color));
            left.push(Span::raw(" "));
        }
    }
    left.push(Span::styled(
        fit_text(&crate::render::display_text(&bar.label), width),
        muted,
    ));
    paint(
        frame,
        area.bottom() - 1,
        Line::from(left),
        Line::styled(
            if bar.open {
                "↓ next ↑ main"
            } else {
                "Ctrl+X ↓"
            },
            muted,
        ),
    );
}
