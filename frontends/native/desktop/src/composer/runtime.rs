//! The agent | model | effort pill and its panel. The pill opens a panel with a
//! row per category. Hovering or clicking a row opens that category's list beside
//! the panel, with a search field, as the web's runtime control does.

#[cfg(test)]
mod tests;

use super::{input::TextInput, Choice, Composer, ComposerEvent, Menu, RuntimeView};
use crate::single_line::SingleLine;
use crate::{
    dropdown::{self, Placement},
    icons,
    theme::{px, Theme, RADIUS, ROW, TEXT_BASE, TEXT_SMALL},
};
use gpui::{
    div, prelude::*, AnyElement, App, ClickEvent, Context, Div, Entity, Focusable, FontWeight,
    MouseDownEvent, SharedString, Window,
};

#[cfg(test)]
#[gpui::test]
fn effort_requires_a_chosen_model_with_choices(cx: &mut gpui::TestAppContext) {
    let composer = cx.new(Composer::new);
    composer.update(cx, |composer, _| {
        assert!(!composer.category_enabled(Category::Effort));
        composer.state.runtime.model = Some(Choice {
            id: "model".into(),
            label: "Model".into(),
        });
        composer.state.models = Some(vec![super::ModelChoice {
            id: "model".into(),
            label: "Model".into(),
            selection: None,
            notice: None,
            efforts: vec![],
        }]);
        assert!(!composer.category_enabled(Category::Effort));
        composer.state.models.as_mut().unwrap()[0]
            .efforts
            .push(Choice {
                id: "high".into(),
                label: "High".into(),
            });
        assert!(composer.category_enabled(Category::Effort));
    });
}

/// The web caps a list's height at its `--runtime-height`.
const LIST_MAX_HEIGHT: f32 = 480.;

/// Window width below which a runtime list replaces the category panel instead of
/// cascading beside it.
const CASCADE_MIN_WIDTH: f32 = 830.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Agent,
    Model,
    Effort,
}

impl Category {
    const ALL: [Category; 3] = [Category::Agent, Category::Model, Category::Effort];

    fn heading(self) -> &'static str {
        match self {
            Self::Agent => "Agent",
            Self::Model => "Model",
            Self::Effort => "Effort",
        }
    }

    /// The search field's placeholder, as the web writes it.
    pub(super) fn placeholder(self) -> &'static str {
        match self {
            Self::Agent => "Search Agent…",
            Self::Model => "Search models…",
            Self::Effort => "Search Effort…",
        }
    }
}

impl Composer {
    /// The pill, and while it is open, its panel above it.
    pub(super) fn runtime_control(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cascading = window.viewport_size().width >= px(CASCADE_MIN_WIDTH);
        let open = matches!(self.menu, Some(Menu::Runtime(_)));
        let pill = pill(&self.state.runtime, open, theme).on_click(
            cx.listener(|this, _: &ClickEvent, _, cx| this.toggle(Menu::Runtime(None), cx)),
        );
        let menu = open.then(|| self.runtime_panel(theme, cascading, cx));
        dropdown::floating(
            pill,
            menu,
            Placement::Above { end: true },
            px(6.),
            cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_menu(window, cx)),
        )
    }

    fn runtime_panel(&self, theme: Theme, cascading: bool, cx: &mut Context<Self>) -> AnyElement {
        let expanded = match self.menu {
            Some(Menu::Runtime(category)) => category,
            _ => None,
        };
        if let Some(category) = expanded {
            // A direct shortcut still opens the list while its category row is hidden.
            if !cascading || (self.direct_runtime && !self.category_enabled(category)) {
                return self.submenu(category, theme, true, cx);
            }
        }
        let mut panel = dropdown::surface(theme);
        for category in Category::ALL {
            if category == Category::Effort && !self.category_enabled(category) {
                continue;
            }
            let is_open = expanded == Some(category);
            let row = category_row(
                category,
                self.category_value(category),
                is_open,
                self.category_enabled(category),
                cascading,
                theme,
                cx,
            );
            panel = panel.child(row);
        }
        panel = panel
            .child(advanced_row(theme, cx))
            .children(self.preference_error(false).map(|message| {
                div()
                    .m(px(8.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(theme.danger)
                    .child(message)
            }));
        let submenu = expanded.map(|category| self.submenu(category, theme, false, cx));
        dropdown::beside(panel, submenu, Placement::Left, px(4.))
    }

    /// Show the effort row only for a model that offers choices. Before the
    /// catalog loads, keep the row for a model with a saved effort.
    fn category_enabled(&self, category: Category) -> bool {
        match category {
            Category::Effort => self
                .state
                .runtime
                .model
                .as_ref()
                .is_some_and(|model| match &self.state.models {
                    None => self
                        .state
                        .runtime
                        .effort
                        .as_ref()
                        .is_some_and(|effort| !effort.id.is_empty()),
                    Some(models) => models
                        .iter()
                        .find(|candidate| {
                            candidate.id == model.id
                                && candidate.provider() == self.state.runtime.provider
                        })
                        .is_some_and(|candidate| !candidate.efforts.is_empty()),
                }),
            Category::Agent | Category::Model => true,
        }
    }

    /// The text a category row shows at its right edge.
    fn category_value(&self, category: Category) -> String {
        let view = &self.state.runtime;
        match category {
            Category::Agent => view
                .agent
                .as_ref()
                .map(|agent| agent.label.clone())
                .unwrap_or_default(),
            Category::Model => view
                .model
                .as_ref()
                .and_then(|model| {
                    self.state
                        .models
                        .iter()
                        .flatten()
                        .find(|candidate| {
                            candidate.id == model.id && candidate.provider() == view.provider
                        })
                        .map(|candidate| candidate.label.as_str())
                        .or_else(|| (model.label != model.id).then_some(model.label.as_str()))
                })
                .filter(|label| !label.is_empty())
                .map(|label| qualified_model(provider_label(&view.provider), label))
                .unwrap_or_else(|| "Choose a model".to_owned()),
            Category::Effort => view
                .effort
                .as_ref()
                .filter(|effort| !effort.id.is_empty())
                .map(|effort| effort.label.clone())
                .unwrap_or_default(),
        }
    }

    fn submenu(
        &self,
        category: Category,
        theme: Theme,
        back: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chosen = self.chosen_id(category);
        let rows = self.visible_choices(category, cx);
        let mut panel = dropdown::surface(theme)
            .id("runtime-options")
            .debug_selector(|| "runtime-options".into())
            .max_h(px(LIST_MAX_HEIGHT))
            .overflow_y_scroll();
        if back {
            panel = panel.child(back_row(theme, cx));
        }
        panel = panel.child(search_field(&self.search, theme));
        let searching = !self.search.read(cx).text().trim().is_empty();
        let favorites =
            category == Category::Model && self.model_provider.as_deref() == Some("Favorites");
        if rows.is_empty() && (searching || favorites || category != Category::Model) {
            panel = panel.child(
                div()
                    .py(px(32.))
                    .text_center()
                    .text_size(px(13.))
                    .text_color(theme.muted)
                    .child(if favorites && !searching {
                        "No favorites yet. Press Ctrl+D on a model to add it."
                    } else {
                        "No results found."
                    }),
            );
        }
        for (index, choice) in rows.into_iter().enumerate() {
            let label = match category {
                Category::Model if !self.search.read(cx).text().trim().is_empty() => {
                    let provider = choice
                        .id
                        .split_once('/')
                        .map_or("", |(provider, _)| provider);
                    qualified_model(provider_label(provider), &choice.label)
                }
                Category::Model => choice.label.clone(),
                Category::Agent | Category::Effort => choice.label.clone(),
            };
            let is_chosen = chosen.as_deref() == Some(choice.id.as_str());
            let notice = match category {
                Category::Model => self
                    .state
                    .models
                    .iter()
                    .flatten()
                    .find(|model| model.key() == choice.id)
                    .and_then(|model| model.notice.clone()),
                Category::Agent | Category::Effort => None,
            };
            let favorite_error = self.favorite_error.as_ref().and_then(|(key, message)| {
                (category == Category::Model && key == &choice.id).then_some(*message)
            });
            panel = panel.child(option_row(
                category,
                index,
                choice.id,
                label,
                is_chosen,
                self.highlighted == index,
                notice,
                favorite_error,
                theme,
                cx,
            ));
        }
        if category == Category::Model {
            div()
                .flex()
                .w(px(360.))
                .h(px(392.))
                .rounded(px(crate::theme::MENU_RADIUS))
                .border_1()
                .border_color(theme.line_strong)
                .bg(theme.panel)
                .overflow_hidden()
                .child(self.provider_strip(theme, cx))
                .child(panel.flex_1().min_w(px(0.)).border_0())
                .into_any_element()
        } else {
            panel.into_any_element()
        }
    }

    pub(super) fn model_groups(&self) -> Vec<String> {
        let mut providers: Vec<_> = self
            .state
            .models
            .iter()
            .flatten()
            .map(|model| model.provider().to_owned())
            .collect();
        providers.sort();
        providers.dedup();
        providers.retain(|provider| provider != "Pools");
        let mut groups = vec!["Favorites".to_owned()];
        groups.extend(providers);
        if self
            .state
            .models
            .iter()
            .flatten()
            .any(|model| model.provider() == "Pools")
        {
            groups.push("Pools".into());
        }
        groups
    }

    fn provider_strip(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut strip = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(6.))
            .border_r_1()
            .border_color(theme.line);
        for provider in self.model_groups() {
            let selected = self.model_provider.as_deref() == Some(provider.as_str())
                && self.search.read(cx).text().trim().is_empty();
            let color = if selected {
                theme.text
            } else {
                theme.secondary
            };
            let logo = match provider.as_str() {
                "Favorites" => icons::icon(icons::STAR, px(16.), color).into_any_element(),
                "Pools" => icons::icon(icons::LAYERS, px(16.), color).into_any_element(),
                _ => gpui::svg()
                    .path(SharedString::from(format!("providers/{provider}.svg")))
                    .size(px(18.))
                    .text_color(color)
                    .into_any_element(),
            };
            strip = strip.child(
                div()
                    .id(SharedString::from(format!("provider-{provider}")))
                    .size(px(32.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.))
                    .text_color(theme.secondary)
                    .when(selected, |row| {
                        row.bg(theme.selected).text_color(theme.text)
                    })
                    .hover(|style| style.bg(theme.hover))
                    .cursor_pointer()
                    .child(logo)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.favorite_error = None;
                        this.model_provider = Some(provider.clone());
                        this.highlighted = 0;
                        this.search.update(cx, |search, cx| search.set_text("", cx));
                        window.focus(&this.search.read(cx).focus_handle(cx));
                        cx.notify();
                    })),
            );
        }
        strip.into_any_element()
    }

    fn chosen_id(&self, category: Category) -> Option<String> {
        let view: &RuntimeView = &self.state.runtime;
        let chosen = match category {
            Category::Agent => &view.agent,
            Category::Model => &view.model,
            Category::Effort => &view.effort,
        };
        chosen.as_ref().map(|choice| {
            if category == Category::Model {
                qualified_model(&view.provider, &choice.id)
            } else {
                choice.id.clone()
            }
        })
    }

    /// The rows a list shows: the ones its search and provider selection match.
    /// The model search also matches the provider and the model id, as the web does.
    pub(super) fn visible_choices(&self, category: Category, cx: &App) -> Vec<Choice> {
        let query = self.search.read(cx).text().trim().to_lowercase();
        let rows: Vec<Choice> = match category {
            Category::Agent => self.state.agents.clone().unwrap_or_default(),
            Category::Model => self
                .state
                .models
                .iter()
                .flatten()
                .filter(|model| {
                    !query.is_empty()
                        || self.model_provider.as_deref().is_none_or(|provider| {
                            if provider == "Favorites" {
                                self.favorite_models.contains(&model.key())
                            } else {
                                provider == model.provider()
                            }
                        })
                })
                .map(|model| Choice {
                    id: model.key(),
                    label: model.label.clone(),
                })
                .collect(),
            Category::Effort => self
                .state
                .runtime
                .model
                .as_ref()
                .and_then(|model| {
                    self.state.models.as_ref()?.iter().find(|candidate| {
                        candidate.id == model.id
                            && candidate.provider() == self.state.runtime.provider
                    })
                })
                .map(|model| model.efforts.clone())
                .unwrap_or_default(),
        };
        rows.into_iter()
            .filter(|row| {
                query.is_empty()
                    || row.label.to_lowercase().contains(&query)
                    || (category == Category::Model && row.id.to_lowercase().contains(&query))
            })
            .collect()
    }
}

/// The closed pill reads `agent | model | effort` on the raised fill. A part that has no value is
/// left out with its separator, and so is an effort that would only say Default or Unavailable.
/// Open, the model names its provider.
fn pill(view: &RuntimeView, open: bool, theme: Theme) -> crate::motion::Feedback {
    let [agent, model, effort] = pill_parts(view, open);
    let parts = [
        agent.map(|label| (label, theme.secondary)),
        model.map(|label| (label, theme.text)),
        effort.map(|label| (label, theme.muted)),
    ];
    let mut row = crate::motion::feedback(
        div().id("composer-runtime"),
        if open { theme.selected } else { theme.raised },
        theme.selected,
        theme.selected,
        theme.motion,
    )
    .focus_outline(theme.secondary)
    .focus_outline_style(2., -2., ROW / 2.)
    .flex()
    .flex_row()
    .min_w_0()
    .items_center()
    .gap(px(6.))
    .h(px(ROW))
    .px(px(10.))
    .rounded_full()
    .text_size(px(TEXT_SMALL))
    .font_weight(FontWeight(450.))
    .line_height(px(16.))
    .whitespace_nowrap()
    .cursor_pointer();
    for (index, (label, color)) in parts.into_iter().flatten().enumerate() {
        if index > 0 {
            row = row.child(div().flex_none().text_color(theme.line_strong).child("|"));
        }
        row = row.child(div().min_w_0().truncate().text_color(color).child(label));
    }
    row.child(div().flex_none().flex().child(icons::icon(
        icons::CHEVRON_DOWN,
        px(12.),
        theme.muted,
    )))
}

/// The pill's agent, model and effort labels; a part with nothing worth saying is `None`.
pub(super) fn pill_parts(view: &RuntimeView, open: bool) -> [Option<String>; 3] {
    let model = view.model.as_ref().map(|model| {
        if open && !view.provider.is_empty() {
            qualified_model(provider_label(&view.provider), &model.label)
        } else {
            model.label.clone()
        }
    });
    [
        view.agent
            .as_ref()
            .map(|agent| agent.label.clone())
            .filter(|label| !label.is_empty()),
        model.filter(|label| !label.is_empty() && !label.ends_with('/')),
        view.effort
            .as_ref()
            .filter(|effort| !matches!(effort.label.as_str(), "Default" | "Unavailable"))
            .map(|effort| effort.label.clone()),
    ]
}

/// A category row: its name, its current value at the right, and a chevron
/// that points at the list it opens.
fn category_row(
    category: Category,
    value: String,
    expanded: bool,
    enabled: bool,
    cascading: bool,
    theme: Theme,
    cx: &mut Context<Composer>,
) -> impl IntoElement {
    crate::motion::feedback(
        div().id(SharedString::from(format!(
            "runtime-{}",
            category.heading()
        ))),
        if expanded {
            theme.selected
        } else {
            gpui::transparent_black()
        },
        theme.selected,
        theme.selected,
        theme.motion,
    )
    .foreground(theme.text, theme.text, theme.text)
    .flex()
    .flex_row()
    .items_center()
    .gap(px(8.))
    .min_w(px(0.))
    .h(px(ROW))
    .px(px(8.))
    .rounded(px(RADIUS))
    .text_size(px(TEXT_BASE))
    .text_color(theme.text)
    .cursor_pointer()
    .line_height(px(18.))
    .when(!enabled, |row| row.opacity(0.5))
    .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
        if *hovered && enabled && cascading {
            this.open_category(category, window, cx);
        }
    }))
    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
        if enabled {
            this.open_category(category, window, cx)
        }
    }))
    .child(div().flex_none().child(category.heading()))
    .child(
        div()
            .flex()
            .flex_grow()
            .min_w(px(0.))
            .items_center()
            .justify_end()
            .gap(px(8.))
            .child(
                div()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.muted)
                    .child(value),
            )
            .child(div().flex_none().child(icons::icon(
                icons::CHEVRON_RIGHT,
                px(14.),
                theme.muted,
            ))),
    )
}

/// One row of a list: the label, and a check on the chosen row. The highlighted
/// row, which the pointer is over or the first one at first, takes the selected fill.
#[allow(clippy::too_many_arguments)]
fn option_row(
    category: Category,
    index: usize,
    id: String,
    label: String,
    chosen: bool,
    highlighted: bool,
    notice: Option<String>,
    favorite_error: Option<&'static str>,
    theme: Theme,
    cx: &mut Context<Composer>,
) -> impl IntoElement {
    crate::motion::feedback(
        div().id(SharedString::from(format!(
            "runtime-{}-option-{index}",
            category.heading()
        ))),
        if highlighted {
            theme.selected
        } else {
            gpui::transparent_black()
        },
        theme.selected,
        theme.selected,
        theme.motion,
    )
    .foreground(theme.text, theme.text, theme.text)
    .flex()
    .flex_row()
    .items_center()
    .gap(px(8.))
    .w_full()
    .min_h(px(32.))
    .px(px(8.))
    .py(px(6.))
    .rounded(px(8.))
    .text_size(px(13.))
    .text_color(theme.text)
    .cursor_pointer()
    .line_height(px(18.))
    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
        if *hovered {
            this.highlight(index, cx);
        }
    }))
    .child(
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .child(div().single_line().child(label))
            .when_some(notice, |column, notice| {
                column.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.secondary)
                        .child(notice),
                )
            })
            .children(favorite_error.map(|message| {
                div()
                    .text_size(px(TEXT_SMALL))
                    .line_height(px(18.))
                    .text_color(theme.danger)
                    .child(message)
            })),
    )
    .when(category == Category::Model && index < 9, |row| {
        row.child(
            div()
                .text_size(px(11.))
                .text_color(theme.muted)
                .child(format!("Ctrl+{}", index + 1)),
        )
    })
    .when(chosen, |row| {
        row.child(icons::icon(icons::CHECK, px(16.), theme.text))
    })
    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
        this.choose_runtime(category, id.clone(), window, cx)
    }))
}

/// The list's search field: a search glyph, then the text, above a rule.
fn search_field(search: &Entity<TextInput>, theme: Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .flex_none()
        .min_h(px(32.))
        .mt(px(2.))
        .mx(px(4.))
        .mb(px(4.))
        .px(px(6.))
        .py(px(4.))
        .border_b_1()
        .border_color(theme.line)
        .text_color(theme.muted)
        .child(icons::icon(icons::SEARCH, px(16.), theme.muted))
        .child(
            // The web sizes the field at `14ch`, so it keeps its width whatever the list is.
            div()
                .flex_none()
                .w(px(104.))
                .text_size(px(13.))
                .line_height(px(20.))
                .text_color(theme.text)
                .child(search.clone()),
        )
}

/// The web's "Advanced model settings" row. A press asks the chat to open its settings dialog.
fn advanced_row(theme: Theme, cx: &mut Context<Composer>) -> impl IntoElement {
    crate::motion::feedback(
        div().id("runtime-advanced"),
        gpui::transparent_black(),
        theme.selected,
        theme.selected,
        theme.motion,
    )
    .mt(px(4.))
    .rounded_bl(px(9.))
    .rounded_br(px(9.))
    .flex()
    .flex_row()
    .items_center()
    .gap(px(8.))
    .min_h(px(32.))
    .px(px(8.))
    .py(px(6.))
    .border_t_1()
    .border_color(theme.line)
    .text_size(px(13.))
    .line_height(px(18.))
    .text_color(theme.text)
    .cursor_pointer()
    .child(div().flex_1().child("Advanced model settings"))
    .child(icons::icon(icons::CHEVRON_RIGHT, px(12.), theme.muted))
    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
        // Keep this menu until the dialog's reads have succeeded.
        cx.emit(ComposerEvent::AdvancedSettings);
        cx.notify();
    }))
}

/// Display names belong in labels; ids still identify catalog rows and favorites.
fn provider_label(provider: &str) -> &str {
    if provider == "Pools" {
        return provider;
    }
    kanto_contracts::providers::inventory::find_provider(provider)
        .map_or("", |provider| provider.label)
}

/// "provider/model", or the model alone while the provider is not known yet.
fn qualified_model(provider: &str, model: &str) -> String {
    if provider.is_empty() {
        model.to_owned()
    } else {
        format!("{provider}/{model}")
    }
}

/// The Back row of a list shown in place of the category panel.
fn back_row(theme: Theme, cx: &mut Context<Composer>) -> impl IntoElement {
    div()
        .id("runtime-back")
        .flex()
        .flex_row()
        .items_center()
        .min_h(px(32.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(8.))
        .text_size(px(13.))
        .text_color(theme.secondary)
        .cursor_pointer()
        .hover(move |style| style.bg(theme.selected))
        .child("\u{2039} Back")
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.favorite_error = None;
            this.menu = Some(Menu::Runtime(None));
            cx.notify();
        }))
}
