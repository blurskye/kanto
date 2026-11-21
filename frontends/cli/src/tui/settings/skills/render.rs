use super::*;
use crate::tui::{
    theme,
    views::shell::fit_text,
    widgets::{self, SettingsRows},
};
use ratatui::{
    layout::Rect,
    style::Modifier,
    text::{Line, Span},
    Frame,
};

pub(in crate::tui) fn draw(
    frame: &mut Frame<'_>,
    area: Rect,
    footer: Rect,
    owner: &Owner,
    no_color: bool,
) {
    let mut rows = SettingsRows::default();
    let hints: &[(&str, u8)] = match &owner.mode {
        Mode::Source(editor) => {
            rows.heading("Install from git URL");
            rows.text("");
            rows.field("Git URL or folder", editor, true, false);
            rows.action_notice(&owner.status);
            &[("Enter preview", 0), ("Esc back", 0)]
        }
        Mode::Choose {
            source,
            found,
            index,
            destination,
        } => {
            let folder = std::path::Path::new(source).is_absolute();
            rows.heading(if folder {
                "Install from folder"
            } else {
                "Install from git URL"
            });
            rows.text("");
            rows.read_only_field(if folder { "Folder" } else { "Git URL" }, source, false);
            if !found.is_empty() {
                let label = destination
                    .as_deref()
                    .map(|id| owner.project_label(id))
                    .filter(|label| !label.is_empty())
                    .unwrap_or_else(|| owner.place_label(SkillScope::Personal));
                rows.row(
                    "Install to",
                    None,
                    widgets::dropdown_value(label, no_color),
                    false,
                    false,
                );
            }
            let count = if found.len() == 1 {
                "1 skill".to_owned()
            } else {
                format!("{} skills", found.len())
            };
            rows.text("");
            rows.notice(&count);
            for (i, item) in found.iter().enumerate() {
                rows.item(
                    &item.name,
                    &item.description,
                    Span::raw(if item.has_scripts { "Has scripts" } else { "" }),
                    i == *index,
                );
                if i == *index {
                    rows.action_notice(&owner.status);
                }
                rows.text("");
            }
            if let Some(item) = found.get(*index) {
                rows.notice(&format!("Files · {}", item.total_files));
                for file in item.files.iter().take(12) {
                    rows.notice(&file.path);
                }
            }
            let mut hints = vec![];
            if found.len() > 1 {
                hints.push(("↑↓ move", 0));
            }
            if !owner.projects.is_empty() && !found.is_empty() {
                hints.push(("←→ change", 1));
                hints.push(("g Global", 1));
            }
            if !found.is_empty() {
                hints.push(("Enter install", 0));
            }
            hints.push(("Esc cancel", 0));
            rows.draw(frame, area, footer, &hints, false, no_color);
            return;
        }
        Mode::Filter { index } => {
            rows.heading("Skills");
            for (i, label) in std::iter::once("All projects")
                .chain(owner.projects.iter().map(|p| p.label.as_str()))
                .enumerate()
            {
                rows.row(label, None, Span::raw(""), i == *index, false);
            }
            &[("↑↓ move", 0), ("Enter select", 0), ("Esc back", 0)]
        }
        Mode::Detail { scope } => {
            rows.heading("Skills");
            let mut actions = vec![("↑↓ move", 0)];
            if let Some(skill) = owner.selected_skill() {
                rows.text("");
                rows.item(
                    &skill.name,
                    &skill.description,
                    widgets::toggle(skill.enabled, no_color),
                    false,
                );
                rows.text("");
                rows.heading("Copies");
                rows.text("");
                for place in [SkillScope::Personal, SkillScope::Project] {
                    for copy in skill.copies.iter().filter(|copy| copy.scope == place) {
                        let selected = copy.scope == *scope;
                        let has_personal =
                            skill.copies.iter().any(|c| c.scope == SkillScope::Personal);
                        let badge = if place == SkillScope::Project && has_personal {
                            overrides_global(selected, no_color)
                        } else {
                            Span::raw("")
                        };
                        rows.row_with_hint(
                            owner.place_label(copy.scope),
                            &copy.path,
                            badge,
                            selected,
                            false,
                        );
                        if selected {
                            if copy.updatable {
                                actions.push(("u update", 1));
                            }
                            actions.push(("d remove", 0));
                            if owner.action_project().is_some()
                                && !skill.copies.iter().any(|c| c.scope == other(copy.scope))
                            {
                                actions.extend([("c copy", 2), ("m move", 2)]);
                            }
                            rows.action_notice(&owner.status);
                        }
                        rows.text("");
                    }
                }
            }
            actions.extend([("e on/off", 2), ("Esc back", 0)]);
            rows.draw(
                frame,
                area,
                footer,
                &actions,
                owner.pending.is_none(),
                no_color,
            );
            return;
        }

        _ => {
            rows.heading("Skills");
            rows.row(
                "",
                None,
                widgets::dropdown_value(owner.filter_label(), no_color),
                false,
                false,
            );
            rows.text("");
            let installed = owner.rows();
            let mut last_group = None;
            for (i, (skill, scope, project)) in installed.iter().enumerate() {
                let group = (*scope, *project);
                if last_group != Some(group) {
                    rows.heading(if *scope == SkillScope::Personal {
                        owner.place_label(*scope)
                    } else {
                        project.map_or("", |id| owner.project_label(id))
                    });
                    last_group = Some(group);
                    rows.text("");
                }
                let selected = i == owner.selected;
                let toggle = widgets::toggle(skill.enabled, no_color);
                let control = if *scope == SkillScope::Project
                    && skill
                        .copies
                        .iter()
                        .any(|copy| copy.scope == SkillScope::Personal)
                {
                    Line::from(vec![
                        overrides_global(selected, no_color),
                        Span::raw(" "),
                        toggle,
                    ])
                } else {
                    Line::from(toggle)
                };
                rows.item(&skill.name, &skill.description, control, selected);
                if selected {
                    rows.action_notice(&owner.status);
                }
                rows.text("");
            }
            if installed.is_empty() {
                if owner.loaded {
                    rows.notice("No skills");
                }
                rows.action_notice(&owner.status);
                &[("i install", 0), ("f filter", 1), ("Esc back", 0)]
            } else if matches!(owner.mode, Mode::Confirm(_)) {
                &[("y remove", 0), ("n cancel", 0)]
            } else {
                &[
                    ("↑↓ move", 0),
                    ("Enter details", 0),
                    ("i install", 0),
                    ("f filter", 1),
                    ("Esc back", 0),
                ]
            }
        }
    };
    rows.draw(
        frame,
        area,
        footer,
        hints,
        owner.pending.is_none(),
        no_color,
    );
}

fn overrides_global(selected: bool, no_color: bool) -> Span<'static> {
    let bg = if selected {
        theme::SELECTED
    } else {
        theme::INPUT
    };
    Span::styled(
        " Overrides global ",
        theme::style(no_color, theme::MUTED, bg).remove_modifier(Modifier::BOLD),
    )
}
