//! Feature-owned metadata/edit lifecycle; no provider credential read-back.
use crate::{
    features::{dialogs::ConfirmSettingsActionDialog, draft::Activity, run_view, session},
    models::AppState,
    primitives::controls::{Button, Div, Input, Section, Select, Textarea},
};
use dioxus::prelude::*;
use kanto_client::secrets::SecretsConnection;
use kanto_contracts::secrets::*;
use kanto_frontend_shared::presentation::secrets::state_label;

/// Parent composes this from verified, currently configured consumer owners.
/// An arbitrary name is NOT an installed executable/connector capability.
#[derive(Clone, PartialEq)]
pub(crate) struct SecretConsumerOption {
    pub consumer: SecretConsumer,
    pub label: String,
    pub unavailable_reason: Option<String>,
}
#[derive(Clone)]
pub(crate) struct SecretConsumerInventory {
    pub source: run_view::Source,
    pub options: Vec<SecretConsumerOption>,
}
#[derive(Clone, Copy)]
pub(crate) struct SecretConsumerCatalog(pub Signal<Option<SecretConsumerInventory>>);
fn machine_only(consumer: &SecretConsumer) -> bool {
    matches!(
        consumer.kind,
        SecretConsumerKind::ProxyPassword | SecretConsumerKind::ConnectorCredential
    ) || consumer.kind == SecretConsumerKind::McpEnvironment && consumer.slot == "BEARER_TOKEN"
}
#[cfg(test)]
mod catalog_scope_tests {
    use super::*;
    #[test]
    fn machine_proxy_connector_and_http_bearer_choices_cannot_be_project_secrets() {
        for (kind, slot) in [
            (SecretConsumerKind::ProxyPassword, "password"),
            (SecretConsumerKind::ConnectorCredential, "bot_token"),
            (SecretConsumerKind::McpEnvironment, "BEARER_TOKEN"),
        ] {
            assert!(machine_only(&SecretConsumer {
                kind,
                id: "configured-id".into(),
                slot: slot.into()
            }));
        }
        assert!(!machine_only(&SecretConsumer {
            kind: SecretConsumerKind::HookEnvironment,
            id: "hook-id".into(),
            slot: "APP_TOKEN".into()
        }));
    }
}
#[derive(Clone)]
struct Editor {
    id: String,
    expected: Option<i64>,
    definition: SecretDefinition,
    expiry: Expiry,
    baseline: Option<SecretDefinition>,
    replacement: ProtectedValue,
    activity: Activity,
    source: super::settings_services::RequestOwner,
}
#[derive(Clone, Default)]
struct ProtectedValue(String);
impl std::fmt::Debug for ProtectedValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[REDACTED]")
    }
}
/// The Expires choice. A chosen span counts from the moment the secret is saved.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Expiry {
    Never,
    /// Keep the expiry the secret already has.
    Kept,
    InDays(i64),
}
impl Expiry {
    fn for_saved(saved: Option<i64>) -> Self {
        if saved.is_some() {
            Self::Kept
        } else {
            Self::Never
        }
    }
    fn choice(self) -> String {
        match self {
            Self::Never => "never".into(),
            Self::Kept => "kept".into(),
            Self::InDays(days) => days.to_string(),
        }
    }
    fn from_choice(choice: &str) -> Self {
        match choice {
            "kept" => Self::Kept,
            other => other.parse().map_or(Self::Never, Self::InDays),
        }
    }
}
impl Editor {
    fn saved_expiry(&self) -> Option<i64> {
        self.baseline.as_ref().and_then(|saved| saved.expires_at)
    }
    fn dirty(&self) -> bool {
        self.baseline.as_ref() != Some(&self.definition)
            || !self.replacement.0.is_empty()
            || self.expiry != Expiry::for_saved(self.saved_expiry())
    }
    fn request(&self) -> SaveSecretRequest {
        let expires_at = match self.expiry {
            Expiry::Never => None,
            Expiry::Kept => self.saved_expiry(),
            Expiry::InDays(days) => Some(crate::platform::clock::now_seconds() + days * 86_400),
        };
        SaveSecretRequest {
            id: self.id.clone(),
            expected_revision: self.expected,
            definition: SecretDefinition {
                expires_at,
                ..self.definition.clone()
            },
            replacement: (!self.replacement.0.is_empty())
                .then(|| SecretInput::new(self.replacement.0.clone())),
        }
    }
}

#[component]
pub(crate) fn SecretsSettingsPanel(
    app: Signal<AppState>,
    #[props(default = true)] active: bool,
    #[props(default = true)] compact: bool,
) -> Element {
    session::provide();
    let mut page = use_signal(|| None::<SecretList>);
    let mut page_source = use_signal(|| None::<super::settings_services::RequestOwner>);
    let mut editor = use_signal(|| None::<Editor>);
    let mut editor_open = use_signal(|| false);
    let mut tab = use_signal(|| "Details".to_owned());
    let mut revealed = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut refresh = use_signal(|| 0u64);
    let mut load_generation = use_signal(crate::features::draft::Edit::default);
    let mut flight = use_signal(crate::features::draft::Edit::default);
    let mut audit_generation = use_signal(crate::features::draft::Edit::default);
    let mut project_scope = use_signal(|| false);
    // Wide layout: whose secrets the list shows; None is the ones for all projects.
    let mut filter = use_signal(|| None::<String>);
    let mut audit = use_signal(|| None::<SecretAuditPage>);
    let mut audit_id = use_signal(|| None::<String>);
    let mut audit_source = use_signal(|| None::<super::settings_services::RequestOwner>);
    let mut confirm =
        use_signal(|| None::<(SecretRef, bool, super::settings_services::RequestOwner)>);
    let catalog = try_consume_context::<SecretConsumerCatalog>();
    let project_secret = editor
        .read()
        .as_ref()
        .map_or(project_scope(), |e| e.definition.project_id.is_some());
    let options = catalog
        .and_then(|c| {
            c.0.read()
                .as_ref()
                .filter(|v| v.source.current())
                .map(|v| v.options.clone())
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|option| !project_secret || !machine_only(&option.consumer))
        .collect::<Vec<_>>();
    let can_add = options.iter().any(|o| o.unavailable_reason.is_none());
    let identity = use_memo(move || {
        let state = app.read();
        (
            state.auth.selection_epoch.clone(),
            state.runtime.selection_epoch.clone(),
            state.auth.owner_identity(),
            state.projects.selected_id.clone(),
            state.chat.selected_chat,
            state.chat.attachment_epoch,
            state.ui.project_selection_view.clone(),
            state.chat_sessions.authority.clone(),
        )
    });
    let current_project = identity.read().3.clone();
    let add_project = current_project.clone();
    use_effect(use_reactive!(|active, compact| {
        let _ = refresh();
        let context = identity.read().clone();
        let project = if !compact {
            filter()
        } else if project_scope() {
            context.3
        } else {
            None
        };
        if !active {
            return;
        }
        let source = run_view::capture(app);
        let generation = crate::features::draft::Edit::default();
        load_generation.set(generation.clone());
        let owner = super::settings_services::RequestOwner::view(source.clone());
        spawn(async move {
            let result = async {
                owner.revalidate().await?;
                if *load_generation.peek() != generation {
                    return Err(kanto_client::connection::ClientError::StaleContext);
                }
                owner.endpoint()?.list_secrets(project, None).await
            }
            .await;
            if owner.revalidate().await.is_err()
                || !owner.current()
                || *load_generation.peek() != generation
            {
                return;
            }
            match result {
                Ok(value) => {
                    page_source.set(Some(owner));
                    page.set(Some(value));
                    if !busy() {
                        error.set(None);
                    }
                }
                Err(e) => {
                    error.set(Some(e.to_string()));
                }
            }
        });
    }));
    let pending = busy();
    let current_page = page().filter(|_| page_source.peek().as_ref().is_some_and(|s| s.current()));
    let form = editor.read().clone();
    let unavailable_bindings = form
        .as_ref()
        .map(|e| {
            e.definition
                .consumers
                .iter()
                .filter(|c| !options.iter().any(|o| &o.consumer == *c))
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let stale = form.as_ref().is_some_and(|e| !e.source.current());
    let submit = move |_| {
        let Some(draft) = editor.peek().clone() else {
            return;
        };
        if busy() || draft.activity.composing || !draft.dirty() || !draft.source.current() {
            return;
        }
        let source = draft.source.clone();
        let submitted = draft.activity.edit.clone();
        let request = draft.request();
        busy.set(true);
        let operation = crate::features::draft::Edit::default();
        flight.set(operation.clone());
        let owner = source.clone();
        spawn(async move {
            let unchanged = || {
                *flight.peek() == operation
                    && editor.peek().as_ref().is_some_and(|e| {
                        e.id == draft.id
                            && e.expected == draft.expected
                            && e.activity.accepts(&submitted)
                    })
            };
            if owner.revalidate().await.is_err() || !owner.current() || !unchanged() {
                // Nothing was sent: release the busy flag for this operation only.
                if *flight.peek() == operation {
                    busy.set(false);
                }
                return;
            }
            let result = match owner.endpoint() {
                Ok(endpoint) => endpoint.save_secret(request).await,
                Err(e) => Err(e),
            };
            if owner.revalidate().await.is_err() || !owner.current() || !unchanged() {
                return;
            }
            if super::settings_services::write_settled(&result) {
                busy.set(false);
            }
            match result { Ok(_) => { editor.set(None); error.set(None); refresh += 1; }, Err(e) => error.set(Some(format!("{e} Your input was kept and not sent again. Check the saved record before saving again."))) }
        });
    };
    let actions = form.as_ref().map(|draft| rsx! {
        Div { class: if compact { "flex justify-end gap-2" } else { "settings-secret-actions" },
            Button { class: "kanto-button", disabled: pending, onclick: move |_| { if busy() { return; } editor.set(None); editor_open.set(false); flight.set(Default::default()); }, if compact { "Discard changes" } else { "Cancel" } }
            Button { class: if compact { "kanto-button" } else { "kanto-button settings-primary" }, disabled: pending || stale || draft.activity.composing || !draft.dirty() || draft.definition.consumers.is_empty(), onclick: submit, "Save" }
        }
    });
    let load_audit = use_callback(move |()| {
        let Some(draft) = editor.peek().clone().filter(|e| e.expected.is_some()) else {
            return;
        };
        let owner = draft.source;
        if !owner.current() {
            return;
        }
        audit.set(None);
        error.set(None);
        let generation = crate::features::draft::Edit::default();
        audit_generation.set(generation.clone());
        spawn(async move {
            let result = async {
                owner.revalidate().await?;
                if *audit_generation.peek() != generation {
                    return Err(kanto_client::connection::ClientError::StaleContext);
                }
                owner.endpoint()?.secret_audit(draft.id.clone(), None).await
            }
            .await;
            if owner.revalidate().await.is_err()
                || !owner.current()
                || *audit_generation.peek() != generation
            {
                return;
            }
            match result {
                Ok(value) => {
                    audit_id.set(Some(draft.id));
                    audit_source.set(Some(owner));
                    audit.set(Some(value));
                }
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    });
    // Revokes or deletes the secret once its confirmation is accepted.
    let mut change = move |reference: SecretRef,
                           delete: bool,
                           source: super::settings_services::RequestOwner| {
        confirm.set(None);
        if !source.current() {
            error.set(Some(
                "The machine or session changed, so the confirmation was not sent.".into(),
            ));
            return;
        }
        busy.set(true);
        let operation = crate::features::draft::Edit::default();
        flight.set(operation.clone());
        let request = ChangeSecretRequest { reference };
        let owner = source;
        spawn(async move {
            if owner.revalidate().await.is_err() || !owner.current() || *flight.peek() != operation
            {
                // Nothing was sent: release the busy flag for this operation only.
                if *flight.peek() == operation {
                    busy.set(false);
                    error.set(Some("Nothing was changed. Try again.".into()));
                }
                return;
            }
            let result = match owner.endpoint() {
                Ok(endpoint) => {
                    if delete {
                        endpoint.delete_secret(request).await
                    } else {
                        endpoint.revoke_secret(request).await
                    }
                }
                Err(e) => Err(e),
            };
            if owner.revalidate().await.is_err() || !owner.current() || *flight.peek() != operation
            {
                return;
            }
            if super::settings_services::write_settled(&result) {
                busy.set(false);
            }
            match result {
                Ok(_) => {
                    editor.set(None);
                    editor_open.set(false);
                    refresh += 1;
                }
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };
    // The next page of the list shown, for the same machine and scope.
    let mut more = move |after: String| {
        let Some(source) = page_source.peek().clone().filter(|s| s.current()) else {
            return;
        };
        let generation = crate::features::draft::Edit::default();
        load_generation.set(generation.clone());
        let project = if !compact {
            filter.peek().clone()
        } else if project_scope() {
            app.peek().projects.selected_id.clone()
        } else {
            None
        };
        let owner = source.clone();
        spawn(async move {
            let result = async {
                owner.revalidate().await?;
                if *load_generation.peek() != generation {
                    return Err(kanto_client::connection::ClientError::StaleContext);
                }
                owner.endpoint()?.list_secrets(project, Some(after)).await
            }
            .await;
            if owner.revalidate().await.is_err()
                || !owner.current()
                || *load_generation.peek() != generation
            {
                return;
            }
            match result {
                Ok(next) => page.with_mut(|p| {
                    if let Some(p) = p {
                        p.items.extend(next.items);
                        p.next_after = next.next_after;
                    }
                }),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };
    let history_content = rsx! {
        if let Some(history) = audit() {
            if compact {
                for row in history.entries { p { class: "text-xs", "{row.at} · {row.action:?} · version {row.reference.revision}" } }
            } else if history.entries.is_empty() { div { class: "settings-secret-empty", "Nothing yet" } }
            else { div { class: "settings-card",
                for row in history.entries { div { class: "kanto-setting-row", "{row.at} · {row.action:?} · version {row.reference.revision}" } }
            } }
            if let Some(before) = history.next_before {
                Button { class: "kanto-button", disabled: pending, onclick: move |_| {
                    let Some(id) = audit_id.peek().clone() else { return; };
                    let Some(source) = audit_source.peek().clone().filter(|s| s.current()) else { return; };
                    let generation = crate::features::draft::Edit::default(); audit_generation.set(generation.clone());
                    let owner = source.clone();
                    spawn(async move { let result = async { owner.revalidate().await?;
                        if *audit_generation.peek() != generation { return Err(kanto_client::connection::ClientError::StaleContext); }
                        owner.endpoint()?.secret_audit(id, Some(before)).await }.await;
                        if owner.revalidate().await.is_err() || !owner.current() || *audit_generation.peek() != generation { return; }
                        match result { Ok(value) => audit.set(Some(value)), Err(e) => error.set(Some(e.to_string())) }
                    });
                }, if compact { "Older activity" } else { "Show older" } }
            }
        } else if let Some(message) = error() { p { role: "alert", "{message}" } }
    };
    if !compact {
        use crate::components::shared::dropdown::{Dropdown, DropdownOption};
        use crate::features::settings::kit::{SkIcon, SkPage, SkRow, SkSwitch};
        let projects = app.read().projects.registered.clone();
        let project_label = {
            let projects = projects.clone();
            move |id: &str| {
                projects
                    .iter()
                    .find(|p| p.id == id)
                    .map_or_else(|| id.to_owned(), |p| p.label.clone())
            }
        };
        let applies_to = std::iter::once(DropdownOption {
            value: String::new(),
            label: "All projects".into(),
        })
        .chain(projects.iter().map(|p| DropdownOption {
            value: p.id.clone(),
            label: p.label.clone(),
        }))
        .collect::<Vec<_>>();
        let now = crate::platform::clock::now_seconds();
        let when = |at: i64| {
            crate::features::formatting::local_datetime(
                at,
                crate::platform::clock::utc_offset_minutes(at),
            )
        };
        let rows = current_page.clone().map(|p| p.items).unwrap_or_default();
        let open_state = form
            .as_ref()
            .and_then(|draft| rows.iter().find(|row| row.reference.id == draft.id))
            .map(|row| row.state);
        let mut open = move |row: Option<SecretView>| {
            let source = match &row {
                Some(_) => match page_source.peek().clone().filter(|s| s.current()) {
                    Some(source) => source,
                    None => return,
                },
                None => super::settings_services::RequestOwner::view(run_view::capture(app)),
            };
            tab.set("Details".into());
            revealed.set(false);
            audit.set(None);
            audit_generation.set(Default::default());
            error.set(None);
            editor_open.set(true);
            editor.set(Some(match row {
                Some(row) => Editor {
                    id: row.reference.id.clone(),
                    expected: Some(row.reference.revision),
                    expiry: Expiry::for_saved(row.definition.expires_at),
                    baseline: Some(row.definition.clone()),
                    definition: row.definition,
                    replacement: ProtectedValue::default(),
                    activity: Activity::default(),
                    source,
                },
                None => Editor {
                    id: format!("secret-{}", new_id()),
                    expected: None,
                    definition: SecretDefinition {
                        name: String::new(),
                        project_id: filter.peek().clone(),
                        consumers: vec![],
                        expires_at: None,
                    },
                    expiry: Expiry::Never,
                    baseline: None,
                    replacement: ProtectedValue::default(),
                    activity: Activity::default(),
                    source,
                },
            }));
        };
        let mut open_new = open;
        let close = move || {
            if busy() {
                return;
            }
            editor.set(None);
            editor_open.set(false);
            flight.set(Default::default());
        };
        let mut close_footer = close;
        let mut close_dialog = close;
        let shown_error = error().filter(|_| !editor_open());
        return rsx! {
            style { dangerous_inner_html: crate::features::settings::MACHINE_DATA_STYLE }
            SkPage { label: "Secrets",
                section { aria_label: "Secrets",
                    div { class: "sk-section-head",
                        h2 { class: "sk-title-repeat", "Secrets" }
                        div { class: "sk-toolbar",
                            if !projects.is_empty() {
                                div { class: "sk-control",
                                    Dropdown { value: filter().unwrap_or_default(), options: applies_to.clone(), aria_label: "Show secrets for",
                                        on_change: move |value: String| filter.set((!value.is_empty()).then_some(value)) }
                                }
                            }
                            Button { r#type: "button", class: "sk-btn primary", disabled: pending || editor().is_some(),
                                onclick: move |_| open_new(None), SkIcon { name: "plus" } "Add secret" }
                        }
                    }
                    div { class: "sk-card",
                        for row in rows.iter().cloned() {
                            SkRow { key: "{row.reference.id}", title: row.definition.name.clone(),
                                meta: [
                                    row.definition.project_id.as_deref().map(&project_label).unwrap_or_default(),
                                    if row.definition.consumers.len() == 1 { "1 use".to_owned() } else { format!("{} uses", row.definition.consumers.len()) },
                                    row.definition.expires_at.filter(|at| *at > now && row.state == SecretState::Configured).map(|at| format!("Expires {}", when(at))).unwrap_or_default(),
                                ].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · "),
                                onclick: { let row = row.clone(); move |_| if !busy() && editor.peek().is_none() { open(Some(row.clone())) } },
                                end: state_chip(row.state) }
                        }
                        if current_page.is_some() && rows.is_empty() { div { class: "sk-empty", "No secrets" } }
                        if current_page.is_none() && shown_error.is_none() { crate::features::settings::kit::SettingsSkeleton {} }
                    }
                    if let Some(after) = current_page.as_ref().and_then(|p| p.next_after.clone()) {
                        Button { r#type: "button", class: "sk-btn ghost", style: "margin-top:8px", disabled: pending, onclick: move |_| more(after.clone()), "Show more" }
                    }
                    if !editor_open() && editor().is_some() {
                        Button { r#type: "button", class: "sk-btn", style: "margin-top:8px", onclick: move |_| editor_open.set(true), "Continue editing" }
                    }
                    if let Some(message) = shown_error { p { role: "alert", class: "sk-alert", "{message}" } }
                }
            }
            if editor_open() {
                if let Some(draft) = form.clone() {
                    crate::features::dialogs::SettingsDialog {
                        title: if draft.definition.name.is_empty() { "Add secret".to_owned() } else { draft.definition.name.clone() },
                        desktop: true, blocked: pending || draft.activity.composing, on_close: move |_| close_dialog(),
                        tabs: draft.expected.is_some().then(|| rsx! {
                            crate::features::settings_controls::SettingsEditorTabs {
                                labels: vec!["Details".into(), "Activity".into()], selected: tab(),
                                onchange: move |next: String| { if next == "Activity" { load_audit.call(()); } tab.set(next); }
                            }
                        }),
                        footer: rsx! {
                            if let Some(revision) = draft.expected {
                                for (delete, label) in [(true, "Delete"), (false, "Revoke")] {
                                    Button { r#type: "button", class: if delete { "sk-btn danger" } else { "sk-btn" },
                                        disabled: pending || stale || (!delete && open_state == Some(SecretState::Revoked)),
                                        onclick: {
                                            let source = draft.source.clone();
                                            let reference = SecretRef { id: draft.id.clone(), revision };
                                            move |_| if source.current() { confirm.set(Some((reference.clone(), delete, source.clone()))); }
                                        },
                                        "{label}" }
                                }
                            }
                            span { class: "grow" }
                            Button { r#type: "button", class: "sk-btn", disabled: pending, onclick: move |_| close_footer(), "Cancel" }
                            Button { r#type: "button", class: "sk-btn primary",
                                disabled: pending || stale || draft.activity.composing || !draft.dirty() || draft.definition.consumers.is_empty(),
                                onclick: submit, if draft.expected.is_some() { "Save" } else { "Add" } }
                        },
                        if tab() == "Activity" && draft.expected.is_some() {
                            if let Some(history) = audit() {
                                if history.entries.is_empty() { div { class: "sk-empty", "No activity" } }
                                else {
                                    div { class: "sk-card",
                                        for row in history.entries {
                                            SkRow { title: format!("{:?}", row.action), meta: format!("{} · version {}", when(row.at), row.reference.revision) }
                                        }
                                    }
                                }
                                if let Some(before) = history.next_before {
                                    Button { r#type: "button", class: "sk-btn ghost", style: "margin-top:8px", disabled: pending, onclick: move |_| {
                                        let Some(id) = audit_id.peek().clone() else { return; };
                                        let Some(owner) = audit_source.peek().clone().filter(|s| s.current()) else { return; };
                                        let generation = crate::features::draft::Edit::default();
                                        audit_generation.set(generation.clone());
                                        spawn(async move {
                                            let result = async {
                                                owner.revalidate().await?;
                                                if *audit_generation.peek() != generation { return Err(kanto_client::connection::ClientError::StaleContext); }
                                                owner.endpoint()?.secret_audit(id, Some(before)).await
                                            }.await;
                                            if owner.revalidate().await.is_err() || !owner.current() || *audit_generation.peek() != generation { return; }
                                            match result { Ok(value) => audit.set(Some(value)), Err(e) => error.set(Some(e.to_string())) }
                                        });
                                    }, "Show older" }
                                }
                            } else if let Some(message) = error() {
                                p { role: "alert", class: "sk-alert", "{message}" }
                            } else {
                                crate::features::settings::kit::SettingsSkeleton {}
                            }
                        } else {
                            div { class: "sk-form",
                                if stale { p { role: "alert", class: "sk-alert", "The machine or project changed. These edits belong to the previous one; discard them to edit here." } }
                                label { class: "sk-field", span { "Name" }
                                    Input { class: "sk-input", aria_label: "Name", value: draft.definition.name.clone(), disabled: pending || stale, autocomplete: "off", spellcheck: "false",
                                        oninput: move |event: FormEvent| edit(editor, |e| e.definition.name = event.value()) }
                                }
                                div { class: "sk-field",
                                    label { r#for: "secret-value", "Value" }
                                    span { class: "sk-secret",
                                        Textarea { id: "secret-value", class: if revealed() { "sk-input mono secret-value secret-line" } else { "sk-input mono secret-value secret-line masked" },
                                            rows: "1", autocomplete: "off", autocapitalize: "off", spellcheck: "false",
                                            placeholder: if draft.expected.is_some() { "••••••••" } else { "" },
                                            value: draft.replacement.0.clone(), disabled: pending || stale,
                                            oncompositionstart: move |_| composition(editor, true), oncompositionend: move |_| composition(editor, false),
                                            oninput: move |event: FormEvent| edit(editor, |e| e.replacement = ProtectedValue(event.value())) }
                                        Button { r#type: "button", class: "sk-secret-eye", aria_label: if revealed() { "Hide" } else { "Show" },
                                            aria_pressed: revealed().to_string(), aria_controls: "secret-value", onclick: move |_| revealed.toggle(),
                                            SkIcon { name: if revealed() { "eye-off" } else { "eye" } } }
                                    }
                                }
                                div { class: "sk-grid",
                                    div { class: "sk-field", span { "Applies to" }
                                        Dropdown { value: draft.definition.project_id.clone().unwrap_or_default(), options: applies_to.clone(), aria_label: "Applies to",
                                            on_change: move |value: String| edit(editor, |e| e.definition.project_id = (!value.is_empty()).then_some(value)) }
                                    }
                                    div { class: "sk-field", span { "Expires" }
                                        Dropdown { value: draft.expiry.choice(), aria_label: "Expires",
                                            options: [("never".to_owned(), "Never".to_owned())].into_iter()
                                                .chain(draft.saved_expiry().map(|at| ("kept".to_owned(), when(at))))
                                                .chain([("30", "In 30 days"), ("90", "In 90 days"), ("365", "In a year")].map(|(v, l)| (v.to_owned(), l.to_owned())))
                                                .map(|(value, label)| DropdownOption { value, label }).collect::<Vec<_>>(),
                                            on_change: move |value: String| edit(editor, |e| e.expiry = Expiry::from_choice(&value)) }
                                    }
                                }
                                if !options.is_empty() || !draft.definition.consumers.is_empty() {
                                    div {
                                        div { class: "sk-section-head", h2 { "Used by" } }
                                        div { class: "sk-card",
                                            for option in options.iter().cloned() {
                                                SkRow { key: "{option.label}", title: option.label.replace(" (machine scope)", ""), meta: option.unavailable_reason.clone().unwrap_or_default(),
                                                    end: rsx! { SkSwitch { label: option.label.clone(), disabled: pending || stale || option.unavailable_reason.is_some(),
                                                        value: draft.definition.consumers.contains(&option.consumer),
                                                        on_change: { let consumer = option.consumer.clone(); move |on: bool| edit(editor, |e| { e.definition.consumers.retain(|c| c != &consumer); if on { e.definition.consumers.push(consumer.clone()); } }) } } } }
                                            }
                                            for consumer in unavailable_bindings.iter().cloned() {
                                                SkRow { title: format!("{:?} · {}", consumer.kind, consumer.slot),
                                                    end: rsx! {
                                                        span { class: "sk-chip", "Unavailable" }
                                                        Button { r#type: "button", class: "sk-btn ghost", disabled: pending || stale,
                                                            onclick: move |_| edit(editor, |e| e.definition.consumers.retain(|c| c != &consumer)), "Remove" }
                                                    } }
                                            }
                                        }
                                    }
                                }
                                if let Some(message) = error() { p { role: "alert", class: "sk-alert", "{message}" } }
                            }
                        }
                    }
                }
            }
            if active {
                crate::primitives::motion::Presented { open: confirm().is_some(),
                    if let Some((reference, delete, confirmed_source)) = confirm() {
                        ConfirmSettingsActionDialog { title: if delete { "Delete secret?" } else { "Revoke secret?" },
                            description: format!("{} stops being used right away.", form.as_ref().map_or("The secret", |d| d.definition.name.as_str())),
                            action: if delete { "Delete" } else { "Revoke" }, on_cancel: move |_| confirm.set(None),
                            on_confirm: move |_| change(reference.clone(), delete, confirmed_source.clone()) }
                    }
                }
            }
        };
    }
    rsx! {
        Section { class: "grid gap-2", inert: if active { None } else { Some("") }, aria_hidden: (!active).to_string(),
            Div { class: "flex flex-wrap items-center justify-between gap-2",
                h2 { class: "text-xs font-medium text-kanto-muted", "Secrets" }
                Div { class: "flex items-center gap-2",
                    Div { class: "flex gap-1 rounded-lg bg-kanto-raised p-0.5", role: "group", aria_label: "Secret scope",
                        Button { class: "kanto-button", aria_pressed: (!project_scope()).to_string(), disabled: pending || editor().is_some(), onclick: move |_| project_scope.set(false), "Machine" }
                        Button { class: "kanto-button", aria_pressed: project_scope().to_string(), disabled: pending || editor().is_some() || current_project.is_none(), onclick: move |_| project_scope.set(true), "This project" }
                    }
                Button { class: "kanto-button", disabled: pending || editor().is_some() || (compact && !can_add), onclick: move |_| {
                    tab.set("Details".into()); revealed.set(false); audit.set(None); audit_generation.set(Default::default());
                    editor_open.set(true);
                    editor.set(Some(Editor { id: format!("secret-{}", crate::features::secrets::new_id()), expected: None,
                        definition: SecretDefinition { name: String::new(), project_id: if project_scope() { add_project.clone() } else { None }, consumers: vec![], expires_at: None }, expiry: Expiry::Never, baseline: None,
                        replacement: ProtectedValue::default(), activity: Activity::default(), source: super::settings_services::RequestOwner::view(run_view::capture(app)) }));
                }, if !compact { crate::components::shared::icons::IconPlus {} } else { "+ " } "Add secret" }
                }
            }
            if !editor_open() && editor().is_some() { Button { class: "kanto-button", onclick: move |_| editor_open.set(true), "Continue editing" } }
            if let Some(message) = error() { p { role: "alert", class: "text-xs text-kanto-danger", "{message}" } }
            if let Some(current) = current_page {
                if current.items.is_empty() { Div { role: "status", class: "rounded-xl border border-kanto-border bg-kanto-panel p-8 text-center text-xs text-kanto-muted", "No secrets yet" } }
                for row in current.items {
                    Button { key: "{row.reference.id}", class: "kanto-setting-row w-full rounded-xl border border-kanto-border bg-kanto-panel px-3 text-left", disabled: pending || editor().is_some(), onclick: {
                        let row = row.clone(); move |_| {
                            let Some(source) = page_source.peek().clone().filter(|s| s.current()) else { return; };
                            tab.set("Details".into()); revealed.set(false); audit.set(None); audit_generation.set(Default::default());
                            editor_open.set(true);
                            editor.set(Some(Editor { id: row.reference.id.clone(), expected: Some(row.reference.revision), definition: row.definition.clone(), expiry: Expiry::for_saved(row.definition.expires_at), baseline: Some(row.definition.clone()), replacement: ProtectedValue::default(), activity: Activity::default(), source }));
                        }
                    },
                        span { class: "grid size-7 shrink-0 place-items-center rounded-md bg-kanto-raised", crate::features::settings_controls::SettingsMenuIcon { name: "secrets" } }
                        Div { class: "grid flex-1 gap-1",
                            strong { "{row.definition.name}" }
                            span { class: "text-xs text-kanto-muted", "{row.definition.consumers.len()} uses" }
                            if row.state != SecretState::Configured { span { class: "text-xs text-kanto-warning", "{state_label(row.state)}" } }
                            if let Some(expiry) = row.definition.expires_at { span { class: "text-xs", "Expiry (Unix seconds): {expiry}" } }
                        }
                        span { aria_hidden: "true", "›" }
                    }
                }
                if let Some(after) = current.next_after {
                    Button { class: "kanto-button", disabled: pending, onclick: move |_| more(after.clone()), "More secrets" }
                }
            }
            if editor_open() {
            if let Some(draft) = form {
                crate::features::dialogs::SettingsDialog { title: if draft.definition.name.is_empty() { "Add secret".to_owned() } else { draft.definition.name.clone() }, desktop: !compact, blocked: pending || draft.activity.composing, on_close: move |_| editor_open.set(false),
                footer: if compact { None } else { actions.clone() },
                tabs: (!compact && draft.expected.is_some()).then(|| rsx! {
                    crate::features::settings_controls::SettingsEditorTabs {
                        labels: vec!["Details".into(), "Activity".into()], selected: tab(),
                        onchange: move |next: String| { if next == "Activity" { load_audit.call(()); } tab.set(next); }
                    }
                }),
                Div { class: if compact { "grid gap-3" } else { "settings-secret-details" }, hidden: !compact && tab() != "Details",
                    if stale { p { role: "alert", "The machine or project changed. These edits belong to the previous one; discard them to edit here." } }
                    label { "Name",
                        Input { class: "kanto-input", value: draft.definition.name.clone(), disabled: pending || stale, oninput: move |event: FormEvent| edit(editor, |e| e.definition.name = event.value()) }
                    }
                    label { "Scope",
                        Select { class: "kanto-input", value: if draft.definition.project_id.is_some() { "project" } else { "machine" }, disabled: pending || stale,
                            onchange: move |event: FormEvent| { let project = identity.peek().3.clone(); edit(editor, |e| e.definition.project_id = if event.value() == "project" { project } else { None }); },
                            option { value: "machine", "Machine · your account only" }
                            option { value: "project", disabled: current_project.is_none(), "Selected project · your account only" }
                        }
                    }
                    label { class: "grid gap-1", if draft.expected.is_some() { "Replace value" } else { "Value" },
                        if compact {
                            Input { class: "kanto-input", r#type: "password", autocomplete: "new-password", value: draft.replacement.0.clone(), disabled: pending || stale,
                                oncompositionstart: move |_| composition(editor, true), oncompositionend: move |_| composition(editor, false),
                                oninput: move |event: FormEvent| edit(editor, |e| e.replacement = ProtectedValue(event.value())) }
                        } else {
                            Textarea { class: if revealed() { "kanto-input settings-secret-value" } else { "kanto-input settings-secret-value settings-secret-masked" }, rows: "5", autocomplete: "off", spellcheck: "false", value: draft.replacement.0.clone(), disabled: pending || stale,
                                oncompositionstart: move |_| composition(editor, true), oncompositionend: move |_| composition(editor, false),
                                oninput: move |event: FormEvent| edit(editor, |e| e.replacement = ProtectedValue(event.value())) }
                        }
                    }
                    if !compact { Button { class: "kanto-button settings-secret-reveal", aria_pressed: revealed(), onclick: move |_| revealed.toggle(), if revealed() { "Hide" } else { "Reveal" } } }
                    if compact { p { class: "text-xs text-kanto-muted", "Leave blank to keep the current value. Revoking is separate. This field does not accept multi-line secrets such as key files." } }
                    else if draft.expected.is_some() { p { class: "text-xs text-kanto-muted", "Leave blank to keep the current value." } }
                    label { "Expires",
                        Select { class: "kanto-input", value: draft.expiry.choice(), disabled: pending || stale,
                            onchange: move |event: FormEvent| edit(editor, |e| e.expiry = Expiry::from_choice(&event.value())),
                            option { value: "never", "Never" }
                            if let Some(saved) = draft.saved_expiry() { option { value: "kept", {format!("Current: {}", crate::features::formatting::local_datetime(saved, 0))} } }
                            option { value: "30", "In 30 days" }
                            option { value: "90", "In 90 days" }
                            option { value: "365", "In a year" }
                        }
                    }
                    h3 { "Used by" }
                    if !compact && options.is_empty() { div { class: "settings-secret-empty", "Add a proxy or MCP server to use this" } }
                    for option in options {
                        label { class: "flex gap-2 text-sm",
                            Input { r#type: "checkbox", checked: draft.definition.consumers.contains(&option.consumer), disabled: pending || stale || option.unavailable_reason.is_some(),
                                onchange: { let consumer = option.consumer.clone(); move |event: FormEvent| edit(editor, |e| { e.definition.consumers.retain(|c| c != &consumer); if event.checked() { e.definition.consumers.push(consumer.clone()); } }) } }
                            "{option.label}"
                            if let Some(reason) = option.unavailable_reason { span { class: "text-xs text-kanto-muted", " — {reason}" } }
                        }
                    }
                    for consumer in unavailable_bindings {
                        Div { class: "flex flex-wrap gap-2",
                            p { class: "text-xs text-kanto-muted", "Saved use: {consumer.kind:?} / {consumer.id} / {consumer.slot}. It is not currently available." }
                            Button { class: "kanto-button", disabled: pending || stale, onclick: move |_| edit(editor, |e| e.definition.consumers.retain(|c| c != &consumer)), "Remove use" }
                        }
                    }
                    if let Some(revision) = draft.expected {
                        Div { class: "flex flex-wrap gap-2",
                            if compact { Button { class: "kanto-button", disabled: pending || stale, onclick: move |_| load_audit.call(()), "Activity" } }
                            for (delete, label) in [(false, "Revoke"), (true, "Delete")] {
                                Button { class: "kanto-button", disabled: pending || stale, onclick: {
                                    let source = draft.source.clone(); let reference = SecretRef { id: draft.id.clone(), revision };
                                    move |_| { if source.current() { confirm.set(Some((reference.clone(), delete, source.clone()))); } }
                                }, "{label}" }
                            }
                        }
                    }
                    if let Some(message) = error() { p { role: "alert", "{message}" } }
                    if compact { {actions.clone()} }
                }
                if !compact && tab() == "Activity" { {history_content.clone()} }
                }
            }
            }
            if compact && audit().is_some() {
                crate::features::dialogs::SettingsDialog { title: "Activity", on_close: move |_| { audit_generation.set(Default::default()); audit.set(None); audit_id.set(None); audit_source.set(None); },
                    {history_content}
                }
            }
            if active {
                crate::primitives::motion::Presented { open: confirm().is_some(),
                if let Some((reference, delete, confirmed_source)) = confirm() {
                    ConfirmSettingsActionDialog { title: if delete { "Delete secret?" } else { "Revoke secret?" },
                        description: "The secret stops being provided as soon as this is accepted. Work already started is not cancelled. Activity stays recorded, without secret values.",
                        action: if delete { "Delete" } else { "Revoke" }, on_cancel: move |_| confirm.set(None),
                        on_confirm: move |_| change(reference.clone(), delete, confirmed_source.clone())
                    }
                }
                }
            }
        }
    }
}
/// A chip only when the secret can't be used; a configured one shows none.
fn state_chip(state: SecretState) -> Option<Element> {
    let (class, label) = match state {
        SecretState::Configured => return None,
        SecretState::Revoked => ("sk-chip bad", "Revoked"),
        SecretState::Expired => ("sk-chip bad", "Expired"),
        SecretState::Unavailable => ("sk-chip warn", "Missing"),
    };
    Some(rsx! { span { class, "{label}" } })
}
fn edit(mut editor: Signal<Option<Editor>>, update: impl FnOnce(&mut Editor)) {
    if let Some(editor) = editor.write().as_mut() {
        update(editor);
        editor.activity.edited();
    }
}
fn composition(mut editor: Signal<Option<Editor>>, active: bool) {
    if let Some(editor) = editor.write().as_mut() {
        editor.activity.composition(active);
    }
}
pub(crate) fn new_id() -> String {
    // Existing app edit identity is not a durable ID. Use browser/native-independent
    // wall clock + a mounted sequence; runtime global uniqueness rejects collisions.
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    #[cfg(target_arch = "wasm32")]
    let millis = js_sys::Date::now() as u128;
    #[cfg(not(target_arch = "wasm32"))]
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{millis:x}-{n:x}")
}

#[cfg(all(
    test,
    target_os = "linux",
    not(target_arch = "wasm32"),
    any(
        feature = "server",
        not(any(
            feature = "desktop-client",
            feature = "webview",
            feature = "device-store"
        ))
    )
))]
mod paired_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    #[derive(Default)]
    struct Probe {
        app: Option<Signal<AppState>>,
        scope: Option<ScopeId>,
    }
    impl PartialEq for Probe {
        fn eq(&self, other: &Self) -> bool {
            std::ptr::eq(self, other)
        }
    }
    fn root(probe: Rc<RefCell<Probe>>) -> Element {
        let app = use_signal(AppState::default);
        let owner = dioxus::core::current_scope_id();
        use_context_provider(|| session::Connection {
            endpoint: Err(kanto_client::connection::ClientError::Offline),
            owner,
            run_observer: Default::default(),
        });
        use_hook(|| {
            let mut p = probe.borrow_mut();
            p.app = Some(app);
            p.scope = Some(owner);
        });
        rsx! {}
    }
    #[test]
    fn runtime_and_principal_aba_never_adopt_retained_editor_or_erase_composer() {
        let probe = Rc::new(RefCell::new(Probe::default()));
        let mut dom = VirtualDom::new_with_props(root, probe.clone());
        dom.rebuild_in_place();
        let mut app = probe.borrow().app.unwrap();
        let scope = probe.borrow().scope.unwrap();
        dom.in_scope(scope, || {
            app.write().chat.input = "保持🦀\r\ncomposer\n".into();
            let original_binding = kanto_contracts::identity::SessionBinding {
                runtime_id: "0".repeat(32),
                principal_id: "a".into(),
                session_id: "a".repeat(64),
            };
            app.write().auth.binding = Some(original_binding.clone());
            let source = run_view::capture(app);
            let mut editor = Editor {
                id: "stable".into(),
                expected: None,
                definition: SecretDefinition {
                    name: "Name".into(),
                    project_id: None,
                    consumers: vec![],
                    expires_at: None,
                },
                expiry: Expiry::Never,
                baseline: None,
                replacement: ProtectedValue("🗝\r\nsecret\n".into()),
                activity: Activity::default(),
                source: crate::features::settings_services::RequestOwner::view(source),
            };
            let submitted = editor.activity.edit.clone();
            app.write().runtime.selection_epoch = Default::default(); // A -> B
            app.write().auth.binding = Some(kanto_contracts::identity::SessionBinding {
                runtime_id: "1".repeat(32),
                principal_id: "b".into(),
                session_id: "b".repeat(64),
            });
            app.write().auth.selection_epoch = Default::default();
            app.write().runtime.selection_epoch = Default::default(); // B -> A, same labels
            app.write().auth.binding = Some(original_binding);
            app.write().auth.selection_epoch = Default::default();
            assert!(!editor.source.current());
            editor.definition.name = "Temporary".into();
            editor.activity.edited();
            editor.definition.name = "Name".into();
            editor.activity.edited();
            assert!(!editor.activity.accepts(&submitted));
            assert_eq!(
                editor.request().replacement.unwrap().expose_for_write(),
                "🗝\r\nsecret\n"
            );
            assert_eq!(app.peek().chat.input, "保持🦀\r\ncomposer\n");
        });
    }
    #[test]
    fn protected_value_debug_never_discloses_unicode_or_newlines() {
        let value = ProtectedValue("🗝\r\nsecret\n".into());
        assert_eq!(format!("{value:?}"), "[REDACTED]");
        let input = SecretInput::new(value.0);
        assert_eq!(input.expose_for_write(), "🗝\r\nsecret\n");
    }
}
