//! Native/browser acquisition publishes into Saved files, then answers the exact
//! page chooser. It never attaches files to the conversation or follows navigation.
use super::*;
use crate::{
    features::attachments::{self, acquisition},
    primitives::controls::{Form, Input},
};
use kanto_contracts::attachments::UploadStart;

#[derive(Clone)]
struct Choice {
    owner: Owner,
    lease: BrowserInputLease,
    chooser: BrowserFileChooser,
}
impl Choice {
    fn capture(app: Signal<AppState>, handles: Handles) -> Option<Self> {
        let owner = Owner::capture(app, handles);
        if !owner.current() {
            return None;
        }
        let (lease, chooser) = choose_context(&handles.state.peek(), &owner.project)?;
        Some(Self {
            owner,
            lease,
            chooser,
        })
    }
    fn current(&self) -> bool {
        self.owner.current()
            && choose_context(&self.owner.handles.state.peek(), &self.owner.project)
                == Some((self.lease, self.chooser.clone()))
    }
}

async fn publish(
    choice: &Choice,
    selected: attachments::SelectedFile,
) -> Result<String, ClientError> {
    if !choice.current() {
        return Err(ClientError::StaleContext);
    }
    let endpoint = choice.owner.endpoint().await?;
    let progress = choice.clone();
    let attachment = endpoint
        .upload_attachment_stream(
            UploadStart {
                project_directory_id: choice
                    .owner
                    .project
                    .clone()
                    .ok_or(ClientError::InvalidRequest)?,
                chat_id: None,
                name: selected.file.name,
                content_type: selected.file.content_type,
                size: selected.file.size,
            },
            selected.read,
            move |_, _| progress.current(),
        )
        .await?;
    Ok(attachment.file.id)
}

fn finish(
    choice: &Choice,
    result: Result<Vec<String>, ClientError>,
    mut busy: Signal<bool>,
    mut error: Signal<Option<String>>,
) {
    busy.set(false);
    match result {
        Ok(ids) if choice.current() => {
            if send_files(&choice.owner, choice.lease, choice.chooser.id.clone(), ids) { error.set(None); }
            else { error.set(Some("Files are saved to the project. Choose them from Saved files to send them to the page.".into())); }
        }
        Ok(_) => error.set(Some("The page or control changed. Uploaded files remain in the original project's Saved files.".into())),
        Err(error_value) => error.set(Some(format!("{error_value} Check Saved files before uploading again."))),
    }
}

#[component]
pub(super) fn UploadFiles(app: Signal<AppState>, handles: Handles, disabled: bool) -> Element {
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    {
        return rsx! {
            button { r#type: "button", disabled: disabled || busy(),
                onclick: move |_| {
                    let Some(choice) = Choice::capture(app, handles) else { return; };
                    busy.set(true);
                    spawn(async move {
                        let result = async {
                            let Some(selected) = attachments::selected_android_file("*/*").await? else { return Ok(vec![]); };
                            if !choice.current() { return Err(ClientError::StaleContext); }
                            Ok(vec![publish(&choice, selected).await?])
                        }.await;
                        if matches!(&result, Ok(ids) if ids.is_empty()) { busy.set(false); return; }
                        finish(&choice, result, busy, error);
                    });
                }, "Upload file to page"
            }
            if let Some(error) = error() { p { role: "alert", "{error}" } }
        };
    }
    #[cfg(not(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    )))]
    {
        let mut name = use_signal(|| None::<String>);
        let mut opened = use_signal(|| None::<Choice>);
        use_effect(move || {
            if name.peek().is_none() {
                name.set(Some(acquisition::input_name()));
            }
        });
        let change_name = name();
        let cancel_name = name();
        let multiple = handles
            .state
            .read()
            .view
            .as_ref()
            .and_then(|view| view.file_chooser.as_ref())
            .is_some_and(|chooser| chooser.multiple);
        rsx! {
            Form { class: "kanto-browser-upload", onsubmit: move |event: FormEvent| event.prevent_default(),
                input { r#type: "hidden", name: acquisition::RETURN_TICKET, value: name() }
                label {
                    "Upload files to page"
                    Input { r#type: "file", multiple, name: name(), aria_label: "Upload files to page",
                        disabled: disabled || busy() || opened.read().is_some() || name().is_none(),
                        onclick: move |event: MouseEvent| {
                            if disabled || busy() || opened.peek().is_some() { event.prevent_default(); return; }
                            let Some(choice) = Choice::capture(app, handles) else { event.prevent_default(); return; };
                            opened.set(Some(choice));
                        },
                        oncancel: move |_| {
                            if *name.peek() == cancel_name { opened.set(None); name.set(Some(acquisition::input_name())); }
                        },
                        onchange: move |event: FormEvent| {
                            let Some(name_value) = change_name.as_deref() else { return; };
                            let Some(files) = acquisition::returned_files(&event, name_value) else { return; };
                            let choice = opened.write().take();
                            name.set(Some(acquisition::input_name()));
                            let Some(choice) = choice else { return; };
                            if files.is_empty() || !choice.current() { return; }
                            if files.len() > MAX_CHOSEN_FILES || (!choice.chooser.multiple && files.len() != 1) {
                                error.set(Some(format!("Choose at most {} files.", if choice.chooser.multiple { MAX_CHOSEN_FILES } else { 1 })));
                                return;
                            }
                            // Capture descriptors synchronously after validating the original
                            // dialog owner. No pathname is reopened after later navigation.
                            let selected = files.into_iter().map(attachments::selected_file).collect::<Vec<_>>();
                            busy.set(true);
                            spawn(async move {
                                let result = async {
                                    let mut ids = vec![];
                                    for read in selected {
                                        if !choice.current() { return Err(ClientError::StaleContext); }
                                        let selection = read.await?.ok_or(ClientError::InvalidRequest)?;
                                        ids.push(publish(&choice, selection).await?);
                                    }
                                    Ok(ids)
                                }.await;
                                finish(&choice, result, busy, error);
                            });
                        }
                    }
                }
            }
            if let Some(error) = error() { p { role: "alert", "{error}" } }
        }
    }
}
