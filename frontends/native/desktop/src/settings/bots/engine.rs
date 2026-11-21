//! The engine's own fields and the bot's approval choice.
use super::*;
use crate::settings::layout::{select, select_with_hint, CONTROL, CONTROL_NARROW};
use gpui::SharedString;
use kanto_contracts::bots::{BotScope, EngineConfig, VmImage};

fn engines() -> [EngineConfig; 5] {
    [
        EngineConfig::Host,
        EngineConfig::Sandbox { network: false },
        EngineConfig::Container {
            image: "debian:stable".into(),
            network: false,
        },
        EngineConfig::VirtualMachine {
            image: VmImage::Debian,
            cpus: 2,
            memory_mb: 4096,
        },
        EngineConfig::Remote {
            host: String::new(),
            port: 22,
            user: String::new(),
            key_secret: String::new(),
        },
    ]
}

pub(super) fn valid_engine(engine: &EngineConfig) -> bool {
    match engine {
        EngineConfig::Container { image, .. } => !image.trim().is_empty(),
        EngineConfig::VirtualMachine {
            image,
            cpus,
            memory_mb,
        } => {
            !matches!(image, VmImage::Path(path) if path.trim().is_empty())
                && (1..=64).contains(cpus)
                && *memory_mb >= 512
        }
        EngineConfig::Remote {
            host,
            port,
            user,
            key_secret,
        } => {
            !host.trim().is_empty()
                && *port > 0
                && !user.trim().is_empty()
                && !key_secret.is_empty()
        }
        _ => true,
    }
}

impl BotsPage {
    pub(super) fn reset_engine_fields(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let mut fields = Vec::new();
        match &editor.draft.engine {
            EngineConfig::Container { image, .. } => {
                fields.push(("Image", "debian:stable", image.clone()))
            }
            EngineConfig::VirtualMachine {
                image,
                cpus,
                memory_mb,
            } => {
                if let VmImage::Path(path) = image {
                    fields.push(("Image file", "~/vms/dev.qcow2", path.clone()));
                }
                fields.push(("CPUs", "", cpus.to_string()));
                fields.push(("Memory", "", memory_mb.to_string()));
            }
            EngineConfig::Remote {
                host, port, user, ..
            } => {
                fields.push(("Host", "build.example.com", host.clone()));
                fields.push(("Port", "", port.to_string()));
                fields.push(("User", "kanto", user.clone()));
            }
            _ => {}
        }
        editor.engine_fields.clear();
        editor.engine_changes.clear();
        for (label, placeholder, value) in fields {
            let input = cx.new(|cx| TextInput::new(cx, placeholder, false, false));
            input.update(cx, |input, cx| input.set_text(&value, cx));
            editor.engine_changes.push(cx.subscribe(
                &input,
                move |page, input, event: &InputEvent, cx| {
                    if page.busy || !matches!(event, InputEvent::Changed) {
                        return;
                    }
                    let Some(editor) = &mut page.editor else {
                        return;
                    };
                    let value = input.read(cx).text();
                    match (&mut editor.draft.engine, label) {
                        (EngineConfig::Container { image, .. }, "Image") => {
                            *image = value.to_owned()
                        }
                        (
                            EngineConfig::VirtualMachine {
                                image: VmImage::Path(path),
                                ..
                            },
                            "Image file",
                        ) => *path = value.to_owned(),
                        (EngineConfig::VirtualMachine { cpus, .. }, "CPUs") => {
                            *cpus = value.trim().parse().unwrap_or(0)
                        }
                        (EngineConfig::VirtualMachine { memory_mb, .. }, "Memory") => {
                            *memory_mb = value.trim().parse().unwrap_or(0)
                        }
                        (EngineConfig::Remote { host, .. }, "Host") => *host = value.to_owned(),
                        (EngineConfig::Remote { port, .. }, "Port") => {
                            *port = value.trim().parse().unwrap_or(0)
                        }
                        (EngineConfig::Remote { user, .. }, "User") => *user = value.to_owned(),
                        _ => {}
                    }
                    cx.notify();
                },
            ));
            editor.engine_fields.push((label, input));
        }
    }

    fn choose_engine(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let (Some(editor), Some(engine)) = (&mut self.editor, engines().get(index)) {
            if editor.draft.engine.kind() == engine.kind() {
                return;
            }
            editor.draft.engine = engine.clone();
            self.reset_engine_fields(cx);
            cx.notify();
        }
    }

    fn choose_image(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(Editor {
            draft:
                NewBot {
                    engine: EngineConfig::VirtualMachine { image, .. },
                    ..
                },
            ..
        }) = &mut self.editor
        {
            let next = match index {
                0 => VmImage::Debian,
                1 => VmImage::Arch,
                _ => match image {
                    VmImage::Path(path) => VmImage::Path(path.clone()),
                    _ => VmImage::Path(String::new()),
                },
            };
            if *image == next {
                return;
            }
            *image = next;
            self.reset_engine_fields(cx);
            cx.notify();
        }
    }

    fn toggle_network(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(editor) = &mut self.editor {
            match &mut editor.draft.engine {
                EngineConfig::Sandbox { network } | EngineConfig::Container { network, .. } => {
                    *network = !*network
                }
                _ => return,
            }
            cx.notify();
        }
    }

    pub(super) fn engine_section(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editor = self.editor.as_ref().unwrap();
        let engine = &editor.draft.engine;
        let kinds = engines();
        let labels: Vec<SharedString> = kinds.iter().map(|e| e.label().into()).collect();
        let picker = select(
            "bot-engine",
            CONTROL,
            &labels,
            kinds.iter().position(|e| e.kind() == engine.kind()),
            editor.model_menu == Some("engine"),
            self.busy,
            theme,
            cx,
            |page, open, cx| {
                if let Some(editor) = &mut page.editor {
                    editor.model_menu = open.then_some("engine");
                }
                cx.notify();
            },
            Self::choose_engine,
        );
        let mut rows = vec![compact_row("Engine", "", picker, theme)];
        if let EngineConfig::VirtualMachine { image, .. } = engine {
            let selected = match image {
                VmImage::Debian => 0,
                VmImage::Arch => 1,
                VmImage::Path(_) => 2,
            };
            let mut choices = segments(theme);
            for (index, label) in ["Download Debian", "Download Arch", "Your own"]
                .into_iter()
                .enumerate()
            {
                let on = selected == index;
                let normal = if on {
                    theme.raised
                } else {
                    gpui::transparent_black()
                };
                let ink = if on { theme.text } else { theme.secondary };
                choices = choices.child(
                    crate::motion::feedback(
                        segment(("bot-disk-image", index), label, on, theme)
                            .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                                page.choose_image(index, cx)
                            }))
                            .on_key_down(cx.listener(
                                move |page, event: &gpui::KeyDownEvent, _, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        page.choose_image(index, cx);
                                    }
                                },
                            )),
                        normal,
                        normal,
                        normal,
                        theme.motion,
                    )
                    .foreground(ink, theme.text, theme.text)
                    .focus_outline(theme.secondary)
                    .focus_outline_style(1., 2., 4.),
                );
            }
            rows.push(compact_row("Disk image", "", choices, theme));
        }
        for (label, input) in &editor.engine_fields {
            let narrow = matches!(*label, "CPUs" | "Memory" | "Port");
            let focused = input.read(cx).focus_handle(cx).is_focused(window);
            let control = div()
                .w(px(if narrow { CONTROL_NARROW } else { CONTROL }))
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .border_1()
                .border_color(if focused {
                    theme.muted
                } else {
                    theme.line_strong
                })
                .rounded(px(6.))
                .text_size(px(if narrow { 13. } else { 12. }))
                .when(!narrow, |s| s.font_family(theme.mono))
                .when(self.busy, |s| s.child(input.read(cx).text().to_owned()))
                .when(!self.busy, |s| s.child(input.clone()));
            rows.push(compact_row(
                label,
                if *label == "Memory" { "In MB" } else { "" },
                control,
                theme,
            ));
        }
        if let EngineConfig::Sandbox { network } | EngineConfig::Container { network, .. } = engine
        {
            let normal = if *network {
                theme.text
            } else {
                theme.line_strong
            };
            let switch = crate::settings::layout::switch("bot-network", *network, theme)
                .on_click(cx.listener(|page, _: &ClickEvent, _, cx| page.toggle_network(cx)))
                .on_key_down(cx.listener(|page, event: &gpui::KeyDownEvent, _, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        page.toggle_network(cx);
                    }
                }));
            // The switch's thumb already owns its 150ms CSS-ease travel.
            rows.push(compact_row(
                "Network",
                "",
                crate::motion::feedback(switch, normal, normal, normal, theme.motion)
                    .focus_outline(theme.secondary)
                    .focus_outline_style(1., 2., 8.),
                theme,
            ));
        }
        if let EngineConfig::Remote { key_secret, .. } = engine {
            let mut labels: Vec<SharedString> =
                self.engine_keys.iter().cloned().map(Into::into).collect();
            let mut selected = self.engine_keys.iter().position(|key| key == key_secret);
            let unavailable = if selected.is_none() && !key_secret.is_empty() {
                selected = Some(labels.len());
                labels.push(key_secret.clone().into());
                selected
            } else {
                None
            };
            let picker = select_with_hint(
                "bot-engine-key",
                CONTROL,
                &labels,
                selected,
                editor.model_menu == Some("engine-key"),
                self.busy || self.engine_keys.is_empty(),
                "Choose a secret",
                unavailable,
                theme,
                cx,
                |page, open, cx| {
                    if let Some(editor) = &mut page.editor {
                        editor.model_menu = open.then_some("engine-key");
                    }
                    cx.notify();
                },
                |page, index, cx| {
                    if page.busy {
                        return;
                    }
                    if let (Some(editor), Some(key)) =
                        (&mut page.editor, page.engine_keys.get(index))
                    {
                        if let EngineConfig::Remote { key_secret, .. } = &mut editor.draft.engine {
                            *key_secret = key.clone();
                        }
                    }
                    cx.notify();
                },
            );
            rows.push(compact_row(
                "SSH key",
                if self.engine_keys_empty() {
                    "Add the key under Secrets first"
                } else {
                    ""
                },
                picker,
                theme,
            ));
        }
        let mut body = card(theme);
        let last = rows.len() - 1;
        for (index, row) in rows.into_iter().enumerate() {
            body = body.child(row.when(index != last, |s| s.border_b_1().border_color(theme.line)));
        }
        compact_section("Runs on", div(), body, theme).into_any_element()
    }

    fn choose_approval(&mut self, ask: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(editor) = &mut self.editor {
            if ask {
                if !editor.draft.ask_first.contains(&BotScope::Commands) {
                    editor.draft.ask_first.push(BotScope::Commands);
                }
            } else {
                editor
                    .draft
                    .ask_first
                    .retain(|scope| *scope != BotScope::Commands);
            }
            cx.notify();
        }
    }

    pub(super) fn approval_section(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let editor = self.editor.as_ref().unwrap();
        let mut body = card(theme);
        for (ask, label) in [(true, "Ask first"), (false, "Allowed")] {
            let on = editor.draft.ask_first.contains(&BotScope::Commands) == ask;
            let check = div()
                .size(px(18.))
                .flex_none()
                .rounded_full()
                .border_1()
                .border_color(if on { theme.text } else { theme.line_strong })
                .when(on, |s| s.bg(theme.text))
                .flex()
                .items_center()
                .justify_center()
                .when(on, |s| {
                    s.child(crate::icons::icon(
                        crate::icons::KIT_CHECK,
                        px(14.),
                        theme.bg,
                    ))
                });
            let row = compact_row(label, "", check, theme)
                .id(if ask {
                    "bot-approval-ask"
                } else {
                    "bot-approval-allowed"
                })
                .when(ask, |s| s.border_b_1().border_color(theme.line))
                .when(!self.busy, |s| s.cursor_pointer())
                .on_click(
                    cx.listener(move |page, _: &ClickEvent, _, cx| page.choose_approval(ask, cx)),
                )
                .on_key_down(cx.listener(move |page, event: &gpui::KeyDownEvent, _, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        page.choose_approval(ask, cx);
                    }
                }));
            let normal = gpui::transparent_black();
            let hover = if self.busy { normal } else { theme.hover };
            body = body.child(
                crate::motion::feedback(row, normal, hover, hover, theme.motion).focus_hover(),
            );
        }
        compact_section("Run commands", div(), body, theme).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn engine_and_approval_changes_are_sent_and_keep_other_fields(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(super::super::super::super::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            let bot: Bot = serde_json::from_value(serde_json::json!({
                "id":"bot", "revision":7, "created_at":1, "name":"Reviewer", "icon":"agent", "avatar_seed":"face",
                "instructions":"Read carefully", "agent_id":"coding", "provider":"p", "model":"exact", "thinking_variant":"High",
                "projects":{"all":{"copy":true}}, "secrets":["key"], "ask_first":["secret:key"]
            })).unwrap();
            let mut expected = super::super::from_bot(&bot);
            page.bots = Some(vec![bot]);
            page.open(Some(0), window, cx);
            page.choose_engine(2, cx);
            page.choose_approval(true, cx);
            let editor = page.editor.as_ref().unwrap();
            expected.engine = engines()[2].clone();
            expected.ask_first.push(BotScope::Commands);
            assert!(editor.can_save(false, cx));
            assert_eq!(editor.update_request(cx).unwrap().draft, expected);
        }).unwrap();
    }

    #[gpui::test]
    fn engine_inputs_update_the_draft_and_invalid_values_cannot_save(
        cx: &mut gpui::TestAppContext,
    ) {
        let page = cx.add_window(|_, cx| {
            let trail = cx.new(|_| Trail::default());
            BotsPage::new(super::super::super::super::tests::session(), trail, cx)
        });
        page.update(cx, |page, window, cx| {
            page.open(None, window, cx);
            page.choose_engine(2, cx);
            let editor = page.editor.as_ref().unwrap();
            editor
                .name
                .update(cx, |input, cx| input.set_text("Builder", cx));
            editor.engine_fields[0].1.update(cx, |input, cx| {
                input.set_text("custom:pin", cx);
                cx.emit(InputEvent::Changed);
            });
        })
        .unwrap();
        cx.executor().run_until_parked();
        page.update(cx, |page, _, cx| {
            let editor = page.editor.as_ref().unwrap();
            assert_eq!(
                editor.request(cx).engine,
                EngineConfig::Container {
                    image: "custom:pin".into(),
                    network: false
                }
            );
            editor.engine_fields[0].1.update(cx, |input, cx| {
                input.set_text("", cx);
                cx.emit(InputEvent::Changed);
            });
        })
        .unwrap();
        cx.executor().run_until_parked();
        page.update(cx, |page, _, cx| {
            assert!(!page.editor.as_ref().unwrap().can_save(false, cx))
        })
        .unwrap();
    }
}
