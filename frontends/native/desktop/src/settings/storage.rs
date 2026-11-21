//! Storage & data: the database and attachment files kept on this computer, the memory index, and
//! the usage snapshots this computer keeps. Cleanup previews before it removes anything.

use super::layout::{fact_row, input_at, note, outline_button, run, section, segment};
use crate::composer::input::TextInput;
use crate::icons;
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, ClickEvent, Context, Div, Entity, Render, Window};
use kanto_contracts::data_maintenance::{
    ApplyCleanupRequest, ByteMeasurement, CleanupPreview, CleanupPreviewRequest, CleanupResult,
    SaveRetentionRequest, StorageUsageView, MAX_CLEANUP_ROWS,
};
use kanto_contracts::infrastructure::{InfrastructureSettings, SaveInfrastructureRequest};

/// The retention the daemon accepts, in days.
const RETENTION_DAYS: std::ops::RangeInclusive<u16> = 1..=3650;

/// What a database kind is called on this page.
fn database_kind_label(kind: &str) -> &'static str {
    match kind {
        "postgres" => "PostgreSQL (unsupported)",
        "sqlite" => "SQLite",
        _ => "Unknown",
    }
}

/// Whether the storage is somewhere this app does not support.
fn external_storage(infra: &InfrastructureSettings) -> bool {
    (!infra.storage_kind.is_empty() && infra.storage_kind != "embedded")
        || infra.database_kind != "sqlite"
}

/// One byte measurement, worded the way the web app words it.
fn measured(value: &ByteMeasurement) -> String {
    match value.bytes {
        Some(bytes) => format!(
            "{bytes} bytes{} · observed {} · {}",
            if value.complete {
                ""
            } else {
                " (partial lower bound)"
            },
            value.observed_at,
            value.explanation
        ),
        None => format!("Not measured · {}", value.explanation),
    }
}

fn size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.)
    } else {
        format!("{:.1} MB", bytes as f64 / 1_048_576.)
    }
}

fn storage_fact(title: &'static str, value: String, divider: bool, theme: Theme) -> Div {
    let icon = match title {
        "Database size" => Some(icons::SET_DATA),
        "Attachments" => Some(icons::FOLDER),
        "Memory index" => Some(icons::SET_MEMORY),
        _ => None,
    };
    let mut row = div()
        .min_h(px(49.))
        .px(px(13.))
        .py(px(8.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.))
        .when(divider, |row| row.border_b_1().border_color(theme.line));
    if let Some(icon) = icon {
        row = row.child(
            div()
                .size(px(27.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .bg(theme.raised)
                .child(icons::icon(icon, px(16.), theme.text)),
        );
    }
    row.child(
        div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(div().text_size(px(13.)).child(title))
            .child(note(value, theme)),
    )
}

/// Storage measurements, with maintenance controls under Details.
pub struct StoragePage {
    session: Session,
    infra: Option<InfrastructureSettings>,
    infra_busy: bool,
    infra_error: Option<String>,
    /// A memory index picked here but not saved yet.
    vector_choice: Option<String>,
    usage: Option<StorageUsageView>,
    usage_busy: bool,
    usage_error: Option<String>,
    /// The retention days as typed, until they are saved or discarded.
    days: Entity<TextInput>,
    /// A retention save, a preview or a cleanup is in flight.
    busy: bool,
    preview: Option<CleanupPreview>,
    result: Option<CleanupResult>,
    message: Option<String>,
    details: bool,
}

impl StoragePage {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let days = cx.new(|cx| TextInput::new(cx, "Days", false, false));
        Self {
            session,
            infra: None,
            infra_busy: false,
            infra_error: None,
            vector_choice: None,
            usage: None,
            usage_busy: false,
            usage_error: None,
            days,
            busy: false,
            preview: None,
            result: None,
            message: None,
            details: false,
        }
    }

    /// Reads the storage settings each time the page opens. Unsaved edits stay.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        self.load_infrastructure(cx);
        self.measure_usage(cx);
    }

    fn load_infrastructure(&mut self, cx: &mut Context<Self>) {
        if self.infra_busy {
            return;
        }
        self.infra_busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .load_infrastructure_settings()
                    .await
                    .map_err(|error| error.to_string())
            },
            |page, result, cx| {
                page.infra_busy = false;
                match result {
                    Ok(settings) => {
                        page.infra = Some(settings);
                        page.infra_error = None;
                    }
                    Err(error) => {
                        page.infra_error =
                            Some(format!("Couldn't read the storage settings: {error}"))
                    }
                }
                cx.notify();
            },
        );
    }

    /// Saves the memory index picked on this page, under the revision it was read at.
    fn save_memory_index(&mut self, cx: &mut Context<Self>) {
        let (Some(settings), Some(choice)) = (self.infra.as_ref(), self.vector_choice.clone())
        else {
            return;
        };
        if self.infra_busy {
            return;
        }
        self.infra_busy = true;
        self.infra_error = None;
        let request = SaveInfrastructureRequest {
            expected_revision: settings.revision,
            storage_kind: settings.storage_kind.clone(),
            storage_path: settings.storage_path.clone(),
            vector_kind: choice,
        };
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .save_infrastructure_settings(request)
                    .await
                    .map_err(|error| error.to_string())
            },
            |page, result, cx| {
                page.infra_busy = false;
                match result {
                    Ok(settings) => {
                        page.infra = Some(settings);
                        page.vector_choice = None;
                    }
                    Err(error) => {
                        page.infra_error = Some(format!(
                            "Couldn't save the memory index: {error}. Check the saved setting before saving again."
                        ))
                    }
                }
                cx.notify();
            },
        );
    }

    /// Reads usage, retention and the cleanup status of this computer's data.
    fn measure_usage(&mut self, cx: &mut Context<Self>) {
        if self.usage_busy {
            return;
        }
        self.usage_busy = true;
        self.usage_error = None;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .storage_usage()
                    .await
                    .map_err(|error| error.to_string())
            },
            |page, result, cx| {
                page.usage_busy = false;
                match result {
                    Ok(usage) => {
                        // A retention value being typed stays; a saved one is shown.
                        let shown = page
                            .usage
                            .as_ref()
                            .map(|usage| usage.retention.usage_cache_days.to_string());
                        let typed = page.days.read(cx).text().to_owned();
                        if shown.as_deref().is_none_or(|shown| shown == typed) {
                            let days = usage.retention.usage_cache_days.to_string();
                            page.days.update(cx, |input, cx| input.set_text(&days, cx));
                        }
                        page.usage = Some(usage);
                    }
                    Err(error) => {
                        page.usage_error = Some(format!("Couldn't measure usage: {error}"))
                    }
                }
                cx.notify();
            },
        );
    }

    fn save_retention(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(revision) = self.usage.as_ref().map(|usage| usage.retention.revision) else {
            return;
        };
        let typed = self.days.read(cx).text().trim().to_owned();
        let days = match typed.parse::<u16>() {
            Ok(days) if RETENTION_DAYS.contains(&days) => days,
            _ => {
                self.message = Some("Enter 1–3650 days; your input was kept.".to_owned());
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.message = None;
        let request = SaveRetentionRequest {
            expected_revision: revision,
            usage_cache_days: days,
        };
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .save_retention(request)
                    .await
                    .map_err(|error| error.to_string())
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(policy) => {
                        if let Some(usage) = page.usage.as_mut() {
                            usage.retention = policy;
                        }
                        page.message = Some("Retention saved.".to_owned());
                    }
                    Err(error) => page.message = Some(format!("Couldn't save retention: {error}")),
                }
                cx.notify();
            },
        );
    }

    /// Puts the saved retention back into the field, dropping the typed value.
    fn discard_retention(&mut self, cx: &mut Context<Self>) {
        let Some(saved) = self
            .usage
            .as_ref()
            .map(|usage| usage.retention.usage_cache_days.to_string())
        else {
            return;
        };
        self.days.update(cx, |input, cx| input.set_text(&saved, cx));
        self.message = None;
        cx.notify();
    }

    /// Previews the cache rows a cleanup would remove. Nothing is removed yet.
    fn preview_cleanup(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(revision) = self.usage.as_ref().map(|usage| usage.retention.revision) else {
            return;
        };
        self.busy = true;
        self.message = None;
        self.result = None;
        let request = CleanupPreviewRequest {
            expected_retention_revision: revision,
            max_rows: MAX_CLEANUP_ROWS,
        };
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .preview_cleanup(request)
                    .await
                    .map_err(|error| error.to_string())
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(preview) => page.preview = Some(preview),
                    Err(error) => {
                        page.message = Some(format!("Couldn't preview the cleanup: {error}"))
                    }
                }
                cx.notify();
            },
        );
    }

    /// Removes the rows of the previewed cleanup.
    fn apply_cleanup(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(preview) = self.preview.as_ref() else {
            return;
        };
        if preview.candidate_rows == 0 {
            return;
        }
        self.busy = true;
        self.message = None;
        let request = ApplyCleanupRequest {
            preview_id: preview.id.clone(),
            expected_revision: preview.revision,
        };
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .apply_cleanup(request)
                    .await
                    .map_err(|error| error.to_string())
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(outcome) => {
                        page.preview = None;
                        page.result = Some(outcome);
                    }
                    Err(error) => {
                        page.message = Some(format!("Couldn't apply the cleanup: {error}"))
                    }
                }
                cx.notify();
            },
        );
    }

    /// Drops the previewed cleanup without removing anything.
    fn cancel_cleanup(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(preview) = self.preview.as_ref() else {
            return;
        };
        self.busy = true;
        self.message = None;
        let request = ApplyCleanupRequest {
            preview_id: preview.id.clone(),
            expected_revision: preview.revision,
        };
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .cancel_cleanup(request)
                    .await
                    .map_err(|error| error.to_string())
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(outcome) => {
                        page.preview = None;
                        page.result = Some(outcome);
                    }
                    Err(error) => {
                        page.message = Some(format!("Couldn't cancel the preview: {error}"))
                    }
                }
                cx.notify();
            },
        );
    }

    fn storage_view(
        &self,
        infra: &InfrastructureSettings,
        cx: &mut Context<Self>,
        theme: Theme,
    ) -> Div {
        let managed = infra.vector_source == "environment";
        let external = external_storage(infra);
        let changeable = !managed && !external;
        let shown = self
            .vector_choice
            .clone()
            .unwrap_or_else(|| infra.vector_kind.clone());
        let pick = cx.listener(|this, _: &ClickEvent, _, cx| {
            this.vector_choice = Some("edge".to_owned());
            cx.notify();
        });
        let memory = segment(
            ("storage-memory", 0_usize),
            "On this computer",
            shown == "edge",
            theme,
        );
        let memory = if changeable {
            memory.on_click(pick)
        } else {
            memory
        };
        let hint = if managed {
            "Set outside Kanto."
        } else {
            "Stored on this computer. Memory is turned on in Context & memory."
        };
        let dirty = self
            .vector_choice
            .as_deref()
            .is_some_and(|choice| choice != infra.vector_kind);
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(fact_row(
                "Database",
                "Sizes are under Usage & retention.",
                note(
                    format!(
                        "{} · {}",
                        database_kind_label(&infra.database_kind),
                        infra.database_source
                    ),
                    theme,
                ),
                theme,
            ))
            .child(fact_row(
                "Attachment files",
                "Moving this folder isn't available yet.",
                note(infra.storage_path.clone(), theme),
                theme,
            ))
            .child(fact_row(
                "Cache",
                "Only cached usage data is cleaned up here.",
                note("Cleanup preview below", theme),
                theme,
            ))
            .child(fact_row("Memory index", hint, memory, theme));
        if external {
            body = body.child(note(
                "This machine uses external storage, which Kanto doesn't support. Export your data before changing it.",
                theme,
            ));
        }
        if infra.restart_required {
            body = body.child(note("Restart the server to apply this.", theme));
        }
        if shown != "edge" {
            body = body.child(note(
                "This memory index isn't supported. Choose On this computer to keep using local memory. Nothing is deleted.",
                theme,
            ));
        }
        if dirty {
            let save = cx.listener(|this, _: &ClickEvent, _, cx| this.save_memory_index(cx));
            let discard = cx.listener(|this, _: &ClickEvent, _, cx| {
                this.vector_choice = None;
                cx.notify();
            });
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .child(
                        outline_button("storage-memory-save", "Save memory index", theme)
                            .on_click(save),
                    )
                    .child(
                        outline_button(
                            "storage-memory-discard",
                            "Discard memory index change",
                            theme,
                        )
                        .on_click(discard),
                    ),
            );
        }
        body
    }

    fn usage_view(&self, cx: &mut Context<Self>, theme: Theme) -> impl IntoElement {
        let measure = cx.listener(|this, _: &ClickEvent, _, cx| this.measure_usage(cx));
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(note("Measuring needs administrator access.", theme))
            .child(div().flex().flex_row().child(
                outline_button("storage-measure", "Measure usage", theme).on_click(measure),
            ));
        if let Some(error) = &self.usage_error {
            body = body.child(note(error.clone(), theme));
        }
        if let Some(usage) = &self.usage {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(note(
                        format!("Database · {}", measured(&usage.sqlite)),
                        theme,
                    ))
                    .child(note(
                        format!("Write-ahead log · {}", measured(&usage.wal)),
                        theme,
                    ))
                    .child(note(
                        format!("Shared memory · {}", measured(&usage.shared_memory)),
                        theme,
                    ))
                    .child(note(
                        format!("Local files · {}", measured(&usage.local_files)),
                        theme,
                    ))
                    .child(note(
                        format!(
                            "Attachments · {} attachments · {} bytes stored · {} saved items",
                            usage.attachment_count,
                            usage.attachment_stored_bytes,
                            usage.saved_count
                        ),
                        theme,
                    )),
            );
            let save_retention = cx.listener(|this, _: &ClickEvent, _, cx| this.save_retention(cx));
            let discard_retention =
                cx.listener(|this, _: &ClickEvent, _, cx| this.discard_retention(cx));
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(theme.secondary)
                            .child("Keep usage snapshots for (days)"),
                    )
                    .child(input_at(self.days.clone(), theme, 160.))
                    .child(note(
                        "Cleanup only removes cached usage data, not chats or files.",
                        theme,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.))
                            .child(
                                outline_button("storage-retention-save", "Save retention", theme)
                                    .on_click(save_retention),
                            )
                            .child(
                                outline_button(
                                    "storage-retention-discard",
                                    "Discard retention edit",
                                    theme,
                                )
                                .on_click(discard_retention),
                            ),
                    ),
            );
            for item in &usage.preservation {
                body = body.child(note(format!("• {item}"), theme));
            }
            let preview = cx.listener(|this, _: &ClickEvent, _, cx| this.preview_cleanup(cx));
            body = body.child(div().flex().flex_row().child(
                outline_button("storage-preview", "Preview cleanup", theme).on_click(preview),
            ));
        }
        if let Some(preview) = &self.preview {
            body = body.child(self.preview_view(preview, cx, theme));
        }
        if let Some(outcome) = &self.result {
            body = body.child(note(
                format!(
                    "{:?} · {} snapshots removed · {} bytes freed",
                    outcome.outcome, outcome.deleted_rows, outcome.deleted_payload_bytes
                ),
                theme,
            ));
        }
        section("Usage & retention", body)
    }

    fn preview_view(&self, preview: &CleanupPreview, cx: &mut Context<Self>, theme: Theme) -> Div {
        let apply = cx.listener(|this, _: &ClickEvent, _, cx| this.apply_cleanup(cx));
        let cancel = cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_cleanup(cx));
        let mut block = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(theme.text)
                    .child("Cleanup preview"),
            )
            .child(note(
                format!(
                    "{} old usage snapshots · {} bytes · expires {}",
                    preview.candidate_rows, preview.candidate_bytes, preview.expires_at
                ),
                theme,
            ));
        if preview.more_available {
            block = block.child(note("More items remain outside this preview.", theme));
        }
        block
            .child(note("The database file may not get smaller.", theme))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(6.))
                    .child(
                        outline_button("storage-cleanup-cancel", "Cancel preview", theme)
                            .on_click(cancel),
                    )
                    .child(
                        outline_button("storage-cleanup-apply", "Apply this cleanup", theme)
                            .when(preview.candidate_rows == 0, |button| button.opacity(0.5))
                            .on_click(apply),
                    ),
            )
    }
}

impl Render for StoragePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let mut page = div().flex().flex_col().gap(px(28.));
        if let Some(error) = &self.infra_error {
            page = page.child(note(error.clone(), theme));
        }
        match &self.infra {
            Some(infra) => {
                let mut rows = div()
                    .flex()
                    .flex_col()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(theme.line)
                    .bg(theme.panel)
                    .overflow_hidden();
                let database = self
                    .usage
                    .as_ref()
                    .map(|usage| {
                        let measurements = [&usage.sqlite, &usage.wal, &usage.shared_memory];
                        if measurements.iter().all(|value| value.bytes.is_some()) {
                            let bytes = measurements.iter().filter_map(|value| value.bytes).sum();
                            format!(
                                "{}{}",
                                if measurements.iter().all(|value| value.complete) {
                                    ""
                                } else {
                                    "At least "
                                },
                                size(bytes)
                            )
                        } else {
                            "Not measured".to_owned()
                        }
                    })
                    .unwrap_or_else(|| {
                        if self.usage_busy {
                            "Measuring…"
                        } else {
                            "Not measured"
                        }
                        .to_owned()
                    });
                rows = rows
                    .child(storage_fact("Database size", database, true, theme))
                    .child(storage_fact(
                        "Attachments",
                        infra.storage_path.clone(),
                        true,
                        theme,
                    ))
                    .child(storage_fact(
                        "Memory index",
                        if infra.vector_kind == "edge" {
                            "Local"
                        } else {
                            "Unsupported"
                        }
                        .to_owned(),
                        true,
                        theme,
                    ));
                if let Some(usage) = &self.usage {
                    rows = rows
                        .child(storage_fact(
                            "Files",
                            usage
                                .local_files
                                .bytes
                                .map(|bytes| {
                                    format!(
                                        "{}{}",
                                        if usage.local_files.complete {
                                            ""
                                        } else {
                                            "At least "
                                        },
                                        size(bytes)
                                    )
                                })
                                .unwrap_or_else(|| "Not measured".to_owned()),
                            true,
                            theme,
                        ))
                        .child(storage_fact(
                            "Saved items",
                            format!("{}", usage.saved_count),
                            false,
                            theme,
                        ));
                }
                page = page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(note("Storage", theme))
                        .child(rows),
                );
                if let Some(usage) = &self.usage {
                    page = page.child(note(
                        format!(
                            "Provider usage is kept for {} days and cleaned up automatically.",
                            usage.retention.usage_cache_days
                        ),
                        theme,
                    ));
                }
                if external_storage(infra) {
                    page = page.child(note("This machine uses external storage, which Kanto doesn't support. Export your data before changing it.", theme));
                }
            }
            None if self.infra_busy => page = page.child(note("Loading…", theme)),
            None => {}
        }
        if let Some(error) = &self.usage_error {
            page = page.child(note(error.clone(), theme));
        }
        page = page.child(
            div().child(
                outline_button(
                    "storage-details",
                    if self.details {
                        "Hide details"
                    } else {
                        "Details"
                    },
                    theme,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.details = !this.details;
                    cx.notify();
                })),
            ),
        );
        if self.details {
            if let Some(infra) = &self.infra {
                page = page.child(self.storage_view(infra, cx, theme));
            }
            page = page.child(self.usage_view(cx, theme));
        }
        if let Some(message) = &self.message {
            page = page.child(note(message.clone(), theme));
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::size;

    #[test]
    fn storage_sizes_use_readable_units_without_losing_small_values() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(1023), "1023 B");
        assert_eq!(size(1024), "1 KB");
        assert_eq!(size(1536), "2 KB");
        assert_eq!(size(1_114_112), "1.1 MB");
    }
}
