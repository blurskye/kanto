//! Runs on: one engine, only its own fields, and the line the bot's prompt gets.
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::bots::setup::{new_engine, ENGINE_KINDS};
use crate::features::settings::kit::{SkCard, SkRow, SkSection, SkSeg, SkSwitch};
use crate::models::AppState;
use crate::primitives::controls::Input;
use dioxus::prelude::*;
use kanto_contracts::bots::{EngineConfig, VmImage};

fn edit(mut app: Signal<AppState>, change: impl FnOnce(&mut EngineConfig)) {
    if app.peek().bots.saving || app.peek().bots.reloading {
        return;
    }
    app.with_mut(|state| change(&mut state.bots.draft.engine));
}

/// `keys` are saved secret names a remote engine's ssh key can come from.
#[component]
pub(super) fn RunsOn(app: Signal<AppState>, keys: Vec<String>) -> Element {
    let engine = app.read().bots.draft.engine.clone();
    let kinds = ENGINE_KINDS
        .iter()
        .map(|kind| DropdownOption {
            value: (*kind).to_owned(),
            label: new_engine(kind).label().to_owned(),
        })
        .collect::<Vec<_>>();
    rsx! {
        SkSection { title: "Runs on",
            SkCard {
                SkRow { title: "Engine",
                    end: rsx! { div { class: "sk-control",
                        Dropdown { aria_label: "Runs on", value: engine.kind().to_owned(), options: kinds,
                            on_change: move |kind: String| edit(app, |engine| if engine.kind() != kind { *engine = new_engine(&kind); }) }
                    } }
                }
                {fields(app, &engine, keys)}
            }
            if let Some(line) = engine.prompt_line() {
                p { class: "sk-note bot-line", "{line}" }
            }
        }
    }
}

fn network_row(app: Signal<AppState>, network: bool) -> Element {
    rsx! {
        SkRow { title: "Network",
            end: rsx! { SkSwitch { label: "Network", value: network,
                on_change: move |on: bool| edit(app, |engine| match engine {
                    EngineConfig::Sandbox { network } | EngineConfig::Container { network, .. } => *network = on,
                    _ => {}
                }) } }
        }
    }
}

fn fields(app: Signal<AppState>, engine: &EngineConfig, keys: Vec<String>) -> Element {
    match engine.clone() {
        EngineConfig::Host => rsx! {},
        EngineConfig::Sandbox { network } => network_row(app, network),
        EngineConfig::Container { image, network } => rsx! {
            SkRow { title: "Image",
                end: rsx! { Input { class: "sk-input mono sk-control", aria_label: "Container image", placeholder: "debian:stable", value: image,
                    oninput: move |event: FormEvent| edit(app, |engine| if let EngineConfig::Container { image, .. } = engine { *image = event.value(); }) } }
            }
            {network_row(app, network)}
        },
        EngineConfig::VirtualMachine {
            image,
            cpus,
            memory_mb,
        } => {
            let selected = match &image {
                VmImage::Debian => 0,
                VmImage::Arch => 1,
                VmImage::Path(_) => 2,
            };
            let path = match &image {
                VmImage::Path(path) => Some(path.clone()),
                _ => None,
            };
            rsx! {
                SkRow { title: "Disk image",
                    end: rsx! { SkSeg { label: "Disk image", labels: vec!["Download Debian", "Download Arch", "Your own"], selected: Some(selected),
                        on_change: move |index: usize| edit(app, |engine| if let EngineConfig::VirtualMachine { image, .. } = engine {
                            *image = match index {
                                0 => VmImage::Debian,
                                1 => VmImage::Arch,
                                _ => VmImage::Path(match image { VmImage::Path(path) => path.clone(), _ => String::new() }),
                            };
                        }) } }
                }
                if let Some(path) = path {
                    SkRow { title: "Image file",
                        end: rsx! { Input { class: "sk-input mono sk-control", aria_label: "Disk image path", placeholder: "~/vms/dev.qcow2", value: path,
                            oninput: move |event: FormEvent| edit(app, |engine| if let EngineConfig::VirtualMachine { image: VmImage::Path(path), .. } = engine { *path = event.value(); }) } }
                    }
                }
                SkRow { title: "CPUs",
                    end: rsx! { div { class: "sk-control-narrow",
                        Input { class: "sk-input", r#type: "number", min: "1", max: "64", aria_label: "CPUs", value: "{cpus}",
                            oninput: move |event: FormEvent| edit(app, |engine| if let EngineConfig::VirtualMachine { cpus, .. } = engine { *cpus = event.value().trim().parse().unwrap_or(0); }) }
                    } }
                }
                SkRow { title: "Memory", meta: "In MB",
                    end: rsx! { div { class: "sk-control-narrow",
                        Input { class: "sk-input", r#type: "number", min: "512", step: "512", aria_label: "Memory in MB", value: "{memory_mb}",
                            oninput: move |event: FormEvent| edit(app, |engine| if let EngineConfig::VirtualMachine { memory_mb, .. } = engine { *memory_mb = event.value().trim().parse().unwrap_or(0); }) }
                    } }
                }
            }
        }
        EngineConfig::Remote {
            host,
            port,
            user,
            key_secret,
        } => {
            let mut options = keys
                .into_iter()
                .map(|name| DropdownOption {
                    value: name.clone(),
                    label: name,
                })
                .collect::<Vec<_>>();
            let has_keys = !options.is_empty();
            if !key_secret.is_empty() && !options.iter().any(|option| option.value == key_secret) {
                options.push(DropdownOption {
                    value: key_secret.clone(),
                    label: format!("{key_secret} · Unavailable"),
                });
            }
            rsx! {
                SkRow { title: "Host",
                    end: rsx! { Input { class: "sk-input mono sk-control", aria_label: "Remote host", placeholder: "build.example.com", value: host,
                        oninput: move |event: FormEvent| edit(app, |engine| if let EngineConfig::Remote { host, .. } = engine { *host = event.value(); }) } }
                }
                SkRow { title: "Port",
                    end: rsx! { div { class: "sk-control-narrow",
                        Input { class: "sk-input", r#type: "number", min: "1", max: "65535", aria_label: "Remote port", value: "{port}",
                            oninput: move |event: FormEvent| edit(app, |engine| if let EngineConfig::Remote { port, .. } = engine { *port = event.value().trim().parse().unwrap_or(0); }) }
                    } }
                }
                SkRow { title: "User",
                    end: rsx! { Input { class: "sk-input mono sk-control", aria_label: "Remote user", placeholder: "kanto", value: user,
                        oninput: move |event: FormEvent| edit(app, |engine| if let EngineConfig::Remote { user, .. } = engine { *user = event.value(); }) } }
                }
                SkRow { title: "SSH key", meta: if has_keys { "" } else { "Add the key under Secrets first" },
                    end: (!options.is_empty()).then(|| rsx! { div { class: "sk-control",
                        Dropdown { aria_label: "SSH key secret", value: key_secret, options,
                            on_change: move |name: String| edit(app, |engine| if let EngineConfig::Remote { key_secret, .. } = engine { *key_secret = name; }) }
                    } })
                }
            }
        }
    }
}
