use super::*;
use gpui::{AppContext, TestAppContext};

fn session() -> Session {
    Session {
        connection: kanto_client::http::HttpConnection::new("http://localhost:9", "test")
            .unwrap()
            .into(),
        runtime_id: "test".into(),
    }
}

fn agent(id: &str) -> StoredAgent {
    StoredAgent {
        id: id.into(),
        name: id.into(),
        description: String::new(),
        icon: String::new(),
        provider: String::new(),
        model: String::new(),
        default_thinking_variant: String::new(),
        prompt: "saved".into(),
        is_main_agent: true,
        is_subagent: true,
        tools: None,
        tail: None,
        model_selection: None,
    }
}

#[gpui::test]
fn agents_settings_populated_list_and_editor_render(cx: &mut TestAppContext) {
    let page = cx.add_window(|_, cx| {
        let trail = cx.new(|_| Trail::default());
        AgentsPage::new(session(), trail, cx)
    });
    page.update(cx, |page, window, cx| {
        page.show(
            Configuration {
                revision: 1,
                agents: vec![agent("a"), agent("b")],
                ..Default::default()
            },
            cx,
        );
        let _ = page.render(window, cx);
        page.open("a", cx);
        let _ = page.render(window, cx);
        page.close(cx);
        assert!(page.editor.is_none());
        assert_eq!(page.agents.len(), 2);
        let _ = page.render(window, cx);
    })
    .unwrap();
}

#[gpui::test]
fn subagent_switch_shows_and_hides_description(cx: &mut TestAppContext) {
    let page = cx.new(|cx| {
        let trail = cx.new(|_| Trail::default());
        AgentsPage::new(session(), trail, cx)
    });
    page.update(cx, |page, cx| {
        page.agents = vec![StoredAgent {
            is_subagent: false,
            ..agent("a")
        }];
        page.open("a", cx);
        let visible = |page: &AgentsPage| {
            AgentsPage::description_input(page.editor.as_ref().unwrap(), &page.agents[0]).is_some()
        };
        assert!(!visible(page));
        page.toggle_subagent(cx);
        assert!(visible(page));
        page.toggle_subagent(cx);
        assert!(!visible(page));
    });
}

#[gpui::test]
fn text_drafts_survive_switching_closing_and_a_late_save(cx: &mut TestAppContext) {
    let page = cx.new(|cx| {
        let trail = cx.new(|_| Trail::default());
        AgentsPage::new(session(), trail, cx)
    });
    page.update(cx, |page, cx| {
        page.show(
            Configuration {
                revision: 1,
                agents: vec![agent("a"), agent("b")],
                ..Default::default()
            },
            cx,
        );
        page.open("a", cx);
        page.editor
            .as_ref()
            .unwrap()
            .prompt
            .update(cx, |input, cx| input.set_text("A draft\n", cx));
        page.open("b", cx);
        page.editor
            .as_ref()
            .unwrap()
            .description
            .update(cx, |input, cx| input.set_text("B draft", cx));
        page.close(cx);
        page.open("a", cx);
        assert_eq!(
            page.editor.as_ref().unwrap().prompt.read(cx).text(),
            "A draft\n"
        );
        assert_eq!(page.agents[1].description, "B draft");
        page.flush_editor(cx);
        let submitted = page.agents.clone();
        page.editor
            .as_ref()
            .unwrap()
            .prompt
            .update(cx, |input, cx| input.set_text("newer\ninstructions", cx));
        page.with_selected(|agent| agent.is_main_agent = false, cx);
        page.on_saved(
            Configuration {
                revision: 2,
                agents: submitted.clone(),
                ..Default::default()
            },
            &submitted,
            cx,
        );
        assert_eq!(
            page.editor.as_ref().unwrap().prompt.read(cx).text(),
            "newer\ninstructions"
        );
        assert_eq!(page.agents[0].prompt, "newer\ninstructions");
        assert!(!page.agents[0].is_main_agent);
        assert!(page.working_list_edited());
        assert_eq!(page.saved.as_ref().unwrap().revision, 2);
    });
}

#[gpui::test]
fn tail_edits_validate_and_survive_switching_and_late_saves(cx: &mut TestAppContext) {
    let page = cx.new(|cx| {
        let trail = cx.new(|_| Trail::default());
        AgentsPage::new(session(), trail, cx)
    });
    page.update(cx, |page, cx| {
        page.show(
            Configuration {
                revision: 1,
                agents: vec![agent("a"), agent("b")],
                ..Default::default()
            },
            cx,
        );
        page.open("a", cx);
        page.with_selected(|agent| agent.tail = Some(TailFile::default()), cx);
        let editor = page.editor.as_ref().unwrap();
        editor
            .tail_path
            .update(cx, |input, cx| input.set_text("notes/context.md", cx));
        editor
            .tail_every
            .update(cx, |input, cx| input.set_text("7", cx));
        assert!(page.validate_tail(cx).is_ok());
        page.open("b", cx);
        assert_eq!(
            page.agents[0].tail,
            Some(TailFile {
                path: "notes/context.md".into(),
                every_turns: 7
            })
        );
        page.open("a", cx);
        page.editor
            .as_ref()
            .unwrap()
            .tail_every
            .update(cx, |input, cx| input.set_text("not a number", cx));
        assert!(page.validate_tail(cx).is_err());
        page.close(cx);
        assert!(page.editor.is_some());
        assert_eq!(
            page.editor.as_ref().unwrap().tail_every.read(cx).text(),
            "not a number"
        );
        page.editor
            .as_ref()
            .unwrap()
            .tail_every
            .update(cx, |input, cx| input.set_text("1001", cx));
        assert!(page.validate_tail(cx).is_err());
        page.editor
            .as_ref()
            .unwrap()
            .tail_every
            .update(cx, |input, cx| input.set_text("8", cx));
        page.flush_editor(cx);
        let submitted = page.agents.clone();
        page.with_selected(|agent| agent.tools = Some(vec!["file_read".into()]), cx);
        page.on_saved(
            Configuration {
                revision: 2,
                agents: submitted.clone(),
                ..Default::default()
            },
            &submitted,
            cx,
        );
        assert_eq!(page.agents[0].tools, Some(vec!["file_read".into()]));
        assert!(page.working_list_edited());
    });
}

#[gpui::test]
fn pool_selection_keeps_alias_revision_and_survives_late_save(cx: &mut TestAppContext) {
    use kanto_contracts::providers::pools::{AliasDraft, PoolDraft};
    let page = cx.new(|cx| {
        let trail = cx.new(|_| Trail::default());
        AgentsPage::new(session(), trail, cx)
    });
    page.update(cx, |page, cx| {
        page.show(
            Configuration {
                revision: 1,
                agents: vec![agent("a")],
                ..Default::default()
            },
            cx,
        );
        let pools = vec![PoolView {
            id: "pool".into(),
            revision: 7,
            retired: false,
            default_provider: None,
            configuration: PoolDraft {
                label: "Research".into(),
                aliases: vec![AliasDraft {
                    id: Some("alias".into()),
                    slug: "opus".into(),
                    label: "Opus".into(),
                    declared_identity: "opus".into(),
                    requirements: Default::default(),
                    targets: vec![],
                }],
                ..Default::default()
            },
        }];
        page.finish_catalog_refresh(None, Some(pools), cx);
        page.open("a", cx);
        let submitted = page.agents.clone();
        let selection = ModelSelection::PoolAlias {
            pool_id: "pool".into(),
            alias_id: "alias".into(),
            revision: 7,
        };
        page.with_selected(
            |agent| {
                agent.provider.clear();
                agent.model.clear();
                agent.model_selection = Some(selection.clone());
            },
            cx,
        );
        assert_eq!(
            page.selected_model_label(&page.agents[0]),
            "Research · Opus"
        );
        page.close(cx);
        page.on_saved(
            Configuration {
                revision: 2,
                agents: submitted.clone(),
                ..Default::default()
            },
            &submitted,
            cx,
        );
        assert_eq!(page.agents[0].model_selection, Some(selection));
        assert!(page.working_list_edited());
        page.finish_catalog_refresh(None, Some(vec![]), cx);
        assert_eq!(
            page.selected_model_label(&page.agents[0]),
            "Research · Opus"
        );
    });
}

#[gpui::test]
fn dirty_agents_keep_the_original_revision_on_reload(cx: &mut TestAppContext) {
    let page = cx.new(|cx| {
        let trail = cx.new(|_| Trail::default());
        AgentsPage::new(session(), trail, cx)
    });
    page.update(cx, |page, cx| {
        let saved = Configuration {
            revision: 1,
            agents: vec![agent("a")],
            ..Default::default()
        };
        page.show(saved.clone(), cx);
        page.open("a", cx);
        page.with_selected(|agent| agent.is_main_agent = false, cx);
        let mut newer = saved;
        newer.revision = 2;
        newer.agents[0].tools = Some(vec![]);
        newer.agents.push(agent("new"));
        page.show(newer, cx);
        assert_eq!(page.saved.as_ref().unwrap().revision, 1);
        assert!(!page.agents[0].is_main_agent);
    });
}

#[gpui::test]
fn failed_agent_reads_leave_catalogs_and_draft_untouched(cx: &mut TestAppContext) {
    let page = cx.new(|cx| {
        let trail = cx.new(|_| Trail::default());
        AgentsPage::new(session(), trail, cx)
    });
    page.update(cx, |page, cx| {
        page.show(
            Configuration {
                agents: vec![agent("a")],
                ..Default::default()
            },
            cx,
        );
        page.open("a", cx);
        page.with_selected(|agent| agent.is_main_agent = false, cx);
        page.catalogs.push(AccountCatalog {
            provider_id: "custom".into(),
            account_id: "saved".into(),
            revision: 1,
            models: vec![],
            usage: None,
        });
        page.finish_reload(Err("private details".into()), cx);
        page.finish_catalog_refresh(None, None, cx);
        assert!(page.working_list_edited());
        assert_eq!(page.catalogs[0].account_id, "saved");
        assert_eq!(page.message, None);
        assert_eq!(page.add_error, None);
    });
}

#[gpui::test]
fn rejected_agent_save_keeps_dirty_edits_and_shows_one_message(cx: &mut TestAppContext) {
    let page = cx.new(|cx| {
        let trail = cx.new(|_| Trail::default());
        AgentsPage::new(session(), trail, cx)
    });
    page.update(cx, |page, cx| {
        page.show(
            Configuration {
                agents: vec![agent("a")],
                ..Default::default()
            },
            cx,
        );
        page.open("a", cx);
        page.with_selected(|agent| agent.is_main_agent = false, cx);
        let submitted = page.agents.clone();
        page.finish_save(Err("private details".into()), &submitted, cx);
        assert_eq!(page.agents, submitted);
        assert!(page.working_list_edited());
        assert_eq!(
            page.message,
            Some((false, "Couldn't save the agent. Try again.".into()))
        );
        assert_eq!(page.add_error, None);
    });
}

#[gpui::test]
fn subtitles_identify_the_default_and_subagent_model(cx: &mut TestAppContext) {
    let page = cx.new(|cx| {
        let trail = cx.new(|_| Trail::default());
        AgentsPage::new(session(), trail, cx)
    });
    page.update(cx, |page, _| {
        let default = agent("coding");
        let mut subagent = agent("reviewer");
        subagent.is_main_agent = false;
        subagent.model = "review-model".into();
        page.agents = vec![default.clone(), subagent.clone()];
        assert_eq!(page.agent_meta(&default), "Default");
        assert_eq!(page.agent_meta(&subagent), "Subagent · review-model");
    });
}
