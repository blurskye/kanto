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

fn saved(revision: i64) -> ToolPolicyView {
    ToolPolicyView {
        tools: vec!["command_run".into()],
        revision,
        policy: ToolPolicy {
            internet: true,
            rules: vec![ToolRule {
                tool: "command_run".into(),
                enabled: true,
                granted: false,
                rule: RuleChoice::Allow,
                projects: None,
                paths: Some(vec!["src".into()]),
                programs: None,
                hosts: None,
            }],
        },
    }
}

#[gpui::test]
fn grouped_tools_permissions_and_rule_dialog_render(cx: &mut TestAppContext) {
    let page = cx.add_window(|_, cx| PermissionsPage::new(session(), cx));
    page.update(cx, |page, window, cx| {
        page.apply_saved(saved(1), cx);
        let _ = page.render(window, cx);
        page.permissions_open = true;
        let _ = page.render(window, cx);
        page.permissions_open = false;
        page.editing = Some("command_run".into());
        let _ = page.render(window, cx);
        assert!(!page.rules[0].granted);
        assert_eq!(page.rules[0].paths, Some(vec!["src".into()]));
    })
    .unwrap();
}

#[test]
fn primary_tool_group_uses_web_order_and_keeps_external_rules_separate() {
    assert_eq!(
        MAIN_TOOLS,
        [
            "command_run",
            "file_patch",
            "web_fetch",
            "browser",
            "subagent_start",
            "todo_write"
        ]
    );
    assert!(external_tool("mcp:server:read"));
    assert!(external_tool("extension:files:read"));
    assert!(!external_tool("file_read"));
}

#[gpui::test]
fn edited_restrictions_keep_the_original_revision_on_reload(cx: &mut TestAppContext) {
    let page = cx.new(|cx| PermissionsPage::new(session(), cx));
    page.update(cx, |page, cx| {
        page.apply_saved(saved(1), cx);
        let input = page.lists["command_run"][Restriction::Paths as usize]
            .clone()
            .unwrap();
        input.update(cx, |input, cx| input.set_text("src\ntests", cx));
        page.apply(saved(2), cx);
        assert_eq!(page.base_revision, 1);
        assert_eq!(page.saved.as_ref().unwrap().revision, 2);
        assert_eq!(input.read(cx).text(), "src\ntests");
        assert!(!page.matches_saved(cx));
        page.save(cx);
        page.save(cx);
        assert!(!page.busy);
        assert!(page
            .message
            .as_ref()
            .unwrap()
            .1
            .contains("saved policy changed"));
    });
}

#[gpui::test]
fn discard_restores_the_latest_saved_restrictions(cx: &mut TestAppContext) {
    let page = cx.new(|cx| PermissionsPage::new(session(), cx));
    page.update(cx, |page, cx| {
        page.apply_saved(saved(1), cx);
        page.edit_rule("command_run", |rule| rule.enabled = false, cx);
        let mut newer = saved(2);
        newer.policy.rules[0].paths = Some(vec!["tests".into()]);
        page.apply(newer, cx);
        page.discard(cx);
        assert_eq!(page.base_revision, 2);
        assert!(page.rules[0].enabled);
        assert_eq!(
            page.lists["command_run"][Restriction::Paths as usize]
                .as_ref()
                .unwrap()
                .read(cx)
                .text(),
            "tests"
        );
        assert!(page.matches_saved(cx));
    });
}

#[gpui::test]
fn removing_a_rule_closes_its_editor_and_preserves_other_rules(cx: &mut TestAppContext) {
    let page = cx.new(|cx| PermissionsPage::new(session(), cx));
    page.update(cx, |page, cx| {
        page.apply_saved(saved(1), cx);
        page.add_rule("extension_tool", cx);
        assert_eq!(page.editing.as_deref(), Some("extension_tool"));
        assert!(!page.rules[1].enabled);
        assert!(!page.rules[1].granted);
        page.remove_rule("extension_tool", cx);
        assert!(page.editing.is_none());
        assert_eq!(page.rules, saved(1).policy.rules);
        assert!(!page.lists.contains_key("extension_tool"));
    });
}
