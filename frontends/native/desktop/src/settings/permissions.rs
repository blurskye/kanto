//! Tools & permissions: the rules that enable a tool, allow it within existing permissions, set its
//! approval, and narrow where it may act. Reads and saves use the permission calls the web makes;
//! the labels and the built-in tool list come from the shared tool policy rules.

use super::layout::{
    card, compact_section, empty, outline_button, row, row_icon, row_text, run, segment, switch,
    tall_box,
};
use super::modal::render as modal;
use crate::composer::input::TextInput;
use crate::icons;
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, ClickEvent, Context, Div, Entity, FontWeight, Render, Window};
use kanto_client::connection::ClientError;
use kanto_client::extension_settings::ExtensionSettingsConnection;
use kanto_client::mcp_settings::McpSettingsConnection;
use kanto_client::permissions_settings::PermissionsSettingsConnection;
use kanto_client::providers::ProviderAccountsConnection;
use kanto_contracts::providers::tools::{
    ExportedToolBindingView, UpdateExportedToolBindingRequest,
};
use kanto_contracts::tools::policy::{
    RuleChoice, SaveToolPolicy, ToolPolicy, ToolPolicyView, ToolRule,
};
use kanto_frontend_shared::presentation::tool_policy::{self as rules, Restriction, BUILTIN_TOOLS};
use std::collections::HashMap;

/// The text fields that hold one tool's restriction lists, one entry per line. A restriction has a
/// field only while it is on.
type Lists = [Option<Entity<TextInput>>; 4];

const RULE_CHOICES: [RuleChoice; 2] = [RuleChoice::Allow, RuleChoice::Block];

/// The Tools & permissions page: the saved rules, and the edits made to them.
pub struct PermissionsPage {
    session: Session,
    /// The policy as saved. Its revision is the one a save must name.
    saved: Option<ToolPolicyView>,
    /// The rules as the page edits them. Changes stay here until a save or a discard.
    rules: Vec<ToolRule>,
    lists: HashMap<String, Lists>,
    editing: Option<String>,
    focus: gpui::FocusHandle,
    focus_pending: bool,
    base_revision: i64,
    available: Vec<String>,
    adding: bool,
    permissions_open: bool,
    provider_tools: Vec<ExportedToolBindingView>,
    provider_busy: bool,
    selected_external: Option<String>,
    code_mode_open: bool,
    models: Entity<super::models::ModelsPage>,
    busy: bool,
    confirming: bool,
    message: Option<(bool, String)>,
    error: Option<String>,
}

impl PermissionsPage {
    /// Reads the page's daemon data again. The settings window calls this each time the page opens.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
    }

    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        Self {
            session: session.clone(),
            saved: None,
            rules: Vec::new(),
            lists: HashMap::new(),
            editing: None,
            focus: cx.focus_handle(),
            focus_pending: false,
            base_revision: 0,
            available: Vec::new(),
            adding: false,
            permissions_open: false,
            provider_tools: Vec::new(),
            provider_busy: false,
            selected_external: None,
            code_mode_open: false,
            models: cx.new(|cx| super::models::ModelsPage::new(session.clone(), cx)),
            busy: false,
            confirming: false,
            message: None,
            error: None,
        }
    }

    fn list_texts(&self, cx: &gpui::App) -> HashMap<String, [Option<String>; 4]> {
        self.lists
            .iter()
            .map(|(tool, inputs)| {
                (
                    tool.clone(),
                    std::array::from_fn(|index| {
                        inputs[index]
                            .as_ref()
                            .map(|input| input.read(cx).text().to_owned())
                    }),
                )
            })
            .collect()
    }

    /// Reads the saved policy.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        run(
            cx,
            async move { connection.exported_tools().await.map_err(|e| e.to_string()) },
            |page, result, cx| {
                match result {
                    Ok(tools) => page.provider_tools = tools,
                    Err(error) => {
                        page.error = Some(format!("Couldn't load tool connections: {error}"))
                    }
                }
                cx.notify();
            },
        );
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                let view = connection
                    .load_tool_policy()
                    .await
                    .map_err(|error| error.to_string())?;
                let mut available = Vec::new();
                let mut after = None;
                loop {
                    let page = connection
                        .list_extensions(after.clone())
                        .await
                        .map_err(|error| error.to_string())?;
                    for extension in page.items {
                        available.extend(extension.available_tools);
                    }
                    match page.next_after {
                        Some(next) if after.as_ref() != Some(&next) => after = Some(next),
                        _ => break,
                    }
                }
                after = None;
                loop {
                    let page = connection
                        .list_mcp_settings(after.clone())
                        .await
                        .map_err(|error| error.to_string())?;
                    for server in page.items {
                        available.extend(server.tools.into_iter().map(|tool| tool.name));
                    }
                    match page.next_after {
                        Some(next) if after.as_ref() != Some(&next) => after = Some(next),
                        _ => break,
                    }
                }
                available.sort();
                available.dedup();
                Ok::<_, String>((view, available))
            },
            |page, result, cx| {
                match result {
                    Ok((view, available)) => {
                        page.available = available;
                        page.apply(view, cx);
                        page.error = None;
                    }
                    Err(error) => page.error = Some(error),
                }
                cx.notify();
            },
        );
    }

    /// Shows a saved policy as the working copy unless the working copy has unsaved edits. Then the
    /// edits stay, and only the saved policy changes.
    fn apply(&mut self, view: ToolPolicyView, cx: &mut Context<Self>) {
        let edited = match &self.saved {
            Some(_) => !self.matches_saved(cx),
            None => false,
        };
        if edited {
            self.saved = Some(view);
            cx.notify();
        } else {
            self.apply_saved(view, cx);
        }
    }

    /// Whether the working copy still shows the saved policy, rule by rule and list by list.
    fn matches_saved(&self, cx: &Context<Self>) -> bool {
        let Some(saved) = &self.saved else {
            return true;
        };
        if self.rules != saved.policy.rules {
            return false;
        }
        saved.policy.rules.iter().all(|rule| {
            let lists = self.lists.get(&rule.tool);
            Restriction::ALL
                .into_iter()
                .enumerate()
                .all(|(index, restriction)| {
                    let expected =
                        rules::restriction_list(rule, restriction).map(|values| values.join("\n"));
                    let shown = lists
                        .and_then(|lists| lists[index].as_ref())
                        .map(|input| input.read(cx).text().to_owned());
                    expected == shown
                })
        })
    }

    /// Shows a saved policy as the working copy, with a field for each restriction that is on.
    fn apply_saved(&mut self, view: ToolPolicyView, cx: &mut Context<Self>) {
        self.base_revision = view.revision;
        self.rules = view.policy.rules.clone();
        self.lists.clear();
        for rule in &self.rules {
            let mut lists: Lists = [None, None, None, None];
            for (index, restriction) in Restriction::ALL.into_iter().enumerate() {
                if let Some(values) = rules::restriction_list(rule, restriction) {
                    lists[index] = Some(list_input(&values.join("\n"), cx));
                }
            }
            self.lists.insert(rule.tool.clone(), lists);
        }
        self.saved = Some(view);
        self.confirming = false;
        cx.notify();
    }

    /// Changes one rule in the working copy.
    fn edit_rule(
        &mut self,
        tool: &str,
        change: impl FnOnce(&mut ToolRule),
        cx: &mut Context<Self>,
    ) {
        if let Some(rule) = self.rules.iter_mut().find(|rule| rule.tool == tool) {
            change(rule);
        }
        self.message = None;
        self.confirming = false;
        cx.notify();
    }

    /// Turns a restriction on (an empty list, which permits nothing, until entries are typed) or off.
    fn toggle_restriction(
        &mut self,
        tool: &str,
        restriction: Restriction,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        let index = restriction as usize;
        if on {
            self.edit_rule(
                tool,
                |rule| rules::set_restriction(rule, restriction, Some(Vec::new())),
                cx,
            );
            let input = list_input("", cx);
            self.lists
                .entry(tool.to_owned())
                .or_insert([None, None, None, None])[index] = Some(input);
        } else {
            self.edit_rule(
                tool,
                |rule| rules::set_restriction(rule, restriction, None),
                cx,
            );
            if let Some(lists) = self.lists.get_mut(tool) {
                lists[index] = None;
            }
        }
    }

    /// Adds a rule for a tool that has none. It starts disabled and not allowed, as the web does.
    fn add_rule(&mut self, tool: &str, cx: &mut Context<Self>) {
        if self.rules.iter().any(|rule| rule.tool == tool) {
            return;
        }
        self.rules.push(ToolRule {
            tool: tool.to_owned(),
            enabled: false,
            granted: false,
            rule: RuleChoice::Allow,
            projects: None,
            paths: None,
            programs: None,
            hosts: None,
        });
        self.lists.insert(tool.to_owned(), [None, None, None, None]);
        self.adding = false;
        self.editing = Some(tool.to_owned());
        self.focus_pending = true;
        self.message = None;
        self.confirming = false;
        cx.notify();
    }

    /// Removes a tool's rule from the working copy.
    fn remove_rule(&mut self, tool: &str, cx: &mut Context<Self>) {
        self.rules.retain(|rule| rule.tool != tool);
        self.lists.remove(tool);
        self.editing = None;
        self.message = None;
        self.confirming = false;
        cx.notify();
    }

    /// Drops the changes that were not saved.
    fn discard(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.saved.clone() {
            self.apply_saved(view, cx);
            self.message = Some((true, "Discarded the unsaved changes.".to_owned()));
            cx.notify();
        }
    }

    /// The first click asks for a second one. The second saves the policy under its revision.
    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if !self.confirming {
            self.confirming = true;
            self.message = None;
            cx.notify();
            return;
        }
        let Some(saved) = self.saved.as_ref() else {
            return;
        };
        if saved.revision != self.base_revision {
            self.message = Some((false, "The saved policy changed. Your edits were kept. Discard them or compare the saved rules before saving.".to_owned()));
            self.confirming = false;
            cx.notify();
            return;
        }
        let revision = self.base_revision;
        let mut next_rules = self.rules.clone();
        for rule in &mut next_rules {
            let Some(lists) = self.lists.get(&rule.tool) else {
                continue;
            };
            for (index, restriction) in Restriction::ALL.into_iter().enumerate() {
                if let Some(input) = &lists[index] {
                    let typed = input
                        .read(cx)
                        .text()
                        .lines()
                        .map(str::to_owned)
                        .collect::<Vec<_>>();
                    let values = rules::clean_entries(restriction, typed);
                    if let Some(problem) = rules::entries_problem(restriction, &values) {
                        self.confirming = false;
                        self.message = Some((
                            false,
                            format!("{} · {}: {problem}", rule.tool, restriction.label()),
                        ));
                        cx.notify();
                        return;
                    }
                    rules::set_restriction(rule, restriction, Some(values));
                }
            }
        }
        self.busy = true;
        self.confirming = false;
        self.message = None;
        let submitted_rules = self.rules.clone();
        let submitted_lists = self.list_texts(cx);
        let request = SaveToolPolicy {
            expected_revision: revision,
            policy: ToolPolicy {
                rules: next_rules,
                internet: saved.policy.internet,
            },
        };
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                match connection.save_tool_policy(request).await {
                    Ok(view) => Ok(Some(view)),
                    Err(ClientError::Conflict) => Ok(None),
                    Err(error) => Err(error.to_string()),
                }
            },
            move |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(Some(view)) => {
                        if page.rules == submitted_rules && page.list_texts(cx) == submitted_lists {
                            page.apply_saved(view, cx);
                        } else {
                            page.base_revision = view.revision;
                            page.saved = Some(view);
                        }
                        page.message = None;
                    }
                    Ok(None) => {
                        page.message = Some((
                            false,
                            "The saved policy changed. Your edits were kept. Compare the saved rules before saving."
                                .to_owned(),
                        ));
                    }
                    Err(error) => page.message = Some((false, error)),
                }
                cx.notify();
            },
        );
        cx.notify();
    }
}

/// A field for one restriction's entries, one per line.
fn list_input(text: &str, cx: &mut Context<PermissionsPage>) -> Entity<TextInput> {
    let input = cx.new(|cx| TextInput::new(cx, "One entry per line", true, false));
    input.update(cx, |input, cx| input.set_text(text, cx));
    input
}

impl Render for PermissionsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        let mut page = div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(px(24.))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.editing.take().is_some() {
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        if let Some(error) = self.error.clone() {
            page = page.child(note_line(&error, theme.danger));
        }
        page = page
            .child(self.provider_section(theme, cx))
            .child(self.grants(theme, cx));
        if self.permissions_open {
            let mut other = card(theme);
            for (index, tool) in BUILTIN_TOOLS
                .iter()
                .enumerate()
                .filter(|(_, tool)| !MAIN_TOOLS.contains(tool) && !tool.contains("workflow"))
            {
                other = other.child(self.tool_row(index + 100, tool, theme, cx));
            }
            let body = div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(self.enforcement(theme))
                .child(note_line("Other agent tools", theme.muted))
                .child(other);
            page = page.child(modal(
                "Permissions",
                body,
                div(),
                theme,
                window,
                cx,
                |this, cx| {
                    this.permissions_open = false;
                    cx.notify();
                },
            ));
        }
        if self.code_mode_open {
            page = page.child(modal(
                "Codemode",
                self.models.clone(),
                div(),
                theme,
                window,
                cx,
                |this, cx| {
                    this.code_mode_open = false;
                    cx.notify();
                },
            ));
        }
        if let Some((index, rule)) = self.editing.as_ref().and_then(|tool| {
            self.rules
                .iter()
                .enumerate()
                .find(|(_, rule)| &rule.tool == tool)
        }) {
            let footer = outline_button("permissions-done", "Done", theme).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.editing = None;
                    cx.notify();
                },
            ));
            page = page.child(modal(
                &tool_title(&rule.tool),
                self.rule_card(index, rule, theme, cx),
                footer,
                theme,
                window,
                cx,
                |this, cx| {
                    this.editing = None;
                    cx.notify();
                },
            ));
        }
        page
    }
}

impl PermissionsPage {
    fn change_provider_tool(
        &mut self,
        index: usize,
        account_id: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        if self.provider_busy {
            return;
        }
        let Some(tool) = self.provider_tools.get(index) else {
            return;
        };
        if !tool.accounts.iter().any(|a| a.id == account_id) {
            return;
        }
        let request = UpdateExportedToolBindingRequest {
            tool_name: tool.name.clone(),
            expected_account_id: tool.account_id.clone(),
            expected_enabled: tool.enabled,
            account_id,
            enabled,
        };
        self.provider_busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .update_exported_tool(request)
                    .await
                    .map_err(|e| e.to_string())
            },
            |page, result, cx| {
                page.provider_busy = false;
                match result {
                    Ok(tool) => {
                        if let Some(saved) = page
                            .provider_tools
                            .iter_mut()
                            .find(|t| t.provider_id == tool.provider_id && t.name == tool.name)
                        {
                            *saved = tool;
                        }
                    }
                    Err(_) => {
                        page.error = Some("Couldn't save. Try again.".into());
                        page.reload(cx);
                    }
                }
                cx.notify();
            },
        );
    }

    fn provider_section(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut body = card(theme);
        let mut any = false;
        let mut provider = None;
        for (index, tool) in self
            .provider_tools
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.accounts.is_empty() || t.enabled)
        {
            any = true;
            if provider != Some(&tool.provider_id) {
                body = body.child(
                    note_line(&tool.provider_label, theme.muted)
                        .px(px(13.))
                        .py(px(8.)),
                );
                provider = Some(&tool.provider_id);
            }
            let account = tool
                .account_id
                .as_ref()
                .filter(|id| tool.accounts.iter().any(|a| &a.id == *id))
                .cloned()
                .or_else(|| {
                    (tool.account_id.is_none() && tool.accounts.len() == 1)
                        .then(|| tool.accounts[0].id.clone())
                });
            let enabled = tool.enabled;
            let mut controls = div().flex().items_center().gap(px(8.));
            for (i, candidate) in tool.accounts.iter().enumerate() {
                if tool.accounts.len() > 1 || account.is_none() {
                    let id = candidate.id.clone();
                    controls = controls.child(
                        segment(
                            ("provider-tool-account", index * 100 + i),
                            &candidate.label,
                            account.as_ref() == Some(&candidate.id),
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.change_provider_tool(index, id.clone(), enabled, cx)
                            },
                        )),
                    );
                }
            }
            controls = controls.child(
                switch(("provider-tool-toggle", index), enabled, theme)
                    .when(account.is_none() || self.provider_busy, |s| s.opacity(0.5))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(account) = &account {
                            this.change_provider_tool(index, account.clone(), !enabled, cx);
                        }
                    })),
            );
            body = body.child(
                row(theme, false)
                    .child(row_text(&tool.label, &tool.description, theme))
                    .child(controls),
            );
        }
        if !any {
            body = body.child(empty(
                "Connect an account in Providers & accounts to use provider tools.",
                theme,
            ));
        }
        compact_section("Provider tools", div(), body, theme)
    }

    /// The rules, the tools that can take a rule, and the save row.
    fn grants(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div().flex().flex_col().gap(px(24.));
        if self.saved.is_none() {
            return body;
        }
        let mut builtins = card(theme);
        for (index, tool) in MAIN_TOOLS.iter().enumerate() {
            if self
                .saved
                .as_ref()
                .is_some_and(|view| view.tools.iter().any(|id| id == tool))
            {
                builtins = builtins.child(self.tool_row(index, tool, theme, cx));
            }
        }
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .id("about-tool-permissions")
                        .min_h(px(28.))
                        .text_size(px(13.))
                        .text_color(theme.muted)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.permissions_open = true;
                            cx.notify();
                        }))
                        .child("Agent tools"),
                )
                .child(builtins),
        );
        let mut extra = card(theme);
        let mut count = 0;
        for (index, rule) in self
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| external_tool(&rule.tool))
        {
            count += 1;
            extra = extra.child(self.tool_row(BUILTIN_TOOLS.len() + index, &rule.tool, theme, cx));
        }
        if count == 0 {
            extra = extra.child(empty(
                if self.available.is_empty() {
                    "No MCP servers or extensions with tools."
                } else {
                    "No rules. Tools keep their default permissions."
                },
                theme,
            ));
        }
        let choose = outline_button(
            "permission-choose-tool",
            self.selected_external.as_deref().unwrap_or("Choose a tool"),
            theme,
        )
        .w(px(198.))
        .justify_between()
        .child(icons::icon(icons::CHEVRON_DOWN, px(12.), theme.muted))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.adding = !this.adding;
            cx.notify();
        }));
        let add = div().flex().gap(px(8.)).child(choose).child(
            outline_button("permission-add-rule", "＋ Add rule", theme)
                .when(self.selected_external.is_none(), |b| b.opacity(0.5))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(tool) = this.selected_external.take() {
                        this.add_rule(&tool, cx);
                    }
                })),
        );
        body = body.child(compact_section(
            "MCP and extension tools",
            add,
            extra,
            theme,
        ));
        if self.adding {
            let mut choices = div().flex().flex_col().gap(px(6.));
            for (index, tool) in self
                .available
                .iter()
                .filter(|tool| !self.rules.iter().any(|rule| &rule.tool == *tool))
                .enumerate()
            {
                let tool = tool.clone();
                choices =
                    choices.child(outline_button(("add-tool", index), &tool, theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.selected_external = Some(tool.clone());
                            this.adding = false;
                            cx.notify();
                        }),
                    ));
            }
            if self
                .available
                .iter()
                .all(|tool| self.rules.iter().any(|rule| &rule.tool == tool))
            {
                choices = choices.child(note_line(
                    "No other tools available. Add an extension or discover MCP tools first.",
                    theme.muted,
                ));
            }
            body = body.child(choices);
        }
        body = body.child(
            div()
                .id("permissions-code-mode")
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.models.update(cx, |p, cx| p.on_open(cx));
                    this.code_mode_open = true;
                    cx.notify();
                }))
                .child(
                    card(theme).child(
                        row(theme, true)
                            .child(row_icon(icons::CODE, theme))
                            .child(row_text("Codemode", "How the model calls tools", theme))
                            .child(icons::icon(icons::CHEVRON_RIGHT, px(14.), theme.muted)),
                    ),
                ),
        );
        if self.matches_saved(cx) {
            return body;
        }

        let save_label = if self.confirming {
            "Confirm save"
        } else {
            "Save"
        };
        let actions = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(10.))
            .child(
                outline_button("permissions-save", save_label, theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx))),
            )
            .child(
                outline_button("permissions-discard", "Discard changes", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.discard(cx))),
            )
            .child(
                outline_button("permissions-reload", "Compare saved policy", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reload_saved(cx))),
            );
        body = body.child(actions);
        if let Some((ok, text)) = self.message.clone() {
            let ink = if ok { theme.secondary } else { theme.danger };
            body = body.child(note_line(&text, ink));
        }
        body
    }

    fn tool_row(
        &self,
        index: usize,
        tool: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rule = self.rules.iter().find(|rule| rule.tool == tool);
        let enabled = rule.is_none_or(|rule| rule.enabled);
        let toggle_tool = tool.to_owned();
        let open_tool = tool.to_owned();
        let control = switch(("tool-enabled", index), enabled, theme).on_click(cx.listener(
            move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if !this.rules.iter().any(|rule| rule.tool == toggle_tool) {
                    this.add_rule(&toggle_tool, cx);
                    this.editing = None;
                    this.focus_pending = false;
                }
                this.edit_rule(
                    &toggle_tool,
                    |rule| {
                        rule.enabled = !enabled;
                    },
                    cx,
                );
            },
        ));
        let (title, hint, icon) = tool_presentation(tool);
        row(theme, tool == "todo_write")
            .child(row_icon(icon, theme))
            .child(row_text(
                title,
                if hint.is_empty() {
                    tool.to_owned()
                } else {
                    format!("{tool} · {hint}")
                },
                theme,
            ))
            .child(control)
            .id(("permission-tool", index))
            .border_b_1()
            .border_color(theme.line)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.rules.iter().any(|rule| rule.tool == open_tool) {
                    this.add_rule(&open_tool, cx);
                }
                this.editing = Some(open_tool.clone());
                this.focus_pending = true;
                cx.notify();
            }))
    }

    /// One tool's rule: enabled, allowed, approval, its four restrictions, and removal.
    fn rule_card(
        &self,
        index: usize,
        rule: &ToolRule,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tool = rule.tool.clone();
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .py(px(10.))
            .border_b_1()
            .border_color(theme.line)
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(tool.clone()),
            );

        let enabled_tool = tool.clone();
        card = card.child(choice_row(
            "Enabled",
            segment(
                ("enabled", index),
                on_off(rule.enabled),
                rule.enabled,
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.edit_rule(&enabled_tool, |rule| rule.enabled = !rule.enabled, cx)
            })),
            theme,
        ));

        let granted_tool = tool.clone();
        card = card.child(choice_row(
            "Allowed within existing permissions",
            segment(
                ("granted", index),
                on_off(rule.granted),
                rule.granted,
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.edit_rule(&granted_tool, |rule| rule.granted = !rule.granted, cx)
            })),
            theme,
        ));

        let mut choices = div().flex().flex_row().flex_wrap().gap(px(6.));
        for (choice, value) in RULE_CHOICES.into_iter().enumerate() {
            let choice_tool = tool.clone();
            let chip = segment(
                ("rule", index * RULE_CHOICES.len() + choice),
                rules::rule_label(value),
                rule.rule == value,
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.edit_rule(&choice_tool, move |rule| rule.rule = value, cx)
            }));
            choices = choices.child(chip);
        }
        card = card.child(choice_row("Rule", choices, theme));

        for (kind, restriction) in Restriction::ALL.into_iter().enumerate() {
            card = card.child(self.restriction_block(index, kind, restriction, rule, theme, cx));
        }

        let remove_tool = tool.clone();
        card = card.child(self.enforcement(theme));
        card.child(
            outline_button(("remove-rule", index), "Reset to default", theme).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| this.remove_rule(&remove_tool, cx)),
            ),
        )
    }

    /// One restriction: a switch, and while it is on, the field for its entries.
    fn restriction_block(
        &self,
        index: usize,
        kind: usize,
        restriction: Restriction,
        rule: &ToolRule,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let on = rules::restriction_list(rule, restriction).is_some();
        let tool = rule.tool.clone();
        let mut block = div().flex().flex_col().gap(px(6.)).child(choice_row(
            &format!("Restrict {}", restriction.label()),
            segment(("restrict", index * 4 + kind), on_off(on), on, theme).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.toggle_restriction(&tool, restriction, !on, cx)
                },
            )),
            theme,
        ));
        if let Some(input) = self
            .lists
            .get(&rule.tool)
            .and_then(|lists| lists[kind].clone())
        {
            block = block.child(tall_box(input, theme));
        }
        block
    }

    /// The approval wording and the file and shell limits, as the web's notes state them.
    fn enforcement(&self, theme: Theme) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(note_line("Inherit keeps the default. Deny blocks.", theme.text))
            .child(note_line(
                "File access is limited to the project. Shell commands and MCP servers aren't confined to it.",
                theme.text,
            ))
            .child(note_line(
                "Rules can't give a tool more access than your account has.",
                theme.text,
            ))
    }

    fn reload_saved(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
    }
}

const MAIN_TOOLS: [&str; 6] = [
    "command_run",
    "file_patch",
    "web_fetch",
    "browser",
    "subagent_start",
    "todo_write",
];

fn external_tool(tool: &str) -> bool {
    tool.starts_with("mcp:") || tool.starts_with("extension:")
}

fn tool_presentation(tool: &str) -> (&str, &str, &'static str) {
    match tool {
        "command_run" => (
            "Run commands",
            "Shell commands on this machine",
            icons::SET_PROMPT,
        ),
        "file_patch" => (
            "Edit files",
            "Create, change and delete files",
            icons::TOOL_EDIT,
        ),
        "web_fetch" => ("Read web pages", "Fetch and read web pages", icons::SEARCH),
        "browser" => (
            "Browser",
            "Loads the browser skill to open and use pages",
            icons::SET_NETWORK,
        ),
        "subagent_start" => (
            "Subagents",
            "Hand separate work to another agent",
            icons::SET_USERS,
        ),
        "todo_write" => ("Todo list", "Track steps for longer work", icons::TOOL_TODO),
        _ => (tool, "", icons::SET_EXTENSIONS),
    }
}

fn tool_title(tool: &str) -> String {
    match tool {
        "command_run" => "Run commands",
        "file_patch" => "Edit files",
        "file_read" => "Read files",
        "web_fetch" => "Read web pages",
        "subagent_start" => "Subagents",
        "todo_write" => "Todo list",
        _ => return tool.replace('_', " "),
    }
    .to_owned()
}

fn on_off(on: bool) -> &'static str {
    if on {
        "On"
    } else {
        "Off"
    }
}

/// A label on the left, its control on the right.
fn choice_row(label: &str, control: impl IntoElement, theme: Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .w(px(280.))
                .text_size(px(13.))
                .text_color(theme.text)
                .child(label.to_owned()),
        )
        .child(control)
}

#[cfg(test)]
mod tests;

/// A line of small text in the given colour.
fn note_line(text: &str, ink: gpui::Hsla) -> Div {
    div()
        .text_size(px(12.))
        .text_color(ink)
        .child(text.to_owned())
}
