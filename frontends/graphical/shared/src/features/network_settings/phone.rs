//! Phone network rows edit the existing versioned configuration draft.
use super::*;
use crate::features::settings_controls::SettingsChevronIcon;
use crate::primitives::controls::{Input, Select, Textarea};

#[derive(Clone, PartialEq)]
enum Sheet {
    Proxy(String, Vec<ProxyEndpoint>),
    Route,
}

#[component]
pub(super) fn PhoneNetworkSettings(
    draft: Signal<Option<Draft>>,
    configuration: NetworkConfiguration,
    references: Vec<SecretView>,
    targets: Vec<NetworkScopeOption>,
    disabled: bool,
) -> Element {
    let mut sheet = use_signal(|| None::<Sheet>);
    let available: Vec<_> = targets
        .iter()
        .filter(|target| {
            !configuration
                .overrides
                .iter()
                .any(|row| row.scope == target.scope)
        })
        .cloned()
        .collect();
    let cancel = EventHandler::new(move |()| {
        if let Some(Sheet::Proxy(_, before)) = sheet() {
            mutate(draft, |d| d.configuration.proxies = before);
        }
        sheet.set(None);
    });
    let editing = match sheet() {
        Some(Sheet::Proxy(id, _)) => configuration
            .proxies
            .iter()
            .find(|proxy| proxy.id == id)
            .cloned(),
        _ => None,
    };
    rsx! {
        Div { class: "phone-network-settings",
            PhoneNetworkRows { configuration: configuration.clone(), targets: targets.clone(), disabled,
                can_add_route: available.iter().any(|target| target.unavailable_reason.is_none()),
                on_default: move |value| mutate(draft, |d| d.configuration.default_egress = value),
                on_proxy: { let before = configuration.proxies.clone(); move |id| sheet.set(Some(Sheet::Proxy(id, before.clone()))) },
                on_add_proxy: { let before = configuration.proxies.clone(); move |_| {
                    let id = format!("proxy-{}", crate::features::secrets::new_id());
                    mutate(draft, |d| d.configuration.proxies.push(ProxyEndpoint { id: id.clone(), label: String::new(), url: String::new(), username: None, password: None, bypass_hosts: vec![] }));
                    sheet.set(Some(Sheet::Proxy(id, before.clone())));
                } },
                on_add_route: move |_| sheet.set(Some(Sheet::Route)),
                on_route: move |(scope, binding)| mutate(draft, |d| if let Some(row) = d.configuration.overrides.iter_mut().find(|row| row.scope == scope) { row.binding = binding; }),
                on_remove_route: move |scope| mutate(draft, |d| d.configuration.overrides.retain(|row| row.scope != scope))
            }
            if sheet().is_some() {
                Div { class: "phone-editor-backdrop", onclick: move |_| cancel.call(()),
                    onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape {
                        event.prevent_default(); event.stop_propagation(); cancel.call(());
                    },
                    Section { class: "kanto-dialog phone-editor-sheet phone-network-sheet", role: "dialog", aria_modal: "true", aria_labelledby: "phone-network-sheet-title",
                        onclick: move |event: MouseEvent| event.stop_propagation(),
                        Div { class: "phone-editor-sheet-head",
                            h2 { id: "phone-network-sheet-title", if let Some(proxy) = &editing { if proxy.label.is_empty() { "New proxy" } else { "{proxy.label}" } } else { "Add route" } }
                            Button { class: "settings-release-action", autofocus: true, onclick: move |_| cancel.call(()), "Cancel" }
                        }
                        if let Some(proxy) = editing {
                            Div { class: "phone-editor-sheet-fields",
                                PhoneProxyFields { proxy: proxy.clone(), references, disabled, compact: true,
                                    in_use: binding_uses(&configuration.default_egress, &proxy.id) || configuration.overrides.iter().any(|row| binding_uses(&row.binding, &proxy.id)),
                                    on_change: move |value: ProxyEndpoint| mutate(draft, |d| if let Some(proxy) = d.configuration.proxies.iter_mut().find(|proxy| proxy.id == value.id) { *proxy = value; }),
                                    on_remove: move |id| { mutate(draft, |d| d.configuration.proxies.retain(|proxy| proxy.id != id)); sheet.set(None); }
                                }
                            }
                            Div { class: "phone-editor-sheet-foot",
                                Button { class: "settings-release-action phone-settings-primary", disabled, onclick: move |_| sheet.set(None), "Done" }
                            }
                        } else {
                            Div { class: "phone-settings-card",
                                for target in available {
                                    Button { class: "phone-editor-row", disabled: disabled || target.unavailable_reason.is_some(),
                                        onclick: { let scope = target.scope.clone(); move |_| {
                                            mutate(draft, |d| d.configuration.overrides.push(NetworkOverride { scope: scope.clone(), binding: EgressBinding::Inherit }));
                                            sheet.set(None);
                                        } },
                                        span { strong { "{target.label}" } if let Some(reason) = target.unavailable_reason { small { "{reason}" } } }
                                        SettingsChevronIcon {}
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn PhoneNetworkRows(
    configuration: NetworkConfiguration,
    targets: Vec<NetworkScopeOption>,
    disabled: bool,
    can_add_route: bool,
    on_default: EventHandler<EgressBinding>,
    on_proxy: EventHandler<String>,
    on_add_proxy: EventHandler<()>,
    on_add_route: EventHandler<()>,
    on_route: EventHandler<(NetworkScope, EgressBinding)>,
    on_remove_route: EventHandler<NetworkScope>,
) -> Element {
    rsx! {
        Section { class: "phone-settings-section",
            Div { class: "phone-settings-card phone-network-default",
                PhoneEgressSelect { label: "Default route".to_owned(), binding: configuration.default_egress, proxies: configuration.proxies.clone(), disabled, compact: true, on_change: on_default }
            }
        }
        Section { class: "phone-settings-section", aria_label: "Proxies",
            Div { class: "phone-editor-section-head",
                h2 { "Proxies" }
                Button { class: "settings-release-action", disabled: disabled || configuration.proxies.len() >= 32, onclick: move |_| on_add_proxy.call(()), "+ Add proxy" }
            }
            Div { class: "phone-settings-card",
                if configuration.proxies.is_empty() { p { class: "phone-editor-empty", "No proxies" } }
                for proxy in configuration.proxies.iter() {
                    Button { key: "{proxy.id}", class: "phone-editor-row", disabled, onclick: { let id = proxy.id.clone(); move |_| on_proxy.call(id.clone()) },
                        span { strong { if proxy.label.is_empty() { "Unnamed proxy" } else { "{proxy.label}" } } small { "{proxy.url}" } }
                        SettingsChevronIcon {}
                    }
                }
            }
        }
        Section { class: "phone-settings-section", aria_label: "Per-service routes",
            Div { class: "phone-editor-section-head",
                h2 { "Per-service routes" }
                Button { class: "settings-release-action", disabled: disabled || !can_add_route, onclick: move |_| on_add_route.call(()), "+ Add route" }
            }
            Div { class: "phone-settings-card",
                if configuration.overrides.is_empty() { p { class: "phone-editor-empty", "Everything uses the default route" } }
                for row in configuration.overrides.iter() {
                    Div { class: "phone-network-route",
                        PhoneEgressSelect { label: targets.iter().find(|target| target.scope == row.scope).map(|target| target.label.clone()).unwrap_or_else(|| "Saved target is not available".into()),
                            binding: row.binding.clone(), proxies: configuration.proxies.clone(), disabled, compact: true,
                            on_change: { let scope = row.scope.clone(); move |binding| on_route.call((scope.clone(), binding)) } }
                        Button { class: "settings-release-action", aria_label: "Remove route", disabled,
                            onclick: { let scope = row.scope.clone(); move |_| on_remove_route.call(scope.clone()) }, "Remove" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scene(configuration: NetworkConfiguration) -> Element {
        rsx! { PhoneNetworkRows { configuration, targets: vec![], disabled: false, can_add_route: false,
        on_default: |_| {}, on_proxy: |_| {}, on_add_proxy: |_| {}, on_add_route: |_| {}, on_route: |_| {}, on_remove_route: |_| {} } }
    }
    #[test]
    fn phone_settings_network_empty_state_uses_reference_labels_and_grouped_rows() {
        let mut dom = VirtualDom::new_with_props(scene, NetworkConfiguration::default());
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        for text in [
            "Default route",
            "System default",
            "Proxies",
            "Add proxy",
            "No proxies",
            "Per-service routes",
            "Add route",
            "Everything uses the default route",
        ] {
            assert!(html.contains(text), "{text}: {html}");
        }
        assert_eq!(html.matches("class=\"phone-settings-card").count(), 3);
        assert!(!html.contains("<textarea") && !html.contains("<input"));
        assert!(html.contains("disabled"));
    }
    #[test]
    fn phone_settings_network_lists_real_proxies_instead_of_an_inline_editor() {
        let configuration = NetworkConfiguration {
            proxies: vec![ProxyEndpoint {
                id: "proxy-a".into(),
                label: "Office".into(),
                url: "https://proxy.example:8080".into(),
                username: None,
                password: None,
                bypass_hosts: vec![],
            }],
            ..Default::default()
        };
        let mut dom = VirtualDom::new_with_props(scene, configuration);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Office") && html.contains("https://proxy.example:8080"));
        assert!(!html.contains("No proxies") && !html.contains("Password reference"));
    }
}

#[component]
fn PhoneEgressSelect(
    label: String,
    binding: EgressBinding,
    proxies: Vec<ProxyEndpoint>,
    disabled: bool,
    on_change: EventHandler<EgressBinding>,
    #[props(default)] compact: bool,
) -> Element {
    let value = match binding {
        EgressBinding::Inherit => "inherit".into(),
        EgressBinding::Direct => "direct".into(),
        EgressBinding::Proxy(id) => format!("proxy:{id}"),
    };
    rsx! { label { class: "grid gap-1 text-sm",
        if compact && label == "Default route" {
            span { class: "phone-network-default-label",
                span { class: "phone-settings-icon",
                    svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, view_box: "0 0 24 24", "aria-hidden": "true",
                        path { d: "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM2 12h20M12 2a18 18 0 0 1 0 20 18 18 0 0 1 0-20Z" }
                    }
                }
                "{label}"
            }
        } else { "{label}" }
        Select { class: "kanto-input", value, disabled, onchange: move |event: FormEvent| {
            let value = event.value(); let binding = if value == "inherit" { EgressBinding::Inherit } else if value == "direct" { EgressBinding::Direct } else if let Some(id) = value.strip_prefix("proxy:") { EgressBinding::Proxy(id.into()) } else { return; };
            on_change.call(binding);
        },
            option { value: "inherit", if compact { "System default" } else { "Background service's proxy settings" } }
            option { value: "direct", if compact { "Direct" } else { "No proxy (connect directly)" } }
            for proxy in proxies { option { value: "proxy:{proxy.id}", if compact { "{proxy.label}" } else { "{proxy.label} (proxy)" } } }
        }
    } }
}
#[component]
fn PhoneProxyFields(
    proxy: ProxyEndpoint,
    references: Vec<SecretView>,
    disabled: bool,
    in_use: bool,
    on_change: EventHandler<ProxyEndpoint>,
    on_remove: EventHandler<String>,
    #[props(default)] compact: bool,
) -> Element {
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
    let label_proxy = proxy.clone();
    let url_proxy = proxy.clone();
    let user_proxy = proxy.clone();
    let password_proxy = proxy.clone();
    let bypass_proxy = proxy.clone();
    let password_value = proxy
        .password
        .as_ref()
        .map(|r| format!("{}:{}", r.id, r.revision))
        .unwrap_or_default();
    let unlisted_reference = proxy
        .password
        .as_ref()
        .is_some_and(|r| !eligible.iter().any(|s| s.reference == *r));
    let mut bypass_input = use_signal(|| proxy.bypass_hosts.join("\n"));
    rsx! { Section { class: "grid gap-2 border-b border-kanto-border pb-4",
        if !compact { p { class: "text-xs text-kanto-muted", "Save the proxy, then allow its password secret in Secrets." } }
        label { if compact { "Name" } else { "Label" } Input { class: "kanto-input", value: proxy.label.clone(), disabled, oninput: move |event: FormEvent| { let mut p = label_proxy.clone(); p.label = event.value(); on_change.call(p); } } }
        label { if compact { "Address" } else { "HTTP(S) endpoint (no credentials)" } Input { class: "kanto-input", value: proxy.url.clone(), disabled, oninput: move |event: FormEvent| { let mut p = url_proxy.clone(); p.url = event.value(); on_change.call(p); } } }
        label { if compact { "Username" } else { "Proxy username (optional)" } Input { class: "kanto-input", value: proxy.username.clone().unwrap_or_default(), disabled, oninput: move |event: FormEvent| { let mut p = user_proxy.clone(); let value = event.value(); p.username = (!value.is_empty()).then_some(value); on_change.call(p); } } }
        label { if compact { "Password from Secrets" } else { "Password reference (never the value)" } Select { class: "kanto-input", value: password_value.clone(), disabled,
            onchange: move |event: FormEvent| { let mut p = password_proxy.clone(); let value = event.value();
                p.password = value.rsplit_once(':').and_then(|(id,revision)| revision.parse().ok().map(|revision| SecretRef { id: id.into(), revision })); on_change.call(p); },
            option { value: "", if compact { "None" } else { "No proxy authentication" } }
            if unlisted_reference { option { value: password_value, disabled: true, "Saved secret not listed (check Secrets)" } }
            for secret in eligible { option { value: "{secret.reference.id}:{secret.reference.revision}", "{secret.definition.name}" } }
        } }
        p { class: "text-xs text-kanto-muted", "Sign-in needs a username and an allowed password secret." }
        label { if compact { "Skip the proxy for (one host per line)" } else { "Hosts that bypass the proxy (one per line)" } Textarea { class: "kanto-input min-h-20", value: bypass_input(), disabled,
            oninput: move |event: FormEvent| { let value = event.value(); bypass_input.set(value.clone()); let mut p = bypass_proxy.clone(); p.bypass_hosts = value.lines().filter(|s| !s.is_empty()).map(str::to_owned).collect(); on_change.call(p); } } }
        Button { class: "kanto-button", disabled: disabled || in_use, onclick: move |_| on_remove.call(proxy.id.clone()), if compact { "Remove" } else { "Remove endpoint" } }
        if in_use { p { class: "text-xs text-kanto-muted", "Choose another default or override before removing this proxy." } }
    } }
}
