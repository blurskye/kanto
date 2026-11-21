//! Saved files: the files in the chat's folder, offered to attach to the composer.
//! Choosing a row attaches that file and closes the dialog, as the web's list does.

use crate::theme::px;
use crate::{icons, motion, net, session::Session, single_line::SingleLine, theme::Theme};
use gpui::{
    div, hsla, prelude::*, rgba, ClickEvent, Context, EventEmitter, FocusHandle, Hsla, Image,
    KeyDownEvent, MouseButton, Render, SharedString, Task, Window, WindowAppearance,
};
use kanto_client::{
    attachments::AttachmentConnection, connection::ClientError, projects::ProjectConnection,
};
use kanto_contracts::attachments::{Attachment, StoredAttachment};
use std::{collections::HashMap, sync::Arc, time::Duration};

/// The daemon answers a listing in pages of this many files. A full page may be
/// followed by more.
const PAGE: usize = 256;

pub enum SavedFilesEvent {
    /// A row was chosen: attach this file to the chat.
    Attach(StoredAttachment),
    Close,
}

/// The Saved files dialog for one chat.
/// The folder a chat's files are in.
struct Folder {
    directory_id: String,
}

pub struct SavedFiles {
    session: Session,
    chat_id: Option<i64>,
    /// The chat's project, whose folder holds its files; `None` for a chat without one.
    project_id: Option<i64>,
    /// The folder the files are in. `None` while the chat has none, which means nothing is saved for it.
    folder: Option<Folder>,
    /// Thumbnails of the saved images, by file id.
    thumbnails: HashMap<String, Arc<Image>>,
    files: Vec<StoredAttachment>,
    /// Whether the folder may hold files after the last one listed.
    more: bool,
    loading: bool,
    focus: FocusHandle,
    focus_pending: bool,
    _load: Option<Task<()>>,
}

impl EventEmitter<SavedFilesEvent> for SavedFiles {}

impl SavedFiles {
    /// Fetch the thumbnails of the saved images that do not have one yet.
    fn load_thumbnails(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.folder.as_ref() else {
            return;
        };
        let directory = folder.directory_id.clone();
        let ids: Vec<String> = self
            .files
            .iter()
            .filter(|file| {
                file.content_type.starts_with("image/") && !self.thumbnails.contains_key(&file.id)
            })
            .map(|file| file.id.clone())
            .collect();
        if ids.is_empty() {
            return;
        }
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            let mut found = Vec::new();
            for id in ids {
                if let Some(image) =
                    super::thumbnail(connection.clone(), directory.clone(), id.clone()).await
                {
                    found.push((id, image));
                }
            }
            found
        });
        cx.spawn(async move |this, cx| {
            let found = request.await;
            this.update(cx, |saved, cx| {
                saved.thumbnails.extend(found);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn new(
        session: Session,
        chat_id: Option<i64>,
        project_id: Option<i64>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut saved = Self {
            session,
            chat_id,
            project_id,
            folder: None,
            thumbnails: HashMap::new(),
            files: Vec::new(),
            more: false,
            loading: false,
            focus: cx.focus_handle(),
            focus_pending: true,
            _load: None,
        };
        saved.load(cx);
        saved
    }

    /// Read the chat's folder and its first page of files. A new chat has no folder.
    fn load(&mut self, cx: &mut Context<Self>) {
        if self.chat_id.is_some() {
            self.read_listing(None, cx);
        }
    }

    /// Read the page after the last file listed.
    fn load_more(&mut self, cx: &mut Context<Self>) {
        let (Some(folder), Some(last)) = (&self.folder, self.files.last()) else {
            return;
        };
        if !self.loading {
            self.read_listing(Some((folder.directory_id.clone(), last.id.clone())), cx);
        }
    }

    fn read_listing(&mut self, after: Option<(String, String)>, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chat_id else { return };
        self.loading = true;
        let connection = self.session.connection.clone();
        let project_id = self.project_id;
        self._load = Some(cx.spawn(async move |this, cx| {
            let mut delay = Duration::from_secs(1);
            loop {
                let connection = connection.clone();
                let cursor = after.clone();
                let Ok(request) = this.update(cx, |_, cx| {
                    net::spawn(cx, async move {
                        if let Some((directory, file)) = cursor {
                            let rows = connection.attachments_page(directory, Some(file)).await?;
                            return Ok((None, rows));
                        }
                        // A project chat's files are in its project's folder, as the web lists them.
                        let folder = match project_id {
                            Some(project) => connection
                                .projects()
                                .await?
                                .into_iter()
                                .find(|directory| directory.record_id == Some(project))
                                .map(|directory| Folder {
                                    directory_id: directory.id,
                                }),
                            None => {
                                connection
                                    .chat_workspace(chat_id)
                                    .await?
                                    .map(|workspace| Folder {
                                        directory_id: workspace.directory_id,
                                    })
                            }
                        };
                        let Some(folder) = folder else {
                            return Ok((None, Vec::new()));
                        };
                        let rows = connection
                            .attachments_page(folder.directory_id.clone(), None)
                            .await?;
                        Ok::<_, ClientError>((Some(folder), rows))
                    })
                }) else {
                    return;
                };
                let result = request.await;
                let applied = this.update(cx, |saved, cx| {
                    let applied = saved.apply_listing(result, after.is_some());
                    if applied {
                        saved.load_thumbnails(cx);
                        cx.notify();
                    }
                    applied
                });
                if !matches!(applied, Ok(false)) {
                    return;
                }
                // Retry only a failed read; keep the same cursor until it succeeds.
                cx.background_executor().timer(delay).await;
                delay = (delay * 2).min(Duration::from_secs(30));
            }
        }));
    }

    fn apply_listing(
        &mut self,
        result: Result<(Option<Folder>, Vec<Attachment>), ClientError>,
        append: bool,
    ) -> bool {
        let Ok((folder, rows)) = result else {
            return false;
        };
        self.loading = false;
        self.more = rows.len() == PAGE;
        if !append {
            self.folder = folder;
            self.files.clear();
        }
        self.files.extend(rows.into_iter().map(|row| row.file));
        true
    }
}

impl Render for SavedFiles {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        let card = div()
            .w(px(520.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(16.))
            .rounded(px(20.))
            .border_1()
            .border_color(theme.line)
            .bg(theme.raised)
            // A press inside the card does not reach the scrim behind it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(15.))
                            .line_height(px(20.))
                            .text_color(theme.text)
                            .child("Saved"),
                    )
                    .child(
                        div()
                            .id("saved-files-close")
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(px(28.))
                            .h(px(28.))
                            .rounded_full()
                            .cursor_pointer()
                            .hover(move |style| style.bg(theme.hover))
                            .child(icons::icon(icons::CLOSE, px(16.), theme.muted))
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(SavedFilesEvent::Close)
                            })),
                    ),
            )
            .child(self.scope(theme))
            .child(self.contents(theme, cx));
        let scrim = div()
            .id("saved-files-scrim")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(SavedFilesEvent::Close);
                }
            }))
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .w_full()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(
                if matches!(
                    window.appearance(),
                    WindowAppearance::Dark | WindowAppearance::VibrantDark
                ) {
                    hsla(0., 0., 0., 0.28)
                } else {
                    rgba(0x00000047).into()
                },
            )
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(SavedFilesEvent::Close)))
            .child(motion::rise(
                "saved-files-card",
                motion::SLOW,
                card.into_any_element(),
            ));
        motion::fade("saved-files-scrim", motion::FAST, scrim)
    }
}

impl SavedFiles {
    /// The folder's scope, without exposing the path on disk.
    fn scope(&self, theme: Theme) -> impl IntoElement {
        let label = if self.project_id.is_some() {
            "Project files"
        } else {
            "Chat files"
        };
        div()
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(theme.secondary)
            .child(label)
    }

    /// The rows, or the line that says why there are none. The wording is the web's.
    fn contents(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        if self.loading && self.folder.is_none() {
            return div().into_any_element();
        }
        if self.folder.is_none() {
            return note(
                "Files you create or attach here are saved with this chat.".to_owned(),
                theme.muted,
            )
            .into_any_element();
        }
        if self.files.is_empty() {
            return note("No saved files here".to_owned(), theme.muted).into_any_element();
        }
        // The web's saved gallery: a grid of the same cards the composer shows.
        let mut list =
            div()
                .id("saved-files-list")
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(8.))
                .max_h(px(420.))
                .overflow_y_scroll()
                .children(self.files.iter().map(|file| {
                    file_tile(file, self.thumbnails.get(&file.id).cloned(), theme, cx)
                }));
        if self.more && !self.loading {
            list = list.child(
                div()
                    .id("saved-files-more")
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(32.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(theme.secondary)
                    .hover(move |style| style.bg(theme.hover))
                    .child("More")
                    .on_click(cx.listener(|saved, _: &ClickEvent, _, cx| saved.load_more(cx))),
            );
        }
        list.into_any_element()
    }
}

fn note(text: String, color: Hsla) -> gpui::Div {
    div()
        .py(px(12.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(color)
        .child(text)
}

/// One saved file: its name and size. Choosing it attaches it.
/// A saved file as a card, chosen to attach it to the chat.
fn file_tile(
    file: &StoredAttachment,
    thumbnail: Option<Arc<Image>>,
    theme: Theme,
    cx: &mut Context<SavedFiles>,
) -> impl IntoElement {
    let attach = file.clone();
    div()
        .id(SharedString::from(format!("saved-file-{}", file.id)))
        .cursor_pointer()
        .child(super::tile(
            &file.name,
            file.size,
            &file.content_type,
            thumbnail,
            None,
            false,
            theme,
        ))
        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
            cx.emit(SavedFilesEvent::Attach(attach.clone()))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use kanto_client::http::HttpConnection;

    #[gpui::test]
    fn failed_reads_keep_rows_and_cursor_until_the_same_read_succeeds(cx: &mut TestAppContext) {
        let session = Session {
            connection: HttpConnection::new("http://localhost:9", "test")
                .unwrap()
                .into(),
            runtime_id: "test".into(),
        };
        let saved = cx.new(|cx| SavedFiles::new(session, None, None, cx));
        let row = Attachment {
            file: StoredAttachment {
                id: "old".into(),
                name: "Notes".into(),
                content_type: "text/plain".into(),
                size: 1,
            },
            project_directory_id: "folder".into(),
            chat_id: None,
            sha256: String::new(),
            retired: false,
        };
        saved.update(cx, |saved, _| {
            for append in [false, true] {
                saved.folder = Some(Folder {
                    directory_id: "folder".into(),
                });
                saved.files = vec![row.file.clone()];
                saved.more = true;
                saved.loading = true;
                assert!(!saved.apply_listing(Err(ClientError::Offline), append));
                assert_eq!(saved.files, [row.file.clone()]);
                assert!(saved.more && saved.loading);

                let mut next = row.clone();
                next.file.id = "new".into();
                assert!(saved.apply_listing(Ok((None, vec![next])), append));
                assert_eq!(saved.files.last().unwrap().id, "new");
                assert_eq!(saved.files.len(), if append { 2 } else { 1 });
                assert!(!saved.more && !saved.loading);
            }
        });
    }
}
