//! Appearance settings panel.
use crate::features::appearance::{Appearance, Motion, Setting, Theme, SAVE_ERROR, SCALES};
use crate::features::settings_controls::SettingsSwitch;
use crate::models::AppState;
use crate::primitives::controls::{Button, Div, Input, Section};
use dioxus::prelude::*;
use kanto_frontend_shared::presentation::appearance::CODE_SIZES;

#[component]
pub(crate) fn AppearanceSettingsPanel(app: Signal<AppState>) -> Element {
    let appearance = use_context::<Appearance>();
    let feedback = use_signal(|| None);
    let theme = move || appearance.value().theme;
    let scale = move || appearance.value().scale;
    let code_size = appearance.value().code_size;
    let motion = move || appearance.value().motion;
    let busy = move || !(appearance.ready)() || (appearance.saving)();
    let composer_motion = appearance
        .value()
        .composer_motion
        .unwrap_or(app.read().chat.composer_motion);
    let composer_stick_to_bottom = appearance
        .value()
        .composer_bottom
        .unwrap_or(app.read().chat.composer_stick_to_bottom);

    rsx! {
        h1 { "Appearance" }
        p { class: "mt-1 max-w-[60ch] text-xs leading-[1.5] text-kanto-muted", "Appearance and composer controls are saved on this device, not on the connected machine." }
        if feedback() == Some(Setting::LegacyPanel) {
            p { class: "mt-2 text-xs text-kanto-danger", role: "alert", "{SAVE_ERROR}" }
        }

        Section { class: "mt-8",
            h2 { class: "mb-3 text-[13px] font-medium text-kanto-primary", "Theme" }
            Div { class: "grid grid-cols-3 gap-3 max-[620px]:gap-2",
                for (value, label) in [(Theme::System, "System"), (Theme::Light, "Light"), (Theme::Dark, "Dark")] {
                    Button {
                        class: if theme() == value { "group cursor-pointer border-0 bg-transparent p-0 text-left focus-visible:outline-none" } else { "group cursor-pointer border-0 bg-transparent p-0 text-left opacity-75 hover:opacity-100 focus-visible:outline-none" },
                        aria_pressed: theme() == value,
                        disabled: busy(),
                        onclick: move |_| { let mut next = appearance.value(); next.theme = value; appearance.change(next, feedback, Setting::LegacyPanel); },
                        Div { class: if theme() == value { "relative h-[112px] overflow-hidden rounded-xl border-2 border-solid border-kanto-accent bg-kanto-content p-3 max-[620px]:h-24" } else { "relative h-[112px] overflow-hidden rounded-xl border-2 border-solid border-kanto-border bg-kanto-content p-3 group-focus-visible:border-kanto-accent max-[620px]:h-24" },
                            if value == Theme::System {
                                Div { class: "absolute inset-0 grid grid-cols-2", Div { class: "bg-[#f6f6f4]" } Div { class: "bg-[#181818]" } }
                                Div { class: "absolute inset-x-3 bottom-3 grid h-[58px] grid-cols-2 overflow-hidden rounded-lg border border-black/10 max-[620px]:inset-x-2 max-[620px]:bottom-2 max-[620px]:h-12", Div { class: "bg-[#ffffff]" } Div { class: "bg-[#232323]" } }
                            } else if value == Theme::Light {
                                Div { class: "absolute inset-0 bg-[#f6f6f4]" }
                                Div { class: "absolute inset-x-3 bottom-3 h-[58px] rounded-lg border border-[#dededb] bg-white" }
                            } else {
                                Div { class: "absolute inset-0 bg-[#181818]" }
                                Div { class: "absolute inset-x-3 bottom-3 h-[58px] rounded-lg border border-[#383838] bg-[#232323]" }
                            }
                        }
                        span { class: "mt-2 block text-center text-[12px] text-kanto-secondary max-[620px]:text-[13px]", "{label}" }
                    }
                }
            }
        }

        Section { class: "mt-9",
            h2 { class: "mb-2 text-[13px] font-medium text-kanto-primary", "Interface" }
            Div { class: "overflow-hidden rounded-xl border border-kanto-border bg-kanto-content",
                Div { class: "kanto-setting-row kanto-setting-stack border-b border-kanto-border",
                    Div { class: "grid gap-1", span { class: "text-[13px] text-kanto-primary", "Interface scale" } span { class: "text-[11px] text-kanto-muted", "Resize text and interface controls." } }
                    Div { class: "flex flex-wrap justify-end gap-1 max-[620px]:grid max-[620px]:grid-cols-3", role: "group", aria_label: "Interface scale",
                        for value in SCALES {
                            Button { class: if scale() == value { "min-h-8 cursor-pointer rounded-md border border-kanto-border bg-kanto-selected px-2.5 text-[11px] font-medium text-kanto-primary focus-visible:outline-2 focus-visible:outline-kanto-accent max-[760px]:min-h-11 max-[760px]:text-xs" } else { "min-h-8 cursor-pointer rounded-md border border-transparent bg-transparent px-2.5 text-[11px] text-kanto-muted hover:bg-kanto-hover hover:text-kanto-primary focus-visible:outline-2 focus-visible:outline-kanto-accent max-[760px]:min-h-11 max-[760px]:text-xs" }, aria_pressed: scale() == value, disabled: busy(), onclick: move |_| { let mut next = appearance.value(); next.scale = value; appearance.change(next, feedback, Setting::LegacyPanel); }, "{value}%" }
                        }
                    }
                }
                Div { class: "kanto-setting-row kanto-setting-stack",
                    Div { class: "grid gap-1", span { class: "text-[13px] text-kanto-primary", "Code size" } span { class: "text-[11px] text-kanto-muted", "Used for code blocks, command output, and diffs." } }
                    Div { class: "flex items-center gap-3", role: "group", aria_label: "Code size",
                        Button { class: "grid size-11 shrink-0 place-items-center rounded-lg border border-kanto-border bg-kanto-input text-lg text-kanto-primary", aria_label: "Decrease code size", disabled: busy() || code_size == *CODE_SIZES.start(), onclick: move |_| { let mut next = appearance.value(); next.code_size = next.code_size.saturating_sub(1).max(*CODE_SIZES.start()); appearance.change(next, feedback, Setting::LegacyPanel); }, "−" }
                        output { class: "w-10 text-center text-[12px] tabular-nums text-kanto-secondary", aria_live: "polite", "{code_size}px" }
                        Button { class: "grid size-11 shrink-0 place-items-center rounded-lg border border-kanto-border bg-kanto-input text-lg text-kanto-primary", aria_label: "Increase code size", disabled: busy() || code_size == *CODE_SIZES.end(), onclick: move |_| { let mut next = appearance.value(); next.code_size = (next.code_size + 1).min(*CODE_SIZES.end()); appearance.change(next, feedback, Setting::LegacyPanel); }, "+" }
                    }
                }
            }
        }

        Section { class: "mt-9",
            h2 { class: "mb-2 text-[13px] font-medium text-kanto-primary", "Density and layout" }
            Div { class: "kanto-setting-row",
                span { "Compact desktop forms" }
                Input { r#type: "checkbox", role: "switch", aria_label: "Compact desktop forms", checked: appearance.value().compact_density(), disabled: busy(),
                    onchange: move |e: FormEvent| appearance.change(appearance.value().with_density(e.checked()), feedback, Setting::LegacyPanel) }
            }
            Div { class: "kanto-setting-row",
                span { "Wide conversation and composer" }
                Input { r#type: "checkbox", role: "switch", aria_label: "Wide conversation and composer", checked: appearance.value().wide_chat(), disabled: busy(),
                    onchange: move |e: FormEvent| appearance.change(appearance.value().with_chat_width(e.checked()), feedback, Setting::LegacyPanel) }
            }
        }

        Section { class: "mt-9 pb-8",
            h2 { class: "mb-2 text-[13px] font-medium text-kanto-primary", "Motion and composer" }
            Div { class: "overflow-hidden rounded-xl border border-kanto-border bg-kanto-content",
                Div { class: "kanto-setting-row kanto-setting-stack border-b border-kanto-border",
                    Div { class: "grid gap-1", span { class: "text-[13px] text-kanto-primary", "Reduce motion" } span { class: "text-[11px] text-kanto-muted", "Follow your device or override interface animation." } }
                    Div { class: "flex rounded-lg bg-kanto-input p-0.5", role: "group", aria_label: "Reduce motion",
                        for (value, label) in [(Motion::System, "System"), (Motion::On, "On"), (Motion::Off, "Off")] {
                            Button { class: if motion() == value { "min-h-7 cursor-pointer rounded-md border-0 bg-kanto-selected px-2.5 text-[11px] text-kanto-primary focus-visible:outline-2 focus-visible:outline-kanto-accent max-[760px]:min-h-11 max-[760px]:flex-1 max-[760px]:text-xs" } else { "min-h-7 cursor-pointer rounded-md border-0 bg-transparent px-2.5 text-[11px] text-kanto-muted hover:text-kanto-primary focus-visible:outline-2 focus-visible:outline-kanto-accent max-[760px]:min-h-11 max-[760px]:flex-1 max-[760px]:text-xs" }, aria_pressed: motion() == value, disabled: busy(), onclick: move |_| { let mut next = appearance.value(); next.motion = value; appearance.change(next, feedback, Setting::LegacyPanel); }, "{label}" }
                        }
                    }
                }
                label { class: "kanto-setting-row w-full cursor-pointer border-b border-kanto-border",
                    Div { class: "grid gap-1", span { class: "text-[13px] text-kanto-primary", "Composer animation" } span { class: "text-[11px] text-kanto-muted", "Move the composer between its landing and chat positions." } }
                    Input { class: "sr-only", r#type: "checkbox", checked: composer_motion, disabled: busy(), onchange: move |event: FormEvent| { let mut next = appearance.value(); next.composer_motion = Some(event.checked()); appearance.change(next, feedback, Setting::LegacyPanel); } }
                    SettingsSwitch { enabled: composer_motion }
                }
                label { class: "kanto-setting-row w-full cursor-pointer",
                    Div { class: "grid gap-1", span { class: "text-[13px] text-kanto-primary", "Keep composer at bottom" } span { class: "text-[11px] text-kanto-muted", "Use the chat position for new chats too." } }
                    Input { class: "sr-only", r#type: "checkbox", checked: composer_stick_to_bottom, disabled: busy(), onchange: move |event: FormEvent| { let mut next = appearance.value(); next.composer_bottom = Some(event.checked()); appearance.change(next, feedback, Setting::LegacyPanel); } }
                    SettingsSwitch { enabled: composer_stick_to_bottom }
                }
            }
        }
    }
}
