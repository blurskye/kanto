//! Appearance choices apply to this app immediately, not to the selected machine.

pub(crate) mod background;
use super::general::with_feedback;
use super::layout::{
    alert, card, footer, group, input_box, outline_button, page, primary_button, row, row_text,
    seg, select, CONTROL_NARROW,
};
use super::prefs::{self, DiffColors, MotionChoice, Palette, Prefs, ThemeChoice};
use super::{Menu, Settings};
use crate::theme::{px, Theme, TEXT_SMALL};
use gpui::{
    div, prelude::*, rgb, ClickEvent, Context, Div, FontWeight, Hsla, SharedString, Window,
};
use kanto_frontend_shared::presentation::appearance::{CODE_SIZES, SCALES};

const SAVE_ERROR: &str = "Couldn't save the appearance. Try again.";

/// The accent dots: the theme's own accent, then the fixed choices.
const ACCENTS: [Option<u32>; 6] = [
    None,
    Some(0x8b5cf6),
    Some(0xec4899),
    Some(0xef4444),
    Some(0xf59e0b),
    Some(0x10b981),
];

pub fn render(
    settings: &Settings,
    theme: Theme,
    window: &mut Window,
    cx: &mut Context<Settings>,
) -> impl IntoElement {
    let current = prefs::current();
    let scales: Vec<SharedString> = SCALES.iter().map(|s| format!("{s}%").into()).collect();
    let sizes: Vec<u16> = CODE_SIZES.collect();
    let size_labels: Vec<SharedString> = sizes.iter().map(|s| format!("{s} px").into()).collect();
    let motions = [MotionChoice::System, MotionChoice::On, MotionChoice::Off];
    let interface = card(theme)
        .child(with_feedback(
            false,
            row(theme, false)
                .child(row_text("Size", "", theme))
                .child(select(
                    "interface-size",
                    CONTROL_NARROW,
                    &scales,
                    SCALES.iter().position(|s| *s == current.interface_scale),
                    settings.menu == Some(Menu::Scale),
                    false,
                    theme,
                    cx,
                    |this, open, cx| this.toggle_menu(Menu::Scale, open, cx),
                    |this, index, cx| {
                        this.save_preference(
                            "interface-size",
                            SAVE_ERROR,
                            Prefs {
                                interface_scale: SCALES[index],
                                ..prefs::current()
                            },
                            cx,
                        )
                    },
                )),
            &settings.preference_feedback,
            "interface-size",
            theme,
        ))
        .child(with_feedback(
            false,
            row(theme, false)
                .child(row_text("Density", "", theme))
                .child(seg(
                    "density",
                    &["Comfortable", "Compact"],
                    Some(usize::from(current.compact_density)),
                    theme,
                    cx,
                    |this, index, cx| {
                        this.save_preference(
                            "density",
                            SAVE_ERROR,
                            Prefs {
                                compact_density: index == 1,
                                ..prefs::current()
                            },
                            cx,
                        )
                    },
                )),
            &settings.preference_feedback,
            "density",
            theme,
        ))
        .child(with_feedback(
            false,
            row(theme, false)
                .child(row_text("Chat width", "", theme))
                .child(seg(
                    "chat-width",
                    &["Reading", "Wide"],
                    Some(usize::from(current.wide_chat)),
                    theme,
                    cx,
                    |this, index, cx| {
                        this.save_preference(
                            "chat-width",
                            SAVE_ERROR,
                            Prefs {
                                wide_chat: index == 1,
                                ..prefs::current()
                            },
                            cx,
                        )
                    },
                )),
            &settings.preference_feedback,
            "chat-width",
            theme,
        ))
        .child(with_feedback(
            true,
            row(theme, true)
                .child(row_text("Reduce motion", "", theme))
                .child(seg(
                    "motion",
                    &["System", "On", "Off"],
                    motions.iter().position(|m| *m == current.reduced_motion),
                    theme,
                    cx,
                    move |this, index, cx| {
                        this.save_preference(
                            "motion",
                            SAVE_ERROR,
                            Prefs {
                                reduced_motion: motions[index],
                                ..prefs::current()
                            },
                            cx,
                        )
                    },
                )),
            &settings.preference_feedback,
            "motion",
            theme,
        ));
    let typography = card(theme).child(with_feedback(
        true,
        row(theme, true)
            .child(row_text(
                "Code size",
                "Code, command output and diffs",
                theme,
            ))
            .child(select(
                "code-size",
                CONTROL_NARROW,
                &size_labels,
                sizes.iter().position(|s| *s == current.code_size),
                settings.menu == Some(Menu::CodeSize),
                false,
                theme,
                cx,
                |this, open, cx| this.toggle_menu(Menu::CodeSize, open, cx),
                move |this, index, cx| {
                    this.save_preference(
                        "code-size",
                        SAVE_ERROR,
                        Prefs {
                            code_size: sizes[index],
                            ..prefs::current()
                        },
                        cx,
                    )
                },
            )),
        &settings.preference_feedback,
        "code-size",
        theme,
    ));
    let mut page = page()
        .child(group(
            "Color scheme",
            with_feedback(
                true,
                scheme_cards(current.theme, theme, cx),
                &settings.preference_feedback,
                "color-scheme",
                theme,
            ),
        ))
        .child(group(
            "Themes",
            with_feedback(
                true,
                palette_cards(current, theme, cx),
                &settings.preference_feedback,
                "themes",
                theme,
            ),
        ))
        .child(group(
            "Colors",
            color_controls(current, &settings.preference_feedback, theme, cx),
        ))
        .child(group(
            "Chat background",
            background::render(settings.background_error, theme, cx),
        ))
        .child(group("Interface", interface))
        .child(group("Typography", typography));
    if settings.custom_accent_open {
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.secondary)
                    .child("Hex color"),
            )
            .child(input_box(settings.custom_accent.clone(), theme));
        if let Some(error) = settings.appearance_error.clone() {
            body = body.child(alert(error, theme));
        }
        let buttons = footer()
            .child(
                outline_button("cancel-custom-accent", "Cancel", theme).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| close_custom_accent(this, cx)),
                ),
            )
            .child(
                primary_button("save-custom-accent", "Save", theme).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        let raw = this.custom_accent.read(cx).text().to_owned();
                        match hex_color(&raw) {
                            Some(color) => {
                                match prefs::set(Prefs {
                                    accent: Some(color),
                                    ..prefs::current()
                                }) {
                                    Ok(()) => {
                                        cx.refresh_windows();
                                        close_custom_accent(this, cx);
                                    }
                                    Err(_) => {
                                        this.appearance_error = Some(SAVE_ERROR.into());
                                        cx.notify();
                                    }
                                }
                            }
                            None => {
                                this.appearance_error = Some("Enter a six-digit hex color.".into());
                                cx.notify();
                            }
                        }
                    },
                )),
            );
        page = page.child(super::modal::render(
            "Custom accent color",
            body,
            buttons,
            theme,
            window,
            cx,
            close_custom_accent,
        ));
    }
    page
}

pub(super) fn close_custom_accent(settings: &mut Settings, cx: &mut Context<Settings>) {
    settings.custom_accent_open = false;
    settings.appearance_error = None;
    cx.notify();
}

/// `#RRGGBB` or `RRGGBB` as a colour.
fn hex_color(raw: &str) -> Option<u32> {
    let raw = raw.trim().trim_start_matches('#');
    (raw.len() == 6)
        .then(|| u32::from_str_radix(raw, 16).ok())
        .flatten()
}

fn scheme_cards(selected: ThemeChoice, theme: Theme, cx: &mut Context<Settings>) -> Div {
    let mut cards = div().flex().flex_row().gap(px(12.));
    for (choice, label) in [
        (ThemeChoice::System, "System"),
        (ThemeChoice::Light, "Light"),
        (ThemeChoice::Dark, "Dark"),
    ] {
        let selected = choice == selected;
        let mut preview = div()
            .relative()
            .h(px(96.))
            .flex_none()
            .flex()
            .rounded(px(7.))
            .overflow_hidden()
            .child(preview_plane(choice == ThemeChoice::Dark, theme.accent));
        if choice == ThemeChoice::System {
            // Overlay the right half of one full-size dark preview, as the web clips it.
            preview = preview.child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .w(gpui::relative(0.5))
                    .h_full()
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .right_0()
                            .w(gpui::relative(2.))
                            .h_full()
                            .child(preview_plane(true, theme.accent)),
                    ),
            );
        }
        cards = cards.child(
            div()
                .id(("color-scheme", choice as usize))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(8.))
                .rounded(px(10.))
                .border_1()
                .border_color(if selected { theme.accent } else { theme.line })
                .bg(theme.panel)
                .cursor_pointer()
                .hover(move |s| s.bg(theme.hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.save_preference(
                        "color-scheme",
                        SAVE_ERROR,
                        Prefs {
                            theme: choice,
                            ..prefs::current()
                        },
                        cx,
                    );
                }))
                .child(preview)
                .child(
                    div()
                        .text_size(px(TEXT_SMALL))
                        .line_height(px(16.))
                        .text_color(if selected { theme.text } else { theme.muted })
                        .child(label),
                ),
        );
    }
    cards
}

fn preview_plane(dark: bool, accent: Hsla) -> Div {
    let (background, side, line, bar): (Hsla, Hsla, Hsla, Hsla) = if dark {
        (
            rgb(0x17181b).into(),
            rgb(0x101114).into(),
            rgb(0x2c2e33).into(),
            rgb(0x3a3d44).into(),
        )
    } else {
        (
            rgb(0xffffff).into(),
            rgb(0xe9ecf1).into(),
            rgb(0xd3d7de).into(),
            rgb(0xc6cbd3).into(),
        )
    };
    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .bg(background)
        .child(
            div()
                .w(gpui::relative(0.26))
                .h_full()
                .flex()
                .flex_col()
                .gap(px(5.))
                .px(px(6.))
                .py(px(8.))
                .bg(side)
                .child(preview_bar(1., bar))
                .child(preview_bar(1., bar))
                .child(preview_bar(1., bar)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .justify_between()
                .pt(px(10.))
                .px(px(8.))
                .pb(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(div().flex().justify_end().child(preview_bar(0.34, accent)))
                        .child(preview_bar(0.7, bar))
                        .child(preview_bar(0.45, bar)),
                )
                .child(
                    div()
                        .h(px(18.))
                        .flex_none()
                        .px(px(5.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(line)
                        .child(preview_bar(0.4, bar))
                        .child(div().size(px(8.)).rounded_full().bg(accent)),
                ),
        )
}

fn preview_bar(width: f32, color: Hsla) -> Div {
    div()
        .h(px(5.))
        .w(gpui::relative(width))
        .rounded_full()
        .bg(color)
}

fn palette_cards(current: Prefs, theme: Theme, cx: &mut Context<Settings>) -> Div {
    let mut grid = div().flex().flex_col().gap(px(12.));
    for palettes in Palette::ALL.chunks(3) {
        let mut line = div().flex().gap(px(12.));
        for &palette in palettes {
            let mut orbs = div().flex().justify_center().gap(px(10.));
            for dark in [false, true] {
                let selected = if dark {
                    current.theme_dark == palette
                } else {
                    current.theme_light == palette
                };
                // A 48px pick around a 40px orb; the ring takes the padding's place.
                let mut orb = div()
                    .id(("palette-orb", palette as usize * 2 + usize::from(dark)))
                    .relative()
                    .size(px(48.))
                    .flex_none()
                    .rounded_full()
                    .when(selected, |s| {
                        s.border_2().border_color(theme.accent).p(px(2.))
                    })
                    .when(!selected, |s| {
                        s.p(px(4.)).hover(move |style| {
                            style.border_1().border_color(theme.line_strong).p(px(3.))
                        })
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        let mut next = prefs::current();
                        if dark {
                            next.theme_dark = palette;
                        } else {
                            next.theme_light = palette;
                        }
                        this.save_preference("themes", SAVE_ERROR, next, cx);
                    }))
                    .child(orb_image(palette.accent(dark), dark));
                if selected {
                    orb = orb.child(
                        div()
                            .absolute()
                            .right(px(-2.))
                            .bottom(px(-2.))
                            .size(px(18.))
                            .rounded_full()
                            .border_1()
                            .border_color(theme.line_strong)
                            .bg(theme.bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(crate::icons::icon(
                                if dark {
                                    crate::icons::KIT_MOON
                                } else {
                                    crate::icons::KIT_SUN
                                },
                                px(11.),
                                theme.text,
                            )),
                    );
                }
                orbs = orbs.child(orb);
            }
            line = line.child(
                div()
                    .id(("palette", palette as usize))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .pt(px(14.))
                    .px(px(12.))
                    .pb(px(12.))
                    .border_1()
                    .border_color(theme.line)
                    .rounded(px(10.))
                    .bg(theme.panel)
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.save_preference(
                            "themes",
                            SAVE_ERROR,
                            Prefs {
                                theme_light: palette,
                                theme_dark: palette,
                                ..prefs::current()
                            },
                            cx,
                        )
                    }))
                    .child(orbs)
                    .child(
                        div()
                            .text_size(px(TEXT_SMALL))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(palette.name()),
                    ),
            );
        }
        grid = grid.child(line);
    }
    grid
}

fn mix(a: u32, b: u32, amount: f32) -> u32 {
    let mut result = 0;
    for shift in [0, 8, 16] {
        let a = ((a >> shift) & 255) as f32;
        let b = ((b >> shift) & 255) as f32;
        result |= ((a + (b - a) * amount).round() as u32) << shift;
    }
    result
}

/// A flat 40px orb: the accent mixed into white for light mode, into near-black for dark.
fn orb_image(accent: u32, dark: bool) -> Div {
    let color = if dark {
        mix(0x101014, accent, 0.6)
    } else {
        mix(0xffffff, accent, 0.28)
    };
    div()
        .size(px(40.))
        .flex_none()
        .rounded_full()
        .bg(rgb(color))
}

fn color_controls(
    current: Prefs,
    feedback: &prefs::Feedback,
    theme: Theme,
    cx: &mut Context<Settings>,
) -> Div {
    let mut accents = div().flex().items_center().gap(px(8.));
    for (index, accent) in ACCENTS.into_iter().enumerate() {
        let color = accent.map(|v| rgb(v).into()).unwrap_or(theme.accent);
        accents = accents.child(
            accent_dot(
                ("accent", index),
                current.accent == accent,
                div().bg(color),
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.save_preference(
                    "accent",
                    SAVE_ERROR,
                    Prefs {
                        accent,
                        ..prefs::current()
                    },
                    cx,
                )
            })),
        );
    }
    let custom = current
        .accent
        .filter(|accent| !ACCENTS.contains(&Some(*accent)));
    // The web's rainbow swatch, in four quarters; a chosen custom colour fills it instead.
    let face = match custom {
        Some(color) => div().bg(rgb(color)),
        None => div().child(
            div()
                .size_full()
                .rounded_full()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .child(div().flex_1().bg(rgb(0x8b5cf6)))
                        .child(div().flex_1().bg(rgb(0xef4444))),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .child(div().flex_1().bg(rgb(0x3b82f6)))
                        .child(div().flex_1().bg(rgb(0x10b981))),
                ),
        ),
    };
    let swatch = accent_dot("custom-accent", custom.is_some(), face, theme);
    accents = accents.child(swatch.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
        let color = prefs::current().accent.unwrap_or(0x2f80ed);
        this.custom_accent
            .update(cx, |input, cx| input.set_text(&format!("#{color:06x}"), cx));
        this.preference_feedback = prefs::Feedback::default();
        this.custom_accent_open = true;
        cx.notify();
    })));
    let diffs = [
        DiffColors::Default,
        DiffColors::Colorblind,
        DiffColors::HighContrast,
    ];
    card(theme)
        .child(with_feedback(
            false,
            row(theme, false)
                .child(row_text("Accent color", "", theme))
                .child(accents),
            feedback,
            "accent",
            theme,
        ))
        .child(with_feedback(
            true,
            row(theme, true)
                .child(row_text("Diff colors", "", theme))
                .child(seg(
                    "diff-colors",
                    &["Default", "Colorblind", "High contrast"],
                    diffs.iter().position(|d| *d == current.diff_colors),
                    theme,
                    cx,
                    move |this, index, cx| {
                        this.save_preference(
                            "diff-colors",
                            SAVE_ERROR,
                            Prefs {
                                diff_colors: diffs[index],
                                ..prefs::current()
                            },
                            cx,
                        )
                    },
                )),
            feedback,
            "diff-colors",
            theme,
        ))
}

/// An 18px accent dot. The chosen one wears a ring in the text colour, 2px out.
fn accent_dot(
    id: impl Into<gpui::ElementId>,
    on: bool,
    face: Div,
    theme: Theme,
) -> crate::motion::Feedback {
    let clear = gpui::transparent_black();
    crate::motion::feedback(
        div()
            .id(id)
            .size(px(18.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer(),
        clear,
        clear,
        clear,
        theme.motion,
    )
    .timing(std::time::Duration::from_millis(140), crate::motion::ease)
    .hover_scale(1.22)
    .face(1.22, move |_, scale| {
        face.relative()
            .size(px(18. * scale))
            .flex_none()
            .rounded_full()
            .when(on, |s| {
                s.child(
                    div()
                        .absolute()
                        .left(-px(4. * scale))
                        .top(-px(4. * scale))
                        .size(px(26. * scale))
                        .rounded_full()
                        .border(px(2. * scale))
                        .border_color(theme.text),
                )
            })
            .into_any_element()
    })
}
