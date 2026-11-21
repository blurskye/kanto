use super::*;
use crate::tui::{theme, widgets::SettingsRows};
use ratatui::{layout::Rect, text::Span, Frame};

const LABELS: [&str; 8] = [
    "Short name",
    "Name",
    "Command",
    "Arguments",
    "Secret names",
    "Project (optional)",
    "Sign-in",
    "Allowed tools",
];

pub(super) fn field_label(index: usize, local: bool) -> &'static str {
    if index == 2 && !local {
        "Address"
    } else {
        LABELS[index]
    }
}

pub(in crate::tui) fn draw(
    frame: &mut Frame<'_>,
    area: Rect,
    footer: Rect,
    owner: &Owner,
    no_color: bool,
) {
    let mut rows = SettingsRows::with_field_columns(area.width.saturating_sub(23).min(44));
    if !owner.form {
        rows.heading("MCP servers");
        rows.text("");
        for (index, view) in owner.page.iter().enumerate() {
            rows.row_with_hint(
                &view.definition.label,
                match &view.definition.transport {
                    McpTransport::Stdio { executable, .. } => executable,
                    McpTransport::StreamableHttp { endpoint, .. } => endpoint,
                },
                Span::raw(if view.enabled { "›" } else { "Off  ›" }),
                owner.server == index,
                false,
            );
            rows.text("");
        }
        if owner.loaded && owner.page.is_empty() {
            rows.notice("No servers");
        }
        let mut hints = Vec::new();
        if !owner.page.is_empty() {
            hints.extend([("↑↓ move", 0), ("Enter edit", 0)]);
        }
        hints.extend([("Ctrl+N add", 0), ("r add remote", 0), ("Esc back", 0)]);
        rows.draw(frame, area, footer, &hints, false, no_color);
        return;
    }

    rows.heading(if owner.view.is_some() {
        "Edit server"
    } else {
        "New server"
    });
    rows.text("");
    for &i in owner.form_fields() {
        let label = field_label(i, owner.local);
        let selected = i == owner.selected;
        if i == 0 && owner.view.is_some() {
            rows.read_only_field(label, owner.fields[i].text(), selected);
        } else if !selected && matches!(i, 4 | 5 | 7) && owner.fields[i].is_empty() {
            rows.row(
                label,
                None,
                Span::styled("–", theme::style(no_color, theme::MUTED, theme::BG)),
                false,
                false,
            );
        } else if i == 4 && !selected {
            let names = shlex::split(owner.fields[i].text()).map(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| entry.split_once('=').map(|(_, secret)| secret))
                    .collect::<Vec<_>>()
                    .join(", ")
            });
            rows.field_preview(
                label,
                names.unwrap_or_default(),
                owner.fields[i].text() != owner.baseline[i],
            );
        } else {
            rows.field(
                label,
                &owner.fields[i],
                selected,
                owner.fields[i].text() != owner.baseline[i],
            );
        }
        if selected {
            rows.action_notice(&owner.status);
        }
        rows.text("");
    }
    if let Some(view) = &owner.view {
        if !view.tools.is_empty() {
            rows.heading("Tools");
            for tool in &view.tools {
                rows.text(&tool.name);
            }
        }
    }
    let mut hints = vec![("↑↓ move", 0), ("Ctrl+S save", 0)];
    if owner.view.is_some() && !owner.dirty() {
        hints.push(("Ctrl+R remove", 1));
    }
    if owner.view.is_some() && !owner.definition_dirty() {
        if owner.selected == 7 {
            hints.push(("Ctrl+G save allowed tools", 1));
        } else {
            hints.extend([("Ctrl+E on/off", 2), ("Ctrl+L find tools", 3)]);
        }
    }
    hints.push(("Esc back", 0));
    if owner.confirm.is_some() {
        hints.clear();
    }
    rows.draw(
        frame,
        area,
        footer,
        &hints,
        owner.confirm.is_none() && owner.pending.is_none(),
        no_color,
    );
    if let Some(operation) = &owner.confirm {
        let remove = matches!(operation, Operation::Remove(_));
        let question = if remove {
            format!(
                "Remove {}? Its tools stop working.",
                owner
                    .view
                    .as_ref()
                    .map(|view| view.definition.label.as_str())
                    .unwrap_or_default()
            )
        } else {
            "Discovery runs the server's command (not sandboxed) or connects over HTTPS.".into()
        };
        let modal = super::super::hub::Modal::Info {
            title: "Confirm".into(),
            lines: vec![question],
        };
        let hint = match (remove, owner.confirm_cancel) {
            (true, false) => "› Remove / Cancel",
            (true, true) => "Remove / › Cancel",
            (false, false) => "› Yes / Cancel",
            (false, true) => "Yes / › Cancel",
        };
        super::super::hub::render::draw_modal(frame, area, &modal, Some(hint), no_color);
    }
}
