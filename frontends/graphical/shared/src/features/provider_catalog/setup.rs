//! First-run provider intent and read-only recovery. The existing identity owner
//! owns requests; the daemon owns acceptance, effects and protected credentials.
use super::selection;
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::{
    draft::{Activity, Edit},
    settings_services::retry_read,
};
use crate::models::AppState;
use crate::primitives::controls::{Button, Div, Input};
use dioxus::prelude::*;
use kanto_client::connection::ClientError;
use kanto_contracts::providers::{accounts::*, metadata::AuthType};

/// Opaque original transport, never serialized or Debug. Capture synchronously
/// at the event, not later inside a task using whichever identity is selected.
#[derive(Clone)]
pub(crate) struct Source {
    endpoint: crate::features::session::Endpoint,
    owner: ScopeId,
    scope: crate::features::run_view::Source,
    proof: Proof,
}
#[derive(Clone)]
enum Proof {
    #[cfg(all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    ))]
    Native(crate::native::IdentityControl, crate::native::NativeSession),
    #[cfg(target_arch = "wasm32")]
    Browser(
        crate::features::browser_identity::Identity,
        kanto_contracts::identity::SessionBinding,
    ),
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    Mobile(crate::mobile::MobileSession),
    #[cfg(all(
        not(target_arch = "wasm32"),
        not(all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )),
        not(all(
            target_os = "android",
            feature = "remote-client",
            not(feature = "server")
        ))
    ))]
    Injected,
}
impl Source {
    pub(crate) fn capture(app: Signal<AppState>) -> Result<Self, ClientError> {
        let scope = crate::features::run_view::capture(app);
        #[cfg(all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        ))]
        {
            let control = try_consume_context::<crate::native::IdentityControl>()
                .ok_or(ClientError::Unauthorized)?;
            let session = control.pending().ok_or(ClientError::Unauthorized)?;
            // IdentityControl owns the pending setup session. Use its ancestor
            // scope (supplied at assembly), never a second ClientSession.
            let owner = try_consume_context::<SetupOwner>()
                .ok_or(ClientError::Incompatible)?
                .0;
            Ok(Self {
                endpoint: session.0.connection().clone(),
                owner,
                scope,
                proof: Proof::Native(control, session),
            })
        }
        #[cfg(target_arch = "wasm32")]
        {
            let identity = try_consume_context::<crate::features::browser_identity::Identity>()
                .ok_or(ClientError::Unauthorized)?;
            if *identity.pending.peek() {
                return Err(ClientError::StaleContext);
            }
            let binding = identity
                .binding
                .peek()
                .clone()
                .ok_or(ClientError::Unauthorized)?;
            if binding.runtime_id != identity.runtime_id {
                return Err(ClientError::StaleContext);
            }
            let endpoint = crate::features::browser_identity::connection()?;
            Ok(Self {
                endpoint,
                owner: identity.owner,
                scope,
                proof: Proof::Browser(identity, binding),
            })
        }
        #[cfg(all(
            target_os = "android",
            feature = "remote-client",
            not(feature = "server")
        ))]
        {
            let session = try_consume_context::<crate::mobile::MobileSession>()
                .ok_or(ClientError::Unauthorized)?;
            let connection = try_consume_context::<crate::features::session::Connection>()
                .ok_or(ClientError::Offline)?;
            Ok(Self {
                endpoint: session.0.connection().clone(),
                owner: connection.owner,
                scope,
                proof: Proof::Mobile(session),
            })
        }
        #[cfg(all(
            not(target_arch = "wasm32"),
            not(all(
                target_os = "linux",
                feature = "desktop-client",
                not(feature = "server")
            )),
            not(all(
                target_os = "android",
                feature = "remote-client",
                not(feature = "server")
            ))
        ))]
        {
            let connection = try_consume_context::<crate::features::session::Connection>()
                .ok_or(ClientError::Offline)?;
            Ok(Self {
                endpoint: connection.endpoint?,
                owner: connection.owner,
                scope,
                proof: Proof::Injected,
            })
        }
    }
    pub(crate) fn current(&self) -> bool {
        self.scope.current() && self.proof_current()
    }
    fn proof_current(&self) -> bool {
        match &self.proof {
            #[cfg(all(
                target_os = "linux",
                feature = "desktop-client",
                not(feature = "server")
            ))]
            Proof::Native(control, session) => control.pending().as_ref() == Some(session),
            #[cfg(target_arch = "wasm32")]
            Proof::Browser(identity, binding) => {
                identity
                    .binding
                    .try_peek()
                    .is_ok_and(|v| v.as_ref() == Some(binding))
                    && identity.pending.try_peek().is_ok_and(|v| !*v)
            }
            #[cfg(all(
                target_os = "android",
                feature = "remote-client",
                not(feature = "server")
            ))]
            Proof::Mobile(session) => self.scope.app.try_peek().is_ok_and(|app| {
                app.auth.binding.as_ref().is_some_and(|b| {
                    b.runtime_id == session.0.context().runtime_id
                        && b.principal_id == session.0.context().principal_id
                })
            }),
            #[cfg(all(
                not(target_arch = "wasm32"),
                not(all(
                    target_os = "linux",
                    feature = "desktop-client",
                    not(feature = "server")
                )),
                not(all(
                    target_os = "android",
                    feature = "remote-client",
                    not(feature = "server")
                ))
            ))]
            Proof::Injected => {
                self.scope.authority_current()
                    && self
                        .scope
                        .identity()
                        .is_some_and(crate::features::session::OwnerIdentity::is_valid)
            }
        }
    }
    pub(crate) fn endpoint(&self) -> Result<&crate::features::session::Endpoint, ClientError> {
        self.current()
            .then_some(&self.endpoint)
            .ok_or(ClientError::StaleContext)
    }
    fn read_current(&self) -> bool {
        self.scope.authority_current() && self.proof_current()
    }
    /// The exact ORIGINAL reference may be inspected after root retirement.
    /// No unrestricted endpoint, connection replacement or effect is exposed.
    async fn read_operation_status(&self, id: String) -> Result<AccountOperationView, ClientError> {
        use kanto_client::providers::ProviderAccountsConnection;
        if !self.read_current() {
            return Err(ClientError::StaleContext);
        }
        self.scope.revalidate_retained().await?;
        let receipt = self
            .endpoint
            .provider_account_operation_status(id.clone())
            .await?;
        self.scope.revalidate_retained().await?;
        if !self.read_current() || receipt.id != id {
            return Err(ClientError::StaleContext);
        }
        Ok(receipt)
    }
    fn spawn(&self, task: impl std::future::Future<Output = ()> + 'static) {
        dioxus::core::Runtime::current().spawn(self.owner, task);
    }
}

/// Parent provides the SAME IdentityControl owner scope from AuthorityEntry.
/// This is only a task-lifetime seam, not authority or a successful guard.
#[derive(Clone, Copy)]
pub(crate) struct SetupOwner(pub ScopeId);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Sending,
    Unknown,
    Connected,
}
#[derive(Clone)]
struct Original {
    operation_id: String,
    provider: String,
    label: String,
    account: Option<String>,
    source: Source,
    submitted_edit: Option<Edit>,
    outcome: Outcome,
    read_receipt: Option<AccountOperationView>,
}
impl Original {
    fn receipt_id(&self) -> String {
        format!("credential-edit:{}", self.operation_id)
    }
    fn accepts_receipt(&self, receipt: &AccountOperationView) -> bool {
        receipt.kind == AccountOperationKind::CredentialReplacement
            && receipt.id == self.receipt_id()
            && receipt.provider_id == self.provider
            && self
                .account
                .as_ref()
                .is_none_or(|id| receipt.account_id.as_ref() == Some(id))
    }
    fn accepts_ack(&self, view: &ProviderAccountView) -> bool {
        view.operation_id.as_deref() == Some(self.operation_id.as_str())
            && view.provider_id == self.provider
            && view.label == self.label
            && !view.id.is_empty()
            && !view.claim_required
            && view.revision.is_some_and(|revision| revision >= 0)
            && self.account.as_ref().is_none_or(|id| id == &view.id)
    }
}
struct Journal {
    source: Source,
    page: AccountOperationPage,
}
#[derive(Default)]
pub(crate) struct Controller {
    original: Option<Original>,
    journal: Option<Journal>,
    busy: bool,
    flight: Edit,
    note: Option<String>,
}
impl Controller {
    fn journal_current(&self) -> Option<&AccountOperationPage> {
        self.journal
            .as_ref()
            .filter(|j| j.source.current())
            .map(|j| &j.page)
    }
    fn can_begin(&self, provider: &str) -> bool {
        !self.busy
            && self.original.is_none()
            && self
                .journal_current()
                .is_some_and(|page| !blocks_new(page, provider))
    }
    fn begin(
        &mut self,
        source: Source,
        provider: &str,
        label: &str,
        secret: String,
        activity: &Activity,
    ) -> Option<ConnectProviderAccountRequest> {
        if !source.current() || activity.composing || !self.can_begin(provider) {
            return None;
        }
        if label.trim().is_empty() || label.len() > 512 || secret.len() > 128 * 1024 {
            self.note =
                Some("Not connected. Labels can be up to 512 bytes and keys up to 128 KiB.".into());
            return None;
        }
        let operation_id = new_operation_id();
        // Store the metadata BEFORE dispatch. Never retain the DTO/secret for
        // replay; the only next network action for this identity is a read.
        self.original = Some(Original {
            operation_id: operation_id.clone(),
            provider: provider.into(),
            label: label.into(),
            account: None,
            source,
            submitted_edit: Some(activity.edit.clone()),
            outcome: Outcome::Sending,
            read_receipt: None,
        });
        self.busy = true;
        self.flight = Edit::default();
        self.note = None;
        Some(ConnectProviderAccountRequest {
            region: String::new(),
            method: String::new(),
            operation_id,
            expected_revision: None,
            id: String::new(),
            provider_id: provider.into(),
            label: label.into(),
            credential: secret,
        })
    }
    fn recover_journal(&mut self, receipt: &AccountOperationView) -> bool {
        let Some(journal) = self
            .journal
            .as_ref()
            .filter(|j| j.source.current() && j.page.operations.iter().any(|row| row == receipt))
        else {
            return false;
        };
        let source = journal.source.clone();
        self.recover(source, receipt)
    }
    fn recover(&mut self, source: Source, receipt: &AccountOperationView) -> bool {
        if self.busy
            || self.original.is_some()
            || !source.current()
            || receipt.kind != AccountOperationKind::CredentialReplacement
        {
            return false;
        }
        let Some(operation_id) = receipt
            .id
            .strip_prefix("credential-edit:")
            .filter(|id| valid_operation_id(id))
        else {
            return false;
        };
        self.original = Some(Original {
            operation_id: operation_id.into(),
            provider: receipt.provider_id.clone(),
            label: String::new(),
            account: receipt.account_id.clone(),
            source,
            submitted_edit: None,
            outcome: Outcome::Unknown,
            read_receipt: Some(receipt.clone()),
        });
        true
    }
    fn acknowledge(
        &mut self,
        id: &str,
        result: Result<ProviderAccountView, ClientError>,
    ) -> Option<ProviderAccountView> {
        let original = self.original.as_mut().filter(|o| o.operation_id == id)?;
        self.busy = false;
        original.outcome = Outcome::Unknown;
        match result {
            Ok(view) if original.source.current() && original.accepts_ack(&view) => {
                original.account = Some(view.id.clone());
                original.outcome = Outcome::Connected;
                self.note = Some("Connected. Optional features are still off.".into());
                Some(view)
            }
            Err(error) if error.definitely_rejected() || matches!(error, ClientError::Conflict) => {
                self.note = Some(connection_refusal(&original.provider));
                self.original = None;
                None
            }
            _ => {
                self.note = Some("Couldn't confirm the connection. Check if it worked.".into());
                None
            }
        }
    }
    fn reconcile(&mut self, receipt: &AccountOperationView) -> Option<String> {
        let original = self.original.as_mut()?;
        if !original.source.current() || !original.accepts_receipt(receipt) {
            self.note = Some("This reply is for a different connection. It was ignored.".into());
            return None;
        }
        if original.account.is_none() {
            original.account = receipt.account_id.clone().filter(|id| !id.is_empty());
        }
        if receipt.status == "failed" {
            self.note = Some(connection_refusal(&original.provider));
            self.original = None;
            return None;
        }
        if receipt.status == "connected" {
            let Some(account) = receipt.account_id.as_ref().filter(|id| !id.is_empty()) else {
                self.note = Some("Not confirmed yet.".into());
                return None;
            };
            original.account = Some(account.clone());
            original.outcome = Outcome::Connected;
            self.note = Some("Connected. Optional features are still off.".into());
            Some(account.clone())
        } else {
            // Only an explicit terminal result releases the retained request.
            self.note = Some(
                "Still connecting. Check again, or see it later in Providers & accounts.".into(),
            );
            None
        }
    }
    fn refuse_before_dispatch(&mut self, id: &str, flight: &Edit) -> bool {
        if self.flight != *flight
            || !self
                .original
                .as_ref()
                .is_some_and(|o| o.operation_id == id && o.outcome == Outcome::Sending)
        {
            return false;
        }
        self.original = None;
        self.busy = false;
        self.note = Some("The form changed before sending. Check it and connect again.".into());
        true
    }
    fn may_clear(&self, activity: &Activity) -> bool {
        self.original.as_ref().is_some_and(|o| {
            o.source.current()
                && o.outcome == Outcome::Connected
                && o.submitted_edit
                    .as_ref()
                    .is_some_and(|edit| activity.accepts(edit))
        })
    }
}
fn valid_operation_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
fn new_operation_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    format!(
        "setup_{}_{}",
        crate::platform::clock::now_nanos(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    )
}
fn blocks_new(page: &AccountOperationPage, provider: &str) -> bool {
    page.has_more
        || page.operations.iter().any(|r| {
            r.provider_id == provider
                && r.status != "connected"
                && matches!(
                    r.kind,
                    AccountOperationKind::CredentialReplacement
                        | AccountOperationKind::ObservationRefresh
                        | AccountOperationKind::OAuthSignIn
                        | AccountOperationKind::Unknown
                )
        })
}
#[derive(Clone)]
struct View {
    active: Memo<bool>,
    selected: Signal<String>,
    generation: Signal<Edit>,
    captured: Edit,
    provider: String,
}
impl View {
    fn capture(
        active: Memo<bool>,
        selected: Signal<String>,
        generation: Signal<Edit>,
        provider: &str,
    ) -> Self {
        Self {
            active,
            selected,
            generation,
            captured: generation.peek().clone(),
            provider: provider.into(),
        }
    }
    fn current(&self) -> bool {
        self.active.try_peek().is_ok_and(|v| *v)
            && self.selected.try_peek().is_ok_and(|v| *v == self.provider)
            && self
                .generation
                .try_peek()
                .is_ok_and(|v| *v == self.captured)
    }
}

/// Mounted throughout the wizard, including Back/Skip. Each provider's protected
/// editor stays mounted separately so switching never moves a key or loses Undo.
#[component]
pub(crate) fn ProviderSetup(
    app: Signal<AppState>,
    active: Memo<bool>,
    on_continue: EventHandler<()>,
) -> Element {
    let providers = kanto_contracts::providers::inventory::all_providers()
        .into_iter()
        .filter(|p| matches!(p.default_method().auth, AuthType::ApiKey { .. }))
        .collect::<Vec<_>>();
    let initial = providers
        .iter()
        .find(|p| p.id == kanto_contracts::providers::inventory::default_provider().id)
        .or_else(|| providers.first())
        .map(|p| p.id)
        .unwrap_or("")
        .to_owned();
    let mut selected = use_signal(|| initial);
    let mut generation = use_signal(Edit::default);
    let composing = use_signal(|| Option::<String>::None);
    let last_active = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(false)));
    use_effect(move || {
        let visible = active();
        if last_active.replace(visible) != visible {
            generation.set(Edit::default());
        }
    });
    let options = providers
        .iter()
        .map(|p| DropdownOption {
            value: p.id.into(),
            label: p.label.into(),
        })
        .collect::<Vec<_>>();
    rsx! {
        Div { hidden: !active(), inert: (!active()).then_some("true"),
            p { class: crate::features::onboarding::SETUP_KICKER, "Language model" }
            h1 { "Connect a model provider" }
            p { class: crate::features::onboarding::SETUP_COPY, "Connect now, or skip and add it later in Settings." }
            Div { class: crate::features::onboarding::SETUP_FIELD,
                span { "Provider" }
                Dropdown { value: selected(), options, aria_label: "Select model provider".to_owned(), searchable: true,
                    on_change: move |value: String| {
                        if composing.peek().is_none() && value != *selected.peek() { generation.set(Edit::default()); selected.set(value); }
                    }
                }
            }
            for provider in providers {
                ProviderEditor { key: "{provider.id}", app, active, selected, generation, composing,
                    provider_id: provider.id.to_owned(), on_continue }
            }
            if selected().is_empty() {
                p { role: "status", class: crate::features::onboarding::SETUP_COPY, "No provider with an API key is available here. Other sign-in methods are in Providers & accounts." }
            }
            Button { class: crate::features::onboarding::SETUP_TEXT, disabled: composing.read().is_some(),
                onclick: move |_| {
                    if composing.peek().is_none() { generation.set(Edit::default()); on_continue.call(()); }
                }, "Skip for now" }
        }
    }
}

#[component]
fn ProviderEditor(
    app: Signal<AppState>,
    active: Memo<bool>,
    selected: Signal<String>,
    generation: Signal<Edit>,
    mut composing: Signal<Option<String>>,
    provider_id: String,
    on_continue: EventHandler<()>,
) -> Element {
    let Some(provider) = kanto_contracts::providers::inventory::find_provider(&provider_id) else {
        return rsx! {};
    };
    let label = provider.label;
    let needs_key = provider.requires_credential;
    let placeholder = match provider.default_method().auth {
        AuthType::ApiKey { placeholder, .. } => placeholder,
        _ => "",
    };
    let mut secret = use_signal(String::new);
    let mut activity = use_signal(Activity::default);
    let state = use_signal(Controller::default);
    let form_visible = use_memo(move || active() && selected() == provider_id);
    let id = provider.id.to_owned();
    let composing_start = id.clone();
    let composing_update = id.clone();
    let composing_end = id.clone();
    let journal_id = id.clone();
    use_effect(move || {
        if form_visible()
            && !state.peek().busy
            && state.peek().original.is_none()
            && state.peek().journal_current().is_none()
        {
            read_journal(
                app,
                state,
                View::capture(active, selected, generation, &journal_id),
            );
        }
    });
    let view = View::capture(active, selected, generation, &id);
    let connect_view = view.clone();
    let check_view = view.clone();
    let readiness_view = view.clone();
    let continue_view = view.clone();
    let connected = state
        .read()
        .original
        .as_ref()
        .is_some_and(|o| o.outcome == Outcome::Connected && o.source.current());
    let retained = state.read().original.is_some();
    let can_connect = form_visible()
        && !activity.read().composing
        && (!needs_key || !secret.read().trim().is_empty())
        && state.read().can_begin(&id);
    let page = state.read().journal_current().cloned();
    let recoverable = page
        .as_ref()
        .map(|p| {
            p.operations
                .iter()
                .filter(|r| {
                    r.provider_id == id && r.kind == AccountOperationKind::CredentialReplacement
                })
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let note = state.read().note.clone();
    rsx! {
        Div { hidden: !form_visible(), inert: (!form_visible()).then_some("true"), class: "mt-4 grid gap-3",
            if needs_key {
                label { class: crate::features::onboarding::SETUP_FIELD,
                    span { "API key" }
                    Input { r#type: "password", autocomplete: "off", spellcheck: "false", placeholder,
                        value: secret(), onmounted: move |event: MountedEvent| crate::platform::input::restore_value(event, secret),
                        oninput: move |event: FormEvent| { activity.write().edited(); secret.set(event.value()); },
                        oncompositionstart: move |_| { activity.write().composition(true); if form_visible() { composing.set(Some(composing_start.clone())); } },
                        oncompositionupdate: move |_| { activity.write().composition(true); if form_visible() { composing.set(Some(composing_update.clone())); } },
                        oncompositionend: move |_| { activity.write().composition(false); if composing.peek().as_ref() == Some(&composing_end) { composing.set(None); } },
                    }
                }
            } else { p { class: crate::features::onboarding::SETUP_COPY, "No API key is required for this provider." } }
            if let Some(message) = note { p { class: "m-0 text-xs text-kanto-secondary", role: "status", "{message}" } }
            if let Some(original) = state.read().original.as_ref() {
                if !original.source.current() { p { role: "status", class: crate::features::onboarding::SETUP_COPY,
                    "This form is from an earlier session. Check the result in Settings." } }
                if let Some(receipt) = &original.read_receipt { p { role: "status", class: crate::features::onboarding::SETUP_COPY,
                    "Status: {receipt.status}" } }
            }
            if !retained {
                if page.as_ref().is_some_and(|p| p.has_more) {
                    p { role: "status", class: crate::features::onboarding::SETUP_COPY, "Too many connections are waiting. Check them in Providers & accounts." }
                } else if page.as_ref().is_some_and(|p| blocks_new(p, &id)) {
                    p { role: "status", class: crate::features::onboarding::SETUP_COPY, "A connection is still in progress. Check it below." }
                }
                for receipt in recoverable {
                    {
                        let original_view = view.clone();
                        rsx! { Button { class: crate::features::onboarding::SETUP_SECONDARY, disabled: state.read().busy || activity.read().composing,
                            onclick: move |_| {
                                if !original_view.current() || activity.peek().composing { return; }
                                let mut state = state;
                                let recovered = state.write().recover_journal(&receipt);
                                if recovered { check_original(app, state, secret, activity, original_view.clone()); }
                                else { state.write().note = Some("Out of date. Refresh and try again.".into()); }
                            }, "Check connection" } }
                    }
                }
            }
            Div { class: crate::features::onboarding::SETUP_ACTIONS,
                if connected {
                    Button { class: crate::features::onboarding::SETUP_PRIMARY, disabled: state.read().busy || activity.read().composing,
                        onclick: move |_| {
                            if continue_view.current() && !state.peek().busy && !activity.peek().composing
                                && state.peek().original.as_ref().is_some_and(|o| o.outcome == Outcome::Connected && o.source.current()) { on_continue.call(()); }
                        }, "Continue" }
                } else if retained {
                    Button { class: crate::features::onboarding::SETUP_PRIMARY,
                        disabled: state.read().busy || activity.read().composing || state.read().original.as_ref().is_none_or(|o| !o.source.read_current()),
                        onclick: move |_| check_original(app, state, secret, activity, check_view.clone()),
                        if state.read().busy { "Checking…" } else { "Check status" }
                    }
                } else if state.read().journal_current().is_none() || page.as_ref().is_some_and(|p| blocks_new(p, &id)) {
                    Button { class: crate::features::onboarding::SETUP_SECONDARY, disabled: state.read().busy || activity.read().composing,
                        onclick: move |_| read_journal(app, state, readiness_view.clone()),
                        if state.read().busy { "Checking…" } else { "Check readiness again" }
                    }
                } else {
                    Button { class: crate::features::onboarding::SETUP_PRIMARY, disabled: !can_connect,
                        onclick: move |_| {
                            if !connect_view.current() || activity.peek().composing || needs_key && secret.peek().trim().is_empty() { return; }
                            let mut state = state;
                            let source = match Source::capture(app) { Ok(source) => source, Err(_) => {
                                state.write().note = Some("Setup session ended. Refresh, or finish setup.".into()); return;
                            } };
                            let Some(request) = state.write().begin(source.clone(), &connect_view.provider, label, secret.peek().clone(), &activity.peek()) else { return; };
                            let operation_id = request.operation_id.clone();
                            let flight = state.peek().flight.clone();
                            let submitted_view = connect_view.clone();
                            source.clone().spawn(async move {
                                // Recheck owner/view/edit BEFORE starting the effect, not
                                // only when publishing. A local refusal is safe to retry.
                                if !source.current() || !submitted_view.current() || !state.try_peek().is_ok_and(|s| s.may_dispatch(&operation_id, &activity)) {
                                    if let Ok(mut s) = state.try_write() { s.refuse_before_dispatch(&operation_id, &flight); }
                                    return;
                                }
                                let result = selection::connect_for_setup(&source, request).await;
                                let account = if let Ok(mut s) = state.try_write() {
                                    if s.flight != flight { return; }
                                    let account = s.acknowledge(&operation_id, result); s.busy = false; account
                                } else { return; };
                                if let Some(account) = account {
                                    clear_matching(state, secret, activity, &submitted_view);
                                    publish_connected(app, state, source, submitted_view, &operation_id, account).await;
                                }
                            });
                        }, if state.read().busy { "Connecting…" } else { "Connect provider" }
                    }
                }
            }
        }
    }
}
impl Controller {
    fn may_dispatch(&self, id: &str, activity: &Signal<Activity>) -> bool {
        self.original.as_ref().is_some_and(|o| {
            o.operation_id == id
                && o.outcome == Outcome::Sending
                && o.submitted_edit
                    .as_ref()
                    .is_some_and(|edit| activity.try_peek().is_ok_and(|a| a.accepts(edit)))
        })
    }
}
fn read_journal(app: Signal<AppState>, mut state: Signal<Controller>, view: View) {
    if !view.current() || state.peek().busy || state.peek().original.is_some() {
        return;
    }
    let Ok(source) = Source::capture(app) else {
        return;
    };
    let flight = Edit::default();
    state.with_mut(|s| {
        s.busy = true;
        s.flight = flight.clone();
        s.note = None;
    });
    source.clone().spawn(async move {
        let result = retry_read(
            || {
                source.current()
                    && view.current()
                    && state.try_peek().is_ok_and(|s| s.flight == flight)
            },
            || selection::setup_journal(&source),
        )
        .await;
        if let Ok(mut s) = state.try_write() {
            if s.flight != flight {
                return;
            }
            s.busy = false;
            if source.current() && view.current() {
                if let Ok(page) = result {
                    s.journal = Some(Journal { source, page });
                }
            }
        }
    });
}
fn check_original(
    app: Signal<AppState>,
    mut state: Signal<Controller>,
    secret: Signal<String>,
    activity: Signal<Activity>,
    view: View,
) {
    if !view.current() || state.peek().busy || activity.peek().composing {
        return;
    }
    let Some(original) = state
        .peek()
        .original
        .clone()
        .filter(|o| o.source.read_current())
    else {
        return;
    };
    let flight = Edit::default();
    state.with_mut(|s| {
        s.busy = true;
        s.flight = flight.clone();
        s.note = None;
    });
    let source = original.source;
    source.clone().spawn(async move {
        let result = source
            .read_operation_status(format!("credential-edit:{}", original.operation_id))
            .await;
        let account_id = if let Ok(mut s) = state.try_write() {
            if s.flight != flight {
                return;
            }
            s.busy = false;
            if !source.read_current() {
                return;
            }
            match result {
                Ok(receipt) => {
                    let matches = s
                        .original
                        .as_ref()
                        .is_some_and(|o| o.accepts_receipt(&receipt));
                    if !matches {
                        None
                    } else if source.current() {
                        s.reconcile(&receipt)
                    } else {
                        if let Some(original) = &mut s.original {
                            original.read_receipt = Some(receipt);
                        }
                        s.note = Some("Checked. Nothing changed.".into());
                        None
                    }
                }
                Err(_) => {
                    s.note = Some("Couldn't confirm it connected. Check the list.".into());
                    None
                }
            }
        } else {
            return;
        };
        if let Some(account_id) = account_id {
            clear_matching(state, secret, activity, &view);
            let current = || {
                source.current()
                    && view.current()
                    && connected_to(
                        state,
                        &original.operation_id,
                        &original.provider,
                        &account_id,
                    )
            };
            if let Ok(account) = retry_read(current, || {
                selection::setup_account(&source, original.provider.clone(), account_id.clone())
            })
            .await
            {
                if current() {
                    publish_connected(app, state, source, view, &original.operation_id, account)
                        .await;
                }
            }
        }
    });
}
fn clear_matching(
    state: Signal<Controller>,
    mut secret: Signal<String>,
    activity: Signal<Activity>,
    view: &View,
) {
    if view.current()
        && activity
            .try_peek()
            .is_ok_and(|a| state.try_peek().is_ok_and(|s| s.may_clear(&a)))
    {
        if let Ok(mut value) = secret.try_write() {
            value.clear();
        }
    }
}
fn connection_refusal(provider: &str) -> String {
    let name = kanto_contracts::providers::inventory::find_provider(provider)
        .map_or("the provider", |provider| provider.label);
    format!("Couldn't connect {name}. Try again.")
}

fn connected_to(state: Signal<Controller>, operation: &str, provider: &str, account: &str) -> bool {
    state.try_peek().is_ok_and(|s| {
        s.original.as_ref().is_some_and(|o| {
            o.outcome == Outcome::Connected
                && o.operation_id == operation
                && o.account.as_deref() == Some(account)
                && o.provider == provider
        })
    })
}
async fn publish_connected(
    mut app: Signal<AppState>,
    state: Signal<Controller>,
    source: Source,
    view: View,
    operation: &str,
    account: ProviderAccountView,
) {
    let current = || {
        source.current()
            && view.current()
            && connected_to(state, operation, &account.provider_id, &account.id)
    };
    if !current() {
        return;
    }
    project_account(&mut app.write(), &account);
    let catalog = retry_read(current, || {
        selection::setup_catalog(&source, account.provider_id.clone(), account.id.clone())
    })
    .await;
    if current() {
        if let Ok(catalog) = catalog {
            app.with_mut(|s| selection::publish_catalog(s, catalog));
        }
    }
}
fn project_account(app: &mut AppState, account: &ProviderAccountView) {
    use super::state::{ProviderAccount, ProviderAccountStatus};
    let projection = ProviderAccount {
        id: account.id.clone(),
        provider_id: account.provider_id.clone(),
        label: account.label.clone(),
        credential_present: account.credential_present,
        status: if account.claim_required {
            ProviderAccountStatus::ClaimRequired
        } else if !account.enabled {
            ProviderAccountStatus::Disabled
        } else {
            ProviderAccountStatus::Ready
        },
        detail: kanto_frontend_shared::presentation::provider_accounts::account_detail(account),
        method: account.method.clone(),
        region: account.region.clone(),
    };
    if let Some(old) = app
        .auth
        .accounts
        .iter_mut()
        .find(|a| a.id == account.id && a.provider_id == account.provider_id)
    {
        *old = projection;
    } else {
        app.auth.accounts.push(projection);
    }
    // No global active-account/default/model, optional media, memory or agent
    // mutations. Catalog metadata is separately revision-guarded by its owner.
}

#[cfg(test)]
mod tests;
