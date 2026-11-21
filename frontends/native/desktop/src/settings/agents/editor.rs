//! Agent dialog sections. All edits remain in the page's revisioned draft.
use super::*;
use kanto_frontend_shared::presentation::tool_policy::BUILTIN_TOOLS;

impl AgentsPage {
    pub(super) fn reload_catalogs(&mut self, cx: &mut Context<Self>) {
        if self.catalogs_loading {
            return;
        }
        self.catalogs_loading = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                let (catalogs, pools) = futures_util::join!(read_catalogs(&connection), async {
                    let mut pools = Vec::new();
                    let mut after = None;
                    loop {
                        let page = retry_read(|| {
                            connection.list_pools(ListPools {
                                after: after.clone(),
                                limit: 50,
                            })
                        })
                        .await?;
                        pools.extend(page.pools);
                        match page.next_after {
                            Some(next) => after = Some(next),
                            None => return Ok::<_, kanto_client::connection::ClientError>(pools),
                        }
                    }
                });
                Ok((catalogs.ok(), pools.ok()))
            },
            |page, result, cx| {
                let (catalogs, pools) = result.unwrap_or_default();
                page.finish_catalog_refresh(catalogs, pools, cx);
            },
        );
    }

    pub(super) fn finish_catalog_refresh(
        &mut self,
        catalogs: Option<Vec<AccountCatalog>>,
        pools: Option<Vec<PoolView>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(catalogs) = catalogs {
            self.catalogs = catalogs;
        }
        if let Some(pools) = pools {
            for pool in &pools {
                for alias in &pool.configuration.aliases {
                    if let Some(alias_id) = &alias.id {
                        self.pool_labels.insert(
                            (pool.id.clone(), alias_id.clone()),
                            format!("{} · {}", pool.configuration.label, alias.label),
                        );
                    }
                }
            }
            self.pools = pools;
        }
        self.catalogs_loading = false;
        cx.notify();
    }

    pub(super) fn selected_model_label(&self, agent: &StoredAgent) -> String {
        if let Some(ModelSelection::PoolAlias {
            pool_id, alias_id, ..
        }) = &agent.model_selection
        {
            return self
                .pool_labels
                .get(&(pool_id.clone(), alias_id.clone()))
                .cloned()
                .unwrap_or_else(|| "Pool".to_owned());
        }
        model_label(agent)
    }

    pub(super) fn validate_tail(&self, cx: &Context<Self>) -> Result<(), String> {
        let Some(editor) = &self.editor else {
            return Ok(());
        };
        let Some(agent) = self.agents.iter().find(|agent| agent.id == editor.id) else {
            return Ok(());
        };
        if agent.tail.is_some() {
            let every_turns = editor
                .tail_every
                .read(cx)
                .text()
                .parse::<u16>()
                .map_err(|_| "Use 1 to 1000 turns between reads.".to_owned())?;
            let tail = TailFile {
                path: editor.tail_path.read(cx).text().to_owned(),
                every_turns,
            };
            if !tail.valid() {
                return Err("Choose a project-relative file without . or .. parts, and 1 to 1000 turns between reads.".into());
            }
        }
        Ok(())
    }

    pub(super) fn editor_tabs(
        &self,
        editor: &AgentEditor,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut tabs = div()
            .flex()
            .gap(px(2.))
            .border_b_1()
            .border_color(theme.line);
        for tab in ["General", "Model", "Instructions", "Tools"] {
            tabs = tabs.child(
                div()
                    .id(tab)
                    .h(px(32.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .border_b_2()
                    .border_color(if tab == editor.tab {
                        theme.text
                    } else {
                        gpui::transparent_black()
                    })
                    .text_size(px(13.))
                    .text_color(if tab == editor.tab {
                        theme.text
                    } else {
                        theme.muted
                    })
                    .cursor_pointer()
                    .hover(move |s| s.text_color(theme.text))
                    .active(move |s| s.text_color(theme.text))
                    .child(tab)
                    .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                        if let Some(editor) = &mut page.editor {
                            editor.tab = tab;
                            editor.choosing_model = false;
                        }
                        cx.notify();
                    })),
            );
        }
        let Some(agent) = self.agents.iter().find(|agent| agent.id == editor.id) else {
            return div();
        };
        let body = match editor.tab {
            "Model" => self.model_panel(editor, agent, theme, cx),
            "Instructions" => self.instructions_panel(editor, agent, theme, cx),
            "Tools" => self.tools_panel(agent, theme, cx),
            _ => self.general_panel(editor, theme, cx).into_any_element(),
        };
        div().flex().flex_col().gap(px(16.)).child(tabs).child(body)
    }

    pub(super) fn editor_footer(
        &self,
        editor: &AgentEditor,
        dirty: bool,
        save_label: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let delete_label = if editor.confirming_delete {
            "Confirm remove"
        } else {
            "Delete"
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                outline_button("agent-remove", delete_label, theme)
                    .border_color(gpui::transparent_black())
                    .text_color(theme.danger)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if !this.busy {
                            this.delete(cx);
                        }
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .flex()
                    .justify_end()
                    .px(px(8.))
                    .when_some(
                        self.message
                            .as_ref()
                            .filter(|(ok, _)| !ok)
                            .map(|(_, message)| message.as_str())
                            .or_else(|| {
                                (self.add_error == Some(AddAction::Duplicate))
                                    .then_some("Couldn't duplicate the agent. Try again.")
                            }),
                        |slot, message| {
                            slot.child(super::super::layout::alert(message.into(), theme))
                        },
                    ),
            )
            .child(
                outline_button("agent-duplicate", "Duplicate", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.duplicate(cx))),
            )
            .child(
                outline_button("agent-cancel", "Cancel", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx))),
            )
            .child(if dirty && !self.busy {
                primary_button("agent-save-all", save_label, theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx)))
            } else {
                outline_button("agent-save-all", save_label, theme)
                    .opacity(0.4)
                    .cursor_default()
            })
    }

    fn instructions_panel(
        &self,
        editor: &AgentEditor,
        agent: &StoredAgent,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let mut rows =
            card(theme).child(
                row(theme, agent.tail.is_none())
                    .child(row_text(
                        "Extra file",
                        "Re-reads a project file every few turns",
                        theme,
                    ))
                    .child(switch("agent-tail", agent.tail.is_some(), theme).on_click(
                        cx.listener(|page, _: &ClickEvent, _, cx| {
                            page.with_selected(
                                |agent| {
                                    agent.tail = if agent.tail.is_some() {
                                        None
                                    } else {
                                        Some(TailFile::default())
                                    }
                                },
                                cx,
                            );
                        }),
                    )),
            );
        if agent.tail.is_some() {
            rows = rows
                .child(
                    row(theme, false).child(row_text("File", "", theme)).child(
                        div()
                            .w(px(260.))
                            .child(input_box(editor.tail_path.clone(), theme)),
                    ),
                )
                .child(
                    row(theme, true)
                        .child(row_text("Every", "", theme))
                        .child(
                            div()
                                .w(px(120.))
                                .child(input_box(editor.tail_every.clone(), theme)),
                        )
                        .child(note_line("turns", theme.muted)),
                );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(field_row(
                "Instructions",
                tall_box(editor.prompt.clone(), theme).h(px(220.)),
                theme,
            ))
            .child(rows)
            .into_any_element()
    }

    fn tools_panel(
        &self,
        agent: &StoredAgent,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let mut mode = segments(theme);
        for (custom, label) in [(false, "All tools"), (true, "Custom")] {
            mode = mode.child(
                segment(label, label, agent.tools.is_some() == custom, theme).on_click(
                    cx.listener(move |page, _: &ClickEvent, _, cx| {
                        page.with_selected(
                            |agent| {
                                agent.tools = if custom {
                                    Some(agent.tools.clone().unwrap_or_else(|| {
                                        BUILTIN_TOOLS.iter().map(|s| (*s).to_owned()).collect()
                                    }))
                                } else {
                                    None
                                }
                            },
                            cx,
                        );
                    }),
                ),
            );
        }
        let mut rows = card(theme);
        // Keep saved extension tool names, including those not in the built-in list.
        let mut names: Vec<String> = BUILTIN_TOOLS.iter().map(|s| (*s).to_owned()).collect();
        if let Some(tools) = &agent.tools {
            for name in tools {
                if !names.contains(name) {
                    names.push(name.clone());
                }
            }
        }
        for (index, name) in names.iter().enumerate() {
            let name = name.clone();
            let on = agent
                .tools
                .as_ref()
                .is_none_or(|tools| tools.contains(&name));
            let editable = agent.tools.is_some();
            rows = rows.child(
                row(theme, index + 1 == names.len())
                    .child(row_text(name.clone(), "", theme))
                    .child(
                        switch(("agent-tool", index), on, theme)
                            .when(!editable, |s| s.opacity(0.5))
                            .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                                if editable {
                                    page.with_selected(
                                        |agent| {
                                            if let Some(tools) = &mut agent.tools {
                                                tools.retain(|tool| tool != &name);
                                                if !on {
                                                    tools.push(name.clone());
                                                }
                                            }
                                        },
                                        cx,
                                    );
                                }
                            })),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(mode)
            .child(rows)
            .into_any_element()
    }

    fn model_panel(
        &self,
        editor: &AgentEditor,
        agent: &StoredAgent,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let mut panel = div().flex().flex_col().gap(px(16.));
        if !agent.is_subagent {
            return panel
                .child(note_line(
                    "In chats, the model picker chooses the model.",
                    theme.muted,
                ))
                .into_any_element();
        }
        let mut rows =
            card(theme).child(row(theme, false).child(row_text("Model", "", theme)).child(
                outline_button("agent-model", &self.selected_model_label(agent), theme).on_click(
                    cx.listener(|page, _: &ClickEvent, _, cx| {
                        if let Some(editor) = &mut page.editor {
                            editor.choosing_model = !editor.choosing_model;
                        }
                        cx.notify();
                    }),
                ),
            ));
        let target = match &agent.model_selection {
            Some(ModelSelection::PoolAlias {
                pool_id, alias_id, ..
            }) => self
                .pools
                .iter()
                .find(|pool| pool.id == *pool_id && !pool.retired)
                .and_then(|pool| {
                    pool.configuration
                        .aliases
                        .iter()
                        .find(|alias| alias.id.as_ref() == Some(alias_id))
                })
                .and_then(|alias| alias.targets.iter().find(|target| target.enabled))
                .map(|target| {
                    (
                        target.provider_id.as_str(),
                        target.account_id.as_str(),
                        target.model_id.as_str(),
                    )
                }),
            Some(ModelSelection::Direct {
                provider_id,
                account_id,
                model_id,
                ..
            }) => Some((provider_id.as_str(), account_id.as_str(), model_id.as_str())),
            None => Some((agent.provider.as_str(), "", agent.model.as_str())),
        };
        let model = target.and_then(|(provider, account, id)| {
            self.catalogs
                .iter()
                .filter(|catalog| {
                    catalog.provider_id == provider
                        && (account.is_empty() || catalog.account_id == account)
                })
                .flat_map(|catalog| &catalog.models)
                .find(|model| model.id == id)
        });
        if let Some(reasoning) = model.and_then(|model| model.capabilities.reasoning.value()) {
            let mut choices = segments(theme);
            for (index, label) in std::iter::once("Default")
                .chain(
                    reasoning
                        .variants
                        .iter()
                        .map(|variant| variant.label())
                        .filter(|label| *label != "Default"),
                )
                .enumerate()
            {
                choices = choices.child(
                    segment(
                        ("agent-reasoning", index),
                        label,
                        agent.default_thinking_variant == label
                            || (label == "Default" && agent.default_thinking_variant.is_empty()),
                        theme,
                    )
                    .on_click(cx.listener(
                        move |page, _: &ClickEvent, _, cx| {
                            page.with_selected(
                                |agent| agent.default_thinking_variant = label.to_owned(),
                                cx,
                            );
                        },
                    )),
                );
            }
            rows = rows.child(
                row(theme, true)
                    .child(row_text("Reasoning", "", theme))
                    .child(choices),
            );
        }
        panel = panel.child(rows);
        if editor.choosing_model {
            panel = panel.child(input_box(editor.model_search.clone(), theme));
            let query = editor.model_search.read(cx).text().trim().to_lowercase();
            let mut options = card(theme);
            let mut count = 0usize;
            for pool in self.pools.iter().filter(|pool| !pool.retired) {
                for alias in &pool.configuration.aliases {
                    let Some(alias_id) = &alias.id else { continue };
                    if !format!(
                        "{} {} {}",
                        pool.configuration.label, alias.label, alias.slug
                    )
                    .to_lowercase()
                    .contains(&query)
                    {
                        continue;
                    }
                    let selection = ModelSelection::PoolAlias {
                        pool_id: pool.id.clone(),
                        alias_id: alias_id.clone(),
                        revision: pool.revision,
                    };
                    options = options.child(
                        row(theme, false)
                            .id(("agent-pool-option", count))
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.hover))
                            .child(row_text(
                                alias.label.clone(),
                                format!("Pool · {}", pool.configuration.label),
                                theme,
                            ))
                            .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                                page.with_selected(
                                    |agent| {
                                        agent.provider.clear();
                                        agent.model.clear();
                                        agent.model_selection = Some(selection.clone());
                                    },
                                    cx,
                                );
                                if let Some(editor) = &mut page.editor {
                                    editor.choosing_model = false;
                                }
                            })),
                    );
                    count += 1;
                }
            }
            for catalog in &self.catalogs {
                for model in catalog
                    .models
                    .iter()
                    .filter(|model| model.is_conversation())
                {
                    let provider = find_provider(&catalog.provider_id)
                        .map_or(catalog.provider_id.as_str(), |p| p.label);
                    if !format!("{} {} {}", model.label, model.id, provider)
                        .to_lowercase()
                        .contains(&query)
                    {
                        continue;
                    }
                    let provider_id = catalog.provider_id.clone();
                    let model_id = model.id.clone();
                    let selection = ModelSelection::Direct {
                        provider_id: provider_id.clone(),
                        account_id: catalog.account_id.clone(),
                        model_id: model_id.clone(),
                        protocol: model.protocol,
                    };
                    options = options.child(
                        row(theme, false)
                            .id(("agent-model-option", count))
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.hover))
                            .child(row_text(model.label.clone(), provider, theme))
                            .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                                page.with_selected(
                                    |agent| {
                                        agent.provider = provider_id.clone();
                                        agent.model = model_id.clone();
                                        agent.model_selection = Some(selection.clone());
                                    },
                                    cx,
                                );
                                if let Some(editor) = &mut page.editor {
                                    editor.choosing_model = false;
                                }
                            })),
                    );
                    count += 1;
                }
            }
            if count == 0 && !self.catalogs_loading {
                options = options.child(note_line("No models found", theme.muted).p(px(16.)));
            }
            panel = panel.child(options);
        }
        panel.into_any_element()
    }
}
