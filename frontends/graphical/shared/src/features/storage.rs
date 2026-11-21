//! Canonical SQLite/local files and local memory-index settings.
//! No frontend filesystem access, fabricated usage, or unsafe cleanup.
pub(crate) mod maintenance;

use crate::features::draft::{Activity, Edit};
use crate::features::settings::kit::SkSection;
use crate::features::settings_controls::{SettingsInfoRow, SettingsSelectRow};
use crate::features::{
    run_view,
    settings_services::{write_settled, RequestOwner},
};
use crate::models::AppState;
use crate::primitives::controls::{Button, Div, Section};
use dioxus::prelude::*;
use kanto_client::connection::ClientError;
use kanto_contracts::infrastructure::{InfrastructureSettings, SaveInfrastructureRequest};

fn database_kind_label(kind: &str) -> &'static str {
    match kind {
        "postgres" => "PostgreSQL (unsupported)",
        "sqlite" => "SQLite",
        _ => "Unknown",
    }
}
fn external_storage_configured(kind: &str) -> bool {
    !kind.is_empty() && kind != "embedded"
}
/// Root-retained editor, intentionally neither Debug nor serializable.
#[derive(Default)]
pub(crate) struct StorageEditor {
    settings: Option<InfrastructureSettings>,
    baseline: Option<InfrastructureSettings>,
    activity: Activity,
    pending: bool,
    uncertain: bool,
    error: Option<String>,
    owner: Option<RequestOwner>,
    flight: Option<StorageFlight>,
    read: Option<Edit>,
}
// Retain the exact original request until its outcome is confirmed.
#[derive(Clone)]
struct StorageFlight {
    id: Edit,
    owner: RequestOwner,
    edit: Edit,
    revision: i64,
    request: SaveInfrastructureRequest,
}
#[derive(Clone)]
struct StorageRead {
    id: Edit,
    owner: RequestOwner,
    edit: Edit,
    revision: Option<i64>,
    operation: Option<Edit>,
}
impl StorageEditor {
    fn loaded(&mut self, value: InfrastructureSettings) {
        self.baseline = Some(value.clone());
        self.settings = Some(value);
        self.uncertain = false;
    }
    fn dirty(&self) -> bool {
        self.settings != self.baseline
    }
    fn request(&self) -> Option<SaveInfrastructureRequest> {
        let value = self.settings.as_ref()?;
        if value.revision <= 0
            || value.write_state != "idle"
            || self.pending
            || self.activity.composing
            || self.uncertain
            || external_storage_configured(&value.storage_kind)
            || value.database_kind != "sqlite"
            || !self.dirty()
            || value.vector_kind != "edge"
        {
            return None;
        }
        // Storage paths are descriptive, not a migration contract. Preserve the
        // canonical file root; only the consumed vector-service slice is editable.
        Some(SaveInfrastructureRequest {
            expected_revision: value.revision,
            storage_kind: value.storage_kind.clone(),
            storage_path: value.storage_path.clone(),
            vector_kind: value.vector_kind.clone(),
        })
    }
    fn discard(&mut self) {
        if self.pending || self.flight.is_some() || self.activity.composing {
            return;
        }
        self.settings = self.baseline.clone();
        self.activity.edited();
        // Discard cannot settle an unknown save.
        if !self.uncertain {
            self.error = None;
        }
    }
    fn owns(&self, flight: &StorageFlight) -> bool {
        self.flight.as_ref().is_some_and(|f| f.id == flight.id)
    }
    fn current(&self, flight: &StorageFlight) -> bool {
        self.owns(flight)
            && self.pending
            && self.activity.accepts(&flight.edit)
            && self
                .settings
                .as_ref()
                .is_some_and(|s| s.revision == flight.revision)
    }
    fn read_current(&self, read: &StorageRead) -> bool {
        self.read.as_ref() == Some(&read.id)
            && self.activity.accepts(&read.edit)
            && self.settings.as_ref().map(|s| s.revision) == read.revision
            && self.flight.as_ref().map(|f| f.id.clone()) == read.operation
    }
    fn edit(&mut self, update: impl FnOnce(&mut InfrastructureSettings)) {
        if let Some(value) = &mut self.settings {
            update(value);
            self.activity.edited();
        }
    }
}
fn load(mut editor: Signal<StorageEditor>) {
    if editor.peek().read.is_some() || editor.peek().activity.composing {
        return;
    }
    let Some(owner) = editor.peek().owner.clone().filter(RequestOwner::current) else {
        return;
    };
    let read = StorageRead {
        id: Default::default(),
        owner,
        edit: editor.peek().activity.edit.clone(),
        revision: editor.peek().settings.as_ref().map(|s| s.revision),
        operation: editor.peek().flight.as_ref().map(|f| f.id.clone()),
    };
    editor.write().read = Some(read.id.clone());
    read.owner.clone().spawn(async move {
        let result = async {
            read.owner.revalidate().await?;
            if !editor.try_peek().is_ok_and(|e| e.read_current(&read)) {
                return Err(ClientError::StaleContext);
            }
            let result = read.owner.endpoint()?.load_infrastructure_settings().await;
            read.owner
                .revalidate()
                .await
                .map_err(|_| ClientError::StaleContext)?;
            if !read.owner.current() || !editor.try_peek().is_ok_and(|e| e.read_current(&read)) {
                return Err(ClientError::StaleContext);
            }
            result
        }
        .await;
        if editor.try_peek().is_err() {
            return;
        }
        editor.with_mut(|e| {
            if e.read.as_ref() != Some(&read.id) {
                return;
            }
            // Retire only this read token; a write's pending/custody never moves.
            e.read = None;
            if !read.owner.current()
                || !e.activity.accepts(&read.edit)
                || e.settings.as_ref().map(|s| s.revision) != read.revision
                || e.flight.as_ref().map(|f| f.id.clone()) != read.operation
            {
                if e.flight.is_some() {
                    e.uncertain = true;
                }
                return;
            }
            match result {
                Ok(value)
                    if value.revision > 0
                        && e.baseline
                            .as_ref()
                            .is_none_or(|b| value.revision >= b.revision) =>
                {
                    if e.settings.is_none() {
                        e.loaded(value);
                        e.error = None;
                    } else {
                        // A newer read does not confirm the original save.
                        e.baseline = Some(value);
                        e.error = Some(
                            "The earlier save may not have gone through. Your edits were kept."
                                .into(),
                        );
                    }
                }
                _ => {
                    if e.flight.is_some() {
                        e.uncertain = true;
                    }
                    e.error = Some(
                        "Could not read the storage settings. Your data and edits were kept."
                            .into(),
                    );
                }
            }
        });
    });
}
fn submit(mut editor: Signal<StorageEditor>, request: SaveInfrastructureRequest) {
    if editor.peek().pending || editor.peek().uncertain || editor.peek().activity.composing {
        return;
    }
    let Some(owner) = editor.peek().owner.clone().filter(RequestOwner::current) else {
        return;
    };
    let Some(revision) = editor.peek().settings.as_ref().map(|s| s.revision) else {
        return;
    };
    if request.expected_revision != revision {
        return;
    }
    let flight = StorageFlight {
        id: Default::default(),
        owner,
        edit: editor.peek().activity.edit.clone(),
        revision,
        request,
    };
    editor.with_mut(|e| {
        e.pending = true;
        e.flight = Some(flight.clone());
    });
    flight.owner.clone().spawn(async move {
        // A before-dispatch failure may release ONLY this original token. After
        // dispatch any lost proof/Edit/revision means Unknown, never refusal.
        let preflight = flight.owner.revalidate().await;
        if editor.try_peek().is_err() { return; }
        if preflight.is_err() || !editor.try_peek().is_ok_and(|e|e.current(&flight)) {
            editor.with_mut(|e|if e.owns(&flight) { e.pending=false;e.flight=None;e.error=Some("The storage change was refused. Your edits were kept.".into()); });
            return;
        }
        let endpoint = match flight.owner.endpoint() { Ok(endpoint)=>endpoint,Err(_)=>{
            editor.with_mut(|e|if e.owns(&flight){e.pending=false;e.flight=None;e.error=Some("The storage change was refused before it started.".into());}); return;
        }};
        let result = endpoint.save_infrastructure_settings(flight.request.clone()).await;
        let fresh = flight.owner.revalidate().await;
        if editor.try_peek().is_err() { return; }
        editor.with_mut(|e| {
            if !e.owns(&flight) { return; }
            if fresh.is_err() || !flight.owner.current() || !e.current(&flight) {
                e.uncertain=true;e.error=Some("The change may not have gone through. Check the saved settings before trying again.".into());return;
            }
            match result {
                Ok(value) if storage_ack(&flight,&value) => {
                    e.loaded(value);
                    e.pending=false;e.flight=None;e.uncertain=false;e.error=None;
                },
                // Infrastructure currently maps a partial write to HTTP 409.
                // Conflict alone therefore does NOT prove no mutation here.
                Err(ref error) if matches!(error,ClientError::InvalidRequest|ClientError::Forbidden|ClientError::Unauthorized) && write_settled::<()>(&Err(error.clone()))=>{
                    e.pending=false;e.flight=None;e.error=Some("The server refused the storage change; your drafts were kept.".into());
                },
                _=>{e.uncertain=true;e.error=Some("The change may not have gone through. Check the saved settings.".into());},
            }
        });
    });
}
fn storage_ack(flight: &StorageFlight, value: &InfrastructureSettings) -> bool {
    let request = &flight.request;
    value.revision == flight.revision.saturating_add(1)
        && value.write_state == "idle"
        && value.storage_kind == request.storage_kind
        && value.storage_path == request.storage_path
        && value.vector_kind == request.vector_kind
}
#[component]
pub(crate) fn StorageSettingsPanel(
    #[props(default)] editor: Option<Signal<StorageEditor>>,
    #[props(default = true)] active: bool,
    #[props(default = true)] compact: bool,
) -> Element {
    let app = use_context::<Signal<AppState>>();
    let source = use_hook(move || RequestOwner::runtime(run_view::capture(app)));
    let local = use_signal(StorageEditor::default);
    let mut editor = editor
        .or_else(try_consume_context::<Signal<StorageEditor>>)
        .unwrap_or(local);
    // The existing root-retained editor binds once. A fresh metadata read never
    // replaces its original root/session or rearms a retired runtime.
    if editor.peek().owner.is_none() {
        editor.write().owner = Some(source);
    }
    use_effect(use_reactive!(|active| {
        if active && editor.peek().settings.is_none() && editor.peek().read.is_none() {
            load(editor);
        }
    }));
    let Some(current) = editor.read().settings.clone() else {
        if !compact {
            let reading = editor.read().read.is_some();
            let error = editor.read().error.clone();
            return rsx! {
                style { dangerous_inner_html: crate::features::settings::MACHINE_DATA_STYLE }
                SkSection { title: "Storage",
                    if let Some(message) = error {
                        p { role: "alert", class: "sk-alert", "{message} "
                            Button { r#type: "button", class: "sk-btn ghost", disabled: !active || reading, onclick: move |_| load(editor), "Try again" } }
                    }
                }
            };
        }
        return rsx! {
            if editor.read().read.is_none() { p { class: "text-xs text-kanto-muted", role: "status", "Storage settings aren't available." } }
            if let Some(message) = editor.read().error.clone() { p { class: "text-xs text-kanto-danger", role: "alert", "{message}" } Button { class: "kanto-button", disabled: !active || editor.read().read.is_some(), onclick: move |_| load(editor), "Retry" } }
        };
    };
    let managed = current.vector_source == "environment";
    let unknown_vector = current.vector_kind != "edge";
    let external =
        external_storage_configured(&current.storage_kind) || current.database_kind != "sqlite";
    let _context = {
        let state = app.read();
        (
            state.runtime.selection_epoch.clone(),
            state.auth.selection_epoch.clone(),
            state.chat_sessions.authority.clone(),
        )
    };
    let original_current = editor
        .read()
        .owner
        .as_ref()
        .is_some_and(RequestOwner::current);
    let enabled = active && original_current && !editor.read().pending;
    let save = move |_| {
        if !active {
            return;
        }
        let Some(request) = editor.peek().request() else {
            return;
        };
        submit(editor, request);
    };
    if !compact {
        let uncertain = editor.read().uncertain;
        let error = editor.read().error.clone();
        let reading = editor.read().read.is_some();
        let composing = editor.read().activity.composing;
        // The one supported index: switch to it and save.
        let local_index = move |_: ()| {
            if !enabled || managed || external {
                return;
            }
            editor.write().edit(|s| s.vector_kind = "edge".into());
            let request = editor.peek().request();
            match request {
                Some(request) => submit(editor, request),
                None => editor.write().discard(),
            }
        };
        return rsx! {
            style { dangerous_inner_html: crate::features::settings::MACHINE_DATA_STYLE }
            if !original_current { p { role: "status", class: "sk-alert", "This page is from another machine or session. Your edits weren't applied." } }
            Div { hidden: !original_current, inert: (!original_current).then_some(""),
                if external { p { role: "alert", class: "sk-alert", style: "margin-bottom:8px", "External database: not supported here. Export it before restoring." } }
                maintenance::StorageMaintenancePanel { app, active, compact: false, external, storage_path: current.storage_path.clone(), memory_local: !unknown_vector,
                    on_memory: (!managed && !external).then(|| EventHandler::new(local_index)) }
                if current.restart_required { p { role: "status", class: "sk-note", style: "margin-top:8px", "Restart the server to apply this." } }
                if let Some(message) = error { p { role: "alert", class: "sk-alert", style: "margin-top:8px", "{message}" } }
                if uncertain {
                    Button { r#type: "button", class: "sk-btn", style: "margin-top:8px", disabled: !active || !original_current || reading || composing, onclick: move |_| load(editor), "Check saved settings" }
                }
            }
        };
    }
    rsx! {
        if !original_current { p { role: "status", "This page is from another machine or session. Your edits weren't applied." } }
        Div { class: "grid gap-2", hidden: !original_current, inert: (!original_current).then_some(""),
            h2 { class: "flex min-h-7 items-center text-[13px] font-medium text-kanto-muted", "Storage" }
            if let Some(message) = editor.read().error.clone() { p { class: "text-xs text-kanto-danger", role: "alert", "{message}" } }
            if external { p { class: "text-xs text-kanto-warning", role: "alert", "This machine uses external storage, which Kanto doesn't support. Export your data before changing it." } }
            maintenance::StorageMaintenancePanel { app, active, storage_path: current.storage_path.clone(), memory_local: !unknown_vector }
            if external { SettingsInfoRow { label: "Database", hint: "Database on this machine", value: format!("{} · {}", database_kind_label(&current.database_kind), current.database_source) } }
            if current.restart_required { p { class: "text-xs text-kanto-warning", role: "status", "Restart the server to apply this." } }
            if unknown_vector { Section { class: "rounded-xl border border-kanto-border bg-kanto-panel px-3",
                SettingsSelectRow { label: "Memory index", hint: if managed { "Set outside Kanto." } else { "Stored on this computer. Memory is turned on in Context & memory." }, value: current.vector_kind.clone(), disabled: !enabled || managed || external, options: vec![("edge".into(), "On this computer".into())], onchange: move |v| editor.write().edit(|s| s.vector_kind = v) }
                p { class: "text-xs text-kanto-warning", "This memory index isn't supported. Choose On this computer to keep using local memory. Nothing is deleted." }
            } }
            if let Some(saved) = editor.read().baseline.clone().filter(|s|editor.read().uncertain || s.revision!=current.revision) {
                details { summary { "Saved settings as last read" }
                    SettingsInfoRow { label: "Saved version and status", hint: "Refreshing doesn't confirm your last save.", value: format!("{} · {}",saved.revision,saved.write_state) }
                    SettingsInfoRow { label: "Memory index", hint: "Your choice above is unchanged.", value: saved.vector_kind.clone() }
                }
            }
            if editor.read().dirty() || editor.read().uncertain || editor.read().pending { Div { class: "flex flex-wrap justify-end gap-2",
                if editor.read().uncertain { Button { class: "kanto-button", disabled: !active || !original_current || editor.read().read.is_some() || editor.read().activity.composing, onclick: move |_| load(editor), "Check saved settings" } }
                Button { class: "kanto-button", disabled: !enabled || !editor.read().dirty() || editor.read().activity.composing, onclick: move |_| editor.write().discard(), "Discard changes" }
                Button { class: "kanto-button", disabled: !enabled || editor.read().request().is_none() || managed, onclick: save, if editor.read().uncertain { "Save" } else if editor.read().pending { "Saving vector settings…" } else { "Save vector settings" } }
            } }
        }
    }
}
#[cfg(all(
    test,
    target_os = "linux",
    not(target_arch = "wasm32"),
    any(
        feature = "server",
        not(any(
            feature = "desktop-client",
            feature = "webview",
            feature = "device-store"
        ))
    )
))]
mod paired_tests;
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn fixture() -> InfrastructureSettings {
        InfrastructureSettings {
            revision: 1,
            write_state: "idle".into(),
            storage_path_source: "default".into(),
            database_kind: "sqlite".into(),
            database_source: "default".into(),
            storage_kind: "embedded".into(),
            storage_source: "default".into(),
            storage_path: "/machine/blobs".into(),
            vector_kind: "unsupported".into(),
            vector_source: "bootstrap".into(),
            restart_required: false,
        }
    }
    #[test]
    fn local_choice_preserves_storage_root_and_unknown_save_cannot_replay() {
        let mut editor = StorageEditor::default();
        editor.loaded(fixture());
        assert!(editor.request().is_none());
        editor.edit(|s| s.vector_kind = "edge".into());
        let request = editor.request().unwrap();
        assert_eq!(request.storage_path, "/machine/blobs");
        assert_eq!(request.vector_kind, "edge");
        editor.uncertain = true;
        assert!(editor.request().is_none());
        editor.discard();
        assert!(editor.uncertain, "Discard cannot confirm a save");
    }
    #[test]
    fn composition_and_external_config_fail_closed_without_data_substitution() {
        let mut value = fixture();
        value.storage_kind = "s3".into();
        let mut editor = StorageEditor::default();
        editor.loaded(value);
        editor.edit(|s| s.vector_kind = "edge".into());
        assert!(editor.request().is_none());
        assert_eq!(editor.settings.as_ref().unwrap().storage_kind, "s3");
        editor.loaded(fixture());
        editor.edit(|s| s.vector_kind = "edge".into());
        editor.activity.composition(true);
        assert!(editor.request().is_none());
        assert!(external_storage_configured("s3"));
        assert_eq!(database_kind_label("sqlite"), "SQLite");
    }
}
