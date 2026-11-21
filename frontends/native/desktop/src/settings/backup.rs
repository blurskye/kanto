//! Backup & import: a portable export of agent profiles or one bot's chats, and an import that is
//! previewed before anything is written. Sign-ins, secrets, attachments and saved items are not part
//! of an export.

use super::layout::{
    alert, card, compact_row, compact_section, note, outline_button, run, segment, tall_box,
};
use super::modal::render as modal;
use crate::composer::input::{InputEvent, TextInput};
use crate::dropdown::{self, Placement};
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, ClickEvent, Context, Div, Entity, Render, Subscription, Window};
use kanto_client::bots::BotConnection;
use kanto_contracts::bots::Bot;
use kanto_contracts::data_maintenance::{
    BackupScope, ExportRequest, ImportChoice, ImportDecision, ImportPreview, ImportPreviewRequest,
    ImportResult, PortableBackup, PortableData, MAX_BACKUP_BYTES,
};

/// The largest export the page copies to the clipboard.
const COPY_LIMIT_BYTES: usize = 4 * 1024 * 1024;

/// What an export covers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    AgentProfiles,
    BotChats,
    Shortcuts,
}

/// Reads import text into a preview request. Text over the limit is refused before it is parsed.
fn parse_import(
    text: &str,
    destination: Option<String>,
) -> Result<ImportPreviewRequest, &'static str> {
    if text.len() > MAX_BACKUP_BYTES {
        return Err("The export is over 8 MiB. Choose less to export.");
    }
    let backup: PortableBackup =
        serde_json::from_str(text).map_err(|_| "This isn't a supported Kanto export.")?;
    let destination_bot_id = match &backup.data {
        PortableData::Transcripts(_) => destination.filter(|id| !id.is_empty()),
        PortableData::AgentProfiles(_) => None,
    };
    if matches!(&backup.data, PortableData::Transcripts(_)) && destination_bot_id.is_none() {
        return Err("Choose a bot to import the chats into.");
    }
    Ok(ImportPreviewRequest {
        backup,
        destination_bot_id,
    })
}

/// The backup and import page. Nothing is written until the person confirms a verified preview.
pub struct BackupPage {
    session: Session,
    bots: Vec<Bot>,
    /// The bots have been read at least once, so opening the page reads them again.
    bots_loaded: bool,
    scope: Scope,
    scope_menu: bool,
    importing: bool,
    focus: gpui::FocusHandle,
    focus_pending: bool,
    filename: Option<String>,
    /// The bot whose chats are exported, and the bot imported chats land in.
    bot_id: Option<String>,
    /// The import text the person pastes. Changing it drops the preview of the old text.
    input: Entity<TextInput>,
    _input_changes: Subscription,
    /// The last export, as pretty JSON.
    output: Option<String>,
    /// Confirms that the export was copied.
    notice: Option<String>,
    preview: Option<ImportPreview>,
    decisions: Vec<ImportDecision>,
    shortcut_preview: Option<(
        kanto_client::shortcut_bindings::Bindings,
        kanto_client::shortcut_bindings::Bindings,
        String,
    )>,
    result: Option<ImportResult>,
    /// An import was sent but its outcome is not known. The preview is kept, so checking the
    /// outcome applies nothing new.
    unknown: bool,
    busy: bool,
    /// Problems with reading bots or exporting. Shown beside the export controls.
    export_error: Option<String>,
    /// Problems with checking or importing. Shown beside the import controls.
    import_error: Option<String>,
}

impl BackupPage {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(cx, "Paste an export file", true, false));
        let input_changes =
            cx.subscribe(&input, |this: &mut Self, _input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Changed) && !this.unknown {
                    this.preview = None;
                    this.shortcut_preview = None;
                    cx.notify();
                }
            });
        Self {
            session,
            bots: Vec::new(),
            bots_loaded: false,
            scope: Scope::AgentProfiles,
            scope_menu: false,
            importing: false,
            focus: cx.focus_handle(),
            focus_pending: false,
            filename: None,
            bot_id: None,
            input,
            _input_changes: input_changes,
            output: None,
            notice: None,
            preview: None,
            decisions: Vec::new(),
            shortcut_preview: None,
            result: None,
            unknown: false,
            busy: false,
            export_error: None,
            import_error: None,
        }
    }

    /// Reads the bots again each time the page opens, if they were read before.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        if self.bots_loaded {
            self.load_bots(cx);
        }
    }

    fn load_bots(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.unknown {
            return;
        }
        self.busy = true;
        self.export_error = None;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .bots()
                    .await
                    .map_err(|_| "Couldn't load your bots.".to_owned())
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(bots) => {
                        page.bots = bots;
                        page.bots_loaded = true;
                        // A chosen bot that is no longer owned is no longer chosen.
                        if page
                            .bot_id
                            .as_ref()
                            .is_some_and(|id| !page.bots.iter().any(|bot| &bot.id == id))
                        {
                            page.bot_id = None;
                        }
                    }
                    Err(error) => page.export_error = Some(error),
                }
                cx.notify();
            },
        );
    }

    fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.busy || self.unknown {
            return;
        }
        self.scope = scope;
        self.scope_menu = false;
        if scope == Scope::BotChats && !self.bots_loaded {
            self.load_bots(cx);
        }
        cx.notify();
    }

    fn set_bot(&mut self, id: String, cx: &mut Context<Self>) {
        if self.busy || self.unknown {
            return;
        }
        self.bot_id = Some(id);
        self.preview = None;
        cx.notify();
    }

    /// Exports the chosen scope and keeps it on the page, as pretty JSON.
    fn export(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.unknown {
            return;
        }
        if self.scope == Scope::Shortcuts {
            match super::shortcuts::bindings().and_then(|bindings| {
                serde_json::to_string_pretty(&bindings).map_err(|e| e.to_string())
            }) {
                Ok(text) => {
                    self.output = Some(text);
                    self.save_export(cx);
                }
                Err(error) => self.export_error = Some(error),
            }
            cx.notify();
            return;
        }
        let scope = match self.scope {
            Scope::Shortcuts => unreachable!(),
            Scope::AgentProfiles => BackupScope::AgentProfiles,
            Scope::BotChats => match &self.bot_id {
                Some(bot) if self.bots.iter().any(|known| &known.id == bot) => {
                    BackupScope::BotTranscripts {
                        bot_id: bot.clone(),
                    }
                }
                _ => {
                    self.export_error = Some("Choose a bot to export its chats.".to_owned());
                    cx.notify();
                    return;
                }
            },
        };
        self.busy = true;
        self.export_error = None;
        self.notice = None;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .export_backup(ExportRequest { scope })
                    .await
                    .map_err(|_| "The export didn't finish. Try again.".to_owned())
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(bundle) => match serde_json::to_string_pretty(&bundle) {
                        Ok(text) => {
                            page.output = Some(text);
                            page.preview = None;
                            page.save_export(cx);
                        }
                        Err(_) => {
                            page.export_error =
                                Some("Couldn't create the export. Nothing was copied.".to_owned())
                        }
                    },
                    Err(error) => page.export_error = Some(error),
                }
                cx.notify();
            },
        );
    }

    /// Copies the last export to the clipboard. An export over the copy limit is not copied.
    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(text) = &self.output else {
            return;
        };
        if text.len() > COPY_LIMIT_BYTES {
            return;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
        self.notice = Some("Copied".to_owned());
        cx.notify();
    }

    /// Checks the pasted export and shows what importing it would do. Nothing is written.
    fn preview_import(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.unknown {
            return;
        }
        let text = self.input.read(cx).text().to_owned();
        if text.is_empty() {
            return;
        }
        if let Ok(after) = kanto_client::shortcut_bindings::Bindings::parse(
            &text,
            kanto_frontend_shared::commands::shortcuts::ShortcutPlatform::WindowsLinux,
        ) {
            match super::shortcuts::bindings() {
                Ok(before) => {
                    self.shortcut_preview = Some((before, after, text));
                    self.preview = None;
                    self.import_error = None;
                }
                Err(error) => self.import_error = Some(error),
            }
            cx.notify();
            return;
        }
        let request = match parse_import(&text, self.bot_id.clone()) {
            Ok(request) => request,
            Err(message) => {
                self.import_error = Some(message.to_owned());
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.import_error = None;
        self.result = None;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .preview_import(request)
                    .await
                    .map_err(|_| "This file can't be imported. Nothing was changed.".to_owned())
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(preview) => {
                        page.decisions.clear();
                        page.preview = Some(preview);
                    }
                    Err(error) => page.import_error = Some(error),
                }
                cx.notify();
            },
        );
    }

    /// Imports the previewed export. If the reply is unclear, the preview stays, so checking the
    /// outcome uses the same preview and cannot import twice.
    fn apply_import(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.unknown {
            return;
        }
        if let Some((before, after, text)) = &self.shortcut_preview {
            if self.input.read(cx).text() != text
                || super::shortcuts::bindings().ok().as_ref() != Some(before)
            {
                self.import_error = Some("Keyboard shortcuts changed. Preview again.".into());
            } else {
                match super::shortcuts::save(after.clone()) {
                    Ok(()) => {
                        self.shortcut_preview = None;
                        self.importing = false;
                        self.notice = Some("Keyboard shortcuts imported.".into());
                    }
                    Err(error) => self.import_error = Some(error),
                }
            }
            cx.notify();
            return;
        }
        let Some(preview) = self.preview.as_ref() else {
            return;
        };
        if self.busy || !preview.ready(&self.decisions) {
            return;
        }
        let request = preview.apply_request(&self.decisions, self.unknown);
        self.busy = true;
        self.import_error = None;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection.apply_import(request).await.map_err(|_| {
                    "Couldn't confirm the import. Check the result before importing again."
                        .to_owned()
                })
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(outcome) => {
                        page.result = Some(outcome);
                        page.preview = None;
                        page.unknown = false;
                    }
                    Err(error) => {
                        page.unknown = true;
                        page.import_error = Some(error);
                    }
                }
                cx.notify();
            },
        );
    }

    /// Empties the import text and drops its preview.
    fn discard_import(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.unknown {
            return;
        }
        self.input.update(cx, |input, cx| input.set_text("", cx));
        self.preview = None;
        self.shortcut_preview = None;
        self.import_error = None;
        cx.notify();
    }

    fn save_export(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.output.clone() else {
            return;
        };
        let directory = std::env::current_dir().unwrap_or_default();
        let picked = cx.prompt_for_new_path(&directory, Some("kanto-export.json"));
        cx.spawn(async move |this, cx| {
            let path = match picked.await {
                Ok(Ok(Some(path))) => path,
                _ => return,
            };
            let _ = this.update(cx, |_, cx| {
                run(
                    cx,
                    async move {
                        tokio::fs::write(path, text)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    |page: &mut Self, result, cx| {
                        match result {
                            Ok(()) => page.notice = Some("Export downloaded.".to_owned()),
                            Err(error) => {
                                page.export_error =
                                    Some(format!("Couldn't save the export: {error}"))
                            }
                        }
                        cx.notify();
                    },
                );
            });
        })
        .detach();
    }

    fn choose_file(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.unknown {
            return;
        }
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let path = match picked.await {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(path) => path,
                    None => return,
                },
                _ => return,
            };
            let filename = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
            let _ = this.update(cx, |page, cx| {
                if page.busy || page.unknown {
                    return;
                }
                page.busy = true;
                run(
                    cx,
                    async move {
                        use tokio::io::AsyncReadExt;
                        let file = tokio::fs::File::open(path)
                            .await
                            .map_err(|e| e.to_string())?;
                        let mut text = String::new();
                        file.take((MAX_BACKUP_BYTES + 1) as u64)
                            .read_to_string(&mut text)
                            .await
                            .map_err(|e| e.to_string())?;
                        if text.len() > MAX_BACKUP_BYTES {
                            return Err(
                                "The export is over 8 MiB. Choose less to export.".to_owned()
                            );
                        }
                        Ok(text)
                    },
                    move |page: &mut Self, result, cx| {
                        page.busy = false;
                        match result {
                            Ok(text) => {
                                page.input.update(cx, |input, cx| input.set_text(&text, cx));
                                page.filename = filename;
                                page.preview = None;
                                page.import_error = None;
                            }
                            Err(error) => {
                                page.import_error = Some(format!("Couldn't read the file: {error}"))
                            }
                        }
                        cx.notify();
                    },
                );
            });
        })
        .detach();
    }

    fn export_section(&self, cx: &mut Context<Self>, theme: Theme) -> impl IntoElement {
        let agents =
            cx.listener(|this, _: &ClickEvent, _, cx| this.set_scope(Scope::AgentProfiles, cx));
        let chats = cx.listener(|this, _: &ClickEvent, _, cx| this.set_scope(Scope::BotChats, cx));
        let scopes = dropdown::surface(theme)
            .child(
                segment(
                    ("backup-scope", 0_usize),
                    "Agent profiles",
                    self.scope == Scope::AgentProfiles,
                    theme,
                )
                .on_click(agents),
            )
            .child(
                segment(
                    ("backup-scope", 1_usize),
                    "Bot chats",
                    self.scope == Scope::BotChats,
                    theme,
                )
                .on_click(chats),
            )
            .child(
                segment(
                    ("backup-scope", 2_usize),
                    "Keyboard shortcuts",
                    self.scope == Scope::Shortcuts,
                    theme,
                )
                .on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.set_scope(Scope::Shortcuts, cx)),
                ),
            );
        let trigger = outline_button(
            "backup-scope",
            match self.scope {
                Scope::AgentProfiles => "Agent profiles",
                Scope::BotChats => "Bot chats",
                Scope::Shortcuts => "Keyboard shortcuts",
            },
            theme,
        )
        .w(px(234.))
        .justify_between()
        .child(crate::icons::icon(
            crate::icons::CHEVRON_DOWN,
            px(12.),
            theme.muted,
        ))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.scope_menu = !this.scope_menu;
            cx.notify();
        }));
        let scopes = dropdown::floating(
            trigger,
            self.scope_menu.then(|| scopes.into_any_element()),
            Placement::Below { end: true },
            px(4.),
            cx.listener(|this, _, _, cx| {
                this.scope_menu = false;
                cx.notify();
            }),
        );
        let mut bots = div().flex().flex_row().flex_wrap().gap(px(6.));
        for (index, bot) in self.bots.iter().enumerate() {
            let chosen = self.bot_id.as_deref() == Some(bot.id.as_str());
            let id = bot.id.clone();
            let pick = cx.listener(move |this, _: &ClickEvent, _, cx| this.set_bot(id.clone(), cx));
            bots = bots.child(
                segment(("backup-bot", index), &bot.name, chosen, theme)
                    .when(self.unknown, |b| b.opacity(0.5))
                    .on_click(pick),
            );
        }
        let export = cx.listener(|this, _: &ClickEvent, _, cx| this.export(cx));
        let mut body = card(theme).child(
            super::layout::row(theme, false)
                .child(super::layout::row_icon(crate::icons::SET_BACKUP, theme))
                .child(super::layout::row_text("What to export", "", theme))
                .child(scopes),
        );
        if self.scope == Scope::BotChats {
            body = body.child(
                compact_row("Bot", "", bots, theme)
                    .border_b_1()
                    .border_color(theme.line),
            );
        }
        body = body.child(
            super::layout::row(theme, true)
                .child(super::layout::row_text(
                    "Download export",
                    "Leaves out sign-ins, secrets and drafts",
                    theme,
                ))
                .child(
                    outline_button("backup-export", "Export", theme)
                        .bg(theme.text)
                        .text_color(theme.panel)
                        .when(self.unknown || self.busy, |b| b.opacity(0.5))
                        .on_click(export),
                ),
        );
        if let Some(error) = &self.export_error {
            body = body.child(alert(error.clone(), theme));
        }
        if let Some(text) = &self.output {
            let too_large = text.len() > COPY_LIMIT_BYTES;
            let copy = cx.listener(|this, _: &ClickEvent, _, cx| this.copy(cx));
            body = body
                .child(note(
                    format!("{} bytes · not encrypted, keep it private", text.len()),
                    theme,
                ))
                .child(
                    div().flex().flex_row().child(
                        outline_button("backup-copy", "Copy JSON", theme)
                            .when(too_large, |b| b.opacity(0.5))
                            .on_click(copy),
                    ),
                );
            if too_large {
                body = body.child(note(
                    "Too large to copy (4 MB limit). Choose a smaller scope.",
                    theme,
                ));
            }
            if let Some(notice) = &self.notice {
                body = body.child(note(notice.clone(), theme));
            }
        }
        compact_section("Export", div(), body, theme)
    }

    fn import_section(&self, cx: &mut Context<Self>, theme: Theme) -> impl IntoElement {
        let verify = cx.listener(|this, _: &ClickEvent, _, cx| this.preview_import(cx));
        let discard = cx.listener(|this, _: &ClickEvent, _, cx| this.discard_import(cx));
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                outline_button("backup-choose-file", "Choose file…", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.choose_file(cx))),
            )
            .child(note(
                self.filename.clone().unwrap_or_else(|| {
                    "Choose a file or paste an export. Nothing is imported until you confirm."
                        .to_owned()
                }),
                theme,
            ))
            .child(
                outline_button("backup-import-load-bots", "Choose destination bot", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.load_bots(cx))),
            )
            .children(self.bots.iter().enumerate().map(|(index, bot)| {
                let id = bot.id.clone();
                segment(
                    ("backup-import-bot", index),
                    &bot.name,
                    self.bot_id.as_deref() == Some(bot.id.as_str()),
                    theme,
                )
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.set_bot(id.clone(), cx)),
                )
            }))
            .child(tall_box(self.input.clone(), theme))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        outline_button("backup-verify", "Verify and preview import", theme)
                            .when(self.unknown, |b| b.opacity(0.5))
                            .on_click(verify),
                    )
                    .child(
                        outline_button("backup-discard-import", "Discard import draft", theme)
                            .when(self.unknown, |b| b.opacity(0.5))
                            .on_click(discard),
                    ),
            );
        if let Some(error) = &self.import_error {
            body = body.child(alert(error.clone(), theme));
        }
        if let Some((_, after, _)) = &self.shortcut_preview {
            body = body.child(note("Keyboard shortcuts · This device only. Your custom shortcuts will be replaced.", theme))
                .child(note(serde_json::to_string_pretty(after).unwrap_or_default(), theme))
                .child(outline_button("backup-apply-shortcuts", "Import keyboard shortcuts", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.apply_import(cx))));
        }
        if let Some(preview) = &self.preview {
            body = body.child(self.preview_view(preview, cx, theme));
        }
        if let Some(result) = &self.result {
            body = body.child(note(
                format!(
                    "{:?} · verified {} · {} new chats · {} disabled agent profiles. Existing drafts and defaults were not changed.",
                    result.outcome,
                    result.verified,
                    result.new_chat_ids.len(),
                    result.imported_agent_ids.len()
                ),
                theme,
            ));
        }
        body
    }

    fn preview_view(&self, preview: &ImportPreview, cx: &mut Context<Self>, theme: Theme) -> Div {
        let apply = cx.listener(|this, _: &ClickEvent, _, cx| this.apply_import(cx));
        let label = if self.unknown {
            "See what was imported"
        } else {
            "Import this verified preview"
        };
        let mut block = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .pt(px(12.))
            .border_t_1()
            .border_color(theme.line)
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(theme.text)
                    .child(format!(
                        "{} items · {} visible messages · expires {}",
                        preview.items, preview.messages, preview.expires_at
                    )),
            );
        for collision in &preview.collisions {
            let choice = self
                .decisions
                .iter()
                .find(|d| d.key == collision.key)
                .map(|d| d.choice);
            let mut row = div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(note(collision.name.clone(), theme));
            for (value, label) in [
                (ImportChoice::Skip, "Skip".to_owned()),
                (
                    ImportChoice::KeepBoth,
                    format!("Keep both · {}", collision.copy_name),
                ),
            ] {
                let key = collision.key.clone();
                let id =
                    gpui::SharedString::from(format!("import-choice-{}-{value:?}", key.position));
                let selected_label = if choice == Some(value) {
                    format!("✓ {label}")
                } else {
                    label
                };
                row = row.child(
                    outline_button(id, &selected_label, theme).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            if this.busy || this.unknown {
                                return;
                            }
                            this.decisions.retain(|d| d.key != key);
                            this.decisions.push(ImportDecision {
                                key: key.clone(),
                                choice: value,
                            });
                            cx.notify();
                        },
                    )),
                );
            }
            block = block.child(row);
        }
        for kept in &preview.preservation {
            block = block.child(note(format!("• {kept}"), theme));
        }
        block.child(
            div().flex().flex_row().child(
                outline_button("backup-apply", label, theme)
                    .when(!preview.ready(&self.decisions), |b| b.opacity(0.5))
                    .on_click(apply),
            ),
        )
    }
}

impl Render for BackupPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        let mut page = div().track_focus(&self.focus)
            .flex().flex_col().gap(px(24.))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.scope_menu = false;
                    if !this.busy { this.importing = false; }
                    cx.stop_propagation(); cx.notify();
                }
            }))
            .child(self.export_section(cx, theme))
            .child(compact_section("Import", div(), card(theme).child(super::layout::row(theme, true)
                .child(super::layout::row_icon(crate::icons::FILE, theme))
                .child(super::layout::row_text("Import an export", "Agent profiles, bot chats or keyboard shortcuts", theme)).child(outline_button("backup-open-import", "Import", theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.importing = true;
                    this.focus_pending = true;
                    cx.notify();
                })))), theme))
            .child(note("This isn't a full restore. Providers, other settings and attachments aren't included.", theme));
        if self.busy {
            page = page.child(note("Working…", theme));
        }
        if self.importing {
            let footer = outline_button("backup-close-import", "Close", theme).on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    if !this.busy {
                        this.importing = false;
                        cx.notify();
                    }
                }),
            );
            page = page.child(modal(
                "Import file",
                self.import_section(cx, theme),
                footer,
                theme,
                window,
                cx,
                |this, cx| {
                    if !this.busy {
                        this.importing = false;
                        cx.notify();
                    }
                },
            ));
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGENTS_EXPORT: &str = r#"{"format_version":1,"exported_at":1,"data":{"agent_profiles":[]},"sha256":"not-real","exclusions":[]}"#;
    const CHATS_EXPORT: &str = r#"{"format_version":1,"exported_at":1,"data":{"transcripts":[]},"sha256":"not-real","exclusions":[]}"#;

    #[gpui::test]
    fn keymap_preview_keeps_exact_text_and_editing_invalidates_it(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        let page = cx.new(|cx| BackupPage::new(crate::settings::tests::session(), cx));
        page.update(cx, |page, cx| {
            let text = "{\r\n}\r\n";
            page.input.update(cx, |input, cx| input.set_text(text, cx));
            page.preview_import(cx);
            let (_, after, original) = page.shortcut_preview.as_ref().unwrap();
            assert_eq!(original, text);
            assert_eq!(after, &kanto_client::shortcut_bindings::Bindings::default());
            assert!(page.preview.is_none());
            page.input
                .update(cx, |input, cx| input.set_text("not a keymap", cx));
            page.apply_import(cx);
            assert_eq!(
                page.import_error.as_deref(),
                Some("Keyboard shortcuts changed. Preview again.")
            );
        });
    }

    #[test]
    fn text_that_is_not_an_export_is_refused() {
        assert_eq!(
            parse_import("not json", None).err(),
            Some("This isn't a supported Kanto export.")
        );
    }

    #[test]
    fn oversized_text_is_refused_before_it_is_parsed() {
        let text = "x".repeat(MAX_BACKUP_BYTES + 1);
        assert_eq!(
            parse_import(&text, None).err(),
            Some("The export is over 8 MiB. Choose less to export.")
        );
    }

    #[test]
    fn credentials_in_an_export_are_refused() {
        let value = AGENTS_EXPORT.replace(
            "\"exclusions\":[]",
            "\"exclusions\":[],\"credentials\":{\"token\":\"private\"}",
        );
        assert!(parse_import(&value, None).is_err());
    }

    #[test]
    fn chats_need_a_destination_bot() {
        assert_eq!(
            parse_import(CHATS_EXPORT, None).err(),
            Some("Choose a bot to import the chats into.")
        );
    }

    #[test]
    fn chats_import_into_the_chosen_bot_and_profiles_never_do() {
        let chats = parse_import(CHATS_EXPORT, Some("bot-1".to_owned())).unwrap();
        assert_eq!(chats.destination_bot_id.as_deref(), Some("bot-1"));
        let profiles = parse_import(AGENTS_EXPORT, Some("bot-1".to_owned())).unwrap();
        assert_eq!(profiles.destination_bot_id, None);
    }
}
