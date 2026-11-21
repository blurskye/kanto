//! Captured attachment operations owned by the application, not picker lifetimes.
use crate::primitives::controls::{Button, Div, Input};
use crate::{
    features::{draft::Edit, run_view},
    models::AppState,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use dioxus::{html::FileData, prelude::*};
use kanto_client::{attachments::AttachmentConnection, connection::ClientError};
use kanto_contracts::attachments::*;
pub(crate) mod acquisition;
mod gallery;
pub(crate) mod library;
mod paste;
mod previews;
mod selection;
pub(crate) mod workspace;
pub(crate) use paste::{paste_attachment, PasteAttachment};
#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
pub(crate) use selection::android as selected_android_file;
pub(crate) use selection::{file as selected_file, Selection as SelectedFile};
mod video;
mod viewer;
pub(crate) use gallery::{SavedFilesHost, SavedFilesLibrary};
use library::load as load_library;
pub(crate) use previews::{AttachmentStrip, MessageAttachments, ResultAttachments};
use previews::{Preview, Slots, Target};
pub(crate) use viewer::ImagePreviewHost;
#[derive(Clone, Default, PartialEq)]
pub(crate) struct State {
    pending: usize,
    next_preview: u64,
    previews: Vec<Preview>,
    slots: Slots,
    pub(crate) library: Vec<Attachment>,
    pub(crate) cache: library::Cache,
    pub(crate) library_loading: bool,
    pub(crate) library_more: bool,
    pub(crate) library_start: Option<String>,
    library_open: bool,
    scope: Option<library::Scope>,
    library_owner: Edit,
    drafts: Vec<(
        kanto_contracts::identity::SessionBinding,
        String,
        usize,
        String,
        Vec<StoredAttachment>,
        u64,
    )>,
    viewing: Option<viewer::Request>,
    view_closing: bool,
    operation: Edit,
    acquisition: Edit,
    workspace: Option<workspace::Binding>,
    workspace_request: Option<workspace::Acquisition>,
    workspace_read: Option<(Target, Edit)>,
    workspace_error: Option<String>,
}

/// Retiring a root cannot lose an unresolved preview/acquisition. Keep the
/// private preview representation with its owner, not exposed to machine UI.
pub(crate) fn blocks_retirement(state: &AppState) -> bool {
    state
        .attachment_state
        .previews
        .iter()
        .any(|preview| preview.busy || preview.error.is_some())
}

/// The root SavedFilesHost retains gallery loading, scope and dismissal logic.
pub(crate) fn open_library(mut app: Signal<AppState>) {
    let error = acquisition::navigation_error(&app.peek());
    if let Some(error) = error {
        app.write().chat.attachment_error = Some(error.into());
        return;
    }
    app.write().attachment_state.library_open = true;
}

#[cfg(any(
    test,
    all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    )
))]
fn attach_selection(
    app: Signal<AppState>,
    file: StoredAttachment,
    read: impl std::future::Future<Output = Result<Option<selection::Selection>, ClientError>> + 'static,
) {
    let Some(owner) = acquisition::capture(app) else {
        return;
    };
    begin_upload(app, owner, file, read);
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn paste_browser_files(app: Signal<AppState>, event: &ClipboardEvent) {
    paste_files(
        app,
        crate::features::device_preferences::paste_attachments_allowed(),
        || {
            crate::platform::clipboard::attachments::browser_files(event)
                .ok()
                .map(|files| {
                    files.into_iter().map(|file| {
                        let content_type = file.type_();
                        let metadata = StoredAttachment {
                            id: String::new(),
                            name: file.name(),
                            size: file.size() as u64,
                            content_type: if content_type.is_empty() {
                                "application/octet-stream".into()
                            } else {
                                content_type
                            },
                        };
                        selection::browser_file(file, metadata)
                    })
                })
        },
    );
}

#[cfg(any(target_arch = "wasm32", all(test, feature = "server")))]
fn paste_files<I: Iterator<Item = selection::Selection>>(
    app: Signal<AppState>,
    allowed: bool,
    acquire: impl FnOnce() -> Option<I>,
) {
    if !allowed {
        return;
    }
    let Some(files) = acquire() else { return };
    let mut files = files.peekable();
    if files.peek().is_none() {
        return;
    }
    let Some(owner) = acquisition::capture(app) else {
        return;
    };
    for file in files {
        begin_upload(
            app,
            owner.clone(),
            file.file.clone(),
            std::future::ready(Ok(Some(file))),
        );
    }
}

fn attach_file(app: Signal<AppState>, owner: &acquisition::Capture, file: FileData) {
    // The descriptor/preview helper reads metadata and opens native paths
    // synchronously. Reject before constructing it, not after its future awaits.
    if !owner.current() {
        return;
    }
    let metadata = StoredAttachment {
        id: String::new(),
        name: file.name(),
        size: file.size(),
        content_type: file
            .content_type()
            .unwrap_or_else(|| "application/octet-stream".into()),
    };
    begin_upload(app, owner.clone(), metadata, selection::file(file));
}

#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
pub(crate) fn pick_native_file(app: Signal<AppState>, mime: &'static str) {
    attach_selection(
        app,
        StoredAttachment {
            id: String::new(),
            name: "Selected file".into(),
            content_type: String::new(),
            size: 0,
        },
        selection::android(mime),
    );
}

/// Shared streamed upload, with local previews and captured draft ownership.
fn begin_upload(
    app: Signal<AppState>,
    owner: acquisition::Capture,
    file: StoredAttachment,
    read: impl std::future::Future<Output = Result<Option<selection::Selection>, ClientError>> + 'static,
) {
    if !owner.current() {
        return;
    }
    let mut app = app;
    let source = owner.source;
    let mut target = owner.target;
    let epoch = owner.epoch;
    let binding = owner.binding;
    let workspace_request = owner.workspace;
    let mut chat_id = (source.chat_id > 0).then_some(source.chat_id);
    let slots = app.peek().attachment_state.slots.0.clone();
    let key = app.with_mut(|s| {
        s.attachment_state.next_preview += 1;
        let key = s.attachment_state.next_preview;
        let drafts = &s.attachment_state.drafts;
        s.attachment_state.previews.retain(|p| {
            p.busy
                || p.target == target
                || p.stored_id
                    .as_ref()
                    .is_some_and(|id| drafts.iter().any(|d| d.4.iter().any(|f| &f.id == id)))
        });
        s.attachment_state.previews.push(Preview {
            key,
            target: target.clone(),
            file,
            stored_id: None,
            image: None,
            video: None,
            selected: false,
            busy: true,
            progress: None,
            error: None,
        });
        key
    });
    app.with_mut(|s| {
        s.attachment_state.pending += 1;
        previews::sync_uploads(s);
        s.chat.attachment_error = None;
    });
    source.clone().spawn(async move {
        let result = async {
            let endpoint = source.connection.endpoint.as_ref().map_err(Clone::clone)?;
            if !source.authority_current()
                || !app
                    .peek()
                    .attachment_state
                    .previews
                    .iter()
                    .any(|p| p.key == key)
            {
                return Ok(None);
            }
            let Some(selection) = read.await? else {
                return Ok(None);
            };
            if !source.authority_current() {
                return Err(ClientError::StaleContext);
            }
            let present = app.with_mut(|s| {
                if let Some(row) = s
                    .attachment_state
                    .previews
                    .iter_mut()
                    .find(|p| p.key == key)
                {
                    row.file = selection.file.clone();
                    row.image = selection.image.clone();
                    row.video = selection.video.clone();
                    row.selected = true;
                    true
                } else {
                    false
                }
            });
            if !present {
                return Ok(None);
            }
            let _slot = slots.acquire_arc().await;
            let admitted = workspace::prepare(source.clone(), workspace_request).await?;
            if !admitted.file_current() {
                return Err(ClientError::StaleContext);
            }
            let project_directory_id =
                workspace::directory_id(&app.peek()).ok_or(ClientError::InvalidResponse)?;
            chat_id = (admitted.chat_id > 0).then_some(admitted.chat_id);
            target = Target::capture(&app.peek());
            let progress_source = admitted.clone();
            endpoint
                .upload_attachment_stream(
                    UploadStart {
                        project_directory_id,
                        chat_id,
                        name: selection.file.name,
                        content_type: selection.file.content_type,
                        size: selection.file.size,
                    },
                    selection.read,
                    move |done, total| {
                        if !progress_source.authority_current() {
                            return false;
                        }
                        let unchanged = {
                            let state = app.peek();
                            let Some(row) = state
                                .attachment_state
                                .previews
                                .iter()
                                .find(|p| p.key == key)
                            else {
                                return false;
                            };
                            row.progress.is_some_and(|(previous, previous_total)| {
                                previous_total == total
                                    && if total > 0 {
                                        (previous as u128 * 100 / total as u128)
                                            == (done as u128 * 100 / total as u128)
                                    } else {
                                        previous == done
                                    }
                            })
                        };
                        if unchanged {
                            return true;
                        }
                        app.with_mut(|s| {
                            if let Some(row) = s
                                .attachment_state
                                .previews
                                .iter_mut()
                                .find(|p| p.key == key)
                            {
                                row.progress = Some((done, total));
                                true
                            } else {
                                false
                            }
                        })
                    },
                )
                .await
                .map(Some)
        }
        .await;
        if !app
            .try_peek()
            .is_ok_and(|s| std::sync::Arc::ptr_eq(&s.attachment_state.slots.0, &slots))
        {
            return;
        }
        if !source.authority_current() {
            app.with_mut(|s| {
                s.attachment_state.pending = s.attachment_state.pending.saturating_sub(1);
                s.attachment_state.previews.retain(|p| p.key != key);
                previews::sync_uploads(s);
            });
            return;
        }
        let current = target.current(&app.peek());
        app.with_mut(|s| {
            s.attachment_state.pending = s.attachment_state.pending.saturating_sub(1);
            let cancelled = !s.attachment_state.previews.iter().any(|p| p.key == key);
            if cancelled {
                previews::sync_uploads(s);
                return;
            }
            match result {
                Ok(None) => {
                    s.attachment_state.previews.retain(|p| p.key != key);
                }
                Ok(Some(a)) => {
                    library::uploaded(s, &a);
                    if let Some(row) = s
                        .attachment_state
                        .previews
                        .iter_mut()
                        .find(|p| p.key == key)
                    {
                        row.busy = false;
                        row.stored_id = Some(a.file.id.clone());
                        row.file = a.file.clone();
                    }
                    if current {
                        // Uploads keep their acquisition order among themselves, so a
                        // finished upload goes before any later-acquired upload. A saved
                        // file has no acquisition key and keeps the place it was attached.
                        let previews = &s.attachment_state.previews;
                        let acquired = |id: &str| {
                            previews
                                .iter()
                                .find(|p| p.stored_id.as_deref() == Some(id))
                                .map(|p| p.key)
                        };
                        let at = s
                            .chat
                            .attachments
                            .iter()
                            .position(|file| acquired(&file.id).is_some_and(|other| other > key))
                            .unwrap_or(s.chat.attachments.len());
                        s.chat.attachments.insert(at, a.file.clone());
                        s.chat.draft_activity.edited();
                    } else {
                        if let Some(d) = s.attachment_state.drafts.iter_mut().find(|d| {
                            Some(&d.0) == binding.as_ref()
                                && d.1 == a.project_directory_id
                                && d.2 as i64 == chat_id.unwrap_or(0)
                                && d.5 == epoch
                        }) {
                            if !d.4.iter().any(|v| v.id == a.file.id) {
                                d.4.push(a.file.clone());
                            }
                        }
                    }
                }
                Err(error)
                    if s.attachment_state
                        .previews
                        .iter()
                        .any(|p| p.key == key && !p.selected) =>
                {
                    s.attachment_state.previews.retain(|p| p.key != key);
                    if current {
                        s.chat.attachment_error = Some(
                            crate::features::errors::client_message(
                                &error,
                                "Couldn't open the file. Try again.",
                            )
                            .into(),
                        );
                    }
                }
                Err(error) => {
                    if let Some(row) = s
                        .attachment_state
                        .previews
                        .iter_mut()
                        .find(|p| p.key == key)
                    {
                        row.busy = false;
                        row.error = Some(format!("Upload not confirmed. {error}"));
                    }
                }
            }
            previews::sync_uploads(s);
        });
    });
}
pub(crate) fn retain_before_navigation(state: &mut AppState) -> bool {
    if state.chat.attachments.is_empty() && state.chat.attachment_uploads == 0 {
        return true;
    }
    if state.chat.draft_activity.composing {
        state.chat.attachment_error = Some("Finish typing before leaving this chat.".into());
        return false;
    }
    let (Some(binding), Some(project_directory)) =
        (state.auth.binding.clone(), workspace::directory_id(state))
    else {
        state.chat.attachment_error = Some(if state.chat.attachment_uploads > 0 {
            "Still saving this chat's files. Try again in a moment.".into()
        } else {
            "Reconnect before changing chats.".into()
        });
        return false;
    };
    let draft = (
        binding,
        project_directory,
        state.chat.selected_chat,
        state.chat.input.clone(),
        state.chat.attachments.clone(),
        state.chat.attachment_epoch,
    );
    if state.attachment_state.drafts.contains(&draft) {
        return true;
    }
    if state.attachment_state.drafts.len() >= 32 {
        state.chat.attachment_error =
            Some("Send or remove attached files before leaving this chat.".into());
        return false;
    }
    state.attachment_state.drafts.push(draft);
    true
}
pub(crate) fn blocks_send(state: &AppState) -> bool {
    state
        .attachment_state
        .previews
        .iter()
        .any(|p| p.target.current(state) && (p.busy || p.error.is_some()))
}
pub(crate) fn remove(mut app: Signal<AppState>, id: &str) {
    let mut state = app.write();
    state
        .attachment_state
        .previews
        .retain(|p| p.stored_id.as_deref() != Some(id));
    state.chat.attachments.retain(|a| a.id != id);
    state.chat.draft_activity.edited();
}
#[component]
pub(crate) fn FilePicker(
    app: Signal<AppState>,
    class: String,
    #[props(default)] photos: bool,
    #[props(default)] onpick: EventHandler<()>,
    children: Element,
) -> Element {
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    return rsx! {
        Button { class, r#type: "button", onclick: move |_| {
            pick_native_file(app, if photos { "image/*,video/*" } else { "*/*" });
            onpick.call(());
        }, {children} }
    };
    #[cfg(not(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    )))]
    {
        let mut attempt = use_signal(|| 0u64);
        rsx! {
            crate::primitives::controls::Form { class: "contents",
                onsubmit: move |event: FormEvent| event.prevent_default(),
                label { class,
                    acquisition::DialogInput { key: "{attempt}", app, photos, onpick,
                        onretire: move |_| { let next = attempt.peek().wrapping_add(1); attempt.set(next); }
                    }
                    {children}
                }
            }
        }
    }
}

// Prefer opening below the composer. A docked composer only flips when the
// three actions cannot fit; measurements use the active logical UI scale.
fn file_menu_placement(
    top: f64,
    bottom: f64,
    left: f64,
    width: f64,
    height: f64,
) -> (bool, f64, f64) {
    let below = (height - bottom - 16.0).max(0.0);
    let above = (top - 16.0).max(0.0);
    let upward = below < 160.0 && above > below;
    (
        upward,
        if upward { above } else { below }.min(520.0),
        (width - left - 16.0).clamp(0.0, 560.0),
    )
}

#[component]
pub(crate) fn SavedFiles(mut app: Signal<AppState>) -> Element {
    let mut open = use_signal(|| false);
    let mut trigger = use_signal(|| None::<MountedEvent>);
    let viewport = try_use_context::<crate::platform::viewport::Viewport>();
    let appearance = try_use_context::<crate::features::appearance::Appearance>();
    let mut placement = use_signal(|| (false, 240.0, 320.0));
    let _measure = use_resource(move || {
        let active = open();
        let node = trigger();
        let (width, height) = viewport.map(|v| (v.0)()).unwrap_or((1200.0, 800.0));
        let scale = appearance.map(|a| (a.scale)()).unwrap_or(1.0);
        async move {
            if !active {
                return;
            }
            let Some(node) = node else {
                return;
            };
            if let Ok(rect) = node.get_client_rect().await {
                placement.set(file_menu_placement(
                    rect.origin.y / scale,
                    (rect.origin.y + rect.size.height) / scale,
                    rect.origin.x / scale,
                    width,
                    height,
                ));
            }
        }
    });
    let (upward, room, width) = placement();
    use_effect(move || {
        if app.read().chat.loading_chat && *open.peek() {
            open.set(false);
        }
    });
    let loading_chat = app.read().chat.loading_chat;
    rsx! {
        Div {class:"composer-files text-xs", inert: if loading_chat { Some("true") } else { None },
            onkeydown:move |event: KeyboardEvent| if event.key()==Key::Escape && open(){event.prevent_default();event.stop_propagation();open.set(false);crate::features::conversations::composer::restore_mounted_focus(trigger());},
            Button {id:"desktop-add-files",r#type:"button",class:"composer-add hover:bg-kanto-hover",aria_label:"Add files",title:"Add files",aria_haspopup:"dialog",aria_expanded:open(),onmounted:move |event: MountedEvent|trigger.set(Some(event)),onclick:move |_|open.toggle(),crate::components::shared::icons::IconPlus {}}
            crate::primitives::motion::Presented { open: open(),
            if open() {
                Button {class:"fixed inset-0 z-20 border-0 bg-transparent",aria_label:"Close file menu",onclick:move |_|{open.set(false);crate::features::conversations::composer::restore_mounted_focus(trigger());}}
                Div {class:"composer-popover",role:"dialog",aria_label:"Composer files",aria_modal:"true",
                    "data-upward": upward.to_string(),
                    style: "--file-menu-room:{room}px;--file-menu-width:{width}px",
                    FilePicker { app, photos: true, class: "composer-menu-row hover:bg-kanto-hover focus-within:outline-2 focus-within:outline-kanto-accent",
                        onpick: move |_| {open.set(false);crate::features::conversations::composer::restore_mounted_focus(trigger());},
                        "Photos and videos…"
                    }
                    FilePicker {app, class:"composer-menu-row hover:bg-kanto-hover focus-within:outline-2 focus-within:outline-kanto-accent",
                        onpick: move |_| {open.set(false);crate::features::conversations::composer::restore_mounted_focus(trigger());},
                        crate::components::shared::icons::IconPlus {} "Upload files…"
                    }
                    Button {r#type:"button",class:"composer-menu-row hover:bg-kanto-hover",onclick:move |_|{open.set(false);open_library(app);},crate::components::shared::icons::MatchIcon { name: "folder" } "Saved files"}
                }
            }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_file_menu_prefers_down_and_only_flips_at_the_window_edge() {
        assert_eq!(
            file_menu_placement(500.0, 536.0, 600.0, 1862.0, 961.0),
            (false, 409.0, 560.0)
        );
        assert_eq!(
            file_menu_placement(800.0, 836.0, 600.0, 1280.0, 852.0),
            (true, 520.0, 560.0)
        );
        assert_eq!(
            file_menu_placement(300.0, 336.0, 800.0, 1024.0, 800.0),
            (false, 448.0, 208.0)
        );
    }

    #[cfg(not(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    )))]
    #[test]
    fn unrestricted_picker_omits_accept_instead_of_creating_an_empty_native_filter() {
        fn fixture() -> Element {
            let app = use_signal(AppState::default);
            rsx! {
                FilePicker { app, class: "", "All files" }
                FilePicker { app, class: "", photos: true, "Photos" }
            }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        let inputs = html
            .split("<input")
            .skip(1)
            .map(|part| part.split('>').next().unwrap())
            .filter(|input| input.contains("type=\"file\""))
            .collect::<Vec<_>>();
        assert_eq!(inputs.len(), 2);
        assert!(!inputs[0].contains("accept="));
        assert!(inputs[1].contains("accept=\"image/*,video/*\""));
    }
    #[test]
    fn selection_reserves_upload_slots_before_reading_and_preserves_text() {
        fn fixture() -> Element {
            let app = use_signal(|| {
                let mut state = AppState::default();
                state.projects.selected_id = Some("project".into());
                state.chat.input = "keep this draft".into();
                state
            });
            use_hook(move || {
                for _ in 0..20 {
                    attach_selection(
                        app,
                        StoredAttachment {
                            id: String::new(),
                            name: "fixture".into(),
                            content_type: "text/plain".into(),
                            size: 1,
                        },
                        std::future::pending(),
                    );
                }
                assert_eq!(app.peek().attachment_state.pending, 20);
                assert_eq!(app.peek().chat.attachment_uploads, 20);
                assert_eq!(app.peek().attachment_state.previews.len(), 20);
                assert!(app.peek().chat.attachment_error.is_none());
                assert!(blocks_send(&app.peek()));
                assert_eq!(app.peek().chat.input, "keep this draft");
            });
            rsx! {}
        }
        VirtualDom::new(fixture).rebuild_in_place();
    }
    #[test]
    fn attachment_navigation_retains_drafts_and_refuses_loss_at_the_bound() {
        let mut state = AppState::default();
        state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
            runtime_id: "a".repeat(32),
            principal_id: "fixture".into(),
            session_id: "b".repeat(64),
        });
        state.projects.selected_id = Some("workspace".into());
        state.chat.input = "original".into();
        state.chat.attachments.push(StoredAttachment {
            id: "att-fixture".into(),
            name: "note.txt".into(),
            content_type: "text/plain".into(),
            size: 1,
        });
        state.chat.draft_activity.composing = true;
        assert!(!retain_before_navigation(&mut state));
        assert_eq!(state.chat.input, "original");
        state.chat.draft_activity.composing = false;
        assert!(retain_before_navigation(&mut state));
        assert!(retain_before_navigation(&mut state));
        assert_eq!(state.attachment_state.drafts.len(), 1);
        state.chat.attachment_epoch += 1;
        assert!(retain_before_navigation(&mut state));
        assert_eq!(
            state.attachment_state.drafts.len(),
            2,
            "A→B→A retains a distinct draft"
        );
        for n in 2..32 {
            state.chat.input = n.to_string();
            assert!(retain_before_navigation(&mut state));
        }
        state.chat.input = "newer".into();
        assert!(!retain_before_navigation(&mut state));
        assert_eq!(state.chat.input, "newer");
        assert_eq!(state.chat.attachments.len(), 1);
        assert_eq!(state.attachment_state.drafts[0].3, "original");
        state.projects.selected_id = None;
        state.chat.attachment_error = None;
        assert!(!retain_before_navigation(&mut state));
        assert!(state
            .chat
            .attachment_error
            .as_deref()
            .unwrap()
            .contains("Reconnect before changing chats"));
        assert_eq!(state.chat.input, "newer");
        assert_eq!(state.chat.attachments.len(), 1);
    }
}

/// First-use acceptance moves acquisition previews with the same editor. The
/// navigation epoch stays unchanged; a later navigation still retires them.
pub(crate) fn materialized(state: &mut AppState, old_chat: i64, new_chat: i64) {
    let new = Target::capture(state);
    let mut old = new.clone();
    old.chat = old_chat as usize;
    for preview in &mut state.attachment_state.previews {
        if preview.target == old {
            preview.target = new.clone();
        }
    }
    if let Some(binding) = &mut state.attachment_state.workspace {
        if binding.target == old {
            binding.target = new.clone();
            binding.view.chat_id = new_chat;
        }
    }
    previews::sync_uploads(state);
}
