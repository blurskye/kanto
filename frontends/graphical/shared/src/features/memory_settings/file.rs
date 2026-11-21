//! File mode: the memory file edited as plain text. A save goes through only
//! while the file still holds the text this editor last loaded or saved.
use super::*;
use kanto_client::connection::ClientError;

#[component]
pub(super) fn MemoryFileSection(editor: MemoryEditor, #[props(default)] compact: bool) -> Element {
    let MemoryEditor {
        owner,
        file,
        file_reading,
        error,
        ..
    } = editor;
    let runtime = owner.peek().as_ref().unwrap().runtime.clone();
    let reading = file_reading();
    let Some(value) = file() else {
        return rsx! {
            Section { class: "settings-release-section", aria_label: "Memory file",
                h2 { "Memory file" }
            }
        };
    };
    let current = runtime.current();
    let saving = value.saving();
    let save_owner = runtime.clone();
    let reload_owner = runtime;
    // The phone keeps its own classes; the wide page uses the settings kit.
    let (field, input, alert, actions, button, note) = if compact {
        (
            "settings-release-field settings-release-field-wide",
            "",
            "settings-release-error",
            "settings-release-actions",
            "settings-release-action",
            "settings-release-help",
        )
    } else {
        (
            "sk-field",
            "sk-input",
            "sk-alert",
            "sk-toolbar",
            "sk-btn",
            "sk-note",
        )
    };
    let body = rsx! {
        label { class: field,
            Textarea { class: input, aria_label: "Memory file", rows: "16", placeholder: "Nothing saved yet.", value: value.text.clone(),
                oncompositionstart: move |_| file_edit(file, |f| f.composing = true),
                oncompositionend: move |_| file_edit(file, |f| f.composing = false),
                oninput: move |e: FormEvent| file_edit(file, |f| f.text = e.value()) }
        }
        if let Some(message) = value.validation_error() {
            p { role: "alert", class: alert, "{message}" }
        }
        if value.state == FileState::Changed {
            p { role: "alert", class: alert, "The memory file changed; reload before saving." }
        }
        if value.state == FileState::NotSaved {
            p { role: "alert", class: alert, "The memory file could not be saved. Your text was kept." }
        }
        Div { class: actions,
            Button { class: button, disabled: !current || !value.can_save(),
                onclick: move |_| save_file(file, save_owner.clone()),
                if saving { "Saving…" } else { "Save file" }
            }
            Button { class: button, disabled: !current || saving || reading,
                onclick: move |_| reload_file(file, file_reading, error, reload_owner.clone()), "Reload file" }
        }
        if let Some(text) = value.incoming.clone() {
            p { class: note, "Your text and the file differ. Choose which to keep." }
            label { class: field,
                span { "Current memory file" }
                Textarea { class: input, aria_label: "Current memory file", readonly: true, rows: "8", value: text }
            }
            Div { class: actions,
                Button { class: button, onclick: move |_| file_edit(file, FileDraft::use_incoming), "Use the file's text" }
                Button { class: button, onclick: move |_| file_edit(file, FileDraft::keep_text), "Keep my text" }
            }
        }
    };
    if !compact {
        return rsx! {
            crate::features::settings::kit::SkSection { title: "Memory file",
                Div { class: "sk-form", aria_label: "Memory file", {body} }
            }
        };
    }
    rsx! {
        Section { class: "settings-release-section", aria_label: "Memory file",
            h2 { "Memory file" }
            {body}
        }
    }
}

fn file_edit(mut file: Signal<Option<FileDraft>>, change: impl FnOnce(&mut FileDraft)) {
    file.with_mut(|slot| {
        if let Some(draft) = slot {
            change(draft);
        }
    });
}

pub(super) fn save_file(file: Signal<Option<FileDraft>>, owner: RequestOwner) {
    let Some(current) = file.peek().clone().filter(FileDraft::can_save) else {
        return;
    };
    if !owner.current() {
        return;
    }
    let (expected, text) = (current.loaded, current.text);
    let mut save = 0;
    file_edit(file, |f| save = f.begin_save());
    owner.clone().spawn(async move {
        let saving = || {
            file.try_peek()
                .is_ok_and(|f| f.as_ref().is_some_and(|f| f.saving_as(save)))
        };
        let response = requests::save_file(&owner, &saving, expected, text.clone()).await;
        if !saving() {
            return;
        }
        match response {
            requests::Attempt::Received(Ok(())) => file_edit(file, |f| f.saved(text)),
            requests::Attempt::Received(Err(ClientError::Conflict)) => {
                file_edit(file, |f| f.state = FileState::Changed)
            }
            _ => file_edit(file, |f| f.state = FileState::NotSaved),
        }
    });
}

/// Reads the memory file, one read at a time: a read asked for while another is
/// running does nothing, so an older reply can never replace a newer one.
/// `opening` is the read made when the editor opens; otherwise the user asked
/// for it. False means the read failed.
pub(super) async fn read_file(
    owner: &RequestOwner,
    mut file: Signal<Option<FileDraft>>,
    mut reading: Signal<bool>,
    opening: bool,
    current: impl Fn() -> bool,
) -> bool {
    if !current() || reading.replace(true) {
        return true;
    }
    let saves = file.peek().as_ref().map_or(0, |f| f.saves);
    let result = if opening {
        retry_read(&current, || requests::file(owner, &current)).await
    } else {
        requests::file(owner, &current).await
    };
    if let Ok(mut flag) = reading.try_write() {
        *flag = false;
    }
    if !owner.current() || !current() {
        return true;
    }
    match result {
        Ok(text) => {
            file.with_mut(|slot| match slot {
                Some(f) if opening => f.refresh(text, saves),
                Some(f) => f.review(text, saves),
                None => *slot = Some(FileDraft::new(text)),
            });
            true
        }
        Err(_) => false,
    }
}

pub(super) fn reload_file(
    file: Signal<Option<FileDraft>>,
    reading: Signal<bool>,
    mut error: Signal<Option<String>>,
    owner: RequestOwner,
) {
    if !owner.current() || file.peek().as_ref().is_some_and(FileDraft::saving) {
        return;
    }
    owner.clone().spawn(async move {
        if !read_file(&owner, file, reading, false, || owner.current()).await && owner.current() {
            error.set(Some(
                "The memory file could not be loaded. Your text was kept.".into(),
            ));
        }
    });
}
