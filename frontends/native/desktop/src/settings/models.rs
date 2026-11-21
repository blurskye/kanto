//! Per-model defaults from authenticated account catalogs. The existing advanced
//! settings editor owns capability checks, revisioned saves and cancel behavior.

use super::layout::{alert, card, compact_section, empty, input_box, row, row_text};
use crate::composer::input::{InputEvent, TextInput};
use crate::icons;
use crate::model_settings::{ModelSettingsDialog, ModelSettingsEvent};
use crate::session::Session;
use crate::theme::{px, Theme};
use futures_util::StreamExt;
use gpui::{
    anchored, deferred, div, point, prelude::*, AnchoredPositionMode, ClickEvent, Context, Entity,
    Render, Subscription, Task, Window,
};
use kanto_client::configuration::ConfigurationConnection;
use kanto_client::connection::ClientError;
use kanto_client::events::{subscribe, tokio_sleeper, Update};
use kanto_client::native::NativeConnection;
use kanto_client::providers::{ProviderAccountsConnection, ProviderCatalogConnection};
use kanto_contracts::configuration::{Codemode, Configuration};
use kanto_contracts::events::{AppEvent, ChangeDomain};
use kanto_contracts::providers::catalog::AccountCatalog;
use kanto_contracts::providers::inventory::all_providers;
use kanto_contracts::providers::model_settings::ModelSettingsTarget;

pub struct ModelsPage {
    session: Session,
    catalogs: Option<Vec<AccountCatalog>>,
    watch: Option<Task<()>>,
    loading: bool,
    search: Entity<TextInput>,
    _search_changes: Subscription,
    editor: Option<Entity<ModelSettingsDialog>>,
    editor_events: Option<Subscription>,
    configuration: Option<Configuration>,
    global_open: bool,
    saving: bool,
    mode_error: Option<&'static str>,
}

impl ModelsPage {
    pub(super) const TITLE: &'static str = "Models";

    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new(cx, "Search models", false, false));
        let changes = cx.subscribe(&search, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Changed) {
                cx.notify();
            }
        });
        Self {
            session,
            catalogs: None,
            watch: None,
            loading: false,
            search,
            _search_changes: changes,
            editor: None,
            editor_events: None,
            configuration: None,
            global_open: false,
            saving: false,
            mode_error: None,
        }
    }

    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        if self.watch.is_none() {
            self.watch = Some(watch_model_changes(&self.session, Self::reload, cx));
        }
        self.reload(cx);
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if !self.saving {
            self.load_configuration(cx);
        }
        if self.loading {
            return;
        }
        self.loading = true;
        let connection = self.session.connection.clone();
        super::layout::run(
            cx,
            async move { read_catalogs(&connection).await.map_err(|_| String::new()) },
            Self::finish_catalogs,
        );
    }

    fn finish_catalogs(
        &mut self,
        result: Result<Vec<AccountCatalog>, String>,
        cx: &mut Context<Self>,
    ) {
        if let Ok(catalogs) = result {
            self.catalogs = Some(catalogs);
        }
        self.loading = false;
        cx.notify();
    }

    fn load_configuration(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        super::layout::run(
            cx,
            async move {
                retry_read(|| connection.load_configuration())
                    .await
                    .map_err(|_| String::new())
            },
            |page, result, cx| {
                if let Ok(configuration) = result {
                    if !page.saving
                        && page
                            .configuration
                            .as_ref()
                            .is_none_or(|saved| configuration.revision >= saved.revision)
                    {
                        page.configuration = Some(configuration);
                        cx.notify();
                    }
                }
            },
        );
    }

    fn set_mode(&mut self, mode: Codemode, cx: &mut Context<Self>) {
        let Some(mut configuration) = self.configuration.clone() else {
            return;
        };
        if self.saving || configuration.preferences.codemode == mode {
            return;
        }
        configuration.preferences.codemode = mode;
        self.saving = true;
        self.mode_error = None;
        let connection = self.session.connection.clone();
        super::layout::run(
            cx,
            async move {
                if super::capture_settings_failures() {
                    return Err(String::new());
                }
                connection
                    .save_configuration(configuration)
                    .await
                    .map_err(|_| String::new())
            },
            |page, result, cx| {
                if page.finish_mode_save(result) {
                    // A rejected write can leave us on an old revision. Re-read, never re-submit.
                    page.load_configuration(cx);
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn finish_mode_save(&mut self, result: Result<Configuration, String>) -> bool {
        self.saving = false;
        match result {
            Ok(configuration) => {
                self.configuration = Some(configuration);
                self.mode_error = None;
                false
            }
            Err(_) => {
                self.mode_error = self
                    .global_open
                    .then_some("Couldn't save the codemode setting. Try again.");
                true
            }
        }
    }

    fn edit(&mut self, target: ModelSettingsTarget, label: String, cx: &mut Context<Self>) {
        let editor =
            cx.new(|cx| ModelSettingsDialog::for_model(self.session.clone(), target, label, cx));
        self.editor_events = Some(cx.subscribe(
            &editor,
            |this: &mut Self, _, event: &ModelSettingsEvent, cx| {
                if matches!(event, ModelSettingsEvent::Close) {
                    this.dismiss_dialog(cx);
                }
            },
        ));
        self.editor = Some(editor);
        cx.notify();
    }

    pub fn dismiss_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.editor.take().is_some() || self.global_open;
        self.global_open = false;
        self.mode_error = None;
        if open {
            self.editor_events = None;
            cx.notify();
        }
        open
    }
}

impl Render for ModelsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let query = self.search.read(cx).text().trim().to_lowercase();
        let mut list = card(theme).child(
            row(theme, true)
                .id("all-models")
                .cursor_pointer()
                .hover(move |s| s.bg(theme.hover))
                .active(move |s| s.bg(theme.hover))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.global_open = true;
                    cx.notify();
                }))
                .child(
                    div()
                        .size(px(28.))
                        .rounded(px(6.))
                        .bg(theme.raised)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icons::icon(icons::SET_POOLS, px(16.), theme.text)),
                )
                .child(row_text(
                    "All models",
                    format!(
                        "Codemode {}",
                        match self
                            .configuration
                            .as_ref()
                            .map(|c| c.preferences.codemode)
                            .unwrap_or_default()
                        {
                            Codemode::Off => "off",
                            Codemode::On => "on",
                            Codemode::Only => "only",
                        }
                    ),
                    theme,
                ))
                .child(div().text_color(theme.muted).child("›")),
        );
        let mut count = 0usize;
        if let Some(catalogs) = &self.catalogs {
            for provider in all_providers() {
                let rows: Vec<_> = catalogs
                    .iter()
                    .filter(|catalog| catalog.provider_id == provider.id)
                    .flat_map(|catalog| catalog.models.iter().map(move |model| (catalog, model)))
                    .filter(|(_, model)| {
                        model.is_conversation()
                            && matches_query(&query, &model.label, &model.id, provider.label)
                    })
                    .collect();
                if rows.is_empty() {
                    continue;
                }
                let mut group = div().flex().flex_col();
                for (index, (catalog, model)) in rows.iter().enumerate() {
                    let target = ModelSettingsTarget {
                        provider_id: catalog.provider_id.clone(),
                        account_id: catalog.account_id.clone(),
                        model_id: model.id.clone(),
                        chat_id: None,
                        catalog_revision: catalog.revision,
                    };
                    let label = if model.label.is_empty() {
                        model.id.clone()
                    } else {
                        model.label.clone()
                    };
                    group = group.child(
                        row(theme, index + 1 == rows.len())
                            .id(("model-default", count))
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.hover))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.edit(target.clone(), label.clone(), cx)
                            }))
                            .child(
                                div()
                                    .size(px(30.))
                                    .rounded(px(8.))
                                    .bg(theme.raised)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icons::icon(icons::SET_POOLS, px(18.), theme.text)),
                            )
                            .child(row_text(
                                if model.label.is_empty() {
                                    &model.id
                                } else {
                                    &model.label
                                },
                                "",
                                theme,
                            )),
                    );
                    count += 1;
                }
                list = list.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .pl(px(13.))
                                .text_size(px(13.))
                                .text_color(theme.muted)
                                .child(provider.label),
                        )
                        .child(group),
                );
            }
            if count == 0 {
                list = list.child(empty(
                    if query.is_empty() {
                        "No models"
                    } else {
                        "No models match."
                    },
                    theme,
                ));
            }
        }
        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .mt(px(-2.))
            .child(compact_section(
                Self::TITLE,
                div()
                    .w(px(200.))
                    .child(input_box(self.search.clone(), theme)),
                list,
                theme,
            ));
        if self.global_open {
            let mode = self
                .configuration
                .as_ref()
                .map(|c| c.preferences.codemode)
                .unwrap_or_default();
            let mut choices = div().flex().gap(px(6.));
            for (index, (label, value)) in [
                ("Off", Codemode::Off),
                ("On", Codemode::On),
                ("Only", Codemode::Only),
            ]
            .into_iter()
            .enumerate()
            {
                choices =
                    choices.child(
                        super::layout::segment(("code-mode", index), label, mode == value, theme)
                            .when(self.saving || self.configuration.is_none(), |s| {
                                s.opacity(0.5)
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_mode(value, cx)
                            })),
                    );
            }
            let body = div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_size(px(13.)).child("Codemode"))
                        .child(choices),
                )
                .when_some(self.mode_error, |body, message| {
                    body.child(alert(message.into(), theme))
                });
            page = page.child(super::modal::body_only(
                "All models",
                body,
                theme,
                window,
                cx,
                |this, cx| {
                    this.dismiss_dialog(cx);
                },
            ));
        }
        if let Some(editor) = &self.editor {
            let viewport = window.viewport_size();
            page = page.child(
                deferred(
                    anchored()
                        .position_mode(AnchoredPositionMode::Window)
                        .position(point(px(0.), px(0.)))
                        .child(
                            div()
                                .w(viewport.width)
                                .h(viewport.height)
                                .occlude()
                                .child(editor.clone()),
                        ),
                )
                .priority(5),
            );
        }
        page
    }
}

/// Publish a full catalog read or keep the last complete one.
pub(super) async fn read_catalogs(
    connection: &NativeConnection,
) -> Result<Vec<AccountCatalog>, ClientError> {
    let mut catalogs = Vec::new();
    for provider in all_providers() {
        let accounts =
            retry_read(|| connection.list_provider_accounts(provider.id.to_owned())).await?;
        for account in accounts.into_iter().filter(|account| account.enabled) {
            catalogs.push(
                retry_read(|| {
                    connection.list_provider_models(provider.id.to_owned(), account.id.clone())
                })
                .await?,
            );
        }
    }
    Ok(catalogs)
}

/// Retry transient reads once. Later changes and reconnects arrive on the push stream.
pub(super) async fn retry_read<T, F>(mut read: impl FnMut() -> F) -> Result<T, ClientError>
where
    F: std::future::Future<Output = Result<T, ClientError>>,
{
    match read().await {
        Err(error) if !error.definitely_rejected() => read().await,
        result => result,
    }
}

pub(super) fn watch_model_changes<V: 'static>(
    session: &Session,
    refresh: fn(&mut V, &mut Context<V>),
    cx: &mut Context<V>,
) -> Task<()> {
    let connection = session.connection.clone();
    let (send, mut changes) = futures_channel::mpsc::unbounded();
    let stream = crate::net::spawn(cx, async move {
        let mut events = subscribe(move || Ok(connection.clone()), tokio_sleeper());
        while let Some(update) = events.next().await {
            if matches!(
                update,
                Update::Event(AppEvent::DataChanged {
                    domain: ChangeDomain::All
                        | ChangeDomain::Accounts
                        | ChangeDomain::Catalog
                        | ChangeDomain::Pools,
                })
            ) && send.unbounded_send(()).is_err()
            {
                break;
            }
        }
    });
    cx.spawn(async move |this, cx| {
        let _stream = stream;
        while changes.next().await.is_some() {
            if this.update(cx, refresh).is_err() {
                break;
            }
        }
    })
}

fn matches_query(query: &str, label: &str, id: &str, provider: &str) -> bool {
    [label, id, provider]
        .iter()
        .any(|value| value.to_lowercase().contains(query))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn global_row_and_code_mode_dialog_render_without_catalogs(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let mut page = ModelsPage::new(crate::settings::tests::session(), cx);
            page.catalogs = Some(Vec::new());
            page.configuration = Some(Configuration::default());
            page
        });
        page.update(cx, |page, window, cx| {
            let _ = page.render(window, cx);
            page.global_open = true;
            let _ = page.render(window, cx);
            assert!(page.dismiss_dialog(cx));
            assert!(!page.global_open);
        })
        .unwrap();
    }

    #[gpui::test]
    fn failed_catalog_read_keeps_previous_catalogs(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        let page = cx.new(|cx| ModelsPage::new(crate::settings::tests::session(), cx));
        page.update(cx, |page, cx| {
            let saved = vec![AccountCatalog {
                provider_id: "custom".into(),
                account_id: "saved".into(),
                revision: 2,
                models: Vec::new(),
                usage: None,
            }];
            page.finish_catalogs(Ok(saved.clone()), cx);
            page.finish_catalogs(Err("private details".into()), cx);
            assert_eq!(page.catalogs.as_deref(), Some(saved.as_slice()));
            assert_eq!(page.mode_error, None);
        });
    }

    #[gpui::test]
    fn rejected_mode_save_keeps_current_mode_and_reports_locally(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        let page = cx.new(|cx| ModelsPage::new(crate::settings::tests::session(), cx));
        page.update(cx, |page, cx| {
            page.configuration = Some(Configuration::default());
            page.configuration.as_mut().unwrap().preferences.codemode = Codemode::Off;
            page.global_open = true;
            page.saving = true;
            assert!(page.finish_mode_save(Err("private details".into())));
            assert_eq!(
                page.configuration.as_ref().unwrap().preferences.codemode,
                Codemode::Off
            );
            assert_eq!(
                page.mode_error,
                Some("Couldn't save the codemode setting. Try again.")
            );
            assert!(page.dismiss_dialog(cx));
            assert_eq!(page.mode_error, None);
        });
    }

    #[test]
    fn model_search_includes_label_identity_and_provider() {
        assert!(matches_query("", "Sonnet", "claude-sonnet", "Anthropic"));
        assert!(matches_query(
            "sonnet",
            "Sonnet",
            "claude-sonnet",
            "Anthropic"
        ));
        assert!(matches_query(
            "claude-",
            "Sonnet",
            "claude-sonnet",
            "Anthropic"
        ));
        assert!(matches_query(
            "anthropic",
            "Sonnet",
            "claude-sonnet",
            "Anthropic"
        ));
        assert!(!matches_query(
            "openai",
            "Sonnet",
            "claude-sonnet",
            "Anthropic"
        ));
    }
}
