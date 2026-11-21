//! Workspace commands, the command palette and the Ctrl+Space key menu.
use crate::{
    composer::{
        input::{InputEvent, TextInput},
        Category,
    },
    theme::{px, Theme, ROW, TEXT_BASE},
};
use gpui::{
    div, hsla, point, prelude::*, BoxShadow, ClickEvent, Context, Entity, EventEmitter, Focusable,
    IntoElement, KeyDownEvent, MouseButton, Render, SharedString, Window,
};

pub(crate) const SEARCH_ROW_RADIUS: f32 = 4.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Stop,
    NewChat,
    FocusComposer,
    Search,
    Projects,
    Shortcuts,
    Reasoning,
    Copy,
    FocusLeft,
    FocusDown,
    FocusUp,
    FocusRight,
    Sidebar,
    Model,
    Agent,
    Effort,
    Settings,
    Tools,
    CloseTab,
    PreviousTab,
    NextTab,
    SidePanel,
    Commands,
    Call,
    NewTab,
    AddressBar,
    NextSubagent,
    MainChat,
}

impl Command {
    pub const ALL: [Self; 28] = [
        Self::Stop,
        Self::NewChat,
        Self::FocusComposer,
        Self::Search,
        Self::Projects,
        Self::Sidebar,
        Self::Model,
        Self::Agent,
        Self::Effort,
        Self::Settings,
        Self::Shortcuts,
        Self::Tools,
        Self::Reasoning,
        Self::Copy,
        Self::FocusLeft,
        Self::FocusDown,
        Self::FocusUp,
        Self::FocusRight,
        Self::CloseTab,
        Self::PreviousTab,
        Self::NextTab,
        Self::SidePanel,
        Self::Commands,
        Self::Call,
        Self::NewTab,
        Self::AddressBar,
        Self::NextSubagent,
        Self::MainChat,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Stop => "Stop generating",
            Self::NewChat => "New chat",
            Self::FocusComposer => "Focus composer",
            Self::Search => "Search chats",
            Self::Projects => "Search projects",
            Self::Shortcuts => "All shortcuts",
            Self::Reasoning => "Toggle reasoning",
            Self::Copy => "Copy last response",
            Self::FocusLeft => "Focus left",
            Self::FocusDown => "Focus down",
            Self::FocusUp => "Focus up",
            Self::FocusRight => "Focus right",
            Self::Sidebar => "Sidebar",
            Self::Model => "Choose model",
            Self::Agent => "Choose main agent",
            Self::Effort => "Choose thinking",
            Self::Settings => "Settings",
            Self::Tools => "Cycle tool view",
            Self::CloseTab => "Close tab",
            Self::PreviousTab => "Previous tab",
            Self::NextTab => "Next tab",
            Self::SidePanel => "Side panel",
            Self::Commands => "All commands",
            Self::Call => "Call",
            Self::NewTab => "New tab",
            Self::AddressBar => "Address bar",
            Self::NextSubagent => "Next subagent",
            Self::MainChat => "Main chat",
        }
    }
    pub fn shortcut(self) -> &'static str {
        match self {
            Self::Stop => "Esc",
            Self::NewChat => "Ctrl+Shift+O",
            Self::FocusComposer => "Ctrl+Shift+L",
            Self::Search => "Ctrl+F",
            Self::Projects => "Ctrl+Shift+F",
            Self::Shortcuts => "Ctrl+/",
            Self::Reasoning => "Ctrl+T",
            Self::Copy => "Ctrl+Shift+C",
            Self::FocusLeft => "Ctrl+H",
            Self::FocusDown => "Ctrl+J",
            Self::FocusUp => "Ctrl+K",
            Self::FocusRight => "Ctrl+L",
            Self::Sidebar => "Ctrl+B",
            Self::Model => "Ctrl+Shift+M",
            Self::Agent => "Ctrl+Shift+A",
            Self::Effort => "Ctrl+Shift+T",
            Self::Settings => "Ctrl+,",
            Self::Tools => "Ctrl+O",
            Self::Commands => "Ctrl+Shift+P",
            _ => "",
        }
    }
    pub fn category(self) -> Option<Category> {
        match self {
            Self::Model => Some(Category::Model),
            Self::Agent => Some(Category::Agent),
            Self::Effort => Some(Category::Effort),
            _ => None,
        }
    }
    pub(crate) fn from_shortcut(action: ShortcutAction) -> Option<Self> {
        use ShortcutAction::*;
        Some(match action {
            RunStop => Self::Stop,
            CommandPalette => Self::Commands,
            NewChat => Self::NewChat,
            FocusComposer => Self::FocusComposer,
            SearchChats => Self::Search,
            SearchProjects => Self::Projects,
            ToggleSidebar => Self::Sidebar,
            SelectModel => Self::Model,
            SelectMainAgent => Self::Agent,
            SelectThinking => Self::Effort,
            OpenSettings => Self::Settings,
            ShowShortcuts => Self::Shortcuts,
            ToggleTools => Self::Tools,
            ToggleReasoning => Self::Reasoning,
            CopyLastResponse => Self::Copy,
            FocusLeft => Self::FocusLeft,
            FocusDown => Self::FocusDown,
            FocusUp => Self::FocusUp,
            FocusRight => Self::FocusRight,
            NewTab => Self::NewTab,
            CloseTab => Self::CloseTab,
            PreviousTab => Self::PreviousTab,
            NextTab => Self::NextTab,
            TogglePanel => Self::SidePanel,
            FocusAddress => Self::AddressBar,
            NextSubagent => Self::NextSubagent,
            MainChat => Self::MainChat,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy)]
pub enum PaletteEvent {
    Choose(Command),
    Close,
}
pub struct Palette {
    chat: Option<Entity<crate::chat::ChatView>>,
    _run: Option<gpui::Subscription>,
    input: Entity<TextInput>,
    highlighted: usize,
    opened: bool,
    closing: Option<(std::time::Instant, PaletteEvent)>,
    entered: std::time::Instant,
}
impl EventEmitter<PaletteEvent> for Palette {}
impl Palette {
    pub fn new(chat: Option<Entity<crate::chat::ChatView>>, cx: &mut Context<Self>) -> Self {
        let run = chat
            .as_ref()
            .map(|chat| cx.observe(chat, |_, _, cx| cx.notify()));
        let input = cx.new(|cx| TextInput::new(cx, "Search commands…", false, false));
        cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| {
            if this.closing.is_some() {
                return;
            }
            match event {
                InputEvent::Changed => this.highlighted = 0,
                InputEvent::Up => this.highlighted = this.highlighted.saturating_sub(1),
                InputEvent::Down => {
                    this.highlighted =
                        (this.highlighted + 1).min(this.rows(cx).len().saturating_sub(1))
                }
                InputEvent::Submit => {
                    if let Some(command) = this.rows(cx).get(this.highlighted) {
                        this.close(PaletteEvent::Choose(*command), cx);
                    }
                }
            }
            cx.notify();
        })
        .detach();
        Self {
            chat,
            _run: run,
            input,
            highlighted: 0,
            opened: true,
            closing: None,
            entered: std::time::Instant::now(),
        }
    }
    pub(crate) fn close(&mut self, event: PaletteEvent, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return;
        }
        if crate::settings::prefs::reduces_motion() {
            cx.emit(event);
        } else {
            self.closing = Some((std::time::Instant::now(), event));
            cx.notify();
        }
    }
    pub fn is_closing(&self) -> bool {
        self.closing.is_some()
    }
    fn rows(&self, cx: &gpui::App) -> Vec<Command> {
        matching_commands(
            self.input.read(cx).text(),
            self.chat
                .as_ref()
                .is_some_and(|chat| chat.read(cx).running()),
        )
    }
}
fn matching_commands(query: &str, run_active: bool) -> Vec<Command> {
    let query = query.trim().to_lowercase();
    Command::ALL
        .into_iter()
        .filter(|command| {
            (*command != Command::Stop || run_active)
                && command.title().to_lowercase().contains(&query)
        })
        .collect()
}
impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.opened) {
            window.focus(&self.input.read(cx).focus_handle(cx));
        }
        let leaving = self.closing.map_or(0., |(started, event)| {
            let progress = started.elapsed().as_secs_f32() / crate::motion::FAST.as_secs_f32();
            if progress >= 1. || !theme.motion {
                cx.emit(event);
                1.
            } else {
                window.request_animation_frame();
                crate::motion::ease_in(progress)
            }
        });
        let elapsed = self.entered.elapsed().as_secs_f32();
        let progress = |duration: std::time::Duration| {
            if theme.motion {
                crate::motion::ease_out(elapsed / duration.as_secs_f32())
            } else {
                1.
            }
        };
        let travel = progress(crate::motion::SLOW);
        let opacity = progress(crate::motion::BASE);
        let backdrop = progress(crate::motion::FAST);
        if theme.motion && elapsed < crate::motion::SLOW.as_secs_f32() {
            window.request_animation_frame();
        }
        let scale = 0.98 + 0.02 * travel * (1. - leaving);
        let px = |value| crate::theme::px(value * scale);
        let mut rows = div()
            .id("command-rows")
            .max_h(px(432.))
            .overflow_y_scroll()
            .px(px(4.))
            .pb(px(9.));
        rows = rows.child(
            div()
                .px(px(8.))
                .py(px(2.))
                .text_size(px(10.8))
                .line_height(px(18.))
                .text_color(theme.muted)
                .child("Commands"),
        );
        let choices = self.rows(cx);
        if choices.is_empty() {
            rows = rows.child(
                div()
                    .p(px(12.))
                    .text_color(theme.muted)
                    .child("No matching commands."),
            );
        }
        for (index, command) in choices.into_iter().enumerate() {
            let focus = window
                .use_keyed_state(
                    SharedString::from(format!("command-focus-{command:?}")),
                    cx,
                    |_, cx| cx.focus_handle(),
                )
                .read(cx)
                .clone();
            let focused = focus.is_focused(window);
            rows = rows.child(
                crate::motion::feedback(
                    div().id(SharedString::from(format!("command-{command:?}"))),
                    if self.highlighted == index {
                        theme.hover
                    } else {
                        gpui::transparent_black()
                    },
                    theme.hover,
                    theme.hover,
                    theme.motion,
                )
                .foreground(
                    if self.highlighted == index {
                        theme.text
                    } else {
                        theme.secondary
                    },
                    theme.text,
                    theme.text,
                )
                .timing(crate::motion::HOVER, crate::motion::ease)
                .h(px(ROW))
                .flex_none()
                .px(px(8.))
                .rounded(px(SEARCH_ROW_RADIUS))
                .relative()
                .track_focus(&focus)
                .on_mouse_down(MouseButton::Left, move |_, window, _| window.focus(&focus))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(TEXT_BASE))
                .line_height(px(19.))
                .text_color(if self.highlighted == index {
                    theme.text
                } else {
                    theme.secondary
                })
                .cursor_pointer()
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    this.highlighted = index;
                    cx.notify();
                }))
                .child(div().w(px(16.)).flex_none())
                .child(div().flex_1().child(command.title()))
                .child(
                    div()
                        .text_size(px(9.9))
                        .line_height(px(15.))
                        .text_color(theme.muted)
                        .child(command.shortcut()),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(SEARCH_ROW_RADIUS))
                        .when(focused, |ring| {
                            ring.border_2().border_color(theme.secondary)
                        }),
                )
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "enter" || event.keystroke.key == "space" {
                        cx.stop_propagation();
                        this.close(PaletteEvent::Choose(command), cx);
                    }
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.close(PaletteEvent::Choose(command), cx)
                })),
            );
        }
        div()
            .id("command-palette")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x00000066))
            .opacity(backdrop * (1. - leaving))
            .on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| this.close(PaletteEvent::Close, cx)),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close(PaletteEvent::Close, cx);
                }
            }))
            .child(
                div()
                    .w(px(560.))
                    .max_h(px(477.))
                    .flex()
                    .flex_col()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(theme.line_strong)
                    .bg(theme.panel)
                    .overflow_hidden()
                    .shadow(vec![
                        BoxShadow {
                            color: hsla(0., 0., 0., 0.12),
                            offset: point(px(0.), px(1.)),
                            blur_radius: px(2.),
                            spread_radius: px(0.),
                        },
                        BoxShadow {
                            color: hsla(0., 0., 0., 0.18),
                            offset: point(px(0.), px(8.)),
                            blur_radius: px(24.),
                            spread_radius: px(0.),
                        },
                    ])
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .h(px(43.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px(px(11.))
                            .py(px(7.))
                            .text_size(px(12.6))
                            .child(self.input.clone()),
                    )
                    .child(rows)
                    .relative()
                    .opacity(opacity)
                    .top(px(4. * (1. - travel + leaving))),
            )
    }
}

use kanto_frontend_shared::commands::shortcuts::{shortcut_catalog, ShortcutAction};

pub fn leader_menu(
    theme: Theme,
    on_choose: impl Fn(Command, &mut Window, &mut gpui::App) + Clone + 'static,
) -> impl IntoElement {
    let mut groups = div().flex().gap(px(29.));
    for name in ["Tabs", "General"] {
        let commands = shortcut_catalog()
            .filter(|spec| match name {
                "Tabs" => spec.category == "Tabs",
                _ => !matches!(spec.category, "Tabs" | "Website" | "Editor"),
            })
            .filter_map(|spec| {
                Some((
                    spec.action.leader_key()?,
                    Command::from_shortcut(spec.action)?,
                ))
            })
            .collect::<Vec<_>>();
        if commands.is_empty() {
            continue;
        }
        let mut group = div().flex().flex_col().gap(px(3.)).child(
            div()
                .mb(px(4.))
                .text_size(px(9.9))
                .line_height(px(14.))
                .text_color(theme.muted)
                .child(name),
        );
        for (key, command) in commands {
            let choose = on_choose.clone();
            group = group.child(
                div()
                    .id(SharedString::from(format!("leader-{command:?}")))
                    .cursor_pointer()
                    .rounded(px(4.))
                    .hover(move |style| style.bg(theme.hover))
                    .on_click(move |_, window, cx| choose(command, window, cx))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(10.8))
                    .text_color(theme.secondary)
                    .child(
                        div()
                            .min_w(px(18.))
                            .h(px(18.))
                            .px(px(4.))
                            .border_1()
                            .border_color(theme.line)
                            .rounded(px(5.))
                            .text_center()
                            .text_size(px(10.))
                            .text_color(theme.text)
                            .child(key),
                    )
                    .child(command.title()),
            );
        }
        groups = groups.child(group);
    }
    div()
        .absolute()
        .bottom(px(14.))
        .left_0()
        .w_full()
        .flex()
        .justify_center()
        .child(
            div()
                .px(px(18.))
                .py(px(11.))
                .border_1()
                .border_color(theme.line)
                .rounded(px(12.))
                .bg(theme.raised)
                .shadow_lg()
                .child(groups),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_rows_use_the_desktop_height_and_radius() {
        assert_eq!((ROW, SEARCH_ROW_RADIUS), (28., 4.));
    }
    #[test]
    fn palette_filters_real_commands_case_insensitively() {
        assert_eq!(matching_commands("  MODEL ", false), vec![Command::Model]);
        assert_eq!(
            matching_commands("tab", false),
            vec![
                Command::CloseTab,
                Command::PreviousTab,
                Command::NextTab,
                Command::NewTab
            ]
        );
        assert!(matching_commands("workflow", false).is_empty());
    }
    #[test]
    fn palette_offers_stop_only_during_a_run() {
        assert!(matching_commands("stop", false).is_empty());
        assert_eq!(matching_commands("stop", true), vec![Command::Stop]);
    }
    #[test]
    fn every_leader_key_is_unique() {
        let keys: Vec<_> = shortcut_catalog()
            .filter_map(|spec| spec.action.leader_key())
            .collect();
        let unique: std::collections::HashSet<_> = keys.iter().collect();
        assert_eq!(keys.len(), unique.len());
    }
}
