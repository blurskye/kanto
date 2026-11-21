//! The composer's project picker uses directory identities returned by the runtime.
use super::{Composer, ComposerEvent, Menu};
use crate::{
    dropdown::{self, Placement},
    icons,
    single_line::SingleLine,
    theme::{px, Theme, RADIUS, TEXT_SMALL},
};
use gpui::{
    canvas, div, prelude::*, AnyElement, App, ClickEvent, Context, MouseDownEvent, SharedString,
    TextRun,
};
use kanto_contracts::projects::ProjectTarget;
use unicode_segmentation::UnicodeSegmentation;

/// The strip's project label: the project's name, or "No project".
pub(super) fn project_label(project: Option<&str>) -> &str {
    project.unwrap_or("No project")
}

/// A quiet 24px trigger in the strip under the card; it lights while hovered or open.
pub(super) fn strip_trigger(id: &'static str, open: bool, theme: Theme) -> crate::motion::Feedback {
    crate::motion::feedback(
        div().id(id),
        if open {
            theme.hover
        } else {
            gpui::transparent_black()
        },
        theme.hover,
        theme.hover,
        theme.motion,
    )
    .foreground(
        if open { theme.text } else { theme.secondary },
        theme.text,
        theme.text,
    )
    .flex()
    .items_center()
    .gap(px(6.))
    .min_w(px(0.))
    .max_w_full()
    .h(px(24.))
    .px(px(6.))
    .rounded(px(RADIUS))
    .text_size(px(TEXT_SMALL))
    .line_height(px(16.))
    .whitespace_nowrap()
    .cursor_pointer()
}

impl Composer {
    pub(super) fn project_control(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let open = self.menu == Some(Menu::Project);
        let trigger = strip_trigger("composer-project", open, theme)
            .cursor_pointer()
            .child(icons::icon(icons::FOLDER, px(13.), theme.muted))
            .child(
                div()
                    .min_w(px(0.))
                    .single_line()
                    .child(project_label(self.state.project.as_deref()).to_owned()),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                if this.menu == Some(Menu::Project) {
                    this.close_menu(window, cx);
                } else {
                    this.choose_project(window, cx);
                }
            }));
        let menu = open.then(|| {
            let mut panel = dropdown::surface(theme)
                .w(px(360.))
                .max_h(px(480.))
                .child(dropdown::search(self.search.clone(), theme));
            if let Some(message) = self.project_error {
                panel = panel.child(
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.danger)
                        .child(message),
                );
            }
            for (index, choice) in self.project_choices(cx).into_iter().enumerate() {
                let chosen = match &choice.target {
                    ProjectTarget::Default => self.state.project_id.is_none(),
                    _ => choice.record.is_some() && choice.record == self.state.project_id,
                };
                let icon = match choice.target {
                    ProjectTarget::Default => icons::AGENT,
                    _ => icons::FOLDER,
                };
                let target = choice.target;
                panel = panel.child(
                    dropdown::row(SharedString::from(format!("project-choice-{index}")), theme)
                        .when(index == self.highlighted, |row| row.bg(theme.hover))
                        .child(dropdown::row_icon(icon, theme))
                        .child(
                            dropdown::label(choice.name, None, theme)
                                .items_center()
                                .children(choice.hint.map(|path| path_hint(path, theme))),
                        )
                        .when(chosen, |row| row.child(dropdown::row_check(theme)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.request_project(target.clone(), cx);
                        })),
                );
            }
            panel.into_any_element()
        });
        dropdown::floating(
            trigger,
            menu,
            Placement::Above { end: false },
            px(5.),
            cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_menu(window, cx)),
        )
    }

    pub(super) fn project_choices(&self, cx: &App) -> Vec<ProjectChoice> {
        let query = self.search.read(cx).text().trim().to_lowercase();
        let mut rows = vec![ProjectChoice {
            name: "Let the agent pick".to_owned(),
            hint: None,
            record: None,
            target: ProjectTarget::Default,
        }];
        rows.extend(
            self.state
                .projects
                .iter()
                .flatten()
                .map(|project| ProjectChoice {
                    name: project.label.clone(),
                    hint: Some(home_relative(&project.path)),
                    record: project.record_id,
                    target: ProjectTarget::Registered(project.id.clone()),
                }),
        );
        rows.into_iter()
            .filter(|row| {
                row.name.to_lowercase().contains(&query)
                    || row
                        .hint
                        .as_deref()
                        .is_some_and(|hint| hint.to_lowercase().contains(&query))
            })
            .collect()
    }

    pub(super) fn submit_project(&mut self, cx: &mut Context<Self>) {
        if let Some(choice) = self.project_choices(cx).into_iter().nth(self.highlighted) {
            self.request_project(choice.target, cx);
        }
    }

    fn request_project(&mut self, target: ProjectTarget, cx: &mut Context<Self>) {
        self.project_error = None;
        cx.emit(ComposerEvent::Project(target));
        cx.notify();
    }

    pub(crate) fn project_selected(&mut self, cx: &mut Context<Self>) {
        self.project_error = None;
        if self.menu == Some(Menu::Project) {
            self.menu = None;
            self.focus_input = true;
            cx.notify();
        }
    }
}

/// One row of the project picker: the name, the folder as a quieter hint, and what picking it
/// asks the runtime for.
pub(super) struct ProjectChoice {
    pub name: String,
    pub hint: Option<String>,
    /// The saved project this folder belongs to, if any.
    pub record: Option<i64>,
    pub target: ProjectTarget,
}

/// Fit the path to the space left by the name and check, keeping the end of the path.
fn path_hint(path: String, theme: Theme) -> impl IntoElement {
    let path: SharedString = path.replace(['\n', '\r'], " ").into();
    canvas(
        move |bounds, window, _| {
            let font = window.text_style().font();
            let shape = |text: SharedString| {
                let run = TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color: theme.muted,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window
                    .text_system()
                    .shape_line(text, px(TEXT_SMALL), &[run], None)
            };
            let full = shape(path.clone());
            let width = bounds.size.width;
            if full.width <= width {
                return Some(full);
            }
            let ellipsis = shape("…".into());
            if ellipsis.width > width {
                return None;
            }
            let offsets: Vec<_> = path
                .grapheme_indices(true)
                .map(|(index, _)| index)
                .collect();
            let tail = |offset| shape(format!("…{}", &path[offset..]).into());
            let first_fit = offsets.partition_point(|&offset| tail(offset).width > width);
            Some(
                offsets
                    .get(first_fit)
                    .map_or(ellipsis, |&offset| tail(offset)),
            )
        },
        |bounds, line, window, cx| {
            if let Some(line) = line {
                line.paint(bounds.origin, bounds.size.height, window, cx)
                    .ok();
            }
        },
    )
    .flex_1()
    .min_w_0()
    .h(px(TEXT_SMALL * crate::theme::LINE_HEIGHT))
}

/// Shows a path under a home folder as `~/…`, as the web picker does. The app has no home path
/// from the machine, so it reads the usual home roots.
fn home_relative(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("/root/") {
        return format!("~/{rest}");
    }
    for root in ["/home/", "/Users/"] {
        if let Some((user, rest)) = path
            .strip_prefix(root)
            .and_then(|tail| tail.split_once('/'))
        {
            if !user.is_empty() {
                return format!("~/{rest}");
            }
        }
    }
    path.to_owned()
}

#[cfg(test)]
mod tests {
    use super::{home_relative, project_label};

    #[test]
    fn the_strip_names_the_project_or_says_there_is_none() {
        assert_eq!(project_label(Some("kanto")), "kanto");
        assert_eq!(project_label(None), "No project");
    }

    #[test]
    fn home_paths_read_as_tilde() {
        assert_eq!(home_relative("/home/me/dev/kanto"), "~/dev/kanto");
        assert_eq!(home_relative("/Users/me/kanto"), "~/kanto");
        assert_eq!(home_relative("/root/work"), "~/work");
        assert_eq!(home_relative("/srv/kanto"), "/srv/kanto");
        assert_eq!(home_relative("/home/me"), "/home/me");
    }
}
