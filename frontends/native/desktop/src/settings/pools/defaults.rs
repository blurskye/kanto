//! Machine defaults are saved independently of the active chat's runtime selection.
use super::super::layout::{alert, card, note, outline_button, row, row_text, select};
use super::super::models::{read_catalogs, retry_read};
use crate::{
    dropdown, icons,
    session::Session,
    theme::{px, Theme},
};
use gpui::{div, prelude::*, AnyElement, ClickEvent, Context, Render, Task, Window};
use kanto_client::{configuration::ConfigurationConnection, connection::ClientError};
use kanto_contracts::{
    configuration::Configuration,
    conversations::sessions::DefaultRuntimeSelection,
    providers::{catalog::AccountCatalog, ThinkingVariant},
};

const SAVE_ERROR: &str = "Couldn't save the default models. Try again.";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Choice {
    Agent,
    Model,
    Thinking,
}

impl Choice {
    fn value(self, selection: &DefaultRuntimeSelection) -> String {
        match self {
            Self::Agent => selection.agent_id.clone(),
            Self::Model => format!("{}\n{}", selection.provider_id, selection.model_id),
            Self::Thinking => selection.thinking_variant.label().into(),
        }
    }
}

pub(super) struct DefaultsPanel {
    session: Session,
    configuration: Option<Configuration>,
    catalogs: Vec<AccountCatalog>,
    last_model_label: Option<(String, String)>,
    catalog_read: Option<Task<()>>,
    configuration_read: Option<Task<()>>,
    menu: Option<Choice>,
    saving: bool,
    rejected: Option<(Choice, String)>,
}
impl DefaultsPanel {
    pub(super) fn new(session: Session, _cx: &mut Context<Self>) -> Self {
        Self {
            session,
            configuration: None,
            catalogs: Vec::new(),
            last_model_label: None,
            catalog_read: None,
            configuration_read: None,
            menu: None,
            saving: false,
            rejected: None,
        }
    }
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.read_configuration(cx);
        let connection = self.session.connection.clone();
        let read = crate::net::spawn(cx, async move { read_catalogs(&connection).await });
        self.catalog_read = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |page, cx| {
                page.finish_catalog_read(result);
                cx.notify();
            })
            .ok();
        }));
    }

    fn finish_catalog_read(&mut self, result: Result<Vec<AccountCatalog>, ClientError>) {
        if let Ok(catalogs) = result {
            self.remember_model_label();
            self.catalogs = catalogs;
            self.remember_model_label();
        }
    }

    fn read_configuration(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let connection = self.session.connection.clone();
        let read = crate::net::spawn(cx, async move {
            retry_read(|| connection.load_configuration()).await
        });
        self.configuration_read = Some(cx.spawn(async move |this, cx| {
            if let Ok(configuration) = read.await {
                this.update(cx, |page, cx| {
                    page.apply_configuration(configuration);
                    cx.notify();
                })
                .ok();
            }
        }));
    }

    fn apply_configuration(&mut self, configuration: Configuration) {
        if self
            .configuration
            .as_ref()
            .is_some_and(|saved| configuration.revision < saved.revision)
        {
            return;
        }
        let previous = self.selection();
        self.configuration = Some(configuration);
        self.remember_model_label();
        if self.rejected.as_ref().is_some_and(|(choice, value)| {
            let saved = choice.value(&self.selection());
            saved != choice.value(&previous) || saved == *value
        }) {
            self.rejected = None;
        }
    }

    fn remember_model_label(&mut self) {
        let value = Choice::Model.value(&self.selection());
        if let Some(label) = self.option_label(Choice::Model, &value) {
            self.last_model_label = Some((value, label));
        }
    }
    fn selection(&self) -> DefaultRuntimeSelection {
        self.configuration
            .as_ref()
            .and_then(|c| c.default_runtime.clone())
            .unwrap_or_else(|| DefaultRuntimeSelection {
                model_selection: None,
                agent_id: String::new(),
                provider_id: String::new(),
                model_id: String::new(),
                thinking_variant: ThinkingVariant::Default,
            })
    }
    fn choose(&mut self, choice: Choice, value: String, cx: &mut Context<Self>) {
        let Some(mut configuration) = self.configuration.clone() else {
            return;
        };
        if self.saving {
            return;
        }
        let mut next = self.selection();
        match choice {
            Choice::Agent => next.agent_id = value.clone(),
            Choice::Model => {
                let Some((provider, model)) = value.split_once('\n') else {
                    return;
                };
                next.provider_id = provider.into();
                next.model_id = model.into();
                next.model_selection = None;
            }
            Choice::Thinking => next.thinking_variant = ThinkingVariant::from_label(&value),
        }
        configuration.default_runtime = Some(next);
        self.menu = None;
        self.saving = true;
        self.rejected = None;
        self.configuration_read = None;
        let connection = self.session.connection.clone();
        let save = crate::net::spawn(cx, async move {
            if super::super::capture_settings_failures() {
                return Err(ClientError::Forbidden);
            }
            connection.save_configuration(configuration).await
        });
        cx.spawn(async move |this, cx| {
            let result = save.await;
            this.update(cx, |page, cx| {
                if page.finish_save(choice, value, result) {
                    // Re-read the actual saved choice, never repeat a write.
                    page.read_configuration(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
    fn finish_save(
        &mut self,
        choice: Choice,
        value: String,
        result: Result<Configuration, ClientError>,
    ) -> bool {
        self.saving = false;
        match result {
            Ok(configuration) => {
                self.apply_configuration(configuration);
                false
            }
            Err(error) => {
                if error.definitely_rejected() || error == ClientError::Conflict {
                    self.rejected = Some((choice, value));
                }
                true
            }
        }
    }

    fn toggle_menu(&mut self, choice: Choice) {
        self.menu = (self.menu != Some(choice)).then_some(choice);
        if self.menu == Some(choice) && self.feedback(choice).is_some() {
            self.rejected = None;
        }
    }

    fn feedback(&self, choice: Choice) -> Option<&'static str> {
        self.rejected
            .as_ref()
            .filter(|(at, _)| *at == choice)
            .map(|_| SAVE_ERROR)
    }

    fn options(&self, choice: Choice) -> Vec<(String, String)> {
        match choice {
            Choice::Agent => self
                .configuration
                .as_ref()
                .map(|c| {
                    c.agents
                        .iter()
                        .filter(|a| a.is_main_agent)
                        .map(|a| (a.id.clone(), a.name.clone()))
                        .collect()
                })
                .unwrap_or_default(),
            Choice::Model => {
                let mut models: Vec<_> = self
                    .catalogs
                    .iter()
                    .flat_map(|c| {
                        c.models
                            .iter()
                            .filter(|m| m.is_conversation())
                            .map(move |m| {
                                (
                                    format!("{}\n{}", c.provider_id, m.id),
                                    format!("{} · {}", m.label, c.provider_id),
                                )
                            })
                    })
                    .collect();
                models.sort();
                models.dedup();
                models
            }
            Choice::Thinking => self
                .catalogs
                .iter()
                .filter(|c| c.provider_id == self.selection().provider_id)
                .flat_map(|c| &c.models)
                .find(|m| m.id == self.selection().model_id)
                .and_then(|m| match &m.capabilities.reasoning {
                    kanto_contracts::providers::catalog::CapabilityStatus::Available { value } => {
                        Some(
                            value
                                .variants
                                .iter()
                                .map(|v| (v.label().into(), v.label().into()))
                                .collect(),
                        )
                    }
                    _ => None,
                })
                .unwrap_or_default(),
        }
    }
    fn option_label(&self, choice: Choice, value: &str) -> Option<String> {
        self.options(choice)
            .into_iter()
            .find(|(id, _)| id == value)
            .map(|(_, label)| label)
    }

    fn control_label(&self, choice: Choice, value: &str) -> String {
        self.option_label(choice, value)
            .unwrap_or_else(|| match choice {
                Choice::Model if value != "\n" => self
                    .last_model_label
                    .as_ref()
                    .filter(|(id, _)| id == value)
                    .map_or_else(|| "Model".to_owned(), |(_, label)| label.clone()),
                Choice::Thinking => value.to_owned(),
                _ => "Not set".to_owned(),
            })
    }

    fn control_disabled(&self, choice: Choice) -> bool {
        choice == Choice::Thinking && self.options(choice).is_empty()
    }

    fn control(
        &self,
        choice: Choice,
        value: String,
        cx: &mut Context<Self>,
        theme: Theme,
    ) -> AnyElement {
        let options = self.options(choice);
        let label = self.control_label(choice, &value);
        let available = !self.control_disabled(choice);
        if !available {
            return select(
                "default-thinking",
                234.,
                &[label.into()],
                Some(0),
                false,
                true,
                theme,
                cx,
                |_, _, _| {},
                |_, _, _| {},
            );
        }
        let mut control = div().w(px(234.)).flex_none().child(
            div()
                .id(("default-control", choice as usize))
                .h(px(31.))
                .px(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme.line)
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(13.))
                .text_color(if available { theme.text } else { theme.muted })
                .when(
                    available && !self.saving && self.configuration.is_some(),
                    |s| {
                        s.cursor_pointer()
                            .hover(move |s| s.bg(theme.hover))
                            .active(move |s| s.bg(theme.selected))
                    },
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if available && !this.saving && this.configuration.is_some() {
                        this.toggle_menu(choice);
                        cx.notify();
                    }
                }))
                .child(label)
                .when(available, |s| s.child("⌄")),
        );
        if self.menu == Some(choice) {
            let mut menu = dropdown::surface(theme).w(px(300.));
            for (index, (id, label)) in options.into_iter().enumerate() {
                menu = menu.child(
                    outline_button(("default-option", index), &label, theme)
                        .w_full()
                        .border_0()
                        .justify_start()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.choose(choice, id.clone(), cx)
                        })),
                );
            }
            if self.options(choice).is_empty() {
                menu = menu.child(note("Not set", theme));
            }
            control = control.child(menu);
        }
        control.into_any_element()
    }
}

impl Render for DefaultsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let selection = self.selection();
        let mut rows = card(theme);
        for (choice, label, glyph) in [
            (Choice::Agent, "Agent", icons::SET_AGENTS),
            (Choice::Model, "Model", icons::SET_MEMORY),
            (Choice::Thinking, "Thinking", icons::SET_DIAGNOSTICS),
        ] {
            rows = rows.child(
                row(theme, choice == Choice::Thinking)
                    .child(
                        div()
                            .size(px(28.))
                            .rounded(px(6.))
                            .bg(theme.raised)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icons::icon(glyph, px(16.), theme.text)),
                    )
                    .child(row_text(label, "", theme))
                    .children(
                        self.feedback(choice)
                            .map(|message| alert(message.to_owned(), theme)),
                    )
                    .child(self.control(choice, choice.value(&selection), cx, theme)),
            );
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn thinking_select_is_disabled_without_levels(cx: &mut gpui::TestAppContext) {
        let page = cx.new(|cx| DefaultsPanel::new(crate::settings::tests::session(), cx));
        page.read_with(cx, |page, _| {
            assert!(page.control_disabled(Choice::Thinking));
            assert!(!page.control_disabled(Choice::Model));
        });
    }

    #[gpui::test]
    fn failed_catalog_read_keeps_choices_quiet(cx: &mut gpui::TestAppContext) {
        cx.new(|cx| {
            let mut page = DefaultsPanel::new(crate::settings::tests::session(), cx);
            let catalog = AccountCatalog {
                provider_id: "provider".into(),
                account_id: "account".into(),
                revision: 1,
                models: Vec::new(),
                usage: None,
            };
            page.finish_catalog_read(Ok(vec![catalog]));
            page.last_model_label = Some(("provider\nmodel".into(), "Known model".into()));
            page.finish_catalog_read(Err(ClientError::Offline));
            assert_eq!(page.catalogs[0].account_id, "account");
            assert_eq!(
                page.control_label(Choice::Model, "provider\nmodel"),
                "Known model"
            );
            assert_eq!(page.feedback(Choice::Model), None);
            page
        });
    }

    #[gpui::test]
    fn rejected_default_keeps_the_saved_choice_and_marks_only_that_control(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.new(|cx| {
            let mut page = DefaultsPanel::new(crate::settings::tests::session(), cx);
            let mut saved = page.selection();
            saved.provider_id = "provider".into();
            saved.model_id = "saved".into();
            let configuration = Configuration {
                default_runtime: Some(saved.clone()),
                ..Configuration::default()
            };
            page.apply_configuration(configuration.clone());
            assert!(page.finish_save(
                Choice::Model,
                "provider\nrequested".into(),
                Err(ClientError::Forbidden)
            ));
            page.apply_configuration(configuration);
            assert_eq!(page.selection(), saved);
            assert_eq!(page.rejected.as_ref().unwrap().1, "provider\nrequested");
            assert_eq!(page.feedback(Choice::Model), Some(SAVE_ERROR));
            page.toggle_menu(Choice::Agent);
            assert_eq!(page.feedback(Choice::Model), Some(SAVE_ERROR));
            page.toggle_menu(Choice::Model);
            assert_eq!(page.feedback(Choice::Model), None);

            page.finish_save(
                Choice::Model,
                "provider\nrequested".into(),
                Err(ClientError::Forbidden),
            );
            saved.model_id = "other".into();
            page.apply_configuration(Configuration {
                revision: 2,
                default_runtime: Some(saved),
                ..Configuration::default()
            });
            assert_eq!(page.feedback(Choice::Model), None);
            page
        });
    }

    #[gpui::test]
    fn defaults_render_without_catalogs(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| DefaultsPanel::new(crate::settings::tests::session(), cx));
        page.update(cx, |page, window, cx| {
            let _ = page.render(window, cx);
        })
        .unwrap();
    }
}
