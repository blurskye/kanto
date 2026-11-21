//! Settings › Network on the wide layout: the default proxy, the proxies, the
//! per-service proxies and the default user agent. Changes save as they are made;
//! a proxy is edited in a dialog and saves when the dialog closes with Save.
use super::{binding_uses, mutate, Draft, NetworkScopeOption};
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::settings::kit::{SkCard, SkIcon, SkPage, SkRow, SkSection};
use crate::primitives::controls::{Button, Input, Textarea};
use dioxus::prelude::*;
use kanto_client::network_settings::NetworkSettingsConnection;
use kanto_contracts::{network_settings::*, secrets::*};

/// The dialog's working copy: `None` index is a proxy not in the list yet.
#[derive(Clone, PartialEq)]
struct ProxyEdit {
    index: Option<usize>,
    proxy: ProxyEndpoint,
    bypass: String,
}

#[component]
pub(super) fn DesktopNetwork(
    draft: Signal<Option<Draft>>,
    user_agent: Signal<Option<UserAgentView>>,
    references: Vec<SecretView>,
    targets: Vec<NetworkScopeOption>,
    blocked: bool,
    changed_elsewhere: bool,
    error: Option<String>,
    on_save: EventHandler<()>,
    on_reload: EventHandler<()>,
) -> Element {
    let mut editing = use_signal(|| None::<ProxyEdit>);
    let mut adding = use_signal(|| false);
    let mut tried = use_signal(|| None::<crate::features::draft::Edit>);
    // Save once per edit, when no dialog is open; a failed save waits for the next edit.
    use_effect(move || {
        let ready = draft.read().as_ref().and_then(|d| {
            (d.dirty() && !d.activity.composing && d.source.current())
                .then(|| d.activity.edit.clone())
        });
        let open = editing.read().is_some();
        if let Some(edit) = ready.filter(|_| !open && !blocked && !changed_elsewhere) {
            if tried.peek().as_ref() != Some(&edit) {
                tried.set(Some(edit));
                on_save.call(());
            }
        }
    });
    let Some(d) = draft.read().clone() else {
        return rsx! {
            SkPage { label: "Network",
                if let Some(message) = error {
                    p { role: "alert", class: "sk-alert", "{message}" }
                    Button { r#type: "button", class: "sk-btn", style: "margin-top:8px", onclick: move |_| on_reload.call(()), "Retry" }
                } else {
                    crate::features::settings::kit::SettingsSkeleton {}
                }
            }
        };
    };
    let configuration = d.configuration.clone();
    let routes = route_options(&configuration.proxies);
    let available = targets
        .iter()
        .filter(|t| !configuration.overrides.iter().any(|r| r.scope == t.scope))
        .cloned()
        .collect::<Vec<_>>();
    let can_add_service = available.iter().any(|t| t.unavailable_reason.is_none());
    let editing_in_use = editing.read().as_ref().is_some_and(|e| {
        binding_uses(&configuration.default_egress, &e.proxy.id)
            || configuration
                .overrides
                .iter()
                .any(|r| binding_uses(&r.binding, &e.proxy.id))
    });
    rsx! {
        SkPage { label: "Network",
            section {
                SkCard {
                    SkRow { title: "Proxy",
                        end: rsx! { div { class: "sk-control",
                            Dropdown { value: binding_value(&configuration.default_egress), options: routes.clone(), aria_label: "Proxy",
                                on_change: move |value: String| if let Some(binding) = binding_from(&value) { if !blocked { mutate(draft, |d| d.configuration.default_egress = binding) } } }
                        } } }
                }
            }
            SkSection { title: "Proxies",
                actions: rsx! {
                    Button { r#type: "button", class: "sk-btn", disabled: blocked || configuration.proxies.len() >= 32,
                        onclick: move |_| editing.set(Some(ProxyEdit { index: None, bypass: String::new(), proxy: ProxyEndpoint {
                            id: format!("proxy-{}", crate::features::secrets::new_id()), label: String::new(), url: String::new(),
                            username: None, password: None, bypass_hosts: vec![] } })),
                        SkIcon { name: "plus" } "Add proxy" }
                },
                div { class: "sk-card",
                    for (index, proxy) in configuration.proxies.iter().cloned().enumerate() {
                        SkRow { key: "{proxy.id}", title: if proxy.label.is_empty() { "Unnamed proxy".to_owned() } else { proxy.label.clone() }, meta: proxy.url.clone(),
                            onclick: move |_| if !blocked { editing.set(Some(ProxyEdit { index: Some(index), bypass: proxy.bypass_hosts.join("\n"), proxy: proxy.clone() })) } }
                    }
                    if configuration.proxies.is_empty() { div { class: "sk-empty", "No proxies" } }
                }
            }
            SkSection { title: "Per-service proxies",
                actions: rsx! {
                    Button { r#type: "button", class: "sk-btn", disabled: blocked || !can_add_service, onclick: move |_| adding.set(true),
                        SkIcon { name: "plus" } "Add service" }
                },
                div { class: "sk-card",
                    for row in configuration.overrides.iter().cloned() {
                        SkRow { key: "{row.scope:?}",
                            title: targets.iter().find(|t| t.scope == row.scope).map(|t| t.label.clone()).unwrap_or_else(|| "Saved target is not available".into()),
                            end: rsx! {
                                div { class: "sk-control",
                                    Dropdown { value: binding_value(&row.binding), options: routes.clone(), aria_label: "Route",
                                        on_change: { let scope = row.scope.clone(); move |value: String| if let Some(binding) = binding_from(&value) { if !blocked {
                                            mutate(draft, |d| if let Some(row) = d.configuration.overrides.iter_mut().find(|r| r.scope == scope) { row.binding = binding; })
                                        } } } }
                                }
                                Button { r#type: "button", class: "sk-modal-close", aria_label: "Remove route", disabled: blocked,
                                    onclick: { let scope = row.scope.clone(); move |_| mutate(draft, |d| d.configuration.overrides.retain(|r| r.scope != scope)) },
                                    SkIcon { name: "trash", size: 15 } }
                            } }
                    }
                    if configuration.overrides.is_empty() { div { class: "sk-empty", "No services" } }
                }
            }
            UserAgent { view: user_agent, draft, blocked }
            if changed_elsewhere {
                p { role: "alert", class: "sk-alert", "The saved settings changed. Discard to load them." }
                Button { r#type: "button", class: "sk-btn", style: "margin-top:8px", onclick: move |_| on_reload.call(()), "Discard" }
            } else if let Some(message) = error {
                p { role: "alert", class: "sk-alert", "{message}" }
            }
        }
        if let Some(edit) = editing() {
            ProxyDialog { edit, references, blocked,
                in_use: editing_in_use,
                on_close: move |_| editing.set(None),
                on_keep: move |kept: ProxyEdit| {
                    mutate(draft, |d| match kept.index {
                        Some(index) => if let Some(slot) = d.configuration.proxies.get_mut(index) { *slot = kept.proxy.clone(); },
                        None => d.configuration.proxies.push(kept.proxy.clone()),
                    });
                    editing.set(None);
                },
                on_remove: move |id: String| {
                    mutate(draft, |d| d.configuration.proxies.retain(|p| p.id != id));
                    editing.set(None);
                } }
        }
        if adding() {
            crate::features::dialogs::SettingsDialog { title: "Add service", desktop: true, on_close: move |_| adding.set(false),
                div { class: "sk-card",
                    for target in available.iter().cloned() {
                        SkRow { key: "{target.scope:?}", title: target.label.clone(), meta: target.unavailable_reason.clone().unwrap_or_default(),
                            onclick: target.unavailable_reason.is_none().then(|| EventHandler::new(move |_| {
                                mutate(draft, |d| d.configuration.overrides.push(NetworkOverride { scope: target.scope.clone(), binding: EgressBinding::Inherit }));
                                adding.set(false);
                            })) }
                    }
                }
            }
        }
    }
}

fn route_options(proxies: &[ProxyEndpoint]) -> Vec<DropdownOption> {
    [("inherit", "System default"), ("direct", "Direct")]
        .into_iter()
        .map(|(value, label)| DropdownOption {
            value: value.into(),
            label: label.into(),
        })
        .chain(proxies.iter().map(|proxy| DropdownOption {
            value: format!("proxy:{}", proxy.id),
            label: if proxy.label.is_empty() {
                "Unnamed proxy".into()
            } else {
                proxy.label.clone()
            },
        }))
        .collect()
}

fn binding_value(binding: &EgressBinding) -> String {
    match binding {
        EgressBinding::Inherit => "inherit".into(),
        EgressBinding::Direct => "direct".into(),
        EgressBinding::Proxy(id) => format!("proxy:{id}"),
    }
}

fn binding_from(value: &str) -> Option<EgressBinding> {
    match value {
        "inherit" => Some(EgressBinding::Inherit),
        "direct" => Some(EgressBinding::Direct),
        other => other
            .strip_prefix("proxy:")
            .map(|id| EgressBinding::Proxy(id.into())),
    }
}

/// What stops a proxy from being kept, in the words the dialog shows.
fn proxy_problem(proxy: &ProxyEndpoint) -> Option<&'static str> {
    let url = proxy.url.trim();
    if proxy.label.trim().is_empty() || !(url.starts_with("http://") || url.starts_with("https://"))
    {
        Some("Add a name and an http(s) address.")
    } else if proxy.username.is_some() != proxy.password.is_some() {
        Some("A username needs a password.")
    } else {
        None
    }
}

#[component]
fn ProxyDialog(
    edit: ProxyEdit,
    references: Vec<SecretView>,
    blocked: bool,
    in_use: bool,
    on_close: EventHandler<()>,
    on_keep: EventHandler<ProxyEdit>,
    on_remove: EventHandler<String>,
) -> Element {
    let mut working = use_signal(|| edit.clone());
    let mut problem = use_signal(|| None::<&'static str>);
    let current = working();
    let proxy = current.proxy.clone();
    let eligible = references
        .into_iter()
        .filter(|s| {
            s.state == SecretState::Configured
                && s.definition.project_id.is_none()
                && s.definition.consumers.contains(&SecretConsumer {
                    kind: SecretConsumerKind::ProxyPassword,
                    id: proxy.id.clone(),
                    slot: "password".into(),
                })
        })
        .collect::<Vec<_>>();
    let password_value = proxy
        .password
        .as_ref()
        .map(|r| format!("{}:{}", r.id, r.revision))
        .unwrap_or_default();
    let mut passwords = vec![DropdownOption {
        value: String::new(),
        label: "None".into(),
    }];
    if proxy
        .password
        .as_ref()
        .is_some_and(|r| !eligible.iter().any(|s| s.reference == *r))
    {
        passwords.push(DropdownOption {
            value: password_value.clone(),
            label: "Saved secret not listed (check Secrets)".into(),
        });
    }
    passwords.extend(eligible.iter().map(|secret| DropdownOption {
        value: format!("{}:{}", secret.reference.id, secret.reference.revision),
        label: secret.definition.name.clone(),
    }));
    let fresh = edit.index.is_none();
    let title = if fresh {
        "Add proxy".to_owned()
    } else if proxy.label.is_empty() {
        "Proxy".to_owned()
    } else {
        proxy.label.clone()
    };
    let keep = move |_| {
        let mut kept = working();
        kept.proxy.bypass_hosts = kept
            .bypass
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
        kept.proxy.label = kept.proxy.label.trim().to_owned();
        kept.proxy.url = kept.proxy.url.trim().to_owned();
        match proxy_problem(&kept.proxy) {
            Some(text) => problem.set(Some(text)),
            None => on_keep.call(kept),
        }
    };
    rsx! {
        crate::features::dialogs::SettingsDialog { title, desktop: true, blocked, on_close,
            footer: rsx! {
                if !fresh {
                    Button { r#type: "button", class: "sk-btn danger", disabled: blocked || in_use, title: if in_use { "In use" } else { "" },
                        onclick: { let id = proxy.id.clone(); move |_| on_remove.call(id.clone()) }, "Remove" }
                }
                span { class: "grow" }
                Button { r#type: "button", class: "sk-btn", disabled: blocked, onclick: move |_| on_close.call(()), "Cancel" }
                Button { r#type: "button", class: "sk-btn primary", disabled: blocked, onclick: keep, if fresh { "Add" } else { "Save" } }
            },
            div { class: "sk-form",
                label { class: "sk-field", span { "Name" }
                    Input { class: "sk-input", value: proxy.label.clone(), disabled: blocked, oninput: move |event: FormEvent| working.write().proxy.label = event.value() }
                }
                label { class: "sk-field", span { "Address" }
                    Input { class: "sk-input mono", placeholder: "https://…", value: proxy.url.clone(), disabled: blocked, spellcheck: "false",
                        oninput: move |event: FormEvent| working.write().proxy.url = event.value() }
                }
                div { class: "sk-grid",
                    label { class: "sk-field", span { "Username" }
                        Input { class: "sk-input", value: proxy.username.clone().unwrap_or_default(), disabled: blocked, autocomplete: "off",
                            oninput: move |event: FormEvent| { let value = event.value(); working.write().proxy.username = (!value.is_empty()).then_some(value); } }
                    }
                    div { class: "sk-field", span { "Password" }
                        Dropdown { value: password_value, options: passwords, aria_label: "Proxy password",
                            on_change: move |value: String| working.write().proxy.password = value.rsplit_once(':')
                                .and_then(|(id, revision)| revision.parse().ok().map(|revision| SecretRef { id: id.into(), revision })) }
                    }
                }
                label { class: "sk-field", span { "Skip for" }
                    Textarea { class: "sk-input mono", rows: "3", placeholder: "One host per line", value: current.bypass.clone(), disabled: blocked, spellcheck: "false",
                        oninput: move |event: FormEvent| working.write().bypass = event.value() }
                }
                if let Some(text) = problem() { p { role: "alert", class: "sk-alert", "{text}" } }
            }
        }
    }
}

/// The user agent sent when nothing more specific is set. Saves on Enter or when
/// the field loses focus; empty means Kanto's own.
#[component]
fn UserAgent(
    view: Signal<Option<UserAgentView>>,
    draft: Signal<Option<Draft>>,
    blocked: bool,
) -> Element {
    let saved = view.read().clone();
    let mut text = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let loaded_default = saved.as_ref().map(|v| v.settings.default.clone());
    use_effect(use_reactive!(|loaded_default| {
        if let Some(value) = loaded_default {
            text.set(value.unwrap_or_default());
        }
    }));
    let mut save = move || {
        let Some(saved) = view.peek().clone() else {
            return;
        };
        let Some(owner) = draft.peek().as_ref().map(|d| d.source.clone()) else {
            return;
        };
        let value = text.peek().trim().to_owned();
        let next = (!value.is_empty()).then_some(value);
        if *busy.peek() || saved.settings.default == next || !owner.current() {
            return;
        }
        busy.set(true);
        let request = SaveUserAgentSettings {
            expected_revision: saved.revision,
            settings: UserAgentSettings {
                default: next,
                ..saved.settings.clone()
            },
        };
        spawn(async move {
            let result = async {
                owner.revalidate().await?;
                owner.endpoint()?.save_user_agent_settings(request).await
            }
            .await;
            busy.set(false);
            if owner.revalidate().await.is_err() || !owner.current() {
                return;
            }
            match result {
                Ok(next) => {
                    error.set(None);
                    view.set(Some(next));
                }
                Err(e) => error.set(Some(format!("Couldn't save the user agent: {e}"))),
            }
        });
    };
    let mut save_key = save.clone();
    rsx! {
        SkSection { title: "User agent",
            SkCard {
                SkRow { title: "Default user agent",
                    end: rsx! {
                        Input { class: "sk-input mono sk-control", aria_label: "Default user agent", placeholder: "Kanto's own", value: text(),
                            disabled: blocked || busy() || saved.is_none(), spellcheck: "false", autocomplete: "off",
                            oninput: move |event: FormEvent| text.set(event.value()),
                            onkeydown: move |event: KeyboardEvent| if event.key() == Key::Enter && !event.is_composing() { save_key(); },
                            onblur: move |_| save() }
                    } }
            }
            if let Some(message) = error() { p { role: "alert", class: "sk-alert", "{message}" } }
        }
    }
}
