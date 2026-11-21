//! The current machine's name and paired devices. Pairing offers are created only on request.

use super::layout::{card, compact_section, empty, input_box, note, outline_button, run};
use super::modal::render as modal;
use crate::composer::input::TextInput;
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, ClickEvent, Context, Entity, Render, Window};
use kanto_client::configuration::ConfigurationConnection;
use kanto_client::machines::MachinesConnection;
use kanto_contracts::configuration::{valid_machine_name, Configuration};
use kanto_contracts::machines::{PairedDevice, PairingOffer};

pub struct MachinesPage {
    session: Session,
    devices_only: bool,
    address_open: bool,
    address: Option<String>,
    configuration: Option<Configuration>,
    devices: Vec<PairedDevice>,
    name: Entity<TextInput>,
    editing_name: bool,
    offer: Option<PairingOffer>,
    confirming: Option<String>,
    busy: bool,
    error: Option<String>,
    focus: gpui::FocusHandle,
    focus_pending: bool,
}

impl MachinesPage {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            session,
            devices_only: false,
            address_open: false,
            address: None,
            configuration: None,
            devices: Vec::new(),
            name: cx.new(|cx| TextInput::new(cx, "Machine name", false, false)),
            editing_name: false,
            offer: None,
            confirming: None,
            busy: false,
            error: None,
            focus: cx.focus_handle(),
            focus_pending: false,
        };
        page.on_open(cx);
        page
    }

    pub fn new_devices(session: Session, cx: &mut Context<Self>) -> Self {
        let mut page = Self::new(session, cx);
        page.devices_only = true;
        page
    }

    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .machine_connection_info()
                    .await
                    .map_err(|e| e.to_string())
            },
            |page, result, cx| {
                match result {
                    Ok(info) => page.address = Some(info.address),
                    Err(error) => page.error = Some(format!("Couldn't load the address: {error}")),
                }
                cx.notify();
            },
        );
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                let configuration = connection
                    .load_configuration()
                    .await
                    .map_err(|e| e.to_string())?;
                let devices = connection
                    .paired_devices()
                    .await
                    .map_err(|e| e.to_string())?;
                Ok::<_, String>((configuration, devices))
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok((configuration, devices)) => {
                        if !page.editing_name {
                            page.name.update(cx, |input, cx| {
                                input.set_text(
                                    configuration.machine_name.as_deref().unwrap_or(""),
                                    cx,
                                )
                            });
                            page.configuration = Some(configuration);
                        }
                        page.devices = devices;
                        page.error = None;
                    }
                    Err(error) => {
                        page.error = Some(format!("Couldn't load connected machines: {error}"))
                    }
                }
                cx.notify();
            },
        );
    }

    fn save_name(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(mut configuration) = self.configuration.clone() else {
            return;
        };
        let name = self.name.read(cx).text().trim().to_owned();
        if !valid_machine_name(&name) {
            self.error = Some("Enter a machine name of up to 64 characters.".into());
            cx.notify();
            return;
        }
        configuration.machine_name = Some(name);
        self.busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .save_configuration(configuration)
                    .await
                    .map_err(|e| e.to_string())
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(configuration) => {
                        page.configuration = Some(configuration);
                        page.editing_name = false;
                        page.error = None;
                    }
                    Err(error) => {
                        page.error = Some(format!(
                            "Couldn't save the machine name: {error}. Your edit was kept."
                        ))
                    }
                }
                cx.notify();
            },
        );
    }

    fn pair(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .create_pairing_offer()
                    .await
                    .map_err(|e| e.to_string())
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(offer) => {
                        page.offer = Some(offer);
                        page.focus_pending = true;
                        page.error = None;
                    }
                    Err(error) => page.error = Some(format!("Couldn't add a device: {error}")),
                }
                cx.notify();
            },
        );
    }

    fn revoke(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(device) = self.devices.get(index).filter(|d| d.enabled) else {
            return;
        };
        let id = device.id.clone();
        if self.confirming.as_ref() != Some(&id) {
            self.confirming = Some(id);
            cx.notify();
            return;
        }
        self.busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                match connection.revoke_device(id).await {
                    Ok(true) => Ok(()),
                    Ok(false) => {
                        Err("Access wasn't revoked. Refresh to check the device.".to_owned())
                    }
                    Err(error) => Err(error.to_string()),
                }
            },
            |page, result, cx| {
                page.busy = false;
                page.confirming = None;
                if let Err(error) = result {
                    page.error = Some(error);
                    cx.notify();
                } else {
                    page.on_open(cx);
                }
            },
        );
    }
}

impl Render for MachinesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        let mut page = div()
            .id("machines-settings")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(px(28.))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && !this.busy {
                    this.editing_name = false;
                    this.offer = None;
                    cx.notify();
                    cx.stop_propagation();
                }
            }));
        if let Some(error) = &self.error {
            page = page.child(note(error.clone(), theme));
        }
        let Some(configuration) = &self.configuration else {
            return page
                .child(note(
                    if self.busy {
                        "Loading…"
                    } else {
                        "Couldn't load the machine."
                    },
                    theme,
                ))
                .child(
                    outline_button("machines-retry", "Refresh", theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.on_open(cx))),
                );
        };
        let name = configuration
            .machine_name
            .as_deref()
            .unwrap_or("This computer");
        if !self.devices_only {
            page = page
                .child(compact_section(
                    "Connected machines",
                    div(),
                    card(theme).child(
                        div()
                            .id("machine-name")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.editing_name = true;
                                this.focus_pending = true;
                                cx.notify();
                            }))
                            .child(
                                super::layout::row(theme, true)
                                    .child(super::layout::row_icon(crate::icons::MONITOR, theme))
                                    .child(super::layout::row_text("Machine name", name, theme))
                                    .child(note("›", theme)),
                            ),
                    ),
                    theme,
                ))
                .child(
                    div().mt(px(20.)).bg(theme.selected).rounded(px(6.)).child(
                        super::layout::row(theme, true)
                            .min_h(px(46.))
                            .child(crate::icons::icon(
                                crate::icons::MONITOR,
                                px(14.),
                                theme.muted,
                            ))
                            .child(super::layout::row_text(
                                name,
                                "Kanto is running on this computer",
                                theme,
                            ))
                            .child(crate::icons::icon(crate::icons::CHECK, px(12.), theme.text)),
                    ),
                );
            page = page.child(
                div()
                    .id("machine-address")
                    .text_size(px(12.))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.address_open = !this.address_open;
                        cx.notify();
                    }))
                    .child(if self.address_open {
                        "▾ Address"
                    } else {
                        "▸ Address"
                    })
                    .when(self.address_open, |row| {
                        row.child(note(
                            self.address
                                .clone()
                                .unwrap_or_else(|| "Address unavailable".into()),
                            theme,
                        ))
                    }),
            );
        }
        let mut devices = card(theme);
        if self.devices.is_empty() {
            devices = devices.child(empty("No paired devices.", theme));
        }
        for (index, device) in self.devices.iter().enumerate() {
            let action = if device.enabled {
                outline_button(
                    ("machine-revoke", index),
                    if self.confirming.as_ref() == Some(&device.id) {
                        "Confirm revoke"
                    } else {
                        "Revoke"
                    },
                    theme,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.revoke(index, cx)))
                .into_any_element()
            } else {
                note("Revoked", theme).into_any_element()
            };
            devices = devices.child(
                super::layout::row(theme, index + 1 == self.devices.len())
                    .child(super::layout::row_icon(crate::icons::MONITOR, theme))
                    .child(super::layout::row_text(
                        &device.name,
                        if device.enabled { "" } else { "Revoked" },
                        theme,
                    ))
                    .child(action),
            );
        }
        let actions = div()
            .flex()
            .gap(px(8.))
            .child(
                outline_button("machines-refresh", "Refresh", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.on_open(cx))),
            )
            .child(
                outline_button("machines-pair", "Add device", theme)
                    .bg(theme.primary)
                    .text_color(theme.on_primary)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pair(cx))),
            );
        page = page.child(compact_section("Paired devices", actions, devices, theme));
        if self.editing_name {
            let footer = div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    outline_button("machine-name-cancel", "Cancel", theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            if !this.busy {
                                this.editing_name = false;
                                cx.notify();
                            }
                        },
                    )),
                )
                .child(
                    outline_button("machine-name-save", "Save", theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save_name(cx))),
                );
            page = page.child(modal(
                "Machine name",
                input_box(self.name.clone(), theme),
                footer,
                theme,
                window,
                cx,
                |this, cx| {
                    if !this.busy {
                        this.editing_name = false;
                        cx.notify();
                    }
                },
            ));
        }
        if let Some(offer) = &self.offer {
            let body = div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(note(
                    "Paste this invitation into Kanto on the other device. Keep it private.",
                    theme,
                ))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_family(theme.mono)
                        .child(offer.ticket.clone()),
                )
                .child(note(format!("Expires {}", offer.expires_at), theme));
            let footer = div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    outline_button("pair-copy", "Copy invitation", theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            if let Some(offer) = &this.offer {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    offer.ticket.clone(),
                                ));
                            }
                        },
                    )),
                )
                .child(
                    outline_button("pair-close", "Done", theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.offer = None;
                            this.on_open(cx);
                        },
                    )),
                );
            page = page.child(modal(
                "Add device",
                body,
                footer,
                theme,
                window,
                cx,
                |this, cx| {
                    this.offer = None;
                    cx.notify();
                },
            ));
        }
        page
    }
}
