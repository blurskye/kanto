//! Providers & accounts: the accounts the daemon holds, and the changes the web offers on them.
//! Every read and change goes through the same provider account calls the web makes, and what a
//! row says and does comes from the shared presentation rules.

use super::capture_settings_failures;
use super::layout::{card, empty, input_box, outline_button, row, row_text, run, switch};
use super::modal;
use crate::composer::input::{InputEvent, TextInput};
use crate::theme::{px, Theme};
use crate::{net, session::Session};
#[cfg(test)]
use add_flow::Step;
use add_flow::{AddFlow, Choice};
use futures_util::StreamExt;
use gpui::{
    div, prelude::*, svg, ClickEvent, Context, Div, Entity, Render, Stateful, Subscription, Task,
    Window,
};
use kanto_client::configuration::ConfigurationConnection;
use kanto_client::connection::ClientError;
use kanto_client::events::{subscribe, tokio_sleeper, Update};
use kanto_client::providers::{ProviderAccountsConnection, ProviderCatalogConnection};
use kanto_contracts::events::{AppEvent, ChangeDomain};
use kanto_contracts::providers::accounts::{
    ConnectProviderAccountRequest, OAuthAttemptView, OAuthFlow, OAuthStartIntent,
    ProviderAccountView, RefreshProviderAccountRequest, UpdateProviderAccountRequest,
};
use kanto_contracts::providers::inventory::{all_providers, find_provider};
use kanto_contracts::providers::metadata::ConnectionMethod;
use kanto_frontend_shared::presentation::connection_methods::{
    find_method, method_kind, provider_connection_label, stored_connection, ConfirmedMethods,
    MethodKind,
};
use kanto_frontend_shared::presentation::provider_accounts as rules;
use std::time::{SystemTime, UNIX_EPOCH};

const SAVE_ERROR: &str = "Couldn't save the account. Try again.";
const NAME_SAVE_ERROR: &str = "Couldn't save the name. Try again.";
const REFRESH_ERROR: &str = "Couldn't refresh the account. Try again.";
const REMOVE_ERROR: &str = "Couldn't remove the account. Try again.";
const SIGN_IN_ERROR: &str = "Couldn't sign in to the account. Try again.";

/// A browser sign-in the page is running for one provider.
struct SignIn {
    provider: &'static str,
    attempt: String,
    account: Option<String>,
    name: Option<String>,
    phase: SignInPhase,
    redirect_error: bool,
    submitting_redirect: bool,
}

enum SignInPhase {
    Starting,
    Waiting {
        uri: Option<String>,
        instructions: String,
    },
    SavingName,
    NameNotSaved {
        account: String,
    },
    Ended,
}

impl SignIn {
    fn can_check(&self) -> bool {
        matches!(self.phase, SignInPhase::Waiting { .. }) && !self.submitting_redirect
    }

    fn error(&self) -> Option<&'static str> {
        (matches!(self.phase, SignInPhase::Ended) || self.redirect_error).then_some(SIGN_IN_ERROR)
    }
}

/// An API-key connection being entered for one provider.
struct KeyEntry {
    provider: &'static str,
    method: &'static ConnectionMethod,
    region: &'static str,
    label: Entity<TextInput>,
    key: Entity<TextInput>,
    /// Keeps the form repainting while its fields change.
    _changes: [Subscription; 2],
}

/// The Providers & accounts page. It reads the accounts when it is made and again after each change.
pub struct ProvidersPage {
    session: Session,
    /// The accounts of every provider; `None` until the first read finishes.
    accounts: Option<Vec<ProviderAccountView>>,
    account_error: Option<(String, AccountActionPlace, &'static str)>,
    reload_task: Option<Task<()>>,
    account_events: Option<Task<()>>,
    /// The account whose change is in flight.
    busy: Option<String>,
    /// The account whose removal is waiting for its second click.
    confirming: Option<String>,
    /// The "Add connection" dialog, with what it has asked so far; `None` when it is closed.
    adding: Option<AddFlow>,
    pending_provider: Option<&'static str>,
    provider_search: Entity<TextInput>,
    add_name: Entity<TextInput>,
    _provider_search_changes: Subscription,
    /// The Unofficial methods the person has already accepted.
    confirmed: ConfirmedMethods,
    selected: Option<String>,
    sign_in: Option<SignIn>,
    status_read: Option<Task<()>>,
    /// The API-key connection being entered, if any.
    key_entry: Option<KeyEntry>,
    key_busy: bool,
    key_message: Option<String>,
    /// The computer's name from the daemon configuration; `None` until it is read.
    machine_name: Option<String>,
    /// Where a pasted sign-in address goes. It is made when a sign-in starts.
    redirect: Option<Entity<TextInput>>,
    query: Entity<TextInput>,
    _query_changes: Subscription,
}

impl ProvidersPage {
    pub(super) const ADD_LABEL: &'static str = "Add provider";

    /// Reads the page's daemon data again. The settings window calls this each time the page opens.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        if self.account_events.is_none() {
            self.account_events = Some(self.watch_accounts(cx));
        }
        self.reload(cx);
        self.check_sign_in(cx);
    }

    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| TextInput::new(cx, "Search accounts", false, false));
        let query_changes = cx.subscribe(
            &query,
            |_this: &mut Self, _input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Changed) {
                    cx.notify();
                }
            },
        );
        let provider_search = cx.new(|cx| TextInput::new(cx, "Find a provider", false, false));
        let provider_search_changes = cx.subscribe(
            &provider_search,
            |_this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Changed) {
                    cx.notify();
                }
            },
        );
        Self {
            session,
            accounts: None,
            account_error: None,
            reload_task: None,
            account_events: None,
            busy: None,
            confirming: None,
            adding: None,
            pending_provider: None,
            provider_search,
            add_name: cx.new(|cx| TextInput::new(cx, "", false, false)),
            _provider_search_changes: provider_search_changes,
            confirmed: ConfirmedMethods::default(),
            selected: None,
            sign_in: None,
            status_read: None,
            key_entry: None,
            key_busy: false,
            key_message: None,
            machine_name: None,
            redirect: None,
            query,
            _query_changes: query_changes,
        }
    }

    /// Re-read after account changes (including OAuth settlement) or reconnects.
    fn watch_accounts(&self, cx: &mut Context<Self>) -> Task<()> {
        let connection = self.session.connection.clone();
        let (send, mut changes) = futures_channel::mpsc::unbounded();
        let stream = net::spawn(cx, async move {
            let mut events = subscribe(move || Ok(connection.clone()), tokio_sleeper());
            while let Some(update) = events.next().await {
                if matches!(
                    update,
                    Update::Event(AppEvent::DataChanged {
                        domain: ChangeDomain::All | ChangeDomain::Accounts,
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
                if this
                    .update(cx, |page, cx| {
                        page.reload(cx);
                        page.check_sign_in(cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
    }

    /// A partial read never replaces the accounts already on screen.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let read = net::spawn(cx, async move {
            let mut accounts = Vec::new();
            for provider in all_providers() {
                let rows = retry_read(|| connection.list_provider_accounts(provider.id.to_owned()))
                    .await
                    .ok()?;
                accounts.extend(rows);
            }
            let machine = connection.load_configuration().await.ok();
            Some((accounts, machine))
        });
        // Only apply the latest list; a read started before a write could bring back old data.
        self.reload_task = Some(cx.spawn(async move |this, cx| {
            if let Some((accounts, machine)) = read.await {
                this.update(cx, |page, cx| {
                    page.accounts = Some(accounts);
                    if let Some(machine) = machine {
                        page.machine_name = machine.machine_name;
                    }
                    cx.notify();
                })
                .ok();
            }
        }));
    }

    fn find_account(&self, id: &str) -> Option<ProviderAccountView> {
        self.accounts
            .as_ref()?
            .iter()
            .find(|account| account.id == id)
            .cloned()
    }

    fn begin_account_action(&mut self, account: &ProviderAccountView) -> bool {
        if self.busy.is_some() {
            return false;
        }
        self.busy = Some(account.id.clone());
        self.account_error = None;
        true
    }

    fn finish_account_action(
        &mut self,
        id: String,
        place: AccountActionPlace,
        succeeded: bool,
        failure: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.busy = None;
        self.account_error = (!succeeded).then_some((id, place, failure));
        self.reload(cx);
        cx.notify();
    }

    /// Pauses or resumes an account. The account is read again first, so its revision is current.
    fn toggle(
        &mut self,
        account: &ProviderAccountView,
        place: AccountActionPlace,
        cx: &mut Context<Self>,
    ) {
        if !self.begin_account_action(account) {
            return;
        }
        let connection = self.session.connection.clone();
        let (provider, id) = (account.provider_id.clone(), account.id.clone());
        let acted_on = id.clone();
        let enable = !account.enabled;
        run(
            cx,
            async move {
                if capture_settings_failures() {
                    return Err(SAVE_ERROR.to_owned());
                }
                let rows = retry_read(|| connection.list_provider_accounts(provider.clone()))
                    .await
                    .map_err(|_| SAVE_ERROR.to_owned())?;
                let current = rows
                    .into_iter()
                    .find(|row| row.id == id)
                    .ok_or_else(|| SAVE_ERROR.to_owned())?;
                let revision = current.revision.ok_or_else(|| SAVE_ERROR.to_owned())?;
                connection
                    .update_provider_account(UpdateProviderAccountRequest {
                        region: current.region,
                        method: current.method,
                        operation_id: rules::operation_id(clock_nanos()),
                        expected_revision: revision,
                        id,
                        provider_id: provider,
                        label: current.label,
                        enabled: enable,
                    })
                    .await
                    .map_err(|_| SAVE_ERROR.to_owned())?;
                Ok(())
            },
            move |page, result, cx| {
                page.finish_account_action(acted_on, place, result.is_ok(), SAVE_ERROR, cx);
            },
        );
    }

    /// Re-reads one account's usage, as the web's row Refresh does.
    fn refresh_account(&mut self, account: &ProviderAccountView, cx: &mut Context<Self>) {
        if !self.begin_account_action(account) {
            return;
        }
        let id = account.id.clone();
        let Some(revision) = account.revision else {
            self.finish_account_action(id, AccountActionPlace::Detail, false, REFRESH_ERROR, cx);
            return;
        };
        let connection = self.session.connection.clone();
        let request = RefreshProviderAccountRequest {
            provider_id: account.provider_id.clone(),
            account_id: account.id.clone(),
            operation_id: rules::operation_id(clock_nanos()),
            expected_revision: revision,
        };
        run(
            cx,
            async move {
                if capture_settings_failures() {
                    return Err(REFRESH_ERROR.to_owned());
                }
                connection
                    .refresh_provider_account(request)
                    .await
                    .map(|_| ())
                    .map_err(|_| REFRESH_ERROR.to_owned())
            },
            move |page, result, cx| {
                page.finish_account_action(
                    id,
                    AccountActionPlace::Detail,
                    result.is_ok(),
                    REFRESH_ERROR,
                    cx,
                );
            },
        );
    }

    /// Removes an account once its second click confirms it.
    fn remove(&mut self, account: &ProviderAccountView, cx: &mut Context<Self>) {
        if !self.begin_account_action(account) {
            return;
        }
        self.confirming = None;
        let connection = self.session.connection.clone();
        let (provider, id) = (account.provider_id.clone(), account.id.clone());
        let acted_on = id.clone();
        run(
            cx,
            async move {
                connection
                    .delete_provider_account(provider, id)
                    .await
                    .map_err(|_| REMOVE_ERROR.to_owned())
            },
            move |page, result, cx| {
                page.finish_account_action(
                    acted_on,
                    AccountActionPlace::Detail,
                    result.is_ok(),
                    REMOVE_ERROR,
                    cx,
                );
            },
        );
    }

    /// Opens the form that connects one provider with an API key, by the method chosen.
    fn start_key_entry(&mut self, choice: Choice, cx: &mut Context<Self>) {
        let label = self.add_name.clone();
        let key = cx.new(|cx| TextInput::new(cx, "••••••••", false, true));
        let _changes = [
            cx.subscribe(&label, key_field_changed),
            cx.subscribe(&key, key_field_changed),
        ];
        self.key_entry = Some(KeyEntry {
            provider: choice.provider.id,
            method: choice.method,
            region: choice.region,
            label,
            key,
            _changes,
        });
        self.key_message = None;
        cx.notify();
    }

    /// Connects the entered key, then reads the new account's models, as the web does.
    fn connect_key(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.key_entry.as_ref() else {
            return;
        };
        if self.key_busy {
            return;
        }
        let provider = entry.provider;
        let (method, region) = (entry.method.id.to_owned(), entry.region.to_owned());
        let label = entry.label.read(cx).text().trim().to_owned();
        let key = entry.key.read(cx).text().to_owned();
        let requires_key = find_provider(provider).is_some_and(|found| found.requires_credential);
        if !rules::new_connection_ready(&label, &key, requires_key) {
            return;
        }
        self.key_busy = true;
        self.key_message = None;
        let request = ConnectProviderAccountRequest {
            region,
            method,
            operation_id: rules::operation_id(clock_nanos()),
            expected_revision: None,
            id: String::new(),
            provider_id: provider.to_owned(),
            label,
            credential: key,
        };
        let form = entry.key.clone();
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                if capture_settings_failures() {
                    return Err(String::new());
                }
                let account = connection
                    .connect_provider_account(request)
                    .await
                    .map_err(|_| String::new())?;
                Ok(read_connected_models(account, |provider, id| {
                    connection.list_provider_models(provider, id)
                })
                .await)
            },
            move |page, result, cx| {
                let connected = result.is_ok();
                page.apply_key_connection(&form, result, cx);
                if connected {
                    page.reload(cx);
                }
            },
        );
    }

    fn apply_key_connection(
        &mut self,
        form: &Entity<TextInput>,
        result: Result<ProviderAccountView, String>,
        cx: &mut Context<Self>,
    ) {
        self.key_busy = false;
        let same_form = self
            .key_entry
            .as_ref()
            .is_some_and(|entry| &entry.key == form);
        match result {
            Ok(account) => {
                let accounts = self.accounts.get_or_insert_with(Vec::new);
                accounts.retain(|row| row.id != account.id);
                accounts.push(account);
                if same_form {
                    self.close_dialog(cx);
                }
            }
            Err(_) if same_form => {
                self.key_message = Some("Couldn't connect. Try again.".into());
            }
            Err(_) => {}
        }
        cx.notify();
    }

    /// Starts the browser or device-code sign-in of one connection method.
    fn start_sign_in(
        &mut self,
        provider: &'static str,
        method: String,
        account: Option<String>,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let attempt = rules::operation_id(clock_nanos());
        let started = attempt.clone();
        let flow: OAuthFlow = rules::default_oauth_flow(provider, &method);
        self.adding = None;
        self.account_error = None;
        self.close_sign_in(cx);
        self.sign_in = Some(SignIn {
            provider,
            attempt: attempt.clone(),
            account,
            name,
            phase: SignInPhase::Starting,
            redirect_error: false,
            submitting_redirect: false,
        });
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                if capture_settings_failures() {
                    return Ok(OAuthAttemptView {
                        id: attempt,
                        provider_id: provider.into(),
                        status: "pending".into(),
                        verification_uri: None,
                        user_code: None,
                        account_id: None,
                        error: None,
                    });
                }
                connection
                    .start_provider_oauth(OAuthStartIntent {
                        provider_id: provider.to_owned(),
                        method,
                        attempt_id: attempt,
                        flow,
                        target: None,
                    })
                    .await
                    .map_err(|_| SIGN_IN_ERROR.to_owned())
            },
            move |page, result, cx| {
                let Some(sign_in) = page
                    .sign_in
                    .as_mut()
                    .filter(|sign_in| sign_in.attempt == started)
                else {
                    return;
                };
                match result {
                    Ok(view) => {
                        if let Some(uri) = view.verification_uri.as_deref() {
                            cx.open_url(uri);
                        }
                        page.redirect =
                            Some(cx.new(|cx| {
                                TextInput::new(cx, "Paste the address here", false, false)
                            }));
                        let instructions = match view.user_code.as_deref() {
                            Some(code) => {
                                format!("Enter {code} on the sign-in page, then check here.")
                            }
                            None => {
                                "Finish the sign-in in your browser, then check here.".to_owned()
                            }
                        };
                        sign_in.phase = SignInPhase::Waiting {
                            uri: view.verification_uri,
                            instructions,
                        };
                        // Settlement may have arrived while the start request was in flight.
                        page.check_sign_in(cx);
                    }
                    Err(_) => sign_in.phase = SignInPhase::Ended,
                }
                cx.notify();
            },
        );
    }

    /// Reads on a push or when asked, never on a timer.
    fn check_sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(sign_in) = self.sign_in.as_ref().filter(|sign_in| sign_in.can_check()) else {
            return;
        };
        let attempt = sign_in.attempt.clone();
        let connection = self.session.connection.clone();
        let read = net::spawn(cx, async move {
            retry_read(|| connection.provider_oauth_status(attempt.clone())).await
        });
        self.status_read = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |page, cx| {
                if page.apply_sign_in(result, cx) {
                    page.reload(cx);
                }
            })
            .ok();
        }));
    }

    /// Sends the address once, then checks the sign-in separately.
    fn finish_redirect(&mut self, cx: &mut Context<Self>) {
        let Some(sign_in) = self.sign_in.as_mut().filter(|sign_in| sign_in.can_check()) else {
            return;
        };
        let Some(input) = self.redirect.as_ref() else {
            return;
        };
        let address = input.read(cx).text().trim().to_owned();
        if address.is_empty() {
            return;
        }
        if capture_settings_failures() {
            let expired = OAuthAttemptView {
                id: sign_in.attempt.clone(),
                provider_id: sign_in.provider.into(),
                status: "expired".into(),
                verification_uri: None,
                user_code: None,
                account_id: None,
                error: None,
            };
            self.apply_sign_in(Ok(expired), cx);
            return;
        }
        sign_in.redirect_error = false;
        sign_in.submitting_redirect = true;
        self.status_read = None;
        let attempt = sign_in.attempt.clone();
        let submitted = attempt.clone();
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .submit_provider_oauth_redirect(attempt, address)
                    .await
                    .map_err(|_| SIGN_IN_ERROR.to_owned())
            },
            move |page, result, cx| {
                if let Some(sign_in) = page
                    .sign_in
                    .as_mut()
                    .filter(|sign_in| sign_in.attempt == submitted)
                {
                    sign_in.submitting_redirect = false;
                    sign_in.redirect_error = result.is_err();
                    // Even a lost reply may have landed; only re-read, never replay the submit.
                    page.check_sign_in(cx);
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    /// A failed read does not change the instructions or the attempt.
    fn apply_sign_in(
        &mut self,
        result: Result<OAuthAttemptView, ClientError>,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Ok(view), Some(sign_in)) = (result, self.sign_in.as_mut()) else {
            return false;
        };
        if sign_in.attempt != view.id
            || sign_in.provider != view.provider_id
            || !sign_in.can_check()
        {
            return false;
        }
        match view.status.as_str() {
            "connected" => {
                if let (Some(name), Some(account)) = (sign_in.name.clone(), view.account_id) {
                    self.save_sign_in_name(account, name, cx);
                    false
                } else {
                    self.close_sign_in(cx);
                    true
                }
            }
            "failed" | "expired" => {
                sign_in.phase = SignInPhase::Ended;
                cx.notify();
                false
            }
            _ => false,
        }
    }

    fn save_sign_in_name(&mut self, account: String, name: String, cx: &mut Context<Self>) {
        let Some(sign_in) = self.sign_in.as_mut() else {
            return;
        };
        let provider = sign_in.provider.to_owned();
        let attempt = sign_in.attempt.clone();
        sign_in.phase = SignInPhase::SavingName;
        self.redirect = None;
        let connection = self.session.connection.clone();
        let target = account.clone();
        run(
            cx,
            async move {
                let rows = retry_read(|| connection.list_provider_accounts(provider.clone()))
                    .await
                    .map_err(|_| NAME_SAVE_ERROR.to_owned())?;
                let current = rows
                    .into_iter()
                    .find(|row| row.id == target)
                    .ok_or_else(|| NAME_SAVE_ERROR.to_owned())?;
                if current.label != name {
                    let request = account_name_edit(current, name)
                        .ok_or_else(|| NAME_SAVE_ERROR.to_owned())?;
                    connection
                        .update_provider_account(request)
                        .await
                        .map_err(|_| NAME_SAVE_ERROR.to_owned())?;
                }
                Ok(())
            },
            move |page, result, cx| {
                if let Some(sign_in) = page
                    .sign_in
                    .as_mut()
                    .filter(|sign_in| sign_in.attempt == attempt)
                {
                    if result.is_ok() {
                        page.close_sign_in(cx);
                    } else {
                        sign_in.phase = SignInPhase::NameNotSaved { account };
                    }
                }
                page.reload(cx);
                cx.notify();
            },
        );
        cx.notify();
    }

    fn close_sign_in(&mut self, cx: &mut Context<Self>) {
        self.sign_in = None;
        self.status_read = None;
        self.redirect = None;
        cx.notify();
    }

    fn toolbar(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .gap(px(8.))
            .child(
                div().flex_1().min_w_0().when(
                    self.accounts
                        .as_ref()
                        .is_some_and(|accounts| accounts.len() > 8),
                    |s| s.child(input_box(self.query.clone(), theme)),
                ),
            )
            .child(
                outline_button("add-connection", "", theme)
                    .gap(px(6.))
                    .child(crate::icons::icon(
                        crate::icons::KIT_PLUS,
                        px(14.),
                        theme.text,
                    ))
                    .child(Self::ADD_LABEL)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if !this.key_busy {
                            this.open_provider_picker(cx);
                        }
                    })),
            )
    }

    fn account_list(&self, query: &str, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = card(theme);
        let Some(accounts) = self.accounts.as_ref() else {
            return div();
        };
        if !accounts.iter().any(|account| matches_query(account, query)) {
            return div().child(
                empty(
                    if query.is_empty() {
                        "No providers"
                    } else {
                        "No matching providers"
                    },
                    theme,
                )
                .px(px(0.))
                .py(px(0.))
                .min_h(px(28.)),
            );
        }
        for (index, account) in accounts.iter().enumerate() {
            if matches_query(account, query) {
                list = list.child(self.account_row(index, account, theme, cx));
            }
        }
        list
    }

    fn account_actions(
        &self,
        index: usize,
        account: &ProviderAccountView,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let busy = self.busy.as_deref() == Some(account.id.as_str());
        let id = account.id.clone();
        let mut actions = div().flex().flex_row().flex_wrap().gap(px(8.));
        // The web's order: Edit / reconnect, Refresh, Pause or Resume, Remove. A sign-in account
        // signs in again with its own stored method, never the company's default.
        if let (Some(provider), Some(method)) = (
            find_provider(&account.provider_id),
            reconnect_method(account),
        ) {
            let (provider_id, method_id) = (provider.id, method.id);
            let account_id = id.clone();
            actions = actions.child(
                outline_button(("reconnect", index), "Edit / reconnect", theme).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !busy {
                            this.start_sign_in(
                                provider_id,
                                method_id.to_owned(),
                                Some(account_id.clone()),
                                None,
                                cx,
                            );
                        }
                    }),
                ),
            );
        }
        let refresh_id = id.clone();
        actions = actions.child(
            outline_button(("refresh", index), "Refresh", theme).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    if let (false, Some(view)) = (busy, this.find_account(&refresh_id)) {
                        this.refresh_account(&view, cx);
                    }
                },
            )),
        );
        let pause_id = id.clone();
        actions = actions.child(
            outline_button(("pause", index), rules::pause_label(account), theme).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let (false, Some(view)) = (busy, this.find_account(&pause_id)) {
                        this.toggle(&view, AccountActionPlace::Detail, cx);
                    }
                }),
            ),
        );
        let confirming = self.confirming.as_deref() == Some(account.id.as_str());
        let remove_label = if confirming {
            "Confirm remove"
        } else {
            "Remove"
        };
        let remove_id = id.clone();
        actions = actions.child(
            outline_button(("remove", index), remove_label, theme)
                .text_color(theme.danger)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if busy {
                        return;
                    }
                    if confirming {
                        if let Some(view) = this.find_account(&remove_id) {
                            this.remove(&view, cx);
                        }
                    } else {
                        this.account_error = None;
                        this.confirming = Some(remove_id.clone());
                        cx.notify();
                    }
                })),
        );

        actions
    }

    pub(super) fn dismiss_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        if self.selected.is_none() && self.adding.is_none() && self.key_entry.is_none() {
            return false;
        }
        self.close_dialog(cx);
        true
    }

    fn close_dialog(&mut self, cx: &mut Context<Self>) {
        if self.key_busy {
            return;
        }
        self.selected = None;
        self.adding = None;
        self.key_entry = None;
        self.key_message = None;
        self.confirming = None;
        cx.notify();
    }

    fn account_row(
        &self,
        index: usize,
        account: &ProviderAccountView,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = account.id.clone();
        let toggle_id = account.id.clone();
        let busy = self.busy.as_deref() == Some(account.id.as_str());
        let provider =
            provider_connection_label(&account.provider_id, &account.method, &account.region);
        let meta = match rules::account_detail(account) {
            Some(detail) => format!("{provider} · {detail}"),
            None => provider,
        };
        row(theme, false)
            .child(
                div()
                    .id(("account-detail", index))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.selected = Some(id.clone());
                        cx.notify();
                    }))
                    .child(logo(&account.provider_id, theme))
                    .child(row_text(account.label.clone(), meta, theme)),
            )
            .when(
                self.selected.as_deref() != Some(account.id.as_str()),
                |row| {
                    row.children(
                        self.account_error(&account.id, AccountActionPlace::List)
                            .map(|message| form_error(message, theme)),
                    )
                },
            )
            .child(
                switch(("account-enabled", index), account.enabled, theme).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        if let (false, Some(view)) = (busy, this.find_account(&toggle_id)) {
                            this.toggle(&view, AccountActionPlace::List, cx);
                        }
                    },
                )),
            )
    }

    fn account_error(&self, account: &str, place: AccountActionPlace) -> Option<&'static str> {
        self.account_error
            .as_ref()
            .filter(|(id, origin, _)| id == account && *origin == place)
            .map(|(_, _, message)| *message)
    }

    fn sign_in_panel(
        &self,
        sign_in: &SignIn,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut buttons = div().flex().flex_row().flex_wrap().gap(px(14.));
        if let SignInPhase::Waiting { uri, .. } = &sign_in.phase {
            if let Some(uri) = uri.clone() {
                buttons = buttons.child(
                    action(("sign-in-page", 0), "Open sign-in page", theme, false)
                        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| cx.open_url(&uri))),
                );
            }
            if sign_in.can_check() {
                buttons = buttons.child(
                    action(("check-sign-in", 0), "Check this sign-in", theme, false).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.check_sign_in(cx)),
                    ),
                );
            }
        }
        let name_not_saved = if let SignInPhase::NameNotSaved { account } = &sign_in.phase {
            if let Some(name) = sign_in.name.clone() {
                let account = account.clone();
                buttons =
                    buttons.child(outline_button("save-sign-in-name", "Save", theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.save_sign_in_name(account.clone(), name.clone(), cx);
                        }),
                    ));
            }
            true
        } else {
            false
        };
        let mut panel = div()
            .mt(px(8.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .border_1()
            .border_color(theme.line)
            .rounded(px(8.));
        if let SignInPhase::Waiting { instructions, .. } = &sign_in.phase {
            panel = panel.child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.secondary)
                    .child(instructions.clone()),
            );
        }
        panel = panel.child(buttons);
        if let Some(redirect) = self
            .redirect
            .clone()
            .filter(|_| matches!(sign_in.phase, SignInPhase::Waiting { .. }))
        {
            panel = panel.child(row_text("Sign-in link", "", theme));
            panel = panel.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(32.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .border_1()
                            .border_color(theme.line)
                            .rounded(px(6.))
                            .child(redirect),
                    )
                    .when(sign_in.can_check(), |row| {
                        row.child(
                            outline_button(("finish-sign-in", 0_usize), "Finish", theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.finish_redirect(cx)),
                            ),
                        )
                    }),
            );
        }
        if name_not_saved {
            panel = panel.child(form_error(NAME_SAVE_ERROR, theme));
        }
        if let Some(message) = sign_in.error() {
            panel = panel.child(form_error(message, theme));
        }
        panel.child(
            div().flex().justify_end().child(
                outline_button("close-sign-in", "Close", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_sign_in(cx))),
            ),
        )
    }
}

impl Render for ProvidersPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let query = self.query.read(cx).text().trim().to_lowercase();
        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.toolbar(theme, cx));
        if let Some(flow) = self.adding.as_ref() {
            let (body, footer) = self.add_panel(flow, theme, cx);
            page = page.child(modal::provider(
                "Add provider",
                body,
                footer,
                theme,
                window,
                cx,
                Self::close_dialog,
            ));
        }
        let selected = self
            .selected
            .as_deref()
            .and_then(|id| self.find_account(id));
        if let Some(sign_in) = self.sign_in.as_ref().filter(|sign_in| {
            sign_in.account.is_none()
                || sign_in.account.as_deref()
                    != selected.as_ref().map(|account| account.id.as_str())
        }) {
            page = page.child(self.sign_in_panel(sign_in, theme, cx));
        }
        if let Some(account) = selected {
            let body = div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(row_text(
                    account.label.clone(),
                    account_detail_line(&account),
                    theme,
                ))
                .child(self.account_actions(0, &account, theme, cx))
                .children(
                    self.account_error(&account.id, AccountActionPlace::Detail)
                        .map(|message| form_error(message, theme)),
                )
                .children(
                    self.sign_in
                        .as_ref()
                        .filter(|sign_in| sign_in.account.as_deref() == Some(account.id.as_str()))
                        .map(|sign_in| self.sign_in_panel(sign_in, theme, cx)),
                );
            let footer =
                div()
                    .flex()
                    .justify_end()
                    .child(outline_button("account-done", "Done", theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.close_dialog(cx)),
                    ));
            page = page.child(modal::render(
                "Account",
                body,
                footer,
                theme,
                window,
                cx,
                Self::close_dialog,
            ));
        }
        page.child(self.account_list(&query, theme, cx))
    }
}

/// Reads can be repeated once; later changes, reconnects or opening the page re-read the list.
async fn retry_read<T, F>(mut read: impl FnMut() -> F) -> Result<T, ClientError>
where
    F: std::future::Future<Output = Result<T, ClientError>>,
{
    match read().await {
        Err(error) if !error.definitely_rejected() => read().await,
        result => result,
    }
}

async fn read_connected_models<T, F>(
    account: ProviderAccountView,
    mut read: impl FnMut(String, String) -> F,
) -> ProviderAccountView
where
    F: std::future::Future<Output = Result<T, ClientError>>,
{
    // Connect already discovered and saved the models. This optional read cannot undo that.
    let _ = retry_read(|| read(account.provider_id.clone(), account.id.clone())).await;
    account
}

/// Editing only the label leaves the saved connection method and region alone.
fn account_name_edit(
    current: ProviderAccountView,
    name: String,
) -> Option<UpdateProviderAccountRequest> {
    Some(UpdateProviderAccountRequest {
        region: String::new(),
        method: String::new(),
        operation_id: rules::operation_id(clock_nanos()),
        expected_revision: current.revision?,
        id: current.id,
        provider_id: current.provider_id,
        label: name,
        enabled: current.enabled,
    })
}

fn form_error(message: &str, theme: Theme) -> Div {
    div()
        .text_size(px(12.))
        .text_color(theme.danger)
        .child(message.to_owned())
}

/// Repaints the page when a field of the key form changes, so Connect follows the typing.
fn key_field_changed(
    this: &mut ProvidersPage,
    _input: Entity<TextInput>,
    event: &InputEvent,
    cx: &mut Context<ProvidersPage>,
) {
    if matches!(event, InputEvent::Changed) {
        this.key_message = None;
        cx.notify();
    }
}

/// Whether an account matches the search: its name, or its provider's.
fn matches_query(account: &ProviderAccountView, query: &str) -> bool {
    query.is_empty()
        || account.label.to_lowercase().contains(query)
        || find_provider(&account.provider_id)
            .is_some_and(|provider| provider.label.to_lowercase().contains(query))
}

/// The method an account signs in with again: the one it was saved with, when that is a sign-in.
/// An empty stored method is the company's default. A key account has nothing to sign in to.
fn reconnect_method(account: &ProviderAccountView) -> Option<&'static ConnectionMethod> {
    let (method, _) = stored_connection(account);
    find_method(&account.provider_id, method)
        .filter(|found| method_kind(found) == MethodKind::SignIn)
}

/// Keep action-needed states, but don't announce ordinary connected accounts as Ready.
fn account_detail_line(account: &ProviderAccountView) -> String {
    if account.credential_present && rules::account_status(account) == rules::AccountStatus::Ready {
        let provider =
            provider_connection_label(&account.provider_id, &account.method, &account.region);
        match rules::account_detail(account) {
            Some(detail) => format!("{provider} · {detail}"),
            None => provider,
        }
    } else {
        rules::account_connection_line(account)
    }
}

/// The provider's logo, drawn in the text colour. The icon source serves it under `providers/<id>`.
fn logo(provider_id: &str, theme: Theme) -> impl IntoElement {
    svg()
        .path(format!("providers/{provider_id}.svg"))
        .w(px(20.))
        .h(px(20.))
        .flex_none()
        .text_color(theme.secondary)
}

/// A text action in a row: quiet until hovered, and red for removal.
fn action(id: (&'static str, usize), label: &str, theme: Theme, danger: bool) -> Stateful<Div> {
    let ink = if danger {
        theme.danger
    } else {
        theme.secondary
    };
    let interactive_ink = if danger { theme.danger } else { theme.text };
    div()
        .id(id)
        .text_size(px(12.))
        .text_color(ink)
        .cursor_pointer()
        .hover(move |style| style.text_color(interactive_ink))
        .active(move |style| style.text_color(interactive_ink).bg(theme.selected))
        .child(label.to_owned())
}

mod add_flow;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
enum AccountActionPlace {
    List,
    Detail,
}

/// The clock the operation ids are made from.
fn clock_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos())
}
