//! Switch between the main conversation and its workers without opening a new tab.

use super::ChatView;
use crate::{
    avatar::agent,
    icons, net,
    session::Session,
    single_line::SingleLine,
    theme::{px, Theme},
};
use gpui::{
    div, prelude::*, relative, AnyElement, Bounds, ClickEvent, Context, FocusHandle, KeyDownEvent,
    MouseButton, Pixels, Task, Window,
};
use kanto_client::connection::RuntimeConnection;
use kanto_contracts::runs::workers::{Worker, WorkerTree};
use kanto_frontend_shared::presentation::subagent_bar::{
    bar_agents, bar_label, next_agent, AgentMove, BarAgent,
};
use std::{cell::Cell, rc::Rc};

pub(super) struct SubagentBar {
    pub(super) owner: Option<i64>,
    pub(super) workers: WorkerTree,
    agents: Vec<BarAgent>,
    viewing: Option<BarAgent>,
    read: Option<Task<()>>,
    pending: bool,
    open: bool,
    armed: bool,
    toggle: FocusHandle,
    toggle_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl SubagentBar {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            owner: None,
            workers: WorkerTree::default(),
            agents: Vec::new(),
            viewing: None,
            read: None,
            pending: false,
            open: false,
            armed: false,
            toggle: cx.focus_handle(),
            toggle_bounds: Rc::default(),
        }
    }

    fn set_owner(&mut self, owner: i64, session: &Session, cx: &mut Context<Self>) {
        if self.owner != Some(owner) {
            self.owner = Some(owner);
            self.workers = WorkerTree::default();
            self.agents.clear();
            self.viewing = None;
            self.open = false;
            self.armed = false;
            self.refresh(owner, session, cx);
        }
    }

    fn refresh(&mut self, owner: i64, session: &Session, cx: &mut Context<Self>) {
        if self.owner != Some(owner) {
            return;
        }
        if self.read.is_some() {
            self.pending = true;
            return;
        }
        let session = session.clone();
        let connection = session.connection.clone();
        let read = net::spawn(cx, async move { connection.workers(owner).await });
        self.read = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |bar, cx| {
                // Keep the last successful list quiet on a failed background read.
                if bar.owner == Some(owner) {
                    if let Ok(tree) = result {
                        bar.agents = bar_agents(&tree);
                        bar.workers = tree;
                        if let Some(viewing) = &mut bar.viewing {
                            if let Some(worker) = bar
                                .workers
                                .workers
                                .iter()
                                .find(|worker| worker.chat_id == viewing.chat_id)
                            {
                                viewing.live = worker.status.is_active();
                            }
                        }
                        if !bar.visible() {
                            bar.open = false;
                            bar.armed = false;
                        }
                        cx.notify();
                    }
                }
                bar.read = None;
                if let Some(owner) = bar.owner.filter(|_| std::mem::take(&mut bar.pending)) {
                    bar.refresh(owner, &session, cx);
                }
            });
        }));
    }

    fn visible(&self) -> bool {
        self.viewing.is_some() || !self.agents.is_empty()
    }

    fn target(&self, key: &str) -> Option<Option<i64>> {
        let step = match key {
            "down" | "right" => AgentMove::Next,
            "left" => AgentMove::Previous,
            "up" => AgentMove::Main,
            key => {
                let index = key.parse::<usize>().ok()?.checked_sub(1)?;
                return (index < 9)
                    .then(|| self.agents.get(index).map(|agent| Some(agent.chat_id)))
                    .flatten();
            }
        };
        Some(next_agent(
            &self.agents,
            self.viewing.as_ref().map(|a| a.chat_id),
            step,
        ))
    }
}

impl ChatView {
    pub(crate) fn enable_subagent_bar(&mut self, cx: &mut Context<Self>) {
        let bar = cx.new(SubagentBar::new);
        cx.observe(&bar, |chat, _, cx| {
            chat.composer.update(cx, |_, cx| cx.notify());
            cx.notify();
        })
        .detach();
        let chat = cx.entity().downgrade();
        self.composer.update(cx, |composer, _| {
            composer.set_subagent_renderer(Box::new(move |theme, _, cx| {
                chat.update(cx, |chat, cx| chat.render_subagent_bar(theme, cx))
                    .ok()
                    .flatten()
            }));
        });
        self.subagent_bar = Some(bar);
    }

    pub(crate) fn workers_changed(&mut self, owner: i64, cx: &mut Context<Self>) {
        if let Some(bar) = &self.subagent_bar {
            bar.update(cx, |bar, cx| bar.refresh(owner, &self.session, cx));
        }
    }

    pub(super) fn open_subagent_owner(&self, chat: i64, cx: &mut Context<Self>) {
        let Some(bar) = &self.subagent_bar else {
            return;
        };
        let owner = bar.read(cx).owner;
        if owner.and_then(|owner| self.viewing.get(&owner)).copied() != Some(chat) {
            bar.update(cx, |bar, cx| bar.set_owner(chat, &self.session, cx));
        }
    }

    pub(super) fn bar_workers<'a>(&self, cx: &'a gpui::App) -> &'a [Worker] {
        self.subagent_bar
            .as_ref()
            .map_or(&[], |bar| bar.read(cx).workers.workers.as_slice())
    }

    pub(super) fn move_subagent(
        &mut self,
        step: AgentMove,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.subagent_bar.as_ref().and_then(|bar| {
            let bar = bar.read(cx);
            next_agent(&bar.agents, bar.viewing.as_ref().map(|a| a.chat_id), step)
        });
        self.switch_subagent(target, window, cx);
    }

    fn switch_subagent(
        &mut self,
        target: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = self.subagent_bar.clone() else {
            return;
        };
        let Some(owner) = bar.read(cx).owner else {
            return;
        };
        let next = bar.update(cx, |bar, cx| {
            let selected =
                target.and_then(|id| bar.agents.iter().find(|a| a.chat_id == id).cloned());
            bar.open = false;
            bar.armed = false;
            bar.viewing = selected;
            cx.notify();
            bar.viewing.as_ref().map(|agent| agent.chat_id)
        });
        if let Some(id) = next {
            self.viewing.insert(owner, id);
        } else {
            self.viewing.remove(&owner);
        }
        self.open(next.unwrap_or(owner), cx);
        self.focus_composer(window, cx);
    }

    pub(super) fn subagent_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(bar) = self.subagent_bar.clone() else {
            return false;
        };
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        if key == "escape" && bar.read(cx).open {
            bar.update(cx, |bar, cx| {
                bar.open = false;
                window.focus(&bar.toggle);
                cx.notify();
            });
            return true;
        }
        if key == "x"
            && mods.control
            && !mods.shift
            && !mods.alt
            && !mods.platform
            && bar.read(cx).visible()
            && self.composer.read(cx).can_arm_subagents(window, cx)
        {
            if !event.is_held {
                bar.update(cx, |bar, cx| {
                    bar.armed = true;
                    cx.notify();
                });
            }
            return true;
        }
        if bar.read(cx).armed || bar.read(cx).open && key.len() == 1 {
            let target = (!mods.control && !mods.alt && !mods.platform && !mods.shift)
                .then(|| bar.read(cx).target(key))
                .flatten();
            if let Some(target) = target {
                if !event.is_held {
                    self.switch_subagent(target, window, cx);
                }
                return true;
            }
            bar.update(cx, |bar, cx| {
                bar.armed = false;
                cx.notify();
            });
        }
        false
    }

    fn render_subagent_bar(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = self.subagent_bar.as_ref()?;
        let state = bar.read(cx);
        if !state.visible() {
            return None;
        }
        let agents = state.agents.clone();
        let viewing = state.viewing.clone();
        let label = bar_label(&agents, viewing.as_ref());
        let open = state.open;
        let armed = state.armed;
        let focus = state.toggle.clone();
        let bounds = state.toggle_bounds.clone();
        let profiles = self.agents.as_deref().unwrap_or_default();
        let face = |worker: &BarAgent| {
            agent::face(
                &worker.name,
                agent::profile(profiles, None, &worker.name),
                20.,
                !worker.live,
                theme,
            )
        };
        let toggle = cx.listener(|this, _: &ClickEvent, window, cx| {
            if let Some(bar) = &this.subagent_bar {
                bar.update(cx, |bar, cx| {
                    bar.open = !bar.open;
                    bar.armed = false;
                    window.focus(&bar.toggle);
                    cx.notify();
                });
            }
        });
        let mut button = crate::motion::feedback(
            div().id("subagent-switch").track_focus(&focus),
            if open {
                theme.hover
            } else {
                gpui::transparent_black()
            },
            theme.hover,
            theme.selected,
            theme.motion,
        )
        .relative()
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(28.))
        .min_w_0()
        .px(px(5.))
        .rounded(px(7.))
        .cursor_pointer()
        .on_click(toggle)
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            if matches!(event.keystroke.key.as_str(), "space" | "enter") {
                cx.stop_propagation();
                if let Some(bar) = &this.subagent_bar {
                    bar.update(cx, |bar, cx| {
                        bar.open = !bar.open;
                        cx.notify();
                    });
                }
            }
        }))
        .child(
            gpui::canvas(move |rect, _, _| bounds.set(Some(rect)), |_, _, _, _| {})
                .absolute()
                .inset_0(),
        );
        if let Some(worker) = &viewing {
            button = button.child(face(worker));
        } else {
            button = button.child(
                div()
                    .flex()
                    .gap(px(3.))
                    .children(agents.iter().take(3).map(&face)),
            );
        }
        button = button
            .child(div().min_w_0().single_line().child(label))
            .child(icons::icon(icons::CHEVRON_DOWN, px(12.), theme.muted));
        let mut row = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(5.))
            .justify_between()
            .text_size(px(12.))
            .text_color(theme.secondary)
            .mx(px(12.))
            .mb(px(6.))
            .child(button);
        if viewing.is_some() {
            row = row.child(
                crate::motion::feedback(
                    div().id("subagent-return"),
                    gpui::transparent_black(),
                    theme.hover,
                    theme.selected,
                    theme.motion,
                )
                .flex_none()
                .flex()
                .items_center()
                .h(px(28.))
                .rounded_full()
                .px(px(9.))
                .cursor_pointer()
                .child("Main chat")
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.switch_subagent(None, window, cx)
                })),
            );
        } else {
            row = row.child(
                div().flex().gap(px(4.)).flex_none().children(
                    if armed {
                        ["↓ next", "↑ main"]
                    } else {
                        ["Ctrl+X", "↓"]
                    }
                    .map(|label| keycap(label, theme)),
                ),
            );
        }
        if open {
            let menu_row = |index: usize, target: Option<i64>| {
                crate::motion::feedback(
                    div().id(("subagent-menu-row", index)),
                    gpui::transparent_black(),
                    theme.hover,
                    theme.selected,
                    theme.motion,
                )
                .flex_none()
                .min_h(px(40.))
                .px(px(8.))
                .py(px(5.))
                .gap(px(10.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.switch_subagent(target, window, cx);
                }))
            };
            let mut menu = crate::dropdown::surface(theme)
                .id("subagent-menu")
                .occlude()
                .absolute()
                .left_0()
                .bottom(relative(1.))
                .mb(px(6.))
                .w(px(340.))
                .max_w(relative(1.))
                .max_h(px(320.))
                .overflow_y_scroll()
                .rounded(px(12.))
                .p(px(5.))
                .gap(px(2.))
                .bg(theme.raised)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    if let Some(bar) = &this.subagent_bar {
                        bar.update(cx, |bar, cx| {
                            if !bar
                                .toggle_bounds
                                .get()
                                .is_some_and(|bounds| bounds.contains(&event.position))
                            {
                                bar.open = false;
                                cx.notify();
                            }
                        });
                    }
                }))
                .child(
                    menu_row(0, None)
                        .when(viewing.is_none(), |row| row.bg(theme.selected))
                        .child(icons::icon(icons::CHAT, px(16.), theme.secondary))
                        .child("Main chat"),
                );
            for (i, worker) in agents.iter().enumerate() {
                menu = menu.child(
                    menu_row(i + 1, Some(worker.chat_id))
                        .when(
                            viewing
                                .as_ref()
                                .is_some_and(|selected| selected.chat_id == worker.chat_id),
                            |row| row.bg(theme.selected),
                        )
                        .child(face(worker))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().single_line().child(worker.name.clone()))
                                .child(
                                    div()
                                        .single_line()
                                        .text_size(px(11.))
                                        .text_color(theme.muted)
                                        .child(worker.task.clone()),
                                ),
                        )
                        .children((!worker.live).then(|| {
                            div()
                                .text_size(px(11.))
                                .text_color(theme.muted)
                                .child("Done")
                        }))
                        .children((i < 9).then(|| keycap((i + 1).to_string(), theme))),
                );
            }
            row = row.child(menu);
        }
        Some(row.into_any_element())
    }
}

fn keycap(label: impl Into<gpui::SharedString>, theme: Theme) -> gpui::Div {
    div()
        .flex_none()
        .rounded(px(4.))
        .px(px(4.))
        .h(px(17.))
        .border_1()
        .border_color(theme.line)
        .bg(theme.hover)
        .text_size(px(10.))
        .line_height(px(15.))
        .text_color(theme.muted)
        .child(label.into())
}

#[gpui::test]
fn armed_keys_choose_the_same_chats_as_the_switcher(cx: &mut gpui::TestAppContext) {
    let bar = cx.new(SubagentBar::new);
    bar.update(cx, |bar, _| {
        bar.agents = vec![BarAgent {
            run_id: "run".into(),
            chat_id: 17,
            name: "Vega".into(),
            task: "Check".into(),
            live: true,
        }];
        assert_eq!(bar.target("down"), Some(Some(17)));
        assert_eq!(bar.target("1"), Some(Some(17)));
        assert_eq!(bar.target("up"), Some(None));
        assert_eq!(bar.target("x"), None);
        assert_eq!(bar.target("9"), None);
        assert_eq!(bar_label(&bar.agents, None), "Vega · Check");
    });
}

#[gpui::test]
fn a_workers_change_for_another_chat_leaves_the_bar_alone(cx: &mut gpui::TestAppContext) {
    let bar = cx.new(SubagentBar::new);
    bar.update(cx, |bar, cx| {
        bar.owner = Some(7);
        let session = Session {
            runtime_id: "test".into(),
            connection: kanto_client::http::HttpConnection::new("http://localhost:9", "test-token")
                .unwrap()
                .into(),
        };
        bar.refresh(8, &session, cx);
        assert_eq!(bar.owner, Some(7));
        assert!(bar.read.is_none() && !bar.pending);
    });
}
