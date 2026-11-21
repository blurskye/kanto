//! The tools panel's two bottom sheets: the open tools with a row of new
//! ones, and More, the rare actions for the tool on screen.
use super::super::*;
use super::{shown_url, tab_name, PhoneIcon};
use crate::components::mobile::sheet::{use_sheet_gate, Sheet};
use crate::primitives::controls::Anchor;

/// What the New tab page and the sheet's new row open, in design order.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Choice {
    Browser,
    Terminal,
    Editor,
    Subagents,
}
pub(super) const CHOICES: [Choice; 4] = [
    Choice::Browser,
    Choice::Terminal,
    Choice::Editor,
    Choice::Subagents,
];
impl Choice {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Browser => "Browser",
            Self::Terminal => "Terminal",
            Self::Editor => "Editor",
            Self::Subagents => "Subagents",
        }
    }
    pub(super) fn icon(self) -> &'static str {
        match self {
            Self::Browser => "globe",
            Self::Terminal => "terminal",
            Self::Editor => "code",
            Self::Subagents => "users",
        }
    }
    pub(super) fn tool(self) -> Tool {
        match self {
            Self::Browser => Tool::Browser,
            Self::Terminal => Tool::Terminal,
            Self::Editor => Tool::Editor,
            Self::Subagents => Tool::Subagents,
        }
    }
    pub(super) fn available(self, context: &Contexts) -> bool {
        context.available(self.tool())
    }
    /// The Editor is its own screen on a phone; the others open as tabs.
    pub(super) fn open(self, mut app: Signal<AppState>, scope: &Scope) {
        if self == Self::Editor {
            crate::features::projects::editor::open_selected_project(app);
        } else {
            app.write().workspace.add(scope, self.tool());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Opens {
    /// A workspace tab, by id.
    Tab(u64),
    /// An Editor tab, which a phone shows as its own screen.
    Editor(u64),
}

/// One open tool as the sheet lists it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    opens: Opens,
    name: String,
    /// One quiet line under the name: where a page or project is.
    detail: String,
    icon: &'static str,
    favicon: Option<String>,
    current: bool,
}

/// The open tools: this chat's workspace tabs, then its Editor tabs.
pub(super) fn rows(state: &AppState, entry: &state::Entry, editor: bool) -> Vec<Row> {
    let showing = crate::features::projects::editor::showing(state);
    let mut rows: Vec<Row> = entry
        .tabs
        .iter()
        .filter(|tab| tab.tool != Some(Tool::Editor))
        .map(|tab| Row {
            opens: Opens::Tab(tab.id),
            name: tab_name(tab),
            detail: match tab.tool {
                Some(Tool::Browser)
                    if !tab.browser.url.is_empty() && tab.browser.url != "about:blank" =>
                {
                    shown_url(&tab.browser.url).to_owned()
                }
                _ => String::new(),
            },
            icon: match tab.tool {
                Some(Tool::Browser) => "globe",
                Some(Tool::Terminal) => "terminal",
                Some(Tool::Subagents) => "users",
                None => "plus",
                _ => "panel",
            },
            favicon: tab
                .browser
                .icon
                .clone()
                .filter(|_| tab.tool == Some(Tool::Browser)),
            current: !editor && entry.active == tab.id,
        })
        .collect();
    let owner = crate::features::chat_sessions::active_owner(state);
    rows.extend(
        state
            .projects
            .editor_tabs
            .items
            .iter()
            .filter(|tab| owner.is_some_and(|owner| tab.owner == owner))
            .map(|tab| Row {
                opens: Opens::Editor(tab.id),
                name: "Editor".into(),
                detail: tab.label.clone(),
                icon: "code",
                favicon: None,
                current: editor && showing == Some(tab.id),
            }),
    );
    rows
}

/// Open the workspace over the chat, as when leaving the Editor for a tab.
fn reveal(mut app: Signal<AppState>, scope: &Scope) {
    crate::features::projects::editor::show_chat(app);
    if !app
        .peek()
        .workspace
        .get(scope)
        .is_some_and(|entry| entry.open)
    {
        app.write().workspace.toggle(scope.clone());
    }
}

#[component]
pub(super) fn ToolsSheet(
    app: Signal<AppState>,
    entry: state::Entry,
    rows: Vec<Row>,
    context: Contexts,
    busy: Vec<u64>,
    active: bool,
    editor: bool,
    on_close: EventHandler<()>,
) -> Element {
    let gate = use_sheet_gate();
    let stores = use_context::<Stores>();
    let pane = entry.id;
    let sheet_id = format!("phone-tools-sheet-{pane}");
    use_hook({
        let sheet_id = sheet_id.clone();
        move || crate::primitives::focus::request(&sheet_id)
    });
    let scope = entry.scope.clone();
    rsx! {
        Sheet { label: "Tools", gate, id: sheet_id, variant: "tools", on_close,
            if !rows.is_empty() {
                ul { class: "phone-tool-list", aria_label: "Open tools",
                    for row in rows {
                        {
                            let opens = row.opens;
                            let running = matches!(opens, Opens::Tab(id) if busy.contains(&id));
                            let select_scope = scope.clone();
                            let close_scope = scope.clone();
                            let close_stores = stores.clone();
                            let close_context = context.clone();
                            rsx! {
                                ToolRow { key: "{opens:?}", row, gate, running,
                                    on_select: move |_| {
                                        if !active || !select_scope.current(&app.peek()) { return; }
                                        match opens {
                                            Opens::Tab(id) => {
                                                if editor { reveal(app, &select_scope); }
                                                let mut app = app;
                                                app.write().workspace.select(&select_scope, id);
                                            }
                                            Opens::Editor(id) => crate::features::projects::editor::select_tab(app, id),
                                        }
                                        on_close.call(());
                                    },
                                    on_remove: move |_| {
                                        if !active || !close_scope.current(&app.peek()) { return; }
                                        match opens {
                                            Opens::Tab(id) => close_tab(app, &close_stores, &close_context, &close_scope, pane, id),
                                            Opens::Editor(id) => crate::features::projects::editor::close_tab(app, id),
                                        }
                                    },
                                }
                            }
                        }
                    }
                }
            }
            Div { class: "phone-tool-new", role: "group", aria_label: "Open a new tool",
                for choice in CHOICES {
                    {
                        let scope = scope.clone();
                        let available = choice.available(&context);
                        rsx! {
                            Button { key: "{choice.label()}", r#type: "button", disabled: !active || !available,
                                title: if available { None } else { context.launch_note(choice.tool()) },
                                onclick: move |_| {
                                    if gate.swallowed() || !active || !scope.current(&app.peek()) { return; }
                                    on_close.call(());
                                    if editor && choice != Choice::Editor { reveal(app, &scope); }
                                    choice.open(app, &scope);
                                },
                                span { class: "phone-tool-icon", PhoneIcon { name: choice.icon() } }
                                "{choice.label()}"
                                if let Some(hint) = context.launch_note(choice.tool()) { small { class: "workspace-launch-hint", "{hint}" } }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// How far a row has been dragged sideways. A drag starts after 10 px across;
/// 10 px down first is a scroll and leaves the row alone. Lifting past 35 % of
/// the row's width closes it; a shorter drag springs back.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Slide {
    pointer: Option<(i32, f64, f64)>,
    dx: f64,
    dragging: bool,
    /// The click that ends a drag must not open the row.
    swallow: bool,
}
const SLOP: f64 = 10.0;
const CLOSE_SHARE: f64 = 0.35;

impl Slide {
    fn down(&mut self, pointer: i32, x: f64, y: f64) {
        *self = Self {
            pointer: Some((pointer, x, y)),
            ..Self::default()
        };
    }
    fn moved(&mut self, pointer: i32, x: f64, y: f64) {
        let Some((_, sx, sy)) = self.pointer.filter(|(id, ..)| *id == pointer) else {
            return;
        };
        let dx = x - sx;
        if !self.dragging {
            if (y - sy).abs() > SLOP {
                self.pointer = None;
                return;
            }
            if dx.abs() < SLOP {
                return;
            }
            self.dragging = true;
        }
        self.dx = dx;
    }
    /// The finger lifted (or the browser took it): the side the row leaves
    /// by, or `None` when it springs back.
    fn up(&mut self, pointer: i32, width: f64, cancelled: bool) -> Option<f64> {
        if self.pointer.is_none_or(|(id, ..)| id != pointer) {
            return None;
        }
        self.pointer = None;
        if !std::mem::take(&mut self.dragging) {
            return None;
        }
        self.swallow = true;
        let dx = std::mem::take(&mut self.dx);
        (!cancelled && dx.abs() > width * CLOSE_SHARE).then(|| dx.signum())
    }
}

#[component]
fn ToolRow(
    row: Row,
    gate: crate::components::mobile::sheet::SheetGate,
    running: bool,
    on_select: EventHandler<()>,
    on_remove: EventHandler<()>,
) -> Element {
    let mut slide = use_signal(Slide::default);
    let mut width = use_signal(|| 320.0_f64);
    let mut gone = use_signal(|| None::<f64>);
    let style = if let Some(side) = gone() {
        Some(format!(
            "transform:translateX({}px);opacity:0",
            side * width()
        ))
    } else {
        let shown = slide();
        shown.dragging.then(|| {
            let opacity = (1.0 - shown.dx.abs() / width().max(1.0)).max(0.3);
            format!(
                "transform:translateX({}px);opacity:{opacity};transition:none",
                shown.dx
            )
        })
    };
    let name = row.name.clone();
    let mut lift = move |event: PointerEvent, cancelled: bool| {
        if let Some(side) = slide.write().up(event.pointer_id(), width(), cancelled) {
            if running {
                return;
            }
            gone.set(Some(side));
            spawn(async move {
                futures_timer::Delay::new(std::time::Duration::from_millis(140)).await;
                on_remove.call(());
            });
        }
    };
    rsx! {
        li { class: "phone-tool-card", style,
            onresize: move |event: ResizeEvent| {
                if let Ok(size) = event.data().get_border_box_size() {
                    if size.width > 0.0 { width.set(size.width); }
                }
            },
            onpointerdown: move |event: PointerEvent| {
                if event.pointer_type() != "mouse" && event.is_primary() {
                    let point = event.client_coordinates();
                    slide.write().down(event.pointer_id(), point.x, point.y);
                }
            },
            onpointermove: move |event: PointerEvent| {
                let point = event.client_coordinates();
                slide.write().moved(event.pointer_id(), point.x, point.y);
            },
            onpointerup: move |event: PointerEvent| lift(event, false),
            onpointercancel: move |event: PointerEvent| lift(event, true),
            Button { class: "phone-tool-open", r#type: "button", aria_current: row.current.then_some("page"),
                onclick: move |_| {
                    if std::mem::take(&mut slide.write().swallow) || gate.swallowed() { return; }
                    on_select.call(());
                },
                span { class: "phone-tool-icon",
                    if let Some(icon) = row.favicon.clone() {
                        img { class: "phone-site-icon", src: "{icon}", alt: "", width: "18", height: "18" }
                    } else {
                        PhoneIcon { name: row.icon }
                    }
                }
                span { class: "phone-tool-text",
                    span { class: "phone-tool-name", "{row.name}" }
                    if !row.detail.is_empty() { span { class: "phone-tool-where", "{row.detail}" } }
                }
            }
            Button { class: "phone-tool-close", r#type: "button", aria_label: "Close {name}", disabled: running,
                title: if running { Some("Stop the shell to close this tab") } else { None },
                onpointerdown: move |event: PointerEvent| event.stop_propagation(),
                onclick: move |_| { if !gate.swallowed() { on_remove.call(()); } },
                PhoneIcon { name: "x" }
            }
        }
    }
}

/// More: only the rare things for the tool on screen.
#[component]
pub(super) fn MoreSheet(
    app: Signal<AppState>,
    entry: state::Entry,
    context: Contexts,
    busy: Vec<u64>,
    editor: bool,
    on_close: EventHandler<()>,
) -> Element {
    let gate = use_sheet_gate();
    let web = try_use_context::<super::Web>();
    let browser_menu = web.and_then(|web| (web.menu)()).filter(|menu| {
        !editor
            && entry.tool() == Some(Tool::Browser)
            && (menu.pane, menu.tab) == (entry.id, entry.active)
    });
    let stores = use_context::<Stores>();
    let clipboard = try_use_context::<crate::platform::clipboard::Clipboard>();
    let sheet_id = format!("phone-tools-more-sheet-{}", entry.id);
    use_hook({
        let sheet_id = sheet_id.clone();
        move || crate::primitives::focus::request(&sheet_id)
    });
    let tab = entry.tab(entry.active).cloned();
    let editor_tab = if editor {
        crate::features::projects::editor::showing(&app.read())
    } else {
        None
    };
    let url = tab
        .as_ref()
        .filter(|tab| !editor && tab.tool == Some(Tool::Browser))
        .map(|tab| tab.browser.url.clone())
        .filter(|url| !url.is_empty() && url != "about:blank");
    let name = match &tab {
        _ if editor => "Editor".to_owned(),
        Some(tab) if tab.tool.is_some_and(|tool| tool != Tool::Browser) => tab.label(),
        _ => "tab".to_owned(),
    };
    let running = !editor && busy.contains(&entry.active);
    let scope = entry.scope.clone();
    let pane = entry.id;
    let active_tab = entry.active;
    rsx! {
        Sheet { label: "More", gate, id: sheet_id, variant: "tools", on_close,
            Div { class: "phone-tool-actions",
                if let Some(url) = url {
                    if let Some(clipboard) = clipboard {
                        Button { r#type: "button",
                            onclick: { let url = url.clone(); move |_| {
                                if gate.swallowed() { return; }
                                on_close.call(());
                                let write = clipboard.write(url.clone());
                                spawn(async move {
                                    let status = if write.await.is_ok() { "Link copied" } else { "Could not copy the link" };
                                    let mut app = app;
                                    app.write().ui.shortcut_status = Some(status.into());
                                    crate::features::shortcuts::clear_shortcut_status(app);
                                });
                            } },
                            PhoneIcon { name: "copy" }
                            "Copy link"
                        }
                    }
                    Anchor { href: "{url}", target: "_blank", rel: "noopener noreferrer",
                        onclick: move |_| on_close.call(()),
                        PhoneIcon { name: "external" }
                        "Open in system browser"
                    }
                }
                if let Some(menu) = browser_menu {
                    for (action, label, icon, visible) in [
                        (super::WebAction::Keyboard, "Page keyboard", "keyboard", menu.running),
                        (super::WebAction::Settings, "Browser settings", "more", true),
                        (super::WebAction::TakeControl, "Take control", "hand", menu.needs_take),
                    ] {
                        if visible {
                            Button { r#type: "button",
                                onclick: { let scope = scope.clone(); move |_| {
                                    if gate.swallowed() { return; }
                                    if web.is_some_and(|web| web.request(&app.peek(), &scope, pane, active_tab, action)) {
                                        on_close.call(());
                                    }
                                } },
                                PhoneIcon { name: icon }
                                "{label}"
                            }
                        }
                    }
                }
                Button { r#type: "button", disabled: running,
                    title: if running { Some("Stop the shell to close this tab") } else { None },
                    onclick: move |_| {
                        if gate.swallowed() || !scope.current(&app.peek()) { return; }
                        on_close.call(());
                        match editor_tab {
                            Some(id) => crate::features::projects::editor::close_tab(app, id),
                            None if !editor => close_tab(app, &stores, &context, &scope, pane, active_tab),
                            None => {}
                        }
                    },
                    PhoneIcon { name: "x" }
                    "Close {name}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_sideways_drag_closes_a_short_one_springs_back_and_vertical_drags_scroll() {
        let mut slide = Slide::default();
        slide.down(1, 100.0, 100.0);
        slide.moved(1, 230.0, 104.0);
        assert!(slide.dragging);
        assert_eq!(slide.up(1, 300.0, false), Some(1.0), "past 35 % closes");
        assert!(slide.swallow, "the click that ends a drag is swallowed");

        slide.down(1, 100.0, 100.0);
        slide.moved(1, 40.0, 100.0);
        assert_eq!(slide.up(1, 300.0, false), None, "a short drag springs back");

        slide.down(1, 100.0, 100.0);
        slide.moved(1, -20.0, 100.0);
        assert_eq!(slide.up(1, 300.0, false), Some(-1.0), "either side");

        slide.down(1, 100.0, 100.0);
        slide.moved(1, 104.0, 130.0);
        slide.moved(1, 300.0, 130.0);
        assert!(!slide.dragging, "down first is a scroll");
        assert_eq!(slide.up(1, 300.0, false), None);
        assert!(!slide.swallow, "a tap still opens the row");

        slide.down(1, 100.0, 100.0);
        slide.moved(1, 250.0, 100.0);
        assert_eq!(
            slide.up(1, 300.0, true),
            None,
            "a cancelled drag springs back"
        );
        assert_eq!(
            slide.up(2, 300.0, false),
            None,
            "another finger does not end it"
        );
    }

    #[test]
    fn rows_name_each_tab_with_where_it_is() {
        let scope = Scope {
            runtime_id: "runtime".into(),
            principal_id: "owner".into(),
            chat_id: 1,
            project_directory_id: None,
            owner: None,
        };
        let mut state = AppState::default();
        let entry = state.workspace.ensure(scope);
        let web = entry.add(Tool::Browser).unwrap();
        entry.add(Tool::Browser);
        entry.add(Tool::Terminal);
        entry
            .tabs
            .iter_mut()
            .find(|tab| tab.id == web)
            .unwrap()
            .browser = web_tabs::Page {
            title: "Web browser - Wikipedia".into(),
            url: "https://en.wikipedia.org/wiki/Web_browser".into(),
            ..Default::default()
        };
        let entry = entry.clone();
        let rows = rows(&state, &entry, false);
        let shown: Vec<_> = rows
            .iter()
            .map(|row| {
                (
                    row.name.as_str(),
                    row.detail.as_str(),
                    row.icon,
                    row.current,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                (
                    "Web browser - Wikipedia",
                    "en.wikipedia.org/wiki/Web_browser",
                    "globe",
                    false
                ),
                ("New tab", "", "globe", false),
                ("Terminal", "", "terminal", true),
            ]
        );
    }
}
