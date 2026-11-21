//! Scoped ordinary portable backup/import. Protected custody is a distinct,
//! unsupported operation, never a DB/WAL copy or a pretend encrypted bundle.
use crate::primitives::controls::{Button, Input};
use crate::{
    features::storage::maintenance::RequestStamp, models::AppState, platform::clipboard::Clipboard,
};
use base64::Engine;
use dioxus::prelude::*;
use kanto_client::{bots::BotConnection, connection::ClientError};
use kanto_contracts::{bots::Bot, data_maintenance::*};

fn apply_refused(error: &ClientError) -> bool {
    crate::features::settings_services::write_settled::<()>(&Err(error.clone()))
        || matches!(error, ClientError::Rejected(410 | 429))
}

enum ImportOutcome {
    Imported(ImportResult),
    Refused,
    Unknown,
}

impl ImportOutcome {
    fn classify(response: Result<ImportResult, ClientError>, preview_id: &str) -> Self {
        match response {
            Ok(value)
                if value.preview_id == preview_id
                    && value.outcome == MaintenanceOutcome::Applied
                    && value.verified =>
            {
                Self::Imported(value)
            }
            Ok(value)
                if value.preview_id == preview_id
                    && value.outcome == MaintenanceOutcome::Cancelled
                    && value.verified =>
            {
                Self::Refused
            }
            Err(error) if apply_refused(&error) => Self::Refused,
            _ => Self::Unknown,
        }
    }

    fn message(&self) -> Option<String> {
        let count = |n, noun| format!("{n} {noun}{}", if n == 1 { "" } else { "s" });
        match self {
            Self::Imported(value) => {
                match (value.new_chat_ids.len(), value.imported_agent_ids.len()) {
                    (0, 0) => None,
                    (chats, 0) => Some(format!("Imported {}", count(chats, "chat"))),
                    (0, agents) => Some(format!("Imported {}", count(agents, "agent"))),
                    (chats, agents) => Some(format!(
                        "Imported {} and {}",
                        count(chats, "chat"),
                        count(agents, "agent")
                    )),
                }
            }
            Self::Refused => Some("Couldn't import. Try again.".into()),
            Self::Unknown => None,
        }
    }
}

#[component]
fn ImportConflictChoices(
    collision: ImportCollision,
    mut decisions: Signal<Vec<ImportDecision>>,
    disabled: bool,
) -> Element {
    let key = collision.key.clone();
    let choice = decisions
        .read()
        .iter()
        .find(|d| d.key == key)
        .map(|d| d.choice);
    let selected = match choice {
        Some(ImportChoice::Skip) => "skip",
        Some(ImportChoice::KeepBoth) => "keep_both",
        None => "",
    };
    rsx! {
        label { class: "kanto-setting-row",
            span { "{collision.name}" }
            select { class: "kanto-field", value: selected, disabled,
                onchange: move |event: FormEvent| {
                    let value = match event.value().as_str() {
                        "skip" => Some(ImportChoice::Skip),
                        "keep_both" => Some(ImportChoice::KeepBoth),
                        _ => None,
                    };
                    let mut choices = decisions.write();
                    choices.retain(|d| d.key.preview_id == key.preview_id && d.key != key);
                    if let Some(choice) = value { choices.push(ImportDecision { key: key.clone(), choice }); }
                },
                option { value: "", "Choose" }
                option { value: "skip", "Skip" }
                option { value: "keep_both", "Keep both · {collision.copy_name}" }
            }
        }
    }
}

fn accept_bots(
    previous: &mut Option<(RequestStamp, Vec<Bot>)>,
    stamp: RequestStamp,
    read: Result<Vec<Bot>, ClientError>,
) {
    if let Ok(bots) = read {
        *previous = Some((stamp, bots));
    }
}

const BACKUP_TOO_LARGE: &str = "That file is over 8 MiB.";

fn parse_import(
    text: &str,
    destination: Option<String>,
) -> Result<ImportPreviewRequest, &'static str> {
    if text.len() > MAX_BACKUP_BYTES {
        return Err(BACKUP_TOO_LARGE);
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
#[component]
pub(crate) fn BackupImportSettingsPanel(
    app: Signal<AppState>,
    #[props(default = true)] active: bool,
    #[props(default = true)] compact: bool,
) -> Element {
    let mut bot_choices = use_signal(|| None::<(RequestStamp, Vec<Bot>)>);
    let mut refresh_bots = use_signal(|| 0u64);
    let mut scope = use_signal(|| "agents".to_owned());
    let mut bot_id = use_signal(String::new);
    let mut input = use_signal(String::new);
    let mut import_open = use_signal(|| false);
    let mut input_name = use_signal(|| None::<String>);
    let mut file_reading = use_signal(|| false);
    use_effect(move || {
        if input_name.peek().is_none() {
            input_name.set(Some(crate::features::attachments::acquisition::input_name()));
        }
    });
    let mut output = use_signal(String::new);
    let mut preview = use_signal(|| None::<ImportPreview>);
    let decisions = use_signal(Vec::<ImportDecision>::new);
    let mut result = use_signal(|| None::<String>);
    let mut shortcut_import_pending = use_signal(|| false);
    let mut import_error = use_signal(|| None::<String>);
    let mut source = use_signal(|| None::<RequestStamp>);
    let mut generation = use_signal(|| 0u64);
    let mut busy = use_signal(|| false);
    let mut unknown = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let clipboard = try_consume_context::<Clipboard>().unwrap_or_default();
    let shortcuts = try_consume_context::<crate::features::shortcuts::Shortcuts>();
    let platform = crate::platform::input::shortcut_platform();
    let mut shortcut_preview = use_signal(|| None::<ShortcutPreview>);
    let (account, machine) = {
        let state = app.read();
        (
            state.auth.selection_epoch.clone(),
            state.runtime.selection_epoch.clone(),
        )
    };
    let importing_chats = import_open()
        && serde_json::from_str::<PortableBackup>(&input())
            .is_ok_and(|b| matches!(b.data, PortableData::Transcripts(_)));
    let wants_bots = active && (scope() == "transcripts" || importing_chats);
    let choices = bot_choices
        .read()
        .clone()
        .filter(|(stamp, _)| stamp.current(stamp.generation));
    let bots_current = choices.is_some();
    let bots = choices.map(|(_, bots)| bots).unwrap_or_default();
    use_resource(use_reactive!(|wants_bots, account, machine| {
        let request = refresh_bots();
        let stamp = RequestStamp::capture(app, request);
        let _ = (account, machine);
        async move {
            if !wants_bots {
                return;
            }
            let response = super::appearance::retry_device_read(|| async {
                if !stamp.current(*refresh_bots.peek()) {
                    return Err(ClientError::Offline);
                }
                stamp
                    .source
                    .connection
                    .endpoint
                    .as_ref()
                    .map_err(Clone::clone)?
                    .bots()
                    .await
            })
            .await;
            if stamp.current(*refresh_bots.peek()) && response.is_ok() {
                accept_bots(&mut bot_choices.write(), stamp, response);
            }
        }
    }));
    use_effect(move || {
        if shortcut_import_pending() && shortcuts.is_some_and(|owner| !(owner.saving)()) {
            shortcut_import_pending.set(false);
            if import_error.peek().is_none() {
                shortcut_preview.set(None);
                import_open.set(false);
            }
        }
    });
    let current = source
        .read()
        .as_ref()
        .is_some_and(|s| s.current(generation()));
    let export_bots = bots.clone();
    let export = move |_| {
        if !active || busy() {
            return;
        }
        if scope() == "shortcuts" {
            let Some(owner) = shortcuts.filter(|o| (o.ready)() && !(o.saving)()) else {
                return;
            };
            match serde_json::to_string_pretty(&*owner.value.peek()) {
                Ok(text) => {
                    #[cfg(target_arch = "wasm32")]
                    if let Err(message) = download_export(&text) {
                        error.set(Some(message.into()));
                        return;
                    }
                    output.set(text);
                    source.set(Some(RequestStamp::capture(app, generation())));
                    preview.set(None);
                    error.set(None);
                }
                Err(_) => error.set(Some(
                    "Couldn't create the keyboard shortcuts export.".into(),
                )),
            }
            return;
        }
        let selection = if scope() == "agents" {
            BackupScope::AgentProfiles
        } else {
            if !export_bots.iter().any(|b| b.id == bot_id()) {
                error.set(Some("Choose a bot to export its chats.".into()));
                return;
            }
            BackupScope::BotTranscripts { bot_id: bot_id() }
        };
        generation += 1;
        let stamp = RequestStamp::capture(app, generation());
        busy.set(true);
        error.set(None);
        spawn(async move {
            let response = async {
                stamp
                    .source
                    .connection
                    .endpoint
                    .as_ref()
                    .map_err(Clone::clone)?
                    .export_backup(ExportRequest { scope: selection })
                    .await
            }
            .await;
            if !stamp.current(generation()) {
                busy.set(false);
                return;
            }
            match response {
                Ok(bundle) => match serde_json::to_string(&bundle) {
                    Ok(text) => {
                        #[cfg(target_arch = "wasm32")]
                        if let Err(message) = download_export(&text) {
                            error.set(Some(message.into()));
                        }
                        output.set(text);
                        source.set(Some(stamp));
                        preview.set(None);
                    }
                    Err(_) => error.set(Some(
                        "Couldn't create the export. Nothing was copied.".into(),
                    )),
                },
                Err(_) => error.set(Some("The export didn't finish. Try again.".into())),
            }
            busy.set(false);
        });
    };
    let make_preview = move |_| {
        if !active || busy() || unknown() || shortcut_import_pending() {
            return;
        }
        import_error.set(None);
        shortcut_preview.set(None);
        if let Ok(after) = crate::features::shortcuts::Bindings::parse(&input(), platform) {
            let Some(owner) = shortcuts.filter(|o| (o.ready)() && !(o.saving)()) else {
                error.set(Some("Keyboard shortcuts aren't available yet.".into()));
                return;
            };
            shortcut_preview.set(Some(ShortcutPreview {
                before: owner.value.peek().clone(),
                after,
                text: input(),
            }));
            preview.set(None);
            error.set(None);
            return;
        }
        let request = match parse_import(&input(), bots_current.then(|| bot_id())) {
            Ok(value) => value,
            Err(message) => {
                error.set(Some(message.into()));
                return;
            }
        };
        generation += 1;
        let stamp = RequestStamp::capture(app, generation());
        busy.set(true);
        error.set(None);
        result.set(None);
        spawn(async move {
            let response = async {
                stamp
                    .source
                    .connection
                    .endpoint
                    .as_ref()
                    .map_err(Clone::clone)?
                    .preview_import(request)
                    .await
            }
            .await;
            if !stamp.current(generation()) {
                busy.set(false);
                return;
            }
            match response {
                Ok(value) => {
                    preview.set(Some(value));
                    source.set(Some(stamp));
                    unknown.set(false);
                }
                Err(_) => error.set(Some(
                    "This file can't be imported. Nothing was changed.".into(),
                )),
            }
            busy.set(false);
        });
    };
    let apply = move |_| {
        if !active || busy() || shortcut_import_pending() {
            return;
        }
        if let Some(value) = shortcut_preview() {
            if unknown() {
                return;
            }
            let Some(owner) = shortcuts else {
                return;
            };
            if !value.current(&input(), &owner.value.peek()) || !(owner.ready)() || (owner.saving)()
            {
                import_error.set(Some("Preview the shortcuts again.".into()));
                return;
            }
            shortcut_import_pending.set(owner.change(value.after, platform, import_error));
            return;
        }
        if !current {
            return;
        }
        let Some(value) = preview() else {
            return;
        };
        if !value.ready(&decisions()) {
            return;
        }
        generation += 1;
        let stamp = RequestStamp::capture(app, generation());
        busy.set(true);
        error.set(None);
        import_error.set(None);
        let preview_id = value.id.clone();
        let observing = unknown();
        let request = value.apply_request(&decisions(), observing);
        spawn(async move {
            let response = async {
                stamp
                    .source
                    .connection
                    .endpoint
                    .as_ref()
                    .map_err(Clone::clone)?
                    .apply_import(request)
                    .await
            }
            .await;
            if !stamp.current(generation()) {
                busy.set(false);
                return;
            }
            source.set(Some(stamp));
            let outcome = if observing && response.is_err() {
                ImportOutcome::Unknown
            } else {
                ImportOutcome::classify(response, &preview_id)
            };
            let message = outcome.message();
            match outcome {
                ImportOutcome::Imported(value) => {
                    if !value.new_chat_ids.is_empty() {
                        app.with_mut(crate::features::projects::state::invalidate_chat_list_epoch);
                    }
                    if !value.imported_agent_ids.is_empty() {
                        crate::features::configuration::reload(app);
                    }
                    result.set(message);
                    preview.set(None);
                    unknown.set(false);
                    import_open.set(false);
                }
                ImportOutcome::Refused => {
                    unknown.set(false);
                    import_error.set(message);
                }
                ImportOutcome::Unknown => {
                    unknown.set(true);
                    result.set(None);
                    app.with_mut(crate::features::projects::state::invalidate_chat_list_epoch);
                }
            }
            busy.set(false);
        });
    };
    let copying = clipboard.clone();
    let copy = move |_| {
        if !active || !current {
            return;
        }
        let text = output();
        let writing = copying.write(text);
        spawn(async move {
            if writing.await.is_err() {
                error.set(Some(
                    "Copy didn't finish. Choose a smaller export and try again.".into(),
                ));
            }
        });
    };
    if !compact {
        return rsx! {
            desktop::DesktopBackup {
                app, active, bots, bots_current, scope, bot_id, input, import_open, input_name, file_reading, output,
                preview, decisions, shortcut_preview, result, generation, busy, unknown, error, current, shortcut_import_pending, import_error,
                shortcuts: shortcuts.is_some(),
                export: EventHandler::new(export),
                make_preview: EventHandler::new(make_preview),
                apply: EventHandler::new(apply),
            }
        };
    }
    rsx! {
        section {class:"settings-backup",aria_label:"Import and export",
            h2 {class:"mb-2 text-xs font-medium text-kanto-muted","Export"}
            div {class:"rounded-xl border border-kanto-border bg-kanto-panel px-3",
                label {class:"kanto-setting-row border-b border-kanto-border",span {class:"settings-row-icon settings-desktop-icon",crate::features::settings_controls::SettingsMenuIcon {name:"download"}} span {class:"flex-1","What to export"} select {class:"kanto-field",value:scope(),disabled:!active||busy(),onchange:move |event:FormEvent|scope.set(event.value()),option {value:"agents","Agent profiles"} option {value:"transcripts","Bot chats"} if shortcuts.is_some() { option {value:"shortcuts","Keyboard shortcuts"} }}}
                if scope()=="transcripts" {
                    Button {class:"kanto-button mt-2",disabled:!active||busy()||unknown(),onclick:move |_|refresh_bots += 1,"Load bots"}
                    label {class:"kanto-setting-row",span {"Bot"} select {class:"kanto-field",value:bot_id(),disabled:!active||busy()||!bots_current||unknown(),onchange:move |event:FormEvent|{bot_id.set(event.value());preview.set(None);},option {value:"","Choose a bot"} for bot in bots.iter(){option {value:bot.id.clone(),"{bot.name}"}}}}
                }
                div {class:"kanto-setting-row",
                    span {class:"grid gap-1",span {"Download export"} small {class:"text-xs text-kanto-muted","Leaves out sign-ins, secrets and drafts"}}
                    Button {class:"kanto-button",disabled:!active||busy()||unknown(),onclick:export,"Export"}
                }
            }
            if current && !output().is_empty(){
                p {class:"mt-3 text-xs text-kanto-muted","{output().len()} bytes · not encrypted, keep it private"}
                a {class:"kanto-button mt-2 inline-flex",href:export_url(&output()),download:"kanto-export.json","Download export"}
                details {class:"settings-release-more",summary {"Copy export instead"}
                    Button {class:"kanto-button mt-2",disabled:!active||output().len()>MAX_BACKUP_BYTES,onclick:copy,"Copy JSON"}
                }
            }
            h2 {class:"mb-2 mt-7 text-xs font-medium text-kanto-muted","Import"}
            div {class:"kanto-setting-row rounded-xl border border-kanto-border bg-kanto-panel px-3",
                span {class:"settings-row-icon settings-desktop-icon",crate::features::settings_controls::SettingsMenuIcon {name:"file-code"}}
                span {class:"grid gap-1",span {class:"text-[13px] font-medium","Import an export"} small {class:"text-xs text-kanto-muted","Agent profiles, bot chats or keyboard shortcuts"}}
                if let Some(message) = result().filter(|_| current) { span {role:"status",class:"text-xs text-kanto-muted","{message}"} }
                if unknown() && !import_open() { if let Some(message) = import_error() { span {role:"alert",class:"text-xs text-kanto-danger","{message}"} } }
                Button {class:"kanto-button",disabled:!active || busy() || file_reading(),onclick:move |_|{ if !unknown() { import_error.set(None); } import_open.set(true); },"Import"}
            }
            if import_open() {
            crate::features::dialogs::SettingsDialog {title:if compact {"Import an export"} else {"Import file"},desktop:!compact,blocked:busy() || file_reading() || shortcut_import_pending(),on_close:move |_|import_open.set(false),
            p {class:"mt-2 text-xs text-kanto-muted","Choose an export file. Nothing is imported until you confirm."}
            form {onsubmit:move |e:FormEvent|e.prevent_default(),
                input {r#type:"hidden",name:crate::features::attachments::acquisition::RETURN_TICKET,value:input_name()}
                label {class:"grid gap-1","Export file",
                    Input {class:"kanto-field",r#type:"file",name:input_name(),accept:".json,application/json",disabled:!active || busy() || unknown() || file_reading() || input_name().is_none(),
                        onchange:move |event:FormEvent| {
                            use crate::features::attachments::acquisition;
                            if !active || busy() || unknown() || file_reading() { return; }
                            let Some(name)=input_name() else { return; };
                            let Some(mut files)=acquisition::returned_files(&event,&name) else { return; };
                            import_error.set(None);
                            input_name.set(Some(acquisition::input_name()));
                            if files.is_empty() { return; }
                            if files.len()!=1 {error.set(Some("Choose one export file.".into()));return;}
                            let file=files.remove(0);
                            if file.size()>MAX_BACKUP_BYTES as u64 {error.set(Some(BACKUP_TOO_LARGE.into()));return;}
                            let stamp=RequestStamp::capture(app,generation());
                            file_reading.set(true);
                            spawn(async move {
                                let read=file.read_string().await;
                                file_reading.set(false);
                                if !stamp.current(generation()) {return;}
                                match read {
                                    Ok(text) if text.len()<=MAX_BACKUP_BYTES => {input.set(text);preview.set(None);error.set(None);},
                                    _=>error.set(Some("Could not read the export file as UTF-8 JSON (up to 8 MiB).".into())),
                                }
                            });
                        }
                    }
                }
            }
            if file_reading() {p {role:"status","Reading export file…"}}
            if serde_json::from_str::<PortableBackup>(&input()).is_ok_and(|b| matches!(b.data, PortableData::Transcripts(_))) {
            Button {class:"kanto-button mt-2",disabled:!active||busy()||unknown(),onclick:move |_|refresh_bots += 1,"Load bots for chat import"}
            label {class:"kanto-setting-row",span {"Add chats to"} select {class:"kanto-field",value:bot_id(),disabled:!active||busy()||!bots_current||unknown(),onchange:move |event:FormEvent|{bot_id.set(event.value());preview.set(None);},option {value:"","Choose a bot"} for bot in bots.iter(){option {value:bot.id.clone(),"{bot.name}"}}}}
            p {class:"text-xs text-kanto-muted","Imported chats are added as new chats on this bot."}
            }
            details {class:"settings-release-more",summary {"Paste JSON instead"}
                textarea {class:"kanto-field mt-2 w-full min-h-40",aria_label:"Portable backup JSON to import",value:input(),disabled:!active||busy()||unknown()||file_reading(),oninput:move |event:FormEvent|{input.set(event.value());preview.set(None);import_error.set(None);}}
            }
            div {class:"mt-3 flex flex-wrap gap-2",
                Button {class:"kanto-button",disabled:!active||busy()||file_reading()||input().is_empty()||unknown(),onclick:make_preview,"Verify and preview import"}
                Button {class:"kanto-button",disabled:!active||busy()||unknown(),onclick:move |_|{input.set(String::new());preview.set(None);},"Discard import draft"}
            }
            if let Some(value)=shortcut_preview() {
                div {class:"mt-4 rounded-xl border border-kanto-border bg-kanto-panel p-3",
                    p {"Keyboard shortcuts"}
                    p {class:"text-xs text-kanto-muted","Replaces this device's custom shortcuts."}
                    if value.text != input() {p {role:"status","The file changed. Preview again."}}
                    Button {class:"kanto-button",disabled:!active || busy() || shortcut_import_pending() || value.text != input(),onclick:apply,"Import"}
                }
            }
            if current {
                if let Some(value)=preview(){
                    div {class:"mt-4 border-t border-kanto-border pt-3",
                        p {"{value.items} items · {value.messages} visible messages · expires {value.expires_at}"}
                        for collision in value.collisions.iter() {
                            ImportConflictChoices { collision: collision.clone(), decisions, disabled: !active || busy() || unknown() }
                        }
                        ul {class:"mt-2 text-xs text-kanto-muted",for kept in value.preservation.iter() {li {"{kept}"}}}
                        Button {class:"kanto-button mt-3",disabled:!active||busy()||!value.ready(&decisions()),onclick:apply,if unknown() { "See what was imported" } else { "Import this verified preview" }}
                    }
                }
            }
            if let Some(message)=import_error().or_else(|| error()){p {role:"alert",class:"mt-3 text-xs text-kanto-danger","{message}"}}
            }
            }
            p {class:"mt-7 text-xs text-kanto-muted","This isn't a full restore. Providers, other settings and attachments aren't included."}
            if let Some(message)=error().filter(|_| !import_open()){p {role:"alert",class:"mt-3 text-xs text-kanto-danger","{message}"}}
        }
    }
}
mod desktop;

#[derive(Clone)]
struct ShortcutPreview {
    before: crate::features::shortcuts::Bindings,
    after: crate::features::shortcuts::Bindings,
    text: String,
}
impl ShortcutPreview {
    fn current(&self, text: &str, before: &crate::features::shortcuts::Bindings) -> bool {
        self.text == text && self.before == *before
    }
}
fn export_url(text: &str) -> String {
    format!(
        "data:application/json;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(text.as_bytes())
    )
}
#[cfg(target_arch = "wasm32")]
fn download_export(text: &str) -> Result<(), &'static str> {
    use wasm_bindgen::JsCast;
    let document = web_sys::window()
        .and_then(|w| w.document())
        .ok_or("Could not start the download. Use Download export below.")?;
    let link = document
        .create_element("a")
        .map_err(|_| "Could not create the download.")?;
    link.set_attribute("href", &export_url(text))
        .map_err(|_| "Could not prepare the download.")?;
    link.set_attribute("download", "kanto-export.json")
        .map_err(|_| "Could not name the download.")?;
    let link = link
        .dyn_into::<web_sys::HtmlElement>()
        .map_err(|_| "Could not start the download.")?;
    let body = document.body().ok_or("Could not start the download.")?;
    body.append_child(&link)
        .map_err(|_| "Could not start the download.")?;
    link.click();
    link.remove();
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_file_roundtrip_uses_conflict_validation_and_rejects_a_changed_preview() {
        use crate::features::shortcuts::{Bindings, Chord};
        use kanto_frontend_shared::commands::shortcuts::{ShortcutAction, ShortcutPlatform};
        let platform = ShortcutPlatform::WindowsLinux;
        let bindings = Bindings::default()
            .changed(
                ShortcutAction::NewChat,
                Some(0),
                Some(Chord {
                    key: "j".into(),
                    control: true,
                    meta: false,
                    alt: true,
                    shift: false,
                }),
                platform,
            )
            .unwrap();
        let text = serde_json::to_string_pretty(&bindings).unwrap();
        let after = Bindings::parse(&text, platform).unwrap();
        assert_eq!(
            after.chords(ShortcutAction::NewChat, platform),
            bindings.chords(ShortcutAction::NewChat, platform)
        );
        let preview = ShortcutPreview {
            before: Bindings::default(),
            after,
            text: text.clone(),
        };
        assert!(preview.current(&text, &Bindings::default()));
        assert!(!preview.current(&(text + " "), &Bindings::default()));
        assert!(!preview.current(&preview.text, &bindings));
        assert!(Bindings::parse(r#"{"secret":"not a keymap"}"#, platform).is_err());
    }
    #[test]
    fn download_preserves_exact_export_bytes() {
        let text = "日本語\r\n🦀";
        let url = export_url(text);
        let encoded = url.strip_prefix("data:application/json;base64,").unwrap();
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .unwrap(),
            text.as_bytes()
        );
    }
    #[test]
    fn definite_import_refusals_allow_a_fresh_preview_but_lost_responses_do_not() {
        assert!(apply_refused(&ClientError::Conflict));
        assert!(apply_refused(&ClientError::Rejected(410)));
        assert!(!apply_refused(&ClientError::Offline));
        assert!(!apply_refused(&ClientError::Rejected(503)));
        assert!(!apply_refused(&ClientError::InvalidResponse));
    }
    #[test]
    fn backup_import_feedback_requires_a_verified_matching_result() {
        let applied = ImportResult {
            preview_id: "preview".into(),
            expected_revision: 1,
            decisions: Vec::new(),
            outcome: MaintenanceOutcome::Applied,
            new_chat_ids: vec![7],
            imported_agent_ids: vec!["disabled-agent".into()],
            verified: true,
        };
        let success = ImportOutcome::classify(Ok(applied.clone()), "preview");
        assert_eq!(
            success.message().as_deref(),
            Some("Imported 1 chat and 1 agent")
        );
        let mut single = applied.clone();
        single.imported_agent_ids.clear();
        assert_eq!(
            ImportOutcome::Imported(single).message().as_deref(),
            Some("Imported 1 chat")
        );
        let mut agents = applied.clone();
        agents.new_chat_ids.clear();
        agents
            .imported_agent_ids
            .push("another-disabled-agent".into());
        assert_eq!(
            ImportOutcome::Imported(agents).message().as_deref(),
            Some("Imported 2 agents")
        );
        assert!(matches!(success, ImportOutcome::Imported(value) if value == applied));
        let refused = ImportOutcome::classify(Err(ClientError::Conflict), "preview");
        assert_eq!(
            refused.message().as_deref(),
            Some("Couldn't import. Try again.")
        );
        for unknown in [
            ImportOutcome::classify(
                Ok(ImportResult {
                    verified: false,
                    ..applied.clone()
                }),
                "preview",
            ),
            ImportOutcome::classify(Ok(applied), "other"),
            ImportOutcome::classify(Err(ClientError::Offline), "preview"),
        ] {
            assert_eq!(unknown.message(), None);
        }
    }

    #[test]
    fn failed_prerequisite_read_keeps_previous_bot_choices() {
        fn scene() -> Element {
            let app = use_signal(AppState::default);
            let previous = RequestStamp::capture(app, 1);
            let bot: Bot = serde_json::from_value(serde_json::json!({
                "id": "bot", "name": "Helper", "icon": "", "instructions": "", "agent_id": "",
                "provider": "", "model": "", "thinking_variant": "", "created_at": 0
            }))
            .unwrap();
            let mut choices = Some((previous, vec![bot.clone()]));
            accept_bots(
                &mut choices,
                RequestStamp::capture(app, 2),
                Err(ClientError::Offline),
            );
            let (stamp, bots) = choices.unwrap();
            assert_eq!(stamp.generation, 1);
            assert_eq!(bots, vec![bot]);
            rsx! {}
        }
        VirtualDom::new(scene).rebuild_in_place();
    }

    #[test]
    fn compact_boundary_export_can_be_parsed_for_import() {
        let mut bundle = PortableBackup {
            format_version: 1,
            exported_at: 1,
            data: PortableData::Transcripts(vec![PortableChat {
                source_id: 1,
                title: "Boundary".into(),
                messages: vec![PortableMessage {
                    role: PortableRole::Assistant,
                    text: String::new(),
                    created_at: "now".into(),
                }],
            }]),
            sha256: "a".repeat(64),
            exclusions: Vec::new(),
        };
        let overhead = serde_json::to_string(&bundle).unwrap().len();
        if let PortableData::Transcripts(chats) = &mut bundle.data {
            chats[0].messages[0].text = "x".repeat(MAX_BACKUP_BYTES - overhead);
        }
        let text = serde_json::to_string(&bundle).unwrap();
        assert_eq!(text.len(), MAX_BACKUP_BYTES);
        assert!(serde_json::to_string_pretty(&bundle).unwrap().len() > MAX_BACKUP_BYTES);
        assert_eq!(
            parse_import(&text, Some("bot".into())).unwrap().backup,
            bundle
        );
        assert_eq!(
            parse_import(&(text + " "), Some("bot".into())).unwrap_err(),
            "That file is over 8 MiB."
        );
    }

    #[test]
    fn rejected_import_never_normalizes_or_replaces_mounted_input() {
        let input = "\r\n日本語 e\u{301} 👩🏽‍💻\n".to_owned();
        let before = input.as_bytes().to_vec();
        assert!(parse_import(&input, None).is_err());
        assert_eq!(input.as_bytes(), before);
    }
    #[test]
    fn credential_payload_is_not_an_ordinary_import() {
        let value = r#"{"format_version":1,"exported_at":1,"data":{"agent_profiles":[]},"sha256":"not-real","exclusions":[],"credentials":{"token":"private"}}"#;
        assert!(parse_import(value, None).is_err());
    }
}
