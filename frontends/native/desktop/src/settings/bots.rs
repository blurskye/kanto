//! Bot defaults, the saved roster and each bot’s identity page.

use super::catalog::Page;
use super::detail::{Trail, TrailEvent};
use super::layout::{
    card, chevron, compact_row, compact_section, icon_button, note, run, segment, segments,
};
use crate::avatar;
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{
    div, prelude::*, AnyElement, ClickEvent, Context, Entity, Render, Subscription, Window,
};
use kanto_client::bots::BotConnection;
use kanto_client::configuration::ConfigurationConnection;
use kanto_client::connection::ClientError;
use kanto_contracts::bots::{Bot, CopyMethod};
use kanto_contracts::configuration::Configuration;

mod editor;
mod model;
use editor::Editor;

#[cfg(test)]
mod tests;

const COPY_TITLE: &str = "Project copies";
const COPY_META: &str = "How a bot's own copy of a project is made";
const METHODS: [(CopyMethod, &str); 2] = [
    (CopyMethod::Worktree, "Git worktree"),
    (CopyMethod::PlainCopy, "Plain copy"),
];

pub(super) struct OpenSecrets;
impl gpui::EventEmitter<OpenSecrets> for BotsPage {}

pub struct BotsPage {
    session: Session,
    method: Option<CopyMethod>,
    bots: Option<Vec<Bot>>,
    busy: bool,
    configuration: Option<Configuration>,
    engine_keys: Vec<String>,
    engine_keys_confirmed: bool,
    engine_keys_loading: bool,
    engine_keys_retry: Option<gpui::Task<()>>,
    projects: Option<Vec<kanto_contracts::projects::ProjectDirectory>>,
    project_names: std::collections::HashMap<String, String>,
    projects_loading: bool,
    projects_retry: Option<gpui::Task<()>>,
    catalogs: Vec<kanto_contracts::providers::catalog::AccountCatalog>,
    trail: Entity<Trail>,
    _trail_changes: Subscription,
    editor: Option<Editor>,
    pending_new: bool,
    pending_edit: Option<String>,
    loading: bool,
}

impl BotsPage {
    pub fn new(session: Session, trail: Entity<Trail>, cx: &mut Context<Self>) -> Self {
        let changes = cx.subscribe(&trail, |page, _, event: &TrailEvent, cx| {
            if matches!(
                event,
                TrailEvent::Close {
                    page: Page::Bots,
                    ..
                }
            ) {
                page.editor = None;
                cx.notify();
            }
        });
        Self {
            session,
            method: None,
            bots: None,
            busy: false,
            configuration: None,
            projects: None,
            project_names: std::collections::HashMap::new(),
            projects_loading: false,
            projects_retry: None,
            catalogs: Vec::new(),
            engine_keys: Vec::new(),
            engine_keys_confirmed: false,
            engine_keys_loading: false,
            engine_keys_retry: None,
            trail,
            _trail_changes: changes,
            editor: None,
            pending_new: false,
            pending_edit: None,
            loading: false,
        }
    }

    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.loading = true;
        self.load_engine_keys(cx);
        self.load_projects(cx);
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                Ok((
                    connection.load_configuration().await,
                    connection.bots().await,
                ))
            },
            |page, result, cx| {
                if let Ok((configuration, bots)) = result {
                    page.on_loaded(configuration, bots, cx);
                }
            },
        );
    }

    fn on_loaded(
        &mut self,
        configuration: Result<Configuration, ClientError>,
        bots: Result<Vec<Bot>, ClientError>,
        cx: &mut Context<Self>,
    ) {
        self.loading = false;
        if let Ok(configuration) = configuration {
            self.method = Some(configuration.preferences.bots.copy_method);
            self.configuration = Some(configuration);
            self.seed_new();
        }
        if let Ok(bots) = bots {
            self.bots = Some(bots);
        }
        self.load_model_catalogs(cx);
        cx.notify();
    }

    fn load_projects(&mut self, cx: &mut Context<Self>) {
        if self.projects_loading {
            return;
        }
        self.projects_retry = None;
        self.projects_loading = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                use kanto_client::projects::ProjectConnection;
                connection
                    .projects()
                    .await
                    .map_err(|error| error.to_string())
            },
            Self::on_projects,
        );
    }

    fn on_projects(
        &mut self,
        result: Result<Vec<kanto_contracts::projects::ProjectDirectory>, String>,
        cx: &mut Context<Self>,
    ) {
        self.projects_loading = false;
        match result {
            Ok(projects) => {
                self.project_names.extend(
                    projects
                        .iter()
                        .filter(|p| !p.label.trim().is_empty())
                        .map(|p| (p.id.clone(), p.label.clone())),
                );
                self.projects = Some(projects);
            }
            Err(_) => {
                self.projects_retry = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(2))
                        .await;
                    this.update(cx, |page, cx| page.load_projects(cx)).ok();
                }));
            }
        }
        cx.notify();
    }

    fn load_engine_keys(&mut self, cx: &mut Context<Self>) {
        if self.engine_keys_loading {
            return;
        }
        self.engine_keys_retry = None;
        self.engine_keys_loading = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                use kanto_client::secrets::SecretsConnection;
                let mut keys = Vec::new();
                let mut after = None;
                loop {
                    let list = connection
                        .list_secrets(None, after)
                        .await
                        .map_err(|error| error.to_string())?;
                    keys.extend(
                        list.items
                            .into_iter()
                            .filter(|s| s.state != kanto_contracts::secrets::SecretState::Revoked)
                            .map(|s| s.definition.name),
                    );
                    after = list.next_after;
                    if after.is_none() {
                        break;
                    }
                }
                keys.sort();
                keys.dedup();
                Ok(keys)
            },
            Self::on_engine_keys,
        );
    }

    fn on_engine_keys(&mut self, result: Result<Vec<String>, String>, cx: &mut Context<Self>) {
        self.engine_keys_loading = false;
        match result {
            Ok(keys) => {
                self.engine_keys = keys;
                self.engine_keys_confirmed = true;
            }
            Err(_) => {
                // Keep the last complete list. A failed page is not an empty result.
                self.engine_keys_retry = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(2))
                        .await;
                    this.update(cx, |page, cx| page.load_engine_keys(cx)).ok();
                }));
            }
        }
        cx.notify();
    }

    fn engine_keys_empty(&self) -> bool {
        self.engine_keys_confirmed && self.engine_keys.is_empty()
    }

    fn choose(&mut self, method: CopyMethod, cx: &mut Context<Self>) {
        if self.busy || self.method.is_none() || self.method == Some(method) {
            return;
        }
        self.busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                save_copy_method(&connection, method)
                    .await
                    .map_err(|error| error.to_string())
            },
            |page, result, cx| {
                page.busy = false;
                if let Ok(configuration) = result {
                    page.method = Some(configuration.preferences.bots.copy_method);
                }
                cx.notify();
            },
        );
    }

    fn sections(&self, theme: Theme, cx: &mut Context<Self>) -> [(&'static str, AnyElement); 2] {
        let mut control = div();
        if let Some(method) = self.method {
            control = segments(theme);
            for (index, (value, label)) in METHODS.into_iter().enumerate() {
                control = control.child(
                    segment(("bot-copy-method", index), label, method == value, theme)
                        // The mock has no distinct pressed style or transition for segments.
                        .active(move |style| style.text_color(theme.text))
                        .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                            page.choose(value, cx);
                        })),
                );
            }
        }
        let defaults = card(theme).child(compact_row(COPY_TITLE, COPY_META, control, theme));
        let list = match &self.bots {
            Some(bots) if bots.is_empty() => {
                note("No bots", theme).min_h(px(28.)).flex().items_center()
            }
            Some(bots) => {
                let mut list = card(theme);
                for (index, bot) in bots.iter().enumerate() {
                    let text = compact_row(&bot.name, bot.engine.label(), div(), theme)
                        .flex_1()
                        .min_w_0()
                        .px_0();
                    list = list.child(
                        div()
                            .id(("settings-bot-row", index))
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.hover))
                            // The mock row has no distinct pressed style or transition.
                            .active(move |s| s.bg(theme.hover))
                            .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
                                page.open(Some(index), window, cx);
                            }))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .px(px(12.))
                            .when(index + 1 < bots.len(), |row| {
                                row.border_b_1().border_color(theme.line)
                            })
                            .child(
                                div()
                                    .size(px(32.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(avatar::avatar(
                                        ("settings-bot-face", index),
                                        avatar::Look::of(bot),
                                        28.,
                                        theme,
                                    )),
                            )
                            .child(text)
                            .child(chevron(theme)),
                    );
                }
                list
            }
            None => div(),
        };
        [
            ("Bot defaults", defaults.into_any_element()),
            ("Bots", list.into_any_element()),
        ]
    }
}

// Read the current revision before changing this one preference, as General settings does.
async fn save_copy_method(
    connection: &impl ConfigurationConnection,
    method: CopyMethod,
) -> Result<Configuration, ClientError> {
    let mut configuration = connection.load_configuration().await?;
    configuration.preferences.bots.copy_method = method;
    connection.save_configuration(configuration).await
}

impl Render for BotsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        self.open_pending(window, cx);
        if self.editor.is_some() {
            return self.detail(theme, window, cx).into_any_element();
        }
        let mut page = div().flex().flex_col().gap(px(32.));
        for (title, body) in self.sections(theme, cx) {
            let mut action = div();
            if title == "Bots" {
                action = action.child(
                    icon_button("settings-new-bot", crate::icons::KIT_PLUS, "New bot", theme)
                        .active(move |s| s.bg(theme.hover))
                        .on_click(cx.listener(|page, _: &ClickEvent, window, cx| {
                            page.open(None, window, cx)
                        })),
                );
            }
            page = page.child(compact_section(title, action, body, theme));
        }
        page.into_any_element()
    }
}
