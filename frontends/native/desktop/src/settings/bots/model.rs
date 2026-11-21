//! Account catalog choices for this bot's retained draft.
use super::super::layout::{select, select_with_hint, CONTROL};
use super::*;
use gpui::SharedString;
use kanto_client::providers::{ProviderAccountsConnection, ProviderCatalogConnection};
use kanto_contracts::providers::{
    catalog::{CatalogModelView, ReasoningCapabilities},
    ThinkingVariant,
};

impl BotsPage {
    pub(super) fn load_model_catalogs(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let selection = self
            .configuration
            .as_ref()
            .and_then(|c| c.default_runtime.as_ref())
            .and_then(|s| s.model_selection.clone());
        run(
            cx,
            async move {
                let mut catalogs = Vec::new();
                for provider in kanto_contracts::providers::inventory::all_providers() {
                    let Ok(accounts) = connection.list_provider_accounts(provider.id.into()).await
                    else {
                        continue;
                    };
                    use kanto_frontend_shared::presentation::runtime_selection::{
                        is_ready, ready_account,
                    };
                    let pinned = match &selection {
                        Some(kanto_contracts::providers::pools::ModelSelection::Direct {
                            provider_id,
                            account_id,
                            ..
                        }) if provider_id == provider.id => {
                            accounts.iter().find(|a| a.id == *account_id && is_ready(a))
                        }
                        _ => None,
                    };
                    let Some(account) = pinned.or_else(|| ready_account(&accounts)) else {
                        continue;
                    };
                    if let Ok(catalog) = connection
                        .list_provider_models(provider.id.into(), account.id.clone())
                        .await
                    {
                        catalogs.push(catalog);
                    }
                }
                Ok(catalogs)
            },
            |page, result, cx| {
                if let Ok(catalogs) = result {
                    page.catalogs = catalogs;
                }
                cx.notify();
            },
        );
    }

    fn model_choices(&self) -> Vec<(String, CatalogModelView)> {
        let mut models = Vec::new();
        for catalog in &self.catalogs {
            for model in catalog.models.iter().filter(|m| {
                m.is_conversation()
                    && !m
                        .capabilities
                        .lifecycle_status
                        .value()
                        .is_some_and(|s| !s.is_selectable())
            }) {
                if !models
                    .iter()
                    .any(|(provider, found): &(String, CatalogModelView)| {
                        provider == &catalog.provider_id && found.id == model.id
                    })
                {
                    models.push((catalog.provider_id.clone(), model.clone()));
                }
            }
        }
        models
    }

    fn choose_model(&mut self, provider: String, model: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(editor) = &mut self.editor {
            editor.draft.provider = provider;
            editor.draft.model = model;
            editor.draft.model_selection = None;
            // As on the web, changing model does not silently replace a reasoning pin.
            cx.notify();
        }
    }

    pub(super) fn model_section(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let editor = self.editor.as_ref().unwrap();
        let draft = &editor.draft;
        let (agents, unavailable) = agent_choices(self.configuration.as_ref(), &draft.agent_id);
        let agent_labels: Vec<SharedString> =
            agents.iter().map(|(_, name)| name.clone().into()).collect();
        let agent_selected = agents.iter().position(|(id, _)| id == &draft.agent_id);
        let agent = select_with_hint(
            "bot-agent",
            CONTROL,
            &agent_labels,
            agent_selected,
            editor.model_menu == Some("agent"),
            self.busy,
            "Choose an agent",
            unavailable,
            theme,
            cx,
            |page, open, cx| {
                if let Some(editor) = &mut page.editor {
                    editor.model_menu = open.then_some("agent");
                }
                cx.notify();
            },
            move |page, index, cx| {
                if !page.busy && unavailable != Some(index) {
                    if let (Some(editor), Some((id, _))) = (&mut page.editor, agents.get(index)) {
                        editor.draft.agent_id = id.clone();
                    }
                }
                cx.notify();
            },
        );
        let models = self.model_choices();
        let mut model_labels: Vec<SharedString> = models
            .iter()
            .map(|(provider, model)| {
                let provider = kanto_contracts::providers::inventory::find_provider(provider)
                    .map(|p| p.label)
                    .unwrap_or(provider);
                format!("{} · {}", model.label, provider).into()
            })
            .collect();
        let mut model_selected = models
            .iter()
            .position(|(provider, model)| provider == &draft.provider && model.id == draft.model);
        if model_selected.is_none() && !draft.model.is_empty() {
            model_selected = Some(model_labels.len());
            model_labels.push(draft.model.clone().into());
        }
        let (placeholder, empty) = model_placeholder(models.len());
        let model = select_with_hint(
            "bot-model",
            CONTROL,
            &model_labels,
            model_selected.filter(|_| !empty),
            editor.model_menu == Some("model"),
            self.busy || empty,
            placeholder,
            model_selected.filter(|index| *index >= models.len()),
            theme,
            cx,
            |page, open, cx| {
                if let Some(editor) = &mut page.editor {
                    editor.model_menu = open.then_some("model");
                }
                cx.notify();
            },
            move |page, index, cx| {
                if let Some((provider, model)) = models.get(index) {
                    page.choose_model(provider.clone(), model.id.clone(), cx);
                }
            },
        );
        let models = self.model_choices();
        let reasoning = models
            .iter()
            .find(|(provider, model)| provider == &draft.provider && model.id == draft.model)
            .and_then(|(_, model)| model.capabilities.reasoning.value());
        let levels = thinking_choices(reasoning, &draft.thinking_variant);
        let thinking = if draft.thinking_variant == ThinkingVariant::Default.label() {
            ""
        } else {
            &draft.thinking_variant
        };
        let labels: Vec<SharedString> = levels
            .iter()
            .map(|(_, label)| label.clone().into())
            .collect();
        let selected = levels.iter().position(|(value, _)| value == thinking);
        let thinking = select(
            "bot-thinking",
            CONTROL,
            &labels,
            selected,
            editor.model_menu == Some("thinking"),
            self.busy,
            theme,
            cx,
            |page, open, cx| {
                if let Some(editor) = &mut page.editor {
                    editor.model_menu = open.then_some("thinking");
                }
                cx.notify();
            },
            move |page, index, cx| {
                if !page.busy {
                    if let (Some(editor), Some((value, _))) = (&mut page.editor, levels.get(index))
                    {
                        editor.draft.thinking_variant = value.clone();
                    }
                }
                cx.notify();
            },
        );
        compact_section(
            "Model",
            div(),
            card(theme)
                .child(
                    compact_row("Agent", "", agent, theme)
                        .border_b_1()
                        .border_color(theme.line),
                )
                .child(
                    compact_row("Model", "", model, theme)
                        .border_b_1()
                        .border_color(theme.line),
                )
                .child(compact_row("Thinking", "", thinking, theme)),
            theme,
        )
        .into_any_element()
    }
}

fn model_placeholder(count: usize) -> (&'static str, bool) {
    if count == 0 {
        ("No models", true)
    } else {
        ("Choose a model", false)
    }
}

fn agent_choices(
    configuration: Option<&Configuration>,
    saved: &str,
) -> (Vec<(String, String)>, Option<usize>) {
    let mut all = configuration.into_iter().flat_map(|c| c.agents.iter());
    let mut choices: Vec<_> = all
        .clone()
        .filter(|a| a.is_main_agent)
        .map(|a| (a.id.clone(), a.name.clone()))
        .collect();
    let unavailable = all.find(|a| !a.is_main_agent && a.id == saved).map(|a| {
        let index = choices.len();
        choices.push((a.id.clone(), a.name.clone()));
        index
    });
    (choices, unavailable)
}

fn thinking_choices(
    reasoning: Option<&ReasoningCapabilities>,
    saved: &str,
) -> Vec<(String, String)> {
    let mut levels = vec![(String::new(), "Model default".to_owned())];
    if let Some(reasoning) = reasoning.filter(|r| r.supported && r.wire_format.value().is_some()) {
        levels.extend(
            reasoning
                .variants
                .iter()
                .filter(|v| **v != ThinkingVariant::Default)
                .map(|v| (v.label().to_owned(), v.label().to_owned())),
        );
    }
    let saved = if saved == ThinkingVariant::Default.label() {
        ""
    } else {
        saved
    };
    if !levels.iter().any(|(value, _)| value == saved) {
        levels.push((saved.to_owned(), saved.to_owned()));
    }
    levels
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_model_labels_distinguish_choose_from_no_models() {
        assert_eq!(model_placeholder(1), ("Choose a model", false));
        assert_eq!(model_placeholder(0), ("No models", true));
    }

    #[test]
    fn saved_non_main_agent_keeps_its_name_but_cannot_be_selected() {
        let configuration = Configuration {
            agents: vec![serde_json::from_value(serde_json::json!({
                "id":"retired", "name":"Researcher", "is_main_agent":false,
                "description":"", "icon":"", "provider":"", "model":"", "default_thinking_variant":"", "prompt":""
            })).unwrap()],
            ..Default::default()
        };
        let saved = &configuration.agents[0];
        let (choices, unavailable) = agent_choices(Some(&configuration), &saved.id);
        assert_eq!(
            choices[unavailable.unwrap()],
            (saved.id.clone(), saved.name.clone())
        );
        assert!(agent_choices(Some(&configuration), "another").1.is_none());
    }

    #[test]
    fn thinking_needs_a_wire_format_but_keeps_the_saved_pin() {
        use kanto_contracts::providers::catalog::{CapabilityStatus, ReasoningWireFormat};
        let mut reasoning = ReasoningCapabilities {
            supported: true,
            variants: vec![ThinkingVariant::High],
            wire_format: CapabilityStatus::Unavailable,
        };
        assert_eq!(
            thinking_choices(Some(&reasoning), "Low"),
            vec![
                ("".into(), "Model default".into()),
                ("Low".into(), "Low".into())
            ]
        );
        reasoning.wire_format =
            CapabilityStatus::available(ReasoningWireFormat::OpenAiCompatibleEffort);
        assert_eq!(
            thinking_choices(Some(&reasoning), "Low")
                .into_iter()
                .map(|(value, _)| value)
                .collect::<Vec<_>>(),
            ["", "High", "Low"]
        );
    }

    #[gpui::test]
    fn changing_model_enables_save_and_is_sent(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(super::super::super::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            page.bots = Some(vec![serde_json::from_value(serde_json::json!({
                "id":"bot", "revision":7, "created_at":1, "name":"Reviewer", "icon":"agent",
                "instructions":"Read carefully", "agent_id":"coding", "provider":"p", "model":"old", "thinking_variant":"High"
            })).unwrap()]);
            page.open(Some(0), window, cx);
            assert!(!page.editor.as_ref().unwrap().can_save(false, cx));
            page.choose_model("account-provider".into(), "new-model".into(), cx);
            let editor = page.editor.as_ref().unwrap();
            assert!(editor.can_save(false, cx));
            let sent = editor.update_request(cx).unwrap().draft;
            assert_eq!((sent.provider.as_str(), sent.model.as_str(), sent.thinking_variant.as_str()), ("account-provider", "new-model", "High"));
        }).unwrap();
    }
}
