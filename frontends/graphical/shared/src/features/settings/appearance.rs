//! Personal appearance controls through the existing root preference consumer.
use super::{
    catalog::SettingsTab,
    panels::{NavigateRow, SupportRow},
};
use crate::{
    features::appearance::{Appearance, Motion, SaveFeedback, Setting, Theme, SAVE_ERROR, SCALES},
    primitives::controls::{Button, Div, Section},
};
use dioxus::prelude::*;
use kanto_frontend_shared::presentation::appearance::CODE_SIZES;

#[component]
pub(super) fn AppearanceSaveError(failed: bool, #[props(default)] compact: bool) -> Element {
    rsx! {
        if failed {
            p { role: "alert", class: if compact { "settings-release-error" } else { "sk-alert" }, "{SAVE_ERROR}" }
        }
    }
}

#[component]
pub(super) fn DeviceAppearancePanel(
    on_navigate: EventHandler<SettingsTab>,
    #[props(default)] compact: bool,
) -> Element {
    let Some(owner) = try_consume_context::<Appearance>() else {
        return rsx! { SupportRow { label: "Appearance", reason: "Appearance settings aren't available here." } };
    };
    let feedback: SaveFeedback = use_signal(|| None);
    if !compact {
        return rsx! { DesktopAppearancePanel {} };
    }
    let value = owner.value();
    let busy = !(owner.ready)() || (owner.saving)();
    rsx! {
        Section { class: "settings-release-section", aria_label: "Color scheme",
            h2 { "Color scheme" }
            Div { class: "settings-release-theme-options", role: "group", aria_label: "Theme",
                for (theme, label) in [(Theme::System, "System"), (Theme::Light, "Light"), (Theme::Dark, "Dark")] {
                    Button { key: "{label}", class: "settings-release-theme", aria_pressed: value.theme == theme, disabled: busy,
                        onclick: move |_| { let mut next = owner.value(); next.theme = theme; owner.change(next, feedback, Setting::Scheme); },
                        Div { class: "settings-release-preview", aria_hidden: "true",
                            if theme == Theme::System { ThemePreview { dark: false } ThemePreview { dark: true } }
                            else { ThemePreview { dark: theme == Theme::Dark } }
                        }
                        span { "{label}" }
                    }
                }
            }
            AppearanceSaveError { failed: feedback() == Some(Setting::Scheme), compact: true }
        }
        DesktopColors { busy, feedback }
        Section { class: "settings-release-section", aria_label: "Interface",
            h2 { "Interface" }
            Div { class: "settings-card",
            Div { class: "settings-release-fact",
                span { strong { "Interface scale" } small { class: "settings-release-help", "Resize the actual interface and text." } }
                Div { class: "settings-release-choice-group", role: "group", aria_label: "Interface scale",
                    for scale in SCALES {
                        Button { key: "{scale}", class: "settings-release-action", aria_pressed: value.scale == scale, disabled: busy,
                            onclick: move |_| { let mut next = owner.value(); next.scale = scale; owner.change(next, feedback, Setting::Size); }, "{scale}%" }
                    }
                }
            }
            AppearanceSaveError { failed: feedback() == Some(Setting::Size), compact: true }
            Div { class: "settings-release-fact",
                span { strong { "Code size" } small { class: "settings-release-help", "Code, command output and diffs; independent of UI scale." } }
                Div { class: "settings-release-choice-group", role: "group", aria_label: "Code size",
                    Button { class: "settings-release-action", aria_label: "Decrease code size", disabled: busy || value.code_size <= *CODE_SIZES.start(),
                        onclick: move |_| { let mut next = owner.value(); next.code_size = next.code_size.saturating_sub(1).max(*CODE_SIZES.start()); owner.change(next, feedback, Setting::CodeSize); }, "−" }
                    output { aria_live: "polite", "{value.code_size}px" }
                    Button { class: "settings-release-action", aria_label: "Increase code size", disabled: busy || value.code_size >= *CODE_SIZES.end(),
                        onclick: move |_| { let mut next = owner.value(); next.code_size = next.code_size.saturating_add(1).min(*CODE_SIZES.end()); owner.change(next, feedback, Setting::CodeSize); }, "+" }
                }
            }
            AppearanceSaveError { failed: feedback() == Some(Setting::CodeSize), compact: true }
        }
        }
        Section { class: "settings-release-section", aria_label: "Reduced motion",
            h2 { "Reduced motion" }
            Div { class: "settings-card", Div { class: "settings-release-fact",
            span { "Reduced motion" }
            Div { class: "settings-release-choice-group", role: "group", aria_label: "Reduced motion",
                for (motion, label) in [(Motion::System, "System"), (Motion::On, "On"), (Motion::Off, "Off")] {
                    Button { key: "{label}", class: "settings-release-action", aria_pressed: value.motion == motion, disabled: busy,
                        onclick: move |_| { let mut next = owner.value(); next.motion = motion; owner.change(next, feedback, Setting::Motion); }, "{label}" }
                }
            }
        }
            AppearanceSaveError { failed: feedback() == Some(Setting::Motion), compact: true }
        } }
        NavigateRow { title: "Chat settings", target: SettingsTab::App, on_navigate }
        Section { class: "settings-release-section", aria_label: "Density and layout",
            h2 { "Density and layout" }
            Div { class: "settings-card",
            Div { class: "settings-release-fact",
                span { "Desktop form density" }
                Div { class: "settings-release-choice-group", role: "group", aria_label: "Desktop form density",
                    for (compact, label) in [(false, "Comfortable"), (true, "Compact")] {
                        Button { class: "settings-release-action", disabled: busy, aria_pressed: value.compact_density() == compact,
                            onclick: move |_| owner.change(owner.value().with_density(compact), feedback, Setting::Density), "{label}" }
                    }
                }
            }
            AppearanceSaveError { failed: feedback() == Some(Setting::Density), compact: true }
            Div { class: "settings-release-fact",
                span { "Conversation width" }
                Div { class: "settings-release-choice-group", role: "group", aria_label: "Conversation width",
                    for (wide, label) in [(false, "Reading"), (true, "Wide")] {
                        Button { class: "settings-release-action", disabled: busy, aria_pressed: value.wide_chat() == wide,
                            onclick: move |_| owner.change(owner.value().with_chat_width(wide), feedback, Setting::Width), "{label}" }
                    }
                }
            }
            AppearanceSaveError { failed: feedback() == Some(Setting::Width), compact: true }
            }
        }
    }
}

/// App › Appearance on the wide layout, in the mock's order: scheme, themes,
/// colours, chat background, interface, then code.
#[component]
fn DesktopAppearancePanel() -> Element {
    use super::kit::{SkCard, SkPage, SkRow, SkSection, SkSeg};
    use crate::components::shared::dropdown::{Dropdown, DropdownOption};
    use crate::features::appearance::model::{DiffColors, Palette};
    const SCHEMES: [(Theme, &str); 3] = [
        (Theme::System, "System"),
        (Theme::Light, "Light"),
        (Theme::Dark, "Dark"),
    ];
    const DIFFS: [DiffColors; 3] = [
        DiffColors::Default,
        DiffColors::Colorblind,
        DiffColors::HighContrast,
    ];
    const MOTIONS: [Motion; 3] = [Motion::System, Motion::On, Motion::Off];
    // The preset blue would sit next to the Kanto theme's own blue.
    const ACCENTS: [Option<u32>; 6] = [
        None,
        Some(0x8b5cf6),
        Some(0xec4899),
        Some(0xef4444),
        Some(0xf59e0b),
        Some(0x10b981),
    ];
    let owner = use_context::<Appearance>();
    let value = owner.value();
    let busy = !(owner.ready)() || (owner.saving)();
    let dark = value.dark((owner.system)());
    let feedback: SaveFeedback = use_signal(|| None);
    let theme_accent = if dark {
        value.theme_dark
    } else {
        value.theme_light
    }
    .accent(dark);
    let custom = value
        .accent
        .filter(|accent| !ACCENTS.contains(&Some(*accent)));
    let hex = |v: u32| format!("#{v:06x}");
    let set = move |setting, edit: &dyn Fn(&mut crate::features::appearance::DeviceAppearance)| {
        let mut next = owner.value();
        edit(&mut next);
        owner.change(next, feedback, setting);
    };
    let scales: Vec<DropdownOption> = SCALES
        .iter()
        .map(|size| DropdownOption {
            value: size.to_string(),
            label: format!("{size}%"),
        })
        .collect();
    let code_sizes: Vec<DropdownOption> = CODE_SIZES
        .map(|size| DropdownOption {
            value: size.to_string(),
            label: format!("{size} px"),
        })
        .collect();
    rsx! {
        SkPage { label: "Appearance",
            SkSection { title: "Color scheme",
                div { class: "sk-schemes", role: "group", aria_label: "Color scheme",
                    for (theme, label) in SCHEMES {
                        Button { key: "{label}", r#type: "button", class: if value.theme == theme { "sk-scheme on" } else { "sk-scheme" },
                            aria_pressed: (value.theme == theme).to_string(), disabled: busy,
                            onclick: move |_| set(Setting::Scheme, &|next| next.theme = theme),
                            Div { class: "settings-release-preview", aria_hidden: "true",
                                if theme == Theme::System { ThemePreview { dark: false } ThemePreview { dark: true } }
                                else { ThemePreview { dark: theme == Theme::Dark } }
                            }
                            span { class: "name", "{label}" }
                        }
                    }
                }
                AppearanceSaveError { failed: feedback() == Some(Setting::Scheme) }
            }
            SkSection { title: "Themes",
                div { class: "sk-themes", role: "group", aria_label: "Themes",
                    for palette in Palette::ALL {
                        div { key: "{palette.name()}", class: "sk-theme",
                            Button { r#type: "button", class: "sk-theme-pick", disabled: busy, title: "Use for both light and dark",
                                aria_label: "Use {palette.name()} for light and dark",
                                aria_pressed: (value.theme_light == palette && value.theme_dark == palette).to_string(),
                                onclick: move |_| set(Setting::Themes, &|next| { next.theme_light = palette; next.theme_dark = palette; }) }
                            span { class: "sk-orbs",
                                for mode in [false, true] {
                                    {
                                        let on = if mode { value.theme_dark == palette } else { value.theme_light == palette };
                                        let name = if mode { "dark" } else { "light" };
                                        let class = if on { "sk-orb-pick on" } else { "sk-orb-pick" };
                                        let title: &'static str = if mode { "Use for dark mode only" } else { "Use for light mode only" };
                                        let label = format!("Use {} in {name} mode", palette.name());
                                        let icon = if mode { "moon" } else { "sun" };
                                        rsx! {
                                            Button { key: "{name}", r#type: "button", class, disabled: busy,
                                                title, aria_label: label, aria_pressed: on.to_string(),
                                                onclick: move |_| set(Setting::Themes, &|next| if mode { next.theme_dark = palette } else { next.theme_light = palette }),
                                                span { class: "sk-orb", style: flat_orb(palette.accent(mode), mode) }
                                                if on {
                                                    span { class: "sk-orb-badge",
                                                        crate::features::settings_controls::SettingsMenuIcon { name: icon }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            span { class: "name", "{palette.name()}" }
                        }
                    }
                }
                AppearanceSaveError { failed: feedback() == Some(Setting::Themes) }
            }
            SkSection { title: "Colors",
                SkCard {
                    SkRow { title: "Accent color",
                        end: rsx! {
                            div { class: "sk-accents", role: "group", aria_label: "Accent color",
                                for accent in ACCENTS {
                                    Button { key: "{accent:?}", r#type: "button", class: if value.accent == accent { "sk-accent on" } else { "sk-accent" }, disabled: busy,
                                        aria_pressed: (value.accent == accent).to_string(),
                                        aria_label: accent.map(|v| format!("Accent {}", hex(v))).unwrap_or_else(|| "Theme accent".into()),
                                        style: format!("background:{}", accent.map(hex).unwrap_or_else(|| theme_accent.into())),
                                        onclick: move |_| set(Setting::Accent, &|next| next.accent = accent) }
                                }
                                label { class: if custom.is_some() { "sk-accent custom on" } else { "sk-accent custom" }, title: "Custom color",
                                    style: custom.map(|v| format!("--custom:{}", hex(v))),
                                    input { r#type: "color", aria_label: "Custom accent color", disabled: busy,
                                        value: custom.map(hex).unwrap_or_else(|| theme_accent.into()),
                                        onchange: move |e: FormEvent| if let Ok(color) = u32::from_str_radix(e.value().trim_start_matches('#'), 16) { set(Setting::Accent, &|next| next.accent = Some(color)) } }
                                }
                            }
                        }
                    }
                    AppearanceSaveError { failed: feedback() == Some(Setting::Accent) }
                    SkRow { title: "Diff colors",
                        end: rsx! { SkSeg { label: "Diff colors", labels: vec!["Default", "Colorblind", "High contrast"], disabled: busy,
                            selected: DIFFS.iter().position(|diff| *diff == value.diff_colors),
                            on_change: move |index: usize| set(Setting::Diff, &|next| next.diff_colors = DIFFS[index]) } }
                    }
                    AppearanceSaveError { failed: feedback() == Some(Setting::Diff) }
                }
            }
            crate::features::appearance::background::DesktopBackgroundSettings {}
            SkSection { title: "Interface",
                SkCard {
                    SkRow { title: "Size",
                        end: rsx! { div { class: "sk-control-narrow",
                            Dropdown { value: value.scale.to_string(), options: scales, aria_label: "Interface scale",
                                on_change: move |size: String| if let Ok(size) = size.parse::<u16>() { if !busy { set(Setting::Size, &|next| next.scale = size) } } }
                        } }
                    }
                    AppearanceSaveError { failed: feedback() == Some(Setting::Size) }
                    SkRow { title: "Density",
                        end: rsx! { SkSeg { label: "Desktop form density", labels: vec!["Comfortable", "Compact"], disabled: busy,
                            selected: Some(usize::from(value.compact_density())),
                            on_change: move |index: usize| owner.change(owner.value().with_density(index == 1), feedback, Setting::Density) } }
                    }
                    AppearanceSaveError { failed: feedback() == Some(Setting::Density) }
                    SkRow { title: "Chat width",
                        end: rsx! { SkSeg { label: "Conversation width", labels: vec!["Reading", "Wide"], disabled: busy,
                            selected: Some(usize::from(value.wide_chat())),
                            on_change: move |index: usize| owner.change(owner.value().with_chat_width(index == 1), feedback, Setting::Width) } }
                    }
                    AppearanceSaveError { failed: feedback() == Some(Setting::Width) }
                    SkRow { title: "Reduce motion",
                        end: rsx! { SkSeg { label: "Reduced motion", labels: vec!["System", "On", "Off"], disabled: busy,
                            selected: MOTIONS.iter().position(|motion| *motion == value.motion),
                            on_change: move |index: usize| set(Setting::Motion, &|next| next.motion = MOTIONS[index]) } }
                    }
                    AppearanceSaveError { failed: feedback() == Some(Setting::Motion) }
                }
            }
            SkSection { title: "Typography",
                SkCard {
                    SkRow { title: "Code size", meta: "Code, command output and diffs",
                        end: rsx! { div { class: "sk-control-narrow",
                            Dropdown { value: value.code_size.to_string(), options: code_sizes, aria_label: "Code size",
                                on_change: move |size: String| if let Ok(size) = size.parse::<u16>() { if !busy { set(Setting::CodeSize, &|next| next.code_size = size) } } }
                        } }
                    }
                    AppearanceSaveError { failed: feedback() == Some(Setting::CodeSize) }
                }
            }
        }
    }
}

/// The mock's flat theme swatch: the accent washed toward white or near-black.
fn flat_orb(accent: &str, dark: bool) -> String {
    if dark {
        format!("background:color-mix(in srgb, {accent} 60%, #101014)")
    } else {
        format!("background:color-mix(in srgb, {accent} 28%, #fff)")
    }
}

#[component]
fn ThemePreview(dark: bool) -> Element {
    // Reuse the actual semantic token definitions, not a preview-only palette.
    let tokens = if dark {
        include_str!("../appearance/dark.css")
    } else {
        include_str!("../appearance/light.css")
    };
    rsx! { Div { class: "settings-release-preview-plane", "data-dark": dark.to_string(), style: tokens,
        Div { class: "settings-release-preview-rail", span {} span {} span {} }
        Div { class: "settings-release-preview-chat", span { class: "settings-preview-bubble" } span {} span { class: "settings-preview-short" } Div { class: "settings-release-preview-input", i {} b {} } }
    } }
}

#[component]
fn DesktopColors(busy: bool, feedback: SaveFeedback) -> Element {
    use crate::features::appearance::model::{DiffColors, Palette};
    let owner = use_context::<Appearance>();
    let value = owner.value();
    let accents = [
        None,
        Some(0x3b82f6),
        Some(0x8b5cf6),
        Some(0xec4899),
        Some(0xef4444),
        Some(0xf59e0b),
        Some(0x10b981),
    ];
    let dark = value.dark((owner.system)());
    let palette = if dark {
        value.theme_dark
    } else {
        value.theme_light
    };
    let color = value
        .accent
        .map(|v| format!("#{v:06x}"))
        .unwrap_or_else(|| palette.accent(dark).into());
    rsx! {
        Section { class: "settings-release-section", aria_label: "Themes",
            h2 { "Themes" }
            div { class: "settings-palette-grid", role: "group", aria_label: "Themes",
                for palette in Palette::ALL {
                    div { class: "settings-palette",
                        Button { class: "settings-palette-both", disabled: busy, aria_label: "Use {palette.name()} for light and dark", title: "Use for both light and dark", aria_pressed: value.theme_light == palette && value.theme_dark == palette,
                            onclick: move |_| { let mut next = owner.value(); next.theme_light = palette; next.theme_dark = palette; owner.change(next, feedback, Setting::Themes); } }
                        div { class: "settings-palette-orbs",
                            for mode in [false, true] {
                                Button { class: "settings-orb-pick", disabled: busy, title: if mode { "Use for dark mode only" } else { "Use for light mode only" }, aria_label: format!("Use {} in {} mode", palette.name(), if mode { "dark" } else { "light" }), aria_pressed: if mode { value.theme_dark == palette } else { value.theme_light == palette },
                                    onclick: move |_| { let mut next = owner.value(); if mode { next.theme_dark = palette; } else { next.theme_light = palette; } owner.change(next, feedback, Setting::Themes); },
                                    span { class: "settings-orb", style: orb(palette.accent(mode), mode) }
                                    if if mode { value.theme_dark == palette } else { value.theme_light == palette } {
                                        span { class: "settings-orb-badge",
                                            if mode { crate::features::settings_controls::SettingsMenuIcon { name: "moon" } }
                                            else { crate::features::settings_controls::SettingsMenuIcon { name: "sun" } }
                                        }
                                    }
                                }
                            }
                        }
                        span { class: "settings-palette-name", "{palette.name()}" }
                    }
                }
            }
            AppearanceSaveError { failed: feedback() == Some(Setting::Themes), compact: true }
        }
        Section { class: "settings-release-section", aria_label: "Colors",
            h2 { "Colors" }
            div { class: "settings-card",
                div { class: "settings-release-fact", span { "Accent color" }
                    div { class: "settings-accents", role: "group", aria_label: "Accent color",
                        for accent in accents {
                            Button { class: "settings-accent", disabled: busy, aria_label: accent.map(|v| format!("Accent #{v:06x}")).unwrap_or_else(|| "Theme accent".into()), title: accent.map(|v| format!("#{v:06x}")).unwrap_or_else(|| "Theme accent".into()), aria_pressed: value.accent == accent, style: format!("background:{}", accent.map(|v| format!("#{v:06x}")).unwrap_or_else(|| palette.accent(dark).into())),
                                onclick: move |_| { let mut next = owner.value(); next.accent = accent; owner.change(next, feedback, Setting::Accent); } }
                        }
                        label { class: "settings-accent settings-accent-custom",
                            input { r#type: "color", aria_label: "Custom accent color", value: color, disabled: busy,
                                onchange: move |e| if let Ok(color) = u32::from_str_radix(e.value().trim_start_matches('#'), 16) { let mut next = owner.value(); next.accent = Some(color); owner.change(next, feedback, Setting::Accent); } }
                        }
                    }
                }
                AppearanceSaveError { failed: feedback() == Some(Setting::Accent), compact: true }
                div { class: "settings-release-fact", span { "Diff colors" }
                    div { class: "settings-release-choice-group", role: "group", aria_label: "Diff colors",
                        for (diff, label) in [(DiffColors::Default, "Default"), (DiffColors::Colorblind, "Colorblind"), (DiffColors::HighContrast, "High contrast")] {
                            Button { class: "settings-release-action", disabled: busy, aria_pressed: value.diff_colors == diff, onclick: move |_| { let mut next = owner.value(); next.diff_colors = diff; owner.change(next, feedback, Setting::Diff); }, "{label}" }
                        }
                    }
                }
                AppearanceSaveError { failed: feedback() == Some(Setting::Diff), compact: true }
            }
        }
        crate::features::appearance::background::BackgroundSettings {}
    }
}
fn orb(accent: &str, dark: bool) -> String {
    if dark {
        format!("background:radial-gradient(circle at 32% 28%,{accent} 0%,color-mix(in srgb,{accent} 40%,#101014) 55%,#0c0c10 100%)")
    } else {
        format!("background:radial-gradient(circle at 32% 28%,#fff 0%,color-mix(in srgb,{accent} 22%,#fff) 45%,color-mix(in srgb,{accent} 70%,#fff) 100%)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn theme_previews_render_actual_semantic_tokens_not_a_competing_palette() {
        fn scene(dark: bool) -> Element {
            rsx! { ThemePreview { dark } }
        }
        for (dark, tokens) in [
            (false, include_str!("../appearance/light.css")),
            (true, include_str!("../appearance/dark.css")),
        ] {
            let mut dom = VirtualDom::new_with_props(scene, dark);
            dom.rebuild_in_place();
            let html = dioxus::ssr::render(&dom);
            assert!(
                html.contains("settings-release-preview-rail")
                    && html.contains("settings-release-preview-input")
            );
            let canvas = tokens
                .split("--kanto-canvas:")
                .nth(1)
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .trim();
            assert!(html.contains(canvas));
            assert!(!html.contains("script"));
        }
    }
}
