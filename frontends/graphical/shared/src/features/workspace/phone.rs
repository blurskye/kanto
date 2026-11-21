//! The phone tools frame, after the design mock's PhoneTools: where you are on
//! top (a website's address pill, or a plain title), one bottom bar, and bottom
//! sheets for the open tools and the rare actions. Tool readers stay in Pane;
//! the browser draws its own address pill.
use super::*;
use crate::primitives::controls::Nav;

mod icons;
mod sheets;

pub(super) use icons::PhoneIcon;

/// Actions lent by the exact browser pane/tab on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum WebAction {
    Back,
    Forward,
    Keyboard,
    Settings,
    TakeControl,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct WebMenu {
    pub(crate) pane: u64,
    pub(crate) tab: u64,
    pub(crate) running: bool,
    pub(crate) needs_take: bool,
}

/// The browser on screen lends the bottom bar navigation and More actions.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Web {
    /// The browser tab whose page takes keys now.
    pub(crate) ready: Signal<Option<(u64, u64)>>,
    pub(crate) menu: Signal<Option<WebMenu>>,
    /// An action asked of that pane and tab.
    pub(crate) asked: Signal<Option<(u64, u64, WebAction)>>,
}

impl Web {
    /// Recheck the captured selection at the click, not just when the menu rendered.
    pub(crate) fn request(
        mut self,
        app: &AppState,
        scope: &Scope,
        pane: u64,
        tab: u64,
        action: WebAction,
    ) -> bool {
        if !scope.current(app)
            || !app.workspace.get(scope).is_some_and(|entry| {
                entry.open
                    && entry.id == pane
                    && entry.active == tab
                    && entry.tool() == Some(Tool::Browser)
            })
        {
            return false;
        }
        self.asked.set(Some((pane, tab, action)));
        true
    }
}

pub(super) fn use_web() -> Web {
    use_context_provider(|| Web {
        ready: Signal::new(None),
        menu: Signal::new(None),
        asked: Signal::new(None),
    })
}

/// What a tab is called on the phone: a website without an address is a New tab.
fn tab_name(tab: &state::Tab) -> String {
    match tab.tool {
        Some(Tool::Browser) if tab.browser.url.is_empty() || tab.browser.url == "about:blank" => {
            "New tab".into()
        }
        _ => tab.label(),
    }
}

/// An address as the phone shows it: no `https://`, no trailing slash.
pub(crate) fn shown_url(url: &str) -> &str {
    let short = url.strip_prefix("https://").unwrap_or(url);
    short.strip_suffix('/').unwrap_or(short)
}

/// The top of every tool but a website and the Editor: its name, and on a
/// terminal what it may do on its computer.
#[component]
pub(super) fn Top(
    entry: state::Entry,
    #[props(default)] on_terminal_controls: EventHandler<()>,
) -> Element {
    let tab = entry.tab(entry.active).cloned();
    if tab
        .as_ref()
        .is_some_and(|tab| tab.tool == Some(Tool::Browser))
    {
        return rsx! {};
    }
    let title = match &tab {
        Some(tab) if tab.tool.is_some() => tab_name(tab),
        _ => "Open a tool".into(),
    };
    rsx! {
        header { class: "phone-tool-top phone-tool-title",
            h2 { "{title}" }
            if entry.tool() == Some(Tool::Terminal) {
                Button { class: "phone-tool-badge", r#type: "button", aria_label: "Terminal access",
                    title: "This terminal can do anything your computer account can: files, network and programs.",
                    onclick: move |_| on_terminal_controls.call(()),
                    PhoneIcon { name: "shield-alert" }
                    span { "Full access" }
                }
            }
        }
    }
}

/// The New tab page: what to open. Nothing starts until a choice is made.
#[component]
pub(super) fn Surfaces(
    app: Signal<AppState>,
    scope: Scope,
    context: Contexts,
    active: bool,
    composing: bool,
) -> Element {
    rsx! {
        Div { class: "phone-surfaces", role: "group", aria_labelledby: "phone-surfaces-title",
            h2 { id: "phone-surfaces-title", "Open a surface" }
            for choice in sheets::CHOICES {
                {
                    let scope = scope.clone();
                    let available = choice.available(&context);
                    rsx! {
                        Button { key: "{choice.label()}", r#type: "button", disabled: !active || composing || !available,
                            title: if available { None } else { context.launch_note(choice.tool()) },
                            onclick: move |_| {
                                if active && !composing && scope.current(&app.peek()) { choice.open(app, &scope); }
                            },
                            PhoneIcon { name: choice.icon() }
                            span { "{choice.label()}" }
                                if let Some(hint) = context.launch_note(choice.tool()) { small { class: "workspace-launch-hint", "{hint}" } }
                        }
                    }
                }
            }
        }
    }
}

/// The phone's bottom bar on every tool, in fixed places: the chat, Back and
/// Forward on a website, the open tools with their count, and More.
#[component]
pub(super) fn Bar(
    app: Signal<AppState>,
    entry: state::Entry,
    active: bool,
    context: Contexts,
    busy: Vec<u64>,
    composing: bool,
    /// Drawn under the Editor, which is its own screen on a phone.
    #[props(default)]
    editor: bool,
) -> Element {
    let mut tools = use_signal(|| false);
    let mut more = use_signal(|| false);
    let web = try_use_context::<Web>();
    let switch_id = format!("phone-tools-switch-{}", entry.id);
    let more_id = format!("phone-tools-more-{}", entry.id);
    use_effect(use_reactive!(|active| {
        if !active {
            tools.set(false);
            more.set(false);
        }
    }));
    let rows = sheets::rows(&app.read(), &entry, editor);
    let count = rows
        .len()
        .saturating_sub(entry.tabs.iter().filter(|tab| tab.tool.is_none()).count());
    let browser = (!editor && entry.tool() == Some(Tool::Browser)).then_some(entry.active);
    let ready =
        browser.is_some_and(|tab| web.is_some_and(|web| (web.ready)() == Some((entry.id, tab))));
    let back_scope = entry.scope.clone();
    let disabled = !active || composing;
    let nav_scope = entry.scope.clone();
    let pane = entry.id;
    let nav = use_callback(move |forward: bool| {
        if let (Some(tab), Some(web)) = (browser, web) {
            web.request(
                &app.peek(),
                &nav_scope,
                pane,
                tab,
                if forward {
                    WebAction::Forward
                } else {
                    WebAction::Back
                },
            );
        }
    });
    rsx! {
        style { dangerous_inner_html: include_str!("phone.css") }
        Nav { class: "phone-tool-bar", aria_label: "Tools panel",
            Button { r#type: "button", aria_label: "Back to chat", disabled,
                onclick: move |_| {
                    if editor { crate::features::projects::editor::show_chat(app); }
                    close(app, &back_scope);
                },
                PhoneIcon { name: "chat" }
            }
            if browser.is_some() {
                Button { r#type: "button", aria_label: "Back", disabled: disabled || !ready, onclick: move |_| nav.call(false),
                    PhoneIcon { name: "back" }
                }
                Button { r#type: "button", aria_label: "Forward", disabled: disabled || !ready, onclick: move |_| nav.call(true),
                    PhoneIcon { name: "forward" }
                }
            } else {
                span {}
                span {}
            }
            if count > 0 {
                Button { id: switch_id.clone(), r#type: "button", aria_label: if count == 1 { "Tools, 1 open".to_string() } else { format!("Tools, {count} open") },
                    aria_haspopup: "dialog", aria_expanded: tools().to_string(), disabled,
                    onclick: move |_| tools.set(true),
                    span { class: "phone-tool-count", if count > 99 { "99+" } else { "{count}" } }
                }
                Button { id: more_id.clone(), r#type: "button", aria_label: "More", aria_haspopup: "dialog", aria_expanded: more().to_string(), disabled,
                    onclick: move |_| more.set(true),
                    PhoneIcon { name: "more" }
                }
            }
        }
        if tools() {
            sheets::ToolsSheet { app, entry: entry.clone(), rows, context: context.clone(), busy: busy.clone(), active, editor,
                on_close: move |_| {
                    tools.set(false);
                    crate::primitives::focus::request(&switch_id);
                },
            }
        }
        if more() {
            sheets::MoreSheet { app, entry: entry.clone(), context, busy, editor,
                on_close: move |_| {
                    more.set(false);
                    crate::primitives::focus::request(&more_id);
                },
            }
        }
    }
}

#[cfg(test)]
mod dismissal_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> Scope {
        Scope {
            runtime_id: "runtime".into(),
            principal_id: "owner".into(),
            chat_id: 1,
            project_directory_id: None,
            owner: None,
        }
    }

    #[test]
    fn the_new_tab_page_offers_the_four_tools_in_design_order() {
        fn fixture() -> Element {
            let app = use_signal(AppState::default);
            rsx! { Surfaces { app, scope: scope(), context: Contexts::default(), active: true, composing: false } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        let labels = ["Browser", "Terminal", "Editor", "Subagents"]
            .map(|label| html.find(&format!("<span>{label}</span>")).unwrap());
        assert!(labels.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(html.matches("<button").count(), 4);
        // Terminal and Editor need a project.
        assert_eq!(html.matches("disabled").count(), 2);
        assert!(!html.contains("Workflows"));
        assert!(!html.contains("Media"));
    }

    #[test]
    fn browser_actions_route_only_to_the_current_open_pane_and_tab() {
        fn fixture() -> Element {
            let mut state = AppState::default();
            state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
                runtime_id: "a".repeat(32),
                principal_id: "owner".into(),
                session_id: "b".repeat(64),
            });
            let scope = Scope::capture(&state).unwrap();
            let entry = state.workspace.ensure(scope.clone());
            entry.open = true;
            let tab = entry.add(Tool::Browser).unwrap();
            let pane = entry.id;
            let mut web = use_web();
            for action in [
                WebAction::Keyboard,
                WebAction::Settings,
                WebAction::TakeControl,
            ] {
                assert!(web.request(&state, &scope, pane, tab, action));
                assert_eq!(*web.asked.peek(), Some((pane, tab, action)));
                web.asked.set(None);
                assert!(!web.request(&state, &scope, pane + 1, tab, action));
            }
            state.workspace.get_mut(&scope).unwrap().add(Tool::Browser);
            assert!(!web.request(&state, &scope, pane, tab, WebAction::TakeControl));
            assert!(web.asked.peek().is_none());
            rsx! {}
        }
        VirtualDom::new(fixture).rebuild_in_place();
    }

    #[test]
    fn addresses_drop_the_scheme_and_the_trailing_slash() {
        assert_eq!(
            shown_url("https://en.wikipedia.org/wiki/Web_browser"),
            "en.wikipedia.org/wiki/Web_browser"
        );
        assert_eq!(shown_url("https://example.com/"), "example.com");
        assert_eq!(shown_url("http://example.com/a"), "http://example.com/a");
    }

    fn frame(tool: Option<Tool>) -> String {
        fn fixture(tool: Option<Tool>) -> Element {
            crate::primitives::focus::provide();
            let mut app = use_signal(AppState::default);
            let editor = use_signal(EditorStore::default);
            let terminal = use_signal(TerminalStore::default);
            let epoch = use_memo(|| 0);
            use_context_provider(|| Stores {
                editor,
                terminal,
                epoch,
                next_epoch: Rc::new(Cell::new(0)),
            });
            use_web();
            let entry = {
                let mut state = app.write();
                let entry = state.workspace.ensure(scope());
                match tool {
                    Some(tool) => {
                        entry.add(tool);
                    }
                    None => entry.launcher(),
                }
                entry.clone()
            };
            rsx! {
                Top { entry: entry.clone() }
                Bar { app, entry, active: true, context: Contexts::default(), busy: vec![], composing: false }
            }
        }
        let mut dom = VirtualDom::new_with_props(fixture, tool);
        dom.rebuild_in_place();
        dioxus::ssr::render(&dom)
    }

    #[test]
    fn one_frame_a_title_or_nothing_on_top_and_one_bottom_bar() {
        let terminal = frame(Some(Tool::Subagents));
        assert!(terminal.contains("<h2>Subagents</h2>"), "{terminal}");
        assert!(terminal.contains("aria-label=\"Back to chat\""));
        assert!(terminal.contains("aria-label=\"Tools, 1 open\""));
        assert!(terminal.contains("aria-label=\"More\""));
        // Back and Forward belong to a website only.
        assert!(!terminal.contains("aria-label=\"Back\""));
        for gone in ["← Back", "Switch tool", "Cancel"] {
            assert!(!terminal.contains(gone), "{gone}");
        }

        let web = frame(Some(Tool::Browser));
        assert!(
            !web.contains("class=\"phone-tool-top phone-tool-title\""),
            "the browser draws its own address pill"
        );
        assert!(web.contains("aria-label=\"Back\""));
        assert!(web.contains("aria-label=\"Forward\""));

        let launcher = frame(None);
        assert!(launcher.contains("<h2>Open a tool</h2>"));
    }

    #[test]
    fn a_terminal_says_it_has_full_access() {
        fn fixture() -> Element {
            let mut app = use_signal(AppState::default);
            let entry = {
                let mut state = app.write();
                let entry = state.workspace.ensure(scope());
                entry.push(Some(Tool::Terminal));
                let id = entry.tabs[0].id;
                entry.select(id);
                entry.clone()
            };
            rsx! { Top { entry } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("<h2>Terminal</h2>"));
        assert!(html.contains("Full access"));
        assert!(html.contains("aria-label=\"Terminal access\""));
    }
}
