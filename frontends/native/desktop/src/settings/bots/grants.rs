//! Project access and secret-name grants in the bot's saved draft.
use super::*;
use crate::settings::layout::{row, row_icon, row_text, switch};
use gpui::{ElementId, KeyDownEvent};
use kanto_contracts::bots::{BotProjects, GrantMode, ProjectGrant};

impl Editor {
    fn set_all_projects(&mut self, all: bool) {
        if all == matches!(self.draft.projects, BotProjects::All { .. }) {
            return;
        }
        self.draft.projects = if all {
            if let BotProjects::Some(grants) = &self.draft.projects {
                self.chosen_projects = grants.clone();
            }
            BotProjects::All {
                copy: self.all_projects_copy,
            }
        } else {
            if let BotProjects::All { copy } = self.draft.projects {
                self.all_projects_copy = copy;
            }
            BotProjects::Some(self.chosen_projects.clone())
        };
        self.model_menu = None;
    }

    fn grant_project(&mut self, id: &str) {
        if let BotProjects::Some(grants) = &mut self.draft.projects {
            if !grants.iter().any(|g| g.project_id == id) {
                grants.push(ProjectGrant {
                    project_id: id.into(),
                    mode: GrantMode::Copy,
                });
            }
        }
    }

    fn remove_project(&mut self, id: &str) {
        if let BotProjects::Some(grants) = &mut self.draft.projects {
            grants.retain(|g| g.project_id != id);
        }
    }

    fn grant_secret(&mut self, name: &str) {
        if !self.draft.secrets.iter().any(|s| s == name) {
            self.draft.secrets.push(name.into());
        }
    }

    fn remove_secret(&mut self, name: &str) {
        self.draft.secrets.retain(|s| s != name);
    }
}

impl BotsPage {
    fn pick_grant(&mut self, project: bool, value: &str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(editor) = &mut self.editor {
            if project {
                editor.grant_project(value);
            } else {
                editor.grant_secret(value);
            }
            editor.model_menu = None;
        }
        cx.notify();
    }

    fn grant_menu_key(
        &mut self,
        project: bool,
        options: &[(String, String)],
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        if self.busy || options.is_empty() {
            return;
        }
        let Some(editor) = &mut self.editor else {
            return;
        };
        let id = if project {
            "project-grants"
        } else {
            "secret-grants"
        };
        let open = editor.model_menu == Some(id);
        match event.keystroke.key.as_str() {
            "escape" if open => {
                editor.model_menu = None;
                cx.stop_propagation();
            }
            "up" | "down" => {
                editor.grant_highlight = if !open {
                    0
                } else if event.keystroke.key == "down" {
                    (editor.grant_highlight + 1) % options.len()
                } else {
                    (editor.grant_highlight + options.len() - 1) % options.len()
                };
                editor.model_menu = Some(id);
                cx.stop_propagation();
            }
            "enter" | "space" => {
                if open {
                    let value = options[editor.grant_highlight.min(options.len() - 1)]
                        .0
                        .clone();
                    self.pick_grant(project, &value, cx);
                } else {
                    editor.model_menu = Some(id);
                    editor.grant_highlight = 0;
                }
                cx.stop_propagation();
            }
            _ => return,
        }
        cx.notify();
    }

    fn grant_menu(
        &self,
        project: bool,
        options: Vec<(String, String)>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editor = self.editor.as_ref().unwrap();
        let id = if project {
            "project-grants"
        } else {
            "secret-grants"
        };
        let label = if project { "Add project" } else { "Add" };
        let disabled = self.busy || options.is_empty();
        let open = editor.model_menu == Some(id) && !disabled;
        let keys = options.clone();
        let trigger = crate::motion::feedback(
            icon_button(id, crate::icons::KIT_PLUS, label, theme),
            gpui::transparent_black(),
            if disabled {
                gpui::transparent_black()
            } else {
                theme.hover
            },
            if disabled {
                gpui::transparent_black()
            } else {
                theme.hover
            },
            theme.motion,
        )
        .gap(px(6.))
        .when(disabled, |s| s.opacity(0.5).cursor_default())
        .when(!disabled, |s| {
            s.focus_outline(theme.secondary)
                .focus_outline_style(1., 2., 6.)
        })
        .child(crate::icons::icon(
            crate::icons::KIT_CHEVRON,
            px(12.),
            theme.text,
        ))
        .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
            if !disabled {
                if let Some(editor) = &mut page.editor {
                    editor.model_menu = (!open).then_some(id);
                    editor.grant_highlight = 0;
                }
                cx.notify();
            }
        }))
        .on_key_down(
            cx.listener(move |page, event, _, cx| page.grant_menu_key(project, &keys, event, cx)),
        );
        let menu = open.then(|| {
            let mut menu = crate::dropdown::surface(theme)
                .id((ElementId::from(id), "menu"))
                .debug_selector(|| "bot-grant-menu".into())
                .min_w(px(200.))
                .max_h(px(240.))
                .overflow_y_scroll();
            for (index, (value, label)) in options.iter().enumerate() {
                let value = value.clone();
                let keys = options.clone();
                menu = menu.child(
                    crate::dropdown::row((id, index), theme)
                        .w_auto()
                        .when(index == editor.grant_highlight, |s| {
                            crate::motion::Feedback::bg(s, theme.hover)
                        })
                        .focus_outline(theme.secondary)
                        .focus_outline_style(1., 2., 4.)
                        .child(label.clone())
                        .on_hover(cx.listener(move |page, hovered, _, cx| {
                            if *hovered {
                                if let Some(editor) = &mut page.editor {
                                    editor.grant_highlight = index;
                                }
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                            page.pick_grant(project, &value, cx)
                        }))
                        .on_key_down(cx.listener(move |page, event, _, cx| {
                            page.grant_menu_key(project, &keys, event, cx)
                        })),
                );
            }
            menu.into_any_element()
        });
        // MenuButton uses the shared dropdown's 150ms ease-out entrance; no exit transition.
        crate::dropdown::floating(
            trigger,
            menu,
            crate::dropdown::Placement::Below { end: true },
            px(4.),
            cx.listener(|page, _, _, cx| {
                if let Some(editor) = &mut page.editor {
                    editor.model_menu = None;
                }
                cx.notify();
            }),
        )
    }

    fn named_project_grants<'a>(
        &'a self,
        grants: &'a [ProjectGrant],
    ) -> Vec<(&'a ProjectGrant, &'a str)> {
        grants
            .iter()
            .filter_map(|grant| {
                self.project_names
                    .get(&grant.project_id)
                    .map(|name| (grant, name.as_str()))
            })
            .collect()
    }

    pub(super) fn projects_section(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let editor = self.editor.as_ref().unwrap();
        let all = matches!(editor.draft.projects, BotProjects::All { .. });
        let mut mode = segments(theme);
        for (index, label) in ["Chosen projects", "All projects"].into_iter().enumerate() {
            let on = all == (index == 1);
            mode = mode.child(
                grant_segment(("bot-project-scope", index), label, on, theme)
                    .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                        if !page.busy {
                            if let Some(editor) = &mut page.editor {
                                editor.set_all_projects(index == 1);
                            }
                            cx.notify();
                        }
                    }))
                    .on_key_down(cx.listener(move |page, event: &KeyDownEvent, _, cx| {
                        if !page.busy && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            if let Some(editor) = &mut page.editor {
                                editor.set_all_projects(index == 1);
                            }
                            cx.notify();
                            cx.stop_propagation();
                        }
                    })),
            );
        }
        let mut body = div().flex().flex_col().gap(px(12.));
        match &editor.draft.projects {
            BotProjects::All { copy } => {
                let normal = if *copy { theme.text } else { theme.line_strong };
                let toggle = switch("bot-project-copies", *copy, theme)
                    .on_click(
                        cx.listener(|page, _: &ClickEvent, _, cx| page.toggle_project_copies(cx)),
                    )
                    .on_key_down(cx.listener(|page, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            page.toggle_project_copies(cx);
                            cx.stop_propagation();
                        }
                    }));
                body = body.child(
                    card(theme).child(compact_row(
                        "Use copies",
                        if *copy {
                            "Works in its own copy of each project"
                        } else {
                            "Works in the real folders"
                        },
                        crate::motion::feedback(toggle, normal, normal, normal, theme.motion)
                            .focus_outline(theme.secondary)
                            .focus_outline_style(1., 2., 8.),
                        theme,
                    )),
                );
            }
            BotProjects::Some(grants) => {
                if grants.is_empty() {
                    body = body.child(
                        note("No projects", theme)
                            .min_h(px(28.))
                            .flex()
                            .items_center(),
                    );
                } else {
                    let mut list = card(theme);
                    let named = self.named_project_grants(grants);
                    for (index, (grant, name)) in named.iter().copied().enumerate() {
                        let mut modes = segments(theme);
                        for (choice, (value, label)) in
                            [(GrantMode::Live, "Live"), (GrantMode::Copy, "Copy")]
                                .into_iter()
                                .enumerate()
                        {
                            let id = grant.project_id.clone();
                            let key_id = id.clone();
                            modes = modes.child(
                                grant_segment(
                                    (
                                        gpui::SharedString::from(format!(
                                            "bot-project-mode-{index}"
                                        )),
                                        choice,
                                    ),
                                    label,
                                    grant.mode == value,
                                    theme,
                                )
                                .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                                    page.project_mode(&id, value, cx)
                                }))
                                .on_key_down(cx.listener(
                                    move |page, event: &KeyDownEvent, _, cx| {
                                        if matches!(event.keystroke.key.as_str(), "enter" | "space")
                                        {
                                            page.project_mode(&key_id, value, cx);
                                            cx.stop_propagation();
                                        }
                                    },
                                )),
                            );
                        }
                        let id = grant.project_id.clone();
                        let key_id = id.clone();
                        list = list.child(
                            row(theme, index + 1 == named.len())
                                .child(row_icon(crate::icons::KIT_FOLDER, theme))
                                .child(row_text(
                                    name,
                                    if grant.mode == GrantMode::Live {
                                        "Works in the real folder"
                                    } else {
                                        "Works in its own copy"
                                    },
                                    theme,
                                ))
                                .child(modes)
                                .child(
                                    remove_button(("bot-project-remove", index), theme)
                                        .on_click(cx.listener(
                                            move |page, _: &ClickEvent, _, cx| {
                                                page.remove_grant(true, &id, cx)
                                            },
                                        ))
                                        .on_key_down(cx.listener(
                                            move |page, event: &KeyDownEvent, _, cx| {
                                                if matches!(
                                                    event.keystroke.key.as_str(),
                                                    "enter" | "space"
                                                ) {
                                                    page.remove_grant(true, &key_id, cx);
                                                    cx.stop_propagation();
                                                }
                                            },
                                        )),
                                ),
                        );
                    }
                    if !named.is_empty() {
                        body = body.child(list);
                    }
                }
                let options = self
                    .projects
                    .iter()
                    .flatten()
                    .filter(|p| !grants.iter().any(|g| g.project_id == p.id))
                    .map(|p| (p.id.clone(), p.label.clone()))
                    .collect();
                body = body.child(
                    div()
                        .flex()
                        .child(self.grant_menu(true, options, theme, cx)),
                );
            }
        }
        compact_section("Projects", mode, body, theme).into_any_element()
    }

    fn toggle_project_copies(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(editor) = &mut self.editor {
            if let BotProjects::All { copy } = &mut editor.draft.projects {
                *copy = !*copy;
            }
        }
        cx.notify();
    }

    fn project_mode(&mut self, id: &str, mode: GrantMode, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(editor) = &mut self.editor {
            if let BotProjects::Some(grants) = &mut editor.draft.projects {
                if let Some(grant) = grants.iter_mut().find(|g| g.project_id == id) {
                    grant.mode = mode;
                }
            }
        }
        cx.notify();
    }

    fn remove_grant(&mut self, project: bool, value: &str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(editor) = &mut self.editor {
            if project {
                editor.remove_project(value);
            } else {
                editor.remove_secret(value);
            }
        }
        cx.notify();
    }

    pub(super) fn secrets_section(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let editor = self.editor.as_ref().unwrap();
        let options = self
            .engine_keys
            .iter()
            .filter(|name| !editor.draft.secrets.contains(name))
            .map(|name| (name.clone(), name.clone()))
            .collect();
        let add = self.grant_menu(false, options, theme, cx);
        let mut list = card(theme);
        if editor.draft.secrets.is_empty() {
            if self.engine_keys_empty() {
                list = list.child(
                    crate::motion::feedback(
                        row(theme, true).id("bot-secrets-settings").cursor_pointer(),
                        gpui::transparent_black(),
                        theme.hover,
                        theme.hover,
                        theme.motion,
                    )
                    .focus_outline(theme.secondary)
                    .focus_outline_style(1., 2., 6.)
                    .child(row_text("No saved secrets yet", "", theme))
                    .colored_child(theme.muted, theme.text, theme.text, move |ink| {
                        crate::icons::icon(crate::icons::KIT_RIGHT, px(15.), ink).into_any_element()
                    })
                    .on_click(cx.listener(|page, _: &ClickEvent, _, cx| {
                        if !page.busy {
                            cx.emit(super::super::OpenSecrets);
                        }
                    }))
                    .on_key_down(cx.listener(
                        |page, event: &KeyDownEvent, _, cx| {
                            if !page.busy
                                && matches!(event.keystroke.key.as_str(), "enter" | "space")
                            {
                                cx.emit(super::super::OpenSecrets);
                                cx.stop_propagation();
                            }
                        },
                    )),
                );
            } else if self.engine_keys_confirmed {
                list = list.child(row(theme, true).child(row_text("No secrets", "", theme)));
            } else {
                list = div();
            }
        } else {
            for (index, name) in editor.draft.secrets.iter().enumerate() {
                let value = name.clone();
                let key_value = value.clone();
                list = list.child(
                    row(theme, index + 1 == editor.draft.secrets.len())
                        .child(row_icon(crate::icons::KIT_KEY, theme))
                        .child(row_text(name, "", theme))
                        .child(
                            remove_button(("bot-secret-remove", index), theme)
                                .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                                    page.remove_grant(false, &value, cx)
                                }))
                                .on_key_down(cx.listener(
                                    move |page, event: &KeyDownEvent, _, cx| {
                                        if matches!(event.keystroke.key.as_str(), "enter" | "space")
                                        {
                                            page.remove_grant(false, &key_value, cx);
                                            cx.stop_propagation();
                                        }
                                    },
                                )),
                        ),
                );
            }
        }
        compact_section("Secrets", add, list, theme).into_any_element()
    }
}

fn grant_segment(
    id: impl Into<ElementId>,
    label: &str,
    selected: bool,
    theme: Theme,
) -> crate::motion::Feedback {
    let normal = if selected {
        theme.raised
    } else {
        gpui::transparent_black()
    };
    crate::motion::feedback(
        segment(id, label, selected, theme),
        normal,
        normal,
        normal,
        theme.motion,
    )
    .foreground(
        if selected {
            theme.text
        } else {
            theme.secondary
        },
        theme.text,
        theme.text,
    )
    .focus_outline(theme.secondary)
    .focus_outline_style(1., 2., 4.)
}

fn remove_button(id: impl Into<ElementId>, theme: Theme) -> crate::motion::Feedback {
    crate::motion::feedback(
        div()
            .id(id)
            .size(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer(),
        gpui::transparent_black(),
        theme.hover,
        theme.hover,
        theme.motion,
    )
    .focus_outline(theme.secondary)
    .focus_outline_style(1., 2., 6.)
    .colored_child(theme.muted, theme.text, theme.text, move |ink| {
        crate::icons::icon(crate::icons::KIT_X, px(14.), ink).into_any_element()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn project_rows_wait_for_names_and_keep_cached_names(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(crate::settings::tests::session(), trail, cx)
        });
        page.update(cx, |page, _, cx| {
            let grants = [ProjectGrant {
                project_id: "private-id".into(),
                mode: GrantMode::Copy,
            }];
            assert!(page.named_project_grants(&grants).is_empty());
            page.on_projects(
                Ok(vec![kanto_contracts::projects::ProjectDirectory {
                    id: "private-id".into(),
                    label: "Garden".into(),
                    path: "/garden".into(),
                    record_id: None,
                }]),
                cx,
            );
            assert_eq!(page.named_project_grants(&grants)[0].1, "Garden");
            page.on_projects(Err("read failed".into()), cx);
            assert_eq!(page.named_project_grants(&grants)[0].1, "Garden");
            page.on_projects(Ok(Vec::new()), cx);
            assert_eq!(page.named_project_grants(&grants)[0].1, "Garden");
        })
        .unwrap();
    }

    #[gpui::test]
    fn grant_and_remove_project(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(crate::settings::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            page.open(None, window, cx);
            page.pick_grant(true, "project", cx);
            page.project_mode("project", GrantMode::Live, cx);
            assert_eq!(
                page.editor.as_ref().unwrap().draft.projects,
                BotProjects::Some(vec![ProjectGrant {
                    project_id: "project".into(),
                    mode: GrantMode::Live
                }])
            );
            page.remove_grant(true, "project", cx);
            assert_eq!(
                page.editor.as_ref().unwrap().draft.projects,
                BotProjects::default()
            );
        })
        .unwrap();
    }

    #[gpui::test]
    fn all_projects_and_back_keeps_grants_and_copy_choice(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(crate::settings::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            page.open(None, window, cx);
            let editor = page.editor.as_mut().unwrap();
            editor.grant_project("project");
            let chosen = editor.draft.projects.clone();
            editor.set_all_projects(true);
            assert_eq!(editor.draft.projects, BotProjects::All { copy: false });
            page.toggle_project_copies(cx);
            let editor = page.editor.as_mut().unwrap();
            editor.set_all_projects(false);
            assert_eq!(editor.draft.projects, chosen);
            editor.set_all_projects(true);
            assert_eq!(editor.draft.projects, BotProjects::All { copy: true });
        })
        .unwrap();
    }

    #[gpui::test]
    fn grant_and_remove_secret_name(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(crate::settings::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            page.open(None, window, cx);
            page.pick_grant(false, "API_KEY", cx);
            assert_eq!(page.editor.as_ref().unwrap().draft.secrets, ["API_KEY"]);
            page.remove_grant(false, "API_KEY", cx);
            assert!(page.editor.as_ref().unwrap().draft.secrets.is_empty());
        })
        .unwrap();
    }

    #[gpui::test]
    fn saved_draft_carries_both_without_changing_other_fields(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(crate::settings::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            page.bots = Some(vec![serde_json::from_value(serde_json::json!({
                "id":"bot", "revision":7, "created_at":1, "name":"Reviewer", "icon":"agent",
                "instructions":"Read carefully", "agent_id":"coding", "provider":"p", "model":"pinned", "thinking_variant":"High"
            })).unwrap()]);
            page.open(Some(0), window, cx);
            let mut expected = page.editor.as_ref().unwrap().request(cx);
            page.pick_grant(true, "project", cx);
            page.pick_grant(false, "API_KEY", cx);
            expected.projects = BotProjects::Some(vec![ProjectGrant { project_id: "project".into(), mode: GrantMode::Copy }]);
            expected.secrets = vec!["API_KEY".into()];
            let editor = page.editor.as_ref().unwrap();
            assert!(editor.can_save(false, cx));
            let sent = editor.update_request(cx).unwrap();
            assert_eq!((sent.expected_revision, sent.draft), (7, expected));
        }).unwrap();
    }
}
