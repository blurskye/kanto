//! The wide Agents page: rows, the agent's own page and its route.
use super::desktop::{group_on, set_group, AgentsView, TOOL_GROUPS};
use super::state::{agent_from_store, AgentsPage};
use super::*;
use kanto_contracts::configuration::{Configuration, StoredAgent};

fn stored(id: &str, name: &str, main: bool, sub: bool, model: &str) -> StoredAgent {
    StoredAgent {
        tools: None,
        id: id.into(),
        name: name.into(),
        is_main_agent: main,
        is_subagent: sub,
        description: String::new(),
        icon: "agent".into(),
        provider: if model.is_empty() {
            String::new()
        } else {
            "gone".into()
        },
        model: model.into(),
        model_selection: None,
        default_thinking_variant: "Default".into(),
        prompt: String::new(),
        tail: None,
    }
}

fn render(item: Option<String>) -> String {
    fn scene(item: Option<String>) -> Element {
        let app = use_signal(|| {
            let mut s = AppState::default();
            let agents = vec![
                stored("coding", "Sisyphus", true, false, ""),
                stored("atlas", "Atlas", false, true, "retired-model"),
                stored("idle", "Idle", false, false, ""),
            ];
            s.configuration = Some(Configuration {
                agents: agents.clone(),
                ..Default::default()
            });
            s.agents.items = agents.into_iter().map(agent_from_store).collect();
            s
        });
        let page = use_signal(AgentsPage::default);
        rsx! { AgentsView { app, page, active: true, item, on_open: move |_| {}, on_close: move |_| {} } }
    }
    let mut dom = VirtualDom::new_with_props(scene, item);
    dom.rebuild_in_place();
    dioxus::ssr::render(&dom)
}

#[test]
fn list_rows_show_the_default_roles_and_only_problems() {
    let html = render(None);
    for text in [
        "Add agent",
        "Sisyphus",
        "Default",
        "Atlas",
        "Subagent · retired-model",
        "Model unavailable",
        "Idle",
    ] {
        assert!(html.contains(text), "missing {text}: {html}");
    }
    assert!(html.contains("sk-avatar"), "{html}");
    // Nothing unsaved: no save bar, no status line.
    assert!(!html.contains("Unsaved agent changes"), "{html}");
    assert!(!html.contains("Subagents on this machine"), "{html}");
    assert!(!html.contains("<select"), "{html}");
}

#[test]
fn an_agent_opens_as_its_own_page_with_tabs_and_footer() {
    let html = render(Some("coding".into()));
    for text in [
        "General",
        "Model",
        "Instructions",
        "Tools",
        "Name",
        "Use in chats",
        "Use as a subagent",
        "Delete",
        "Duplicate",
        "Cancel",
        "Save",
        "avatar-camera",
    ] {
        assert!(html.contains(text), "missing {text}: {html}");
    }
    // The list is not drawn under the agent's page.
    assert!(!html.contains("Add agent"), "{html}");
    // A main agent has no "When to use it";
    assert!(!html.contains("When to use it"), "{html}");
}

#[test]
fn a_missing_agent_says_so() {
    let html = render(Some("gone".into()));
    assert!(html.contains("This agent no longer exists."), "{html}");
}

#[test]
fn agent_detail_route_opens_the_agents_page_with_the_item() {
    match "/settings/agents/coding".parse::<crate::routes::AppRoute>() {
        Ok(crate::routes::AppRoute::SettingsDetail { section, item }) => {
            assert_eq!((section.as_str(), item.as_str()), ("agents", "coding"));
        }
        _ => panic!("agent detail did not parse"),
    }
    let mut nav = crate::features::settings::Navigation::new("agents", true);
    nav.route("agents", true, false, Some("coding".into()));
    assert_eq!(
        nav.page,
        crate::features::settings::catalog::DesktopPage::Agents
    );
    assert_eq!(nav.item.as_deref(), Some("coding"));
}

#[test]
fn tool_switches_add_and_remove_only_their_group() {
    let edit = TOOL_GROUPS
        .iter()
        .find(|(label, _)| *label == "Edit files")
        .unwrap()
        .1;
    let mut tools = vec!["todo_write".to_owned(), "file_read".to_owned()];
    assert!(!group_on(Some(tools.as_slice()), edit));
    assert!(group_on(None, edit), "no list means every tool");
    set_group(&mut tools, edit, true);
    assert!(group_on(Some(tools.as_slice()), edit));
    set_group(&mut tools, edit, false);
    assert_eq!(tools, vec!["todo_write".to_owned(), "file_read".to_owned()]);
}
