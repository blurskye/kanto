//! Network & proxies: the default proxy for new connections, the proxies it can use, and the proxy
//! that each MCP server connects through. Changes apply to new connections. The whole configuration
//! is saved under the revision it was read at.

use super::layout::{
    add_button, alert, card, compact_row, compact_section, danger_button, footer, input_box, note,
    outline_button, primary_button, primary_button_off, run, select, select_with_hint, tall_box,
};
use super::modal::provider as modal;
use super::models::retry_read;
use crate::composer::input::{InputEvent, TextInput};
use crate::session::Session;
use crate::theme::{px, Theme};
use futures_util::StreamExt;
use gpui::{
    div, prelude::*, ClickEvent, Context, Div, Entity, Render, SharedString, Subscription, Task,
    Window,
};
use kanto_client::connection::ClientError;
use kanto_client::events::{subscribe, tokio_sleeper, Update};
use kanto_client::mcp_settings::McpSettingsConnection;
use kanto_client::network_settings::NetworkSettingsConnection;
use kanto_client::secrets::SecretsConnection;
use kanto_contracts::events::{AppEvent, ChangeDomain};
use kanto_contracts::mcp_settings::McpTransport;
use kanto_contracts::network_settings::{
    EgressBinding, NetworkConfiguration, NetworkOverride, NetworkScope, NetworkSettingsView,
    ProxyEndpoint, SaveNetworkSettingsRequest,
};
use kanto_contracts::secrets::SecretRef;

/// The most proxies a configuration holds.
const MAX_PROXIES: usize = 32;

/// The most MCP server pages read for the override choices.
const MAX_PAGES: usize = 20;

const ADDRESS: &str = "Address";
const PASSWORD: &str = "Password";
const PASSWORD_PICKER: usize = usize::MAX;
const REMOVE: &str = "Remove";
const SAVE: &str = "Save";
const SAVE_ERROR: &str = "Couldn't save the network settings. Try again.";

fn reject_capture_action(action: &str) -> bool {
    super::capture_settings_failures()
        && std::env::var_os("KANTO_CAPTURE_NETWORK_REJECTION")
            .and_then(|path| std::fs::read_to_string(path).ok())
            .is_some_and(|rejection| rejection == action)
}

/// Where an egress choice applies: the default, or one override.
#[derive(Clone)]
enum Target {
    Default,
    Override(NetworkScope),
}

/// The text fields of one proxy. Their text is copied into the draft whenever it changes.
struct ProxyRow {
    id: String,
    label: Entity<TextInput>,
    url: Entity<TextInput>,
    username: Entity<TextInput>,
    bypass: Entity<TextInput>,
    _subscriptions: Vec<Subscription>,
}

/// The network settings page.
pub struct NetworkPage {
    session: Session,
    open_route: Option<usize>,
    open_proxy: Option<usize>,
    /// The draft before opening the dialog, and whether it already had page edits.
    proxy_before: Option<(NetworkConfiguration, bool)>,
    show_targets: bool,
    focus: gpui::FocusHandle,
    focus_pending: bool,
    /// The configuration as saved, with the revision a save must name.
    saved: Option<NetworkSettingsView>,
    /// The revision the draft was made from. It differs from the saved one when someone else saved.
    base_revision: i64,
    /// The configuration being edited. Changes stay here until a save or a discard.
    draft: Option<NetworkConfiguration>,
    /// One row of text fields for each proxy in the draft.
    rows: Vec<ProxyRow>,
    /// The MCP servers that can have an override, with the label the page shows for each.
    targets: Vec<(NetworkScope, String)>,
    /// The secrets a proxy can take its password from, with the names shown for them.
    secrets: Vec<(SecretRef, String)>,
    target_labels: Vec<(NetworkScope, String)>,
    secret_labels: std::collections::HashMap<String, String>,
    watch: Option<Task<()>>,
    reading: bool,
    refresh_pending: bool,
    /// What the last check said about the saved configuration.
    busy: bool,
    message: Option<String>,
}

impl NetworkPage {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        Self {
            session,
            open_route: None,
            open_proxy: None,
            proxy_before: None,
            show_targets: false,
            focus: cx.focus_handle(),
            focus_pending: false,
            saved: None,
            base_revision: 0,
            draft: None,
            rows: Vec::new(),
            targets: Vec::new(),
            secrets: Vec::new(),
            target_labels: Vec::new(),
            secret_labels: Default::default(),
            watch: None,
            reading: false,
            refresh_pending: false,
            busy: false,
            message: None,
        }
    }

    /// Reads the saved configuration and choice lists on open and when their data changes.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        if self.watch.is_none() {
            let connection = self.session.connection.clone();
            let (send, mut changes) = futures_channel::mpsc::unbounded();
            let stream = crate::net::spawn(cx, async move {
                let mut events = subscribe(move || Ok(connection.clone()), tokio_sleeper());
                while let Some(update) = events.next().await {
                    if matches!(
                        update,
                        Update::Event(AppEvent::DataChanged {
                            domain: ChangeDomain::All
                                | ChangeDomain::Extensions
                                | ChangeDomain::Secrets,
                        })
                    ) && send.unbounded_send(()).is_err()
                    {
                        break;
                    }
                }
            });
            self.watch = Some(cx.spawn(async move |this, cx| {
                let _stream = stream;
                while changes.next().await.is_some() {
                    if this.update(cx, |page, cx| page.reload(cx)).is_err() {
                        break;
                    }
                }
            }));
        }
        self.reload(cx);
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.reading {
            self.refresh_pending = true;
            return;
        }
        self.reading = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                let targets = async {
                    let mut targets = Vec::new();
                    let mut after = None;
                    for _ in 0..MAX_PAGES {
                        let page =
                            retry_read(|| connection.list_mcp_settings(after.clone())).await?;
                        for server in page.items {
                            if matches!(
                                server.definition.transport,
                                McpTransport::StreamableHttp { .. }
                            ) {
                                targets.push((
                                    NetworkScope::Mcp(server.reference.id),
                                    server.definition.label,
                                ));
                            }
                        }
                        after = page.next_after;
                        if after.is_none() {
                            break;
                        }
                    }
                    Ok::<_, ClientError>(targets)
                };
                let secrets = async {
                    let mut secrets = Vec::new();
                    let mut after = None;
                    for _ in 0..MAX_PAGES {
                        let page =
                            retry_read(|| connection.list_secrets(None, after.clone())).await?;
                        secrets.extend(
                            page.items
                                .into_iter()
                                .map(|secret| (secret.reference, secret.definition.name)),
                        );
                        after = page.next_after;
                        if after.is_none() {
                            break;
                        }
                    }
                    Ok::<_, ClientError>(secrets)
                };
                let view = async {
                    if reject_capture_action("load") {
                        return Err(ClientError::Offline);
                    }
                    retry_read(|| connection.load_network_settings()).await
                };
                let (view, targets, secrets) = futures_util::join!(view, targets, secrets);
                Ok((view.ok(), targets.ok(), secrets.ok()))
            },
            move |page, result, cx| {
                page.reading = false;
                let (view, targets, secrets) = result.unwrap_or_default();
                page.apply_read(view, targets, secrets, cx);
                page.refresh_if_pending(cx);
            },
        );
    }

    fn refresh_if_pending(&mut self, cx: &mut Context<Self>) {
        if !self.busy && std::mem::take(&mut self.refresh_pending) {
            self.reload(cx);
        }
    }

    fn apply_read(
        &mut self,
        view: Option<NetworkSettingsView>,
        targets: Option<Vec<(NetworkScope, String)>>,
        secrets: Option<Vec<(SecretRef, String)>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(targets) = targets {
            for (scope, name) in &targets {
                if let Some((_, label)) =
                    self.target_labels.iter_mut().find(|(key, _)| key == scope)
                {
                    label.clone_from(name);
                } else {
                    self.target_labels.push((scope.clone(), name.clone()));
                }
            }
            self.targets = targets;
        }
        if let Some(secrets) = secrets {
            self.secret_labels.extend(
                secrets
                    .iter()
                    .map(|(reference, name)| (reference.id.clone(), name.clone())),
            );
            self.secrets = secrets;
        }
        if let Some(view) = view.filter(|view| {
            self.saved
                .as_ref()
                .is_none_or(|saved| saved.revision <= view.revision)
        }) {
            self.accept(view, cx);
        }
        cx.notify();
    }

    /// Takes a saved view. A draft with unsaved edits stays; a draft without them moves to the new
    /// configuration. The saved view always updates, so a save names the current revision.
    fn accept(&mut self, view: NetworkSettingsView, cx: &mut Context<Self>) {
        let clean = match (&self.saved, &self.draft) {
            (Some(saved), Some(draft)) => draft == &saved.configuration,
            _ => true,
        };
        if clean
            && self
                .saved
                .as_ref()
                .is_none_or(|saved| saved.revision != view.revision)
        {
            let open_id = self
                .open_proxy
                .and_then(|index| self.rows.get(index))
                .map(|row| row.id.clone());
            self.base_revision = view.revision;
            self.draft = Some(view.configuration.clone());
            self.rebuild_rows(cx);
            self.open_proxy = open_id.and_then(|id| self.rows.iter().position(|row| row.id == id));
            self.proxy_before = self.open_proxy.map(|_| (view.configuration.clone(), false));
        }
        self.saved = Some(view);
        cx.notify();
    }

    /// Makes one row of text fields for each proxy in the draft, filled with its values.
    fn rebuild_rows(&mut self, cx: &mut Context<Self>) {
        let proxies = self
            .draft
            .as_ref()
            .map(|draft| draft.proxies.clone())
            .unwrap_or_default();
        self.rows = proxies
            .iter()
            .map(|proxy| Self::make_row(proxy, cx))
            .collect();
    }

    fn make_row(proxy: &ProxyEndpoint, cx: &mut Context<Self>) -> ProxyRow {
        let label = text_field(cx, "", &proxy.label, false);
        let url = text_field(cx, "https://…", &proxy.url, false);
        let username = text_field(cx, "", proxy.username.as_deref().unwrap_or(""), false);
        let bypass = text_field(
            cx,
            "One host per line",
            &proxy.bypass_hosts.join("\n"),
            true,
        );
        let subscriptions = [label.clone(), url.clone(), username.clone(), bypass.clone()]
            .into_iter()
            .map(|input| {
                cx.subscribe(&input, |this: &mut Self, _input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Changed) {
                        this.sync_rows(cx);
                    }
                })
            })
            .collect();
        ProxyRow {
            id: proxy.id.clone(),
            label,
            url,
            username,
            bypass,
            _subscriptions: subscriptions,
        }
    }

    /// Copies the text fields into the draft, so the draft always holds what was typed.
    fn sync_rows(&mut self, cx: &mut Context<Self>) {
        let edits: Vec<(String, String, String, String, String)> = self
            .rows
            .iter()
            .map(|row| {
                (
                    row.id.clone(),
                    row.label.read(cx).text().to_owned(),
                    row.url.read(cx).text().to_owned(),
                    row.username.read(cx).text().to_owned(),
                    row.bypass.read(cx).text().to_owned(),
                )
            })
            .collect();
        if let Some(draft) = self.draft.as_mut() {
            for (id, label, url, username, bypass) in edits {
                if let Some(proxy) = draft.proxies.iter_mut().find(|proxy| proxy.id == id) {
                    proxy.label = label;
                    proxy.url = url;
                    proxy.username = (!username.is_empty()).then_some(username);
                    proxy.bypass_hosts = bypass
                        .lines()
                        .map(str::trim)
                        .filter(|host| !host.is_empty())
                        .map(str::to_owned)
                        .collect();
                }
            }
        }
        self.clear_feedback();
        cx.notify();
    }

    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut NetworkConfiguration)) {
        if let Some(draft) = self.draft.as_mut() {
            change(draft);
            self.clear_feedback();
            cx.notify();
        }
    }

    fn set_egress(&mut self, target: Target, binding: EgressBinding, cx: &mut Context<Self>) {
        self.open_route = None;
        self.edit(cx, move |draft| match target {
            Target::Default => draft.default_egress = binding,
            Target::Override(scope) => {
                if let Some(row) = draft.overrides.iter_mut().find(|row| row.scope == scope) {
                    row.binding = binding;
                }
            }
        });
    }

    fn set_password(&mut self, id: String, password: Option<SecretRef>, cx: &mut Context<Self>) {
        self.edit(cx, move |draft| {
            if let Some(proxy) = draft.proxies.iter_mut().find(|proxy| proxy.id == id) {
                proxy.password = password;
            }
        });
    }

    fn add_override(&mut self, scope: NetworkScope, cx: &mut Context<Self>) {
        self.edit(cx, move |draft| {
            if !draft.overrides.iter().any(|row| row.scope == scope) {
                draft.overrides.push(NetworkOverride {
                    scope,
                    binding: EgressBinding::Inherit,
                });
            }
        });
    }

    fn reset_override(&mut self, scope: NetworkScope, cx: &mut Context<Self>) {
        self.edit(cx, move |draft| {
            draft.overrides.retain(|row| row.scope != scope)
        });
    }

    fn add_proxy(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        if draft.proxies.len() >= MAX_PROXIES {
            return;
        }
        self.proxy_before = Some((
            draft.clone(),
            self.saved
                .as_ref()
                .is_some_and(|saved| saved.configuration != *draft),
        ));
        let proxy = ProxyEndpoint {
            id: new_proxy_id(),
            label: String::new(),
            url: String::new(),
            username: None,
            password: None,
            bypass_hosts: Vec::new(),
        };
        draft.proxies.push(proxy.clone());
        self.rows.push(Self::make_row(&proxy, cx));
        self.open_proxy = Some(self.rows.len() - 1);
        self.focus_pending = true;
        self.clear_feedback();
        cx.notify();
    }

    fn clear_feedback(&mut self) {
        self.message = None;
    }

    fn cancel_proxy(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.open_proxy = None;
        self.open_route = None;
        if let Some((mut before, dirty)) = self.proxy_before.take() {
            if let Some(saved) = self.saved.as_ref().filter(|_| !dirty) {
                self.base_revision = saved.revision;
                before = saved.configuration.clone();
            }
            if self.draft.as_ref() != Some(&before) {
                self.draft = Some(before);
                self.rebuild_rows(cx);
            }
        }
        self.clear_feedback();
        cx.notify();
    }

    /// Removes a proxy that nothing uses. A proxy in use is kept, and the page says why.
    fn remove_proxy(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        let in_use = matches!(&draft.default_egress, EgressBinding::Proxy(used) if *used == id)
            || draft
                .overrides
                .iter()
                .any(|row| matches!(&row.binding, EgressBinding::Proxy(used) if *used == id));
        if in_use {
            self.message = Some(
                "Reset the default proxy and any overrides that use this proxy first.".to_owned(),
            );
            cx.notify();
            return;
        }
        draft.proxies.retain(|proxy| proxy.id != id);
        self.rows.retain(|row| row.id != id);
        self.open_proxy = None;
        self.proxy_before = None;
        self.clear_feedback();
        cx.notify();
    }

    /// Discards the draft and takes the saved configuration.
    fn discard(&mut self, cx: &mut Context<Self>) {
        let Some(saved) = self.saved.clone() else {
            return;
        };
        self.draft = Some(saved.configuration.clone());
        self.base_revision = saved.revision;
        self.rebuild_rows(cx);
        self.open_proxy = None;
        self.proxy_before = None;
        self.clear_feedback();
        self.reload(cx);
        cx.notify();
    }

    /// Publishes the whole draft under the revision it was read at.
    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.reading {
            return;
        }
        let (Some(saved), Some(draft)) = (self.saved.as_ref(), self.draft.as_ref()) else {
            return;
        };
        if draft == &saved.configuration {
            return;
        }
        if self.base_revision != saved.revision {
            self.message = Some(SAVE_ERROR.into());
            cx.notify();
            return;
        }
        let request = SaveNetworkSettingsRequest {
            expected_revision: saved.revision,
            configuration: draft.clone(),
        };
        self.busy = true;
        self.clear_feedback();
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                if reject_capture_action("save") {
                    return Ok(Err(ClientError::Offline));
                }
                Ok(connection.save_network_settings(request).await)
            },
            |page, result, cx| {
                page.busy = false;
                match result.unwrap_or(Err(ClientError::Offline)) {
                    Ok(view) => {
                        page.base_revision = view.revision;
                        page.draft = Some(view.configuration.clone());
                        page.rebuild_rows(cx);
                        page.clear_feedback();
                        page.open_proxy = None;
                        page.proxy_before = None;
                        page.saved = Some(view);
                    }
                    Err(ClientError::Conflict) => {
                        page.message = Some(SAVE_ERROR.into());
                        page.refresh_pending = true;
                    }
                    Err(_) => page.message = Some(SAVE_ERROR.into()),
                }
                page.refresh_if_pending(cx);
                cx.notify();
            },
        );
    }

    fn service_label(&self, scope: &NetworkScope) -> &str {
        self.target_labels
            .iter()
            .find(|(known, _)| known == scope)
            .map_or("Service", |(_, label)| label.as_str())
    }

    /// The choices for one egress setting: the background service's proxy, no proxy, or one proxy.
    /// `base` keeps the element IDs of different settings apart.
    fn egress_row(
        &self,
        cx: &mut Context<Self>,
        theme: Theme,
        target: Target,
        current: &EgressBinding,
        proxies: &[ProxyEndpoint],
        base: usize,
    ) -> gpui::AnyElement {
        let mut bindings = vec![EgressBinding::Inherit, EgressBinding::Direct];
        let mut labels: Vec<SharedString> = vec!["System default".into(), "Direct".into()];
        for proxy in proxies {
            bindings.push(EgressBinding::Proxy(proxy.id.clone()));
            labels.push(if proxy.label.is_empty() {
                "Unnamed proxy".into()
            } else {
                proxy.label.clone().into()
            });
        }
        let selected = bindings.iter().position(|binding| binding == current);
        div()
            .id(("network-route", base))
            .child(select(
                "route-picker",
                260.,
                &labels,
                selected,
                self.open_route == Some(base),
                self.busy,
                theme,
                cx,
                move |this, open, cx| {
                    if open || this.open_route == Some(base) {
                        this.open_route = open.then_some(base);
                        cx.notify();
                    }
                },
                move |this, choice, cx| {
                    this.set_egress(target.clone(), bindings[choice].clone(), cx);
                },
            ))
            .into_any_element()
    }

    fn proxies_section(
        &self,
        cx: &mut Context<Self>,
        theme: Theme,
        draft: &NetworkConfiguration,
    ) -> impl IntoElement {
        let mut list = if draft.proxies.is_empty() {
            div()
                .flex()
                .items_center()
                .h(px(28.))
                .child(note("No proxies", theme))
        } else {
            card(theme)
        };
        for (index, row) in self.rows.iter().enumerate() {
            let Some(proxy) = draft.proxies.iter().find(|proxy| proxy.id == row.id) else {
                continue;
            };
            list = list.child(
                div()
                    .id(("proxy-details", index))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_proxy = Some(index);
                        this.proxy_before = this.draft.clone().map(|draft| {
                            let dirty = this
                                .saved
                                .as_ref()
                                .is_some_and(|saved| saved.configuration != draft);
                            (draft, dirty)
                        });
                        this.clear_feedback();
                        this.focus_pending = true;
                        cx.notify();
                    }))
                    .child(compact_row(
                        &proxy.label,
                        &proxy.url,
                        note("›", theme),
                        theme,
                    )),
            );
        }
        let can_add = draft.proxies.len() < MAX_PROXIES;
        let action = add_button("network-add-proxy", "Add proxy", can_add, theme)
            .when(can_add, |button| {
                button.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.add_proxy(cx)))
            });
        compact_section("Proxies", action, list, theme)
    }

    fn proxy_card(
        &self,
        cx: &mut Context<Self>,
        theme: Theme,
        row: &ProxyRow,
        proxy: &ProxyEndpoint,
    ) -> Div {
        let mut references = vec![None];
        let mut labels: Vec<SharedString> = vec!["None".into()];
        for (reference, label) in &self.secrets {
            references.push(Some(reference.clone()));
            labels.push(label.clone().into());
        }
        let mut unavailable = None;
        let selected = references
            .iter()
            .position(|reference| reference == &proxy.password)
            .unwrap_or_else(|| {
                let index = references.len();
                unavailable = Some(index);
                references.push(proxy.password.clone());
                labels.push(
                    proxy
                        .password
                        .as_ref()
                        .and_then(|reference| self.secret_labels.get(&reference.id))
                        .map_or("Saved secret not listed", String::as_str)
                        .to_owned()
                        .into(),
                );
                index
            });
        let id = proxy.id.clone();
        let password = select_with_hint(
            "network-password",
            210.,
            &labels,
            Some(selected),
            self.open_route == Some(PASSWORD_PICKER),
            self.busy,
            "",
            unavailable,
            theme,
            cx,
            |this, open, cx| {
                if open || this.open_route == Some(PASSWORD_PICKER) {
                    this.open_route = open.then_some(PASSWORD_PICKER);
                    cx.notify();
                }
            },
            move |this, choice, cx| {
                this.set_password(id.clone(), references[choice].clone(), cx);
            },
        );
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(field_title("Name", theme))
            .child(input_box(row.label.clone(), theme))
            .child(field_title(ADDRESS, theme))
            .child(input_box(row.url.clone(), theme))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(field_title("Username", theme))
                            .child(input_box(row.username.clone(), theme)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(field_title(PASSWORD, theme))
                            .child(password),
                    ),
            )
            .child(field_title("Skip for", theme))
            .child(
                tall_box(row.bypass.clone(), theme)
                    .h(px(84.))
                    .min_h(px(84.)),
            )
    }

    fn overrides_section(
        &self,
        cx: &mut Context<Self>,
        theme: Theme,
        draft: &NetworkConfiguration,
    ) -> impl IntoElement {
        let mut body = if draft.overrides.is_empty() {
            div().child(
                div()
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .child(note("No services", theme)),
            )
        } else {
            card(theme)
        };
        for (index, row) in draft.overrides.iter().enumerate() {
            let label = self.service_label(&row.scope).to_owned();
            let reset = cx.listener({
                let scope = row.scope.clone();
                move |this, _: &ClickEvent, _, cx| this.reset_override(scope.clone(), cx)
            });
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(note(label, theme))
                    .child(self.egress_row(
                        cx,
                        theme,
                        Target::Override(row.scope.clone()),
                        &row.binding,
                        &draft.proxies,
                        index + 1,
                    ))
                    .child(
                        div().flex().flex_row().child(
                            outline_button(("network-reset", index), "Reset to default", theme)
                                .on_click(reset),
                        ),
                    ),
            );
        }
        for (index, (scope, label)) in self.targets.iter().enumerate() {
            if !self.show_targets {
                continue;
            }
            if draft.overrides.iter().any(|row| &row.scope == scope) {
                continue;
            }
            let add = cx.listener({
                let scope = scope.clone();
                move |this, _: &ClickEvent, _, cx| this.add_override(scope.clone(), cx)
            });
            body = body.child(
                div().flex().flex_row().child(
                    outline_button(
                        ("network-add-override", index),
                        &format!("Add override: {label}"),
                        theme,
                    )
                    .on_click(add),
                ),
            );
        }
        let can_add = self
            .targets
            .iter()
            .any(|(scope, _)| !draft.overrides.iter().any(|row| &row.scope == scope));
        let add = add_button("network-add-route", "Add service", can_add, theme).when(
            can_add,
            |button| {
                button.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.show_targets = !this.show_targets;
                    cx.notify();
                }))
            },
        );
        compact_section("Per-service proxies", add, body, theme)
    }

    fn actions(
        &self,
        cx: &mut Context<Self>,
        theme: Theme,
        dirty: bool,
        proxy: Option<&ProxyEndpoint>,
        draft: &NetworkConfiguration,
    ) -> Div {
        let mut row = footer();
        if let Some(proxy) = proxy {
            let in_use = matches!(&draft.default_egress, EgressBinding::Proxy(id) if *id == proxy.id)
                || draft.overrides.iter().any(
                    |entry| matches!(&entry.binding, EgressBinding::Proxy(id) if *id == proxy.id),
                );
            let remove = danger_button("network-remove", REMOVE, theme).pl(px(0.));
            row = row
                .child(if in_use || self.busy {
                    remove.opacity(0.5).cursor_default().into_any_element()
                } else {
                    let id = proxy.id.clone();
                    remove
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.remove_proxy(id.clone(), cx)
                        }))
                        .into_any_element()
                })
                .child(div().flex_1());
        }
        if dirty || proxy.is_some() {
            let in_dialog = proxy.is_some();
            let cancel = outline_button("network-cancel", "Cancel", theme).min_w(px(64.));
            row = row
                .child(if self.busy {
                    cancel.opacity(0.5).cursor_default().into_any_element()
                } else {
                    cancel
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if in_dialog {
                                this.cancel_proxy(cx);
                            } else {
                                this.discard(cx);
                            }
                        }))
                        .into_any_element()
                })
                .child(if dirty && !self.busy {
                    primary_button("network-save", SAVE, theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx)))
                        .into_any_element()
                } else {
                    primary_button_off("network-save", SAVE, theme).into_any_element()
                });
        }
        row
    }

    fn action_feedback(&self, theme: Theme) -> Div {
        div()
            .min_h(px(18.))
            .text_right()
            .when_some(self.message.as_ref(), |body, message| {
                body.child(alert(message.clone(), theme).line_height(px(18.)))
            })
    }
}

/// A text field filled with `text`.
fn text_field(
    cx: &mut Context<NetworkPage>,
    placeholder: &'static str,
    text: &str,
    multiline: bool,
) -> Entity<TextInput> {
    let input = cx.new(|cx| TextInput::new(cx, placeholder, multiline, false));
    input.update(cx, |input, cx| input.set_text(text, cx));
    input
}

/// A small heading above one field.
fn field_title(title: &'static str, theme: Theme) -> Div {
    div()
        .text_size(px(13.))
        .text_color(theme.secondary)
        .child(title)
}

/// An ID for a new proxy. A clock reading and a counter keep two additions from matching.
fn new_proxy_id() -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    format!("proxy-{millis}-{sequence}")
}

impl Render for NetworkPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        let mut page = div()
            .id("network-settings")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(px(28.))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    if this.open_route.take().is_none() && this.open_proxy.is_some() {
                        this.cancel_proxy(cx);
                    }
                    this.show_targets = false;
                    cx.notify();
                    cx.stop_propagation();
                }
            }));
        let (Some(saved), Some(draft)) = (self.saved.clone(), self.draft.clone()) else {
            return page;
        };
        let dirty = draft != saved.configuration;
        page = page.child(card(theme).child(compact_row(
            "Proxy",
            "",
            self.egress_row(
                cx,
                theme,
                Target::Default,
                &draft.default_egress,
                &draft.proxies,
                0,
            ),
            theme,
        )));
        page = page.child(self.proxies_section(cx, theme, &draft));
        page = page.child(self.overrides_section(cx, theme, &draft));
        if self.open_proxy.is_none() {
            page = page.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(self.actions(cx, theme, dirty, None, &draft))
                    .child(self.action_feedback(theme)),
            );
        }
        if let Some(index) = self.open_proxy {
            if let Some(row) = self.rows.get(index) {
                if let Some(proxy) = draft.proxies.iter().find(|p| p.id == row.id) {
                    let body = self.proxy_card(cx, theme, row, proxy);
                    let buttons = self.actions(cx, theme, dirty, Some(proxy), &draft);
                    page = page.child(modal(
                        if proxy.label.is_empty() {
                            "Add proxy"
                        } else {
                            "Proxy"
                        },
                        body,
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(buttons)
                            .child(self.action_feedback(theme)),
                        theme,
                        window,
                        cx,
                        Self::cancel_proxy,
                    ));
                }
            }
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, TestAppContext};

    fn page(cx: &mut TestAppContext) -> Entity<NetworkPage> {
        cx.new(|cx| {
            NetworkPage::new(
                Session {
                    connection: kanto_client::http::HttpConnection::new(
                        "http://localhost:9",
                        "test",
                    )
                    .unwrap()
                    .into(),
                    runtime_id: "test".into(),
                },
                cx,
            )
        })
    }

    fn saved() -> NetworkSettingsView {
        NetworkSettingsView {
            revision: 1,
            configuration: Default::default(),
            applicability: Vec::new(),
        }
    }

    #[gpui::test]
    fn failed_and_stale_reads_keep_password_edits_and_warn_only_after_save(
        cx: &mut TestAppContext,
    ) {
        page(cx).update(cx, |page, cx| {
            page.accept(saved(), cx);
            page.add_proxy(cx);
            let id = page.rows[0].id.clone();
            let secret = SecretRef {
                id: "test".into(),
                revision: 1,
            };
            page.set_password(id, Some(secret.clone()), cx);
            page.apply_read(None, None, None, cx);
            page.open_proxy = None;
            page.apply_read(
                Some(NetworkSettingsView {
                    revision: 2,
                    ..saved()
                }),
                Some(vec![]),
                Some(vec![]),
                cx,
            );
            assert_eq!(
                page.draft.as_ref().unwrap().proxies[0].password,
                Some(secret)
            );
            assert!(page.message.is_none());
            page.save(cx);
            assert_eq!(page.message.as_deref(), Some(SAVE_ERROR));
        });
    }

    #[test]
    fn proxy_controls_use_plain_labels() {
        assert_eq!(
            [ADDRESS, PASSWORD, REMOVE, SAVE],
            ["Address", "Password", "Remove", "Save"]
        );
    }
}
