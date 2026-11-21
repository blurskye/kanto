//! The files attached to the open chat: picking and uploading them, and attaching a
//! file from Saved files. A chip lives in its chat's draft, so it stays when the
//! user switches chats, and it goes with that chat's next run.

use super::{rows::Row, ChatView};
use crate::{
    composer::attachments::{self, Chip, ChipState, PickedFile},
    net,
};
use futures_util::StreamExt;
use gpui::{Context, PathPromptOptions};
use kanto_client::connection::ClientError;
use kanto_contracts::attachments::{Attachment, StoredAttachment};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

impl ChatView {
    /// Save through the authenticated attachment reader, never a blob path or URL.
    pub(super) fn download_file(&mut self, file: StoredAttachment, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chat_id else {
            return;
        };
        let project_id = self.project_id;
        let connection = self.session.connection.clone();
        let epoch = self.epoch;
        let directory = std::env::current_dir().unwrap_or_default();
        let name = std::path::Path::new(&file.name)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("attachment");
        let picked = cx.prompt_for_new_path(&directory, Some(name));
        cx.spawn(async move |this, cx| {
            let path = match picked.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => return,
                Ok(Err(_)) | Err(_) => {
                    this.update(cx, |chat, cx| {
                        chat.finish_download(epoch, Err(String::new()), cx)
                    })
                    .ok();
                    return;
                }
            };
            let Ok(request) = this.update(cx, |_, cx| {
                net::spawn(cx, async move {
                    use base64::{engine::general_purpose::STANDARD, Engine};
                    use kanto_client::attachments::AttachmentConnection;
                    use tokio::io::AsyncWriteExt;
                    let directory = attachments::folder(&connection, chat_id, project_id)
                        .await
                        .map_err(|e| e.to_string())?
                        .directory_id;
                    let mut output = tokio::fs::File::create(path)
                        .await
                        .map_err(|e| e.to_string())?;
                    let mut offset = 0;
                    while offset < file.size {
                        let chunk = connection
                            .attachment_chunk(directory.clone(), file.id.clone(), offset)
                            .await
                            .map_err(|e| e.to_string())?;
                        let bytes = STANDARD
                            .decode(chunk.data_base64)
                            .map_err(|e| e.to_string())?;
                        if chunk.total != file.size
                            || bytes.is_empty()
                            || bytes.len() as u64 > file.size - offset
                        {
                            return Err("Incomplete attachment".to_owned());
                        }
                        output.write_all(&bytes).await.map_err(|e| e.to_string())?;
                        offset += bytes.len() as u64;
                    }
                    output.flush().await.map_err(|e| e.to_string())
                })
            }) else {
                return;
            };
            let result = request.await;
            this.update(cx, |chat, cx| chat.finish_download(epoch, result, cx))
                .ok();
        })
        .detach();
    }

    fn finish_download(&mut self, epoch: u64, result: Result<(), String>, cx: &mut Context<Self>) {
        if self.epoch == epoch && result.is_err() {
            self.show_notice("Couldn't save the file. Try again.".into(), cx);
        }
    }

    /// The chips of the open chat, in the order they were attached.
    pub(super) fn chips(&self) -> &[Chip] {
        self.chat_id
            .and_then(|chat_id| self.drafts.get(&chat_id))
            .map(|draft| draft.attachments.as_slice())
            .unwrap_or(&[])
    }

    /// Whether files can be attached now. While the chat loads, the web asks the user
    /// to choose again once it opens, and this says the same.
    pub(super) fn may_attach(&mut self, cx: &mut Context<Self>) -> bool {
        if self.loading {
            self.show_notice(
                "Chat is still loading. Choose the file again once it opens.".to_owned(),
                cx,
            );
        }
        !self.loading
    }

    /// "Upload files…" was chosen: pick files and upload them to the chat.
    pub(super) fn choose_files(&mut self, cx: &mut Context<Self>) {
        if !self.may_attach(cx) {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let paths: Vec<PathBuf> = match picked.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Err(_)) | Err(_) => {
                    this.update(cx, |chat, cx| {
                        chat.show_notice("Couldn't open the file. Choose it again.".into(), cx)
                    })
                    .ok();
                    return;
                }
                Ok(Ok(None)) => return,
            };
            this.update(cx, |chat, cx| chat.add_files(paths, cx)).ok();
        })
        .detach();
    }

    /// Capture the current draft before reading the clipboard through the platform adapter.
    pub(super) fn paste_files(
        &mut self,
        saved: crate::composer::input::PasteText,
        cx: &mut Context<Self>,
    ) {
        let target = (self.epoch, self.chat_id, self.project_id);
        let request = net::spawn(cx, crate::composer::clipboard_files::acquire());
        cx.spawn(async move |this, cx| {
            let files = request.await;
            let _ = this.update(cx, |chat, cx| {
                if (chat.epoch, chat.chat_id, chat.project_id) != target {
                    return;
                }
                match files {
                    Some(files)
                        if !files.is_empty()
                            && !chat.loading
                            && crate::settings::prefs::current().paste_files =>
                    {
                        match chat.chat_id {
                            Some(id) => chat.start_uploads(id, files, cx),
                            None => chat.create_chat_for_files(files, cx),
                        }
                    }
                    None => chat
                        .composer
                        .update(cx, |composer, cx| composer.finish_file_paste(saved, cx)),
                    Some(_) => {}
                }
            });
        })
        .detach();
    }

    /// Attach the picked files to the open chat. A new chat is created first.
    fn add_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let files = match paths
            .iter()
            .map(|path| PickedFile::open(path))
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(files) => files,
            Err(_) => {
                self.show_notice("Couldn't open the file. Choose it again.".into(), cx);
                return;
            }
        };
        match self.chat_id {
            Some(chat_id) => self.start_uploads(chat_id, files, cx),
            None => self.create_chat_for_files(files, cx),
        }
    }

    /// The first file of a new chat admits the chat: the daemon creates it, titled "Files",
    /// with its scratch folder, and the files go into that folder, as the web's first
    /// upload does. The chat is shown only if this view still shows the new chat.
    fn create_chat_for_files(&mut self, files: Vec<PickedFile>, cx: &mut Context<Self>) {
        if self.creating {
            return;
        }
        self.creating = true;
        let epoch = self.epoch;
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            attachments::folder(&connection, 0, None).await
        });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| chat.on_file_folder(epoch, files, result, cx))
                .ok();
        })
        .detach();
    }

    fn on_file_folder(
        &mut self,
        epoch: u64,
        files: Vec<PickedFile>,
        result: Result<attachments::Folder, ClientError>,
        cx: &mut Context<Self>,
    ) {
        self.creating = false;
        match result {
            Ok(folder) => {
                self.adopt_created_chat(folder.chat_id, epoch, cx);
                self.folder = Some(folder.directory_id);
                self.start_uploads(folder.chat_id, files, cx);
            }
            Err(_) if self.epoch == epoch => {
                self.show_notice("Couldn't attach the file. Try again.".into(), cx)
            }
            Err(_) => {}
        }
    }

    /// One chip and one upload per file. The uploads run side by side.
    fn start_uploads(&mut self, chat_id: i64, files: Vec<PickedFile>, cx: &mut Context<Self>) {
        for file in files {
            self.chip_keys += 1;
            let chip = Chip::uploading(self.chip_keys, &file);
            let (key, cancel) = (chip.key, chip.cancel_flag());
            self.drafts
                .entry(chat_id)
                .or_default()
                .attachments
                .push(chip);
            self.start_upload(chat_id, key, file, cancel, cx);
        }
        self.sync_composer(cx);
    }

    /// Run one upload. Progress comes back over a channel, and the upload's result
    /// settles the chip. Removing the chip sets `cancel`, which stops the transfer.
    fn start_upload(
        &mut self,
        chat_id: i64,
        key: u64,
        file: PickedFile,
        cancel: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) {
        let (progress_tx, mut progress_rx) = futures_channel::mpsc::unbounded();
        let connection = self.session.connection.clone();
        let folder = self.folder.clone();
        let project_id = self.project_id;
        let request = net::spawn(cx, async move {
            let (directory, chat_id) = match folder {
                Some(directory) => (directory, chat_id),
                None => {
                    let found = attachments::folder(&connection, chat_id, project_id).await?;
                    (found.directory_id, found.chat_id)
                }
            };
            attachments::upload(connection, chat_id, directory, file, move |done, total| {
                !cancel.load(Ordering::Relaxed) && progress_tx.unbounded_send((done, total)).is_ok()
            })
            .await
        });
        cx.spawn(async move |this, cx| {
            // The transfer drops its sender when it ends, which ends this loop.
            while let Some((done, total)) = progress_rx.next().await {
                let shown = this.update(cx, |chat, cx| {
                    chat.set_upload_progress(chat_id, key, done, total, cx)
                });
                if shown.is_err() {
                    return;
                }
            }
            let result = request.await;
            this.update(cx, |chat, cx| chat.finish_upload(chat_id, key, result, cx))
                .ok();
        })
        .detach();
    }

    fn set_upload_progress(
        &mut self,
        chat_id: i64,
        key: u64,
        done: u64,
        total: u64,
        cx: &mut Context<Self>,
    ) {
        self.update_chip(chat_id, key, |chip| {
            if matches!(
                chip.state,
                ChipState::Preparing | ChipState::Uploading { .. }
            ) {
                chip.state = ChipState::Uploading { done, total };
            }
        });
        self.sync_composer(cx);
    }

    fn finish_upload(
        &mut self,
        chat_id: i64,
        key: u64,
        result: Result<Attachment, ClientError>,
        cx: &mut Context<Self>,
    ) {
        self.update_chip(chat_id, key, |chip| {
            chip.state = match result {
                Ok(attachment) => ChipState::Stored(attachment.file.id),
                Err(_) => ChipState::Failed,
            };
        });
        self.sync_composer(cx);
    }

    /// Change one chip of a chat. A chip removed meanwhile is not found, and nothing changes.
    fn update_chip(&mut self, chat_id: i64, key: u64, update: impl FnOnce(&mut Chip)) {
        let chip = self
            .drafts
            .get_mut(&chat_id)
            .and_then(|draft| draft.attachments.iter_mut().find(|chip| chip.key == key));
        if let Some(chip) = chip {
            update(chip);
        }
    }

    /// A chip's remove control. A running upload is cancelled. A stored file is not
    /// deleted: it stays in Saved files, as on the web.
    pub(super) fn remove_attachment(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chat_id else { return };
        if let Some(draft) = self.drafts.get_mut(&chat_id) {
            if let Some(index) = draft.attachments.iter().position(|chip| chip.key == key) {
                draft.attachments.remove(index).cancel();
            }
        }
        self.sync_composer(cx);
    }

    /// Attach a file picked from Saved files. A file the composer already holds is not added twice.
    pub(crate) fn attach_saved(&mut self, file: StoredAttachment, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chat_id else { return };
        let held = self
            .chips()
            .iter()
            .any(|chip| matches!(&chip.state, ChipState::Stored(id) if *id == file.id));
        if held {
            return;
        }
        self.chip_keys += 1;
        let key = self.chip_keys;
        let thumbnail_of = file
            .content_type
            .starts_with("image/")
            .then(|| file.id.clone());
        let chip = Chip::saved(key, file);
        self.drafts
            .entry(chat_id)
            .or_default()
            .attachments
            .push(chip);
        self.sync_composer(cx);
        if let Some(id) = thumbnail_of {
            self.load_chip_thumbnail(chat_id, key, id, cx);
        }
    }

    /// A saved image's thumbnail, once the daemon has its preview.
    fn load_chip_thumbnail(&mut self, chat_id: i64, key: u64, id: String, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let folder = self.folder.clone();
        let project_id = self.project_id;
        let request = net::spawn(cx, async move {
            let directory = match folder {
                Some(directory) => directory,
                None => {
                    attachments::folder(&connection, chat_id, project_id)
                        .await
                        .ok()?
                        .directory_id
                }
            };
            attachments::thumbnail(connection, directory, id).await
        });
        cx.spawn(async move |this, cx| {
            if let Some(image) = request.await {
                this.update(cx, |chat, cx| {
                    chat.update_chip(chat_id, key, |chip| chip.image = Some(image));
                    // The composer keeps its own copy of the chips, so it takes the new thumbnail too.
                    chat.sync_composer(cx);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Thumbnails for the stored images that the loaded messages sent. A thumbnail the view
    /// already has is not fetched again.
    pub(super) fn load_thumbnails(&mut self, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chat_id else { return };
        let images: Vec<String> = self
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::User { files, .. } => Some(files),
                _ => None,
            })
            .flatten()
            .filter(|file| {
                file.content_type.starts_with("image/") && !self.thumbnails.contains_key(&file.id)
            })
            .map(|file| file.id.clone())
            .collect();
        if images.is_empty() {
            return;
        }
        let connection = self.session.connection.clone();
        let folder = self.folder.clone();
        let project_id = self.project_id;
        let request = net::spawn(cx, async move {
            let directory = match folder {
                Some(directory) => directory,
                None => match attachments::folder(&connection, chat_id, project_id).await {
                    Ok(found) => found.directory_id,
                    Err(_) => return Vec::new(),
                },
            };
            let mut found = Vec::new();
            for id in images {
                if let Some(image) =
                    attachments::thumbnail(connection.clone(), directory.clone(), id.clone()).await
                {
                    found.push((id, image));
                }
            }
            found
        });
        cx.spawn(async move |this, cx| {
            let found = request.await;
            this.update(cx, |chat, cx| {
                chat.thumbnails.extend(found);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, TestAppContext};

    #[gpui::test]
    fn failed_download_hides_io_and_chunk_details(cx: &mut TestAppContext) {
        let chat = cx.new(|cx| ChatView::new(super::super::tests::session(), cx));
        for details in ["write: permission denied", "chunk stopped at byte 512"] {
            chat.update(cx, |chat, cx| {
                chat.finish_download(chat.epoch, Err(details.into()), cx);
                assert_eq!(
                    chat.notice.as_deref(),
                    Some("Couldn't save the file. Try again.")
                );
            });
        }
    }

    #[gpui::test]
    fn failed_attachment_setup_keeps_existing_chips(cx: &mut TestAppContext) {
        let chat = cx.new(|cx| ChatView::new(super::super::tests::session(), cx));
        chat.update(cx, |chat, cx| {
            chat.chat_id = Some(7);
            chat.attach_saved(
                StoredAttachment {
                    id: "stored".into(),
                    name: "report.txt".into(),
                    content_type: "text/plain".into(),
                    size: 4,
                },
                cx,
            );
            chat.on_file_folder(chat.epoch, vec![], Err(ClientError::InvalidResponse), cx);
            assert!(matches!(&chat.chips()[0].state, ChipState::Stored(id) if id == "stored"));
            assert_eq!(
                chat.notice.as_deref(),
                Some("Couldn't attach the file. Try again.")
            );
        });
    }
}
