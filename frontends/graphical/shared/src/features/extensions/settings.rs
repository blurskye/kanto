use crate::{
    features::{
        dialogs::ConfirmSettingsActionDialog,
        draft::{Activity, Edit},
        run_view, session,
    },
    models::AppState,
    primitives::controls::{Button, Div, Form, Input, Section, Textarea},
};
use dioxus::prelude::*;
use kanto_client::extension_settings::ExtensionSettingsConnection;
use kanto_contracts::extension_settings::*;
mod desktop;
#[derive(Clone)]
struct PackageDraft {
    source: run_view::Source,
    activity: Activity,
    expected: Option<i64>,
    id: String,
    name: String,
    version: String,
    text: String,
    json: String,
    wasm: bool,
}
impl PackageDraft {
    fn request(&self) -> Result<InstallExtension, String> {
        let bundle = if self.wasm {
            serde_json::from_str::<ExtensionBundle>(&self.json)
                .map_err(|_| "Choose a Kanto extension JSON file.".to_owned())?
        } else {
            ExtensionBundle::Instructions {
                id: self.id.clone(),
                name: self.name.clone(),
                version: self.version.clone(),
                text: self.text.clone(),
            }
        };
        if self.expected.is_some() && bundle.id() != self.id {
            return Err("An update must keep the installed ID.".into());
        }
        Ok(InstallExtension {
            expected_revision: self.expected,
            bundle,
        })
    }
}
#[derive(Clone)]
struct ConfigDraft {
    source: run_view::Source,
    activity: Activity,
    view: ExtensionView,
    enabled: bool,
    grants: Vec<String>,
    instructions: bool,
    versions_more: bool,
}
impl ConfigDraft {
    fn dirty(&self) -> bool {
        self.enabled != self.view.enabled
            || self.grants != self.view.granted_tools
            || self.instructions != self.view.instructions_granted
    }
}
#[derive(Clone)]
enum Removal {
    Uninstall(ExtensionRef),
    Rollback(ExtensionRef, i64),
}
#[component]
pub(crate) fn ExtensionsSettingsPanel(
    app: Signal<AppState>,
    #[props(default = true)] active: bool,
    #[props(default = true)] compact: bool,
    /// Wide layout: the "Add" menu's MCP items ask the MCP section for a server or an import.
    #[props(default)]
    mcp_intent: Option<Signal<Option<bool>>>,
) -> Element {
    session::provide();
    let mut items = use_signal(|| None::<ExtensionPage>);
    let mut search = use_signal(String::new);
    let mut package = use_signal(|| None::<PackageDraft>);
    let mut editor_open = use_signal(|| false);
    let mut adding = use_signal(|| false);
    let mut config = use_signal(|| None::<ConfigDraft>);
    let mut error = use_signal(|| None::<String>);
    let mut pending = use_signal(|| false);
    let mut refresh = use_signal(|| 0u64);
    let mut flight = use_signal(Edit::default);
    let mut loads = use_signal(Edit::default);
    let mut metadata_source = use_signal(|| None::<run_view::Source>);
    let mut removal = use_signal(|| None::<(run_view::Source, Removal)>);
    let identity = use_memo(move || {
        let s = app.read();
        (
            s.auth.binding.clone(),
            s.auth.selection_epoch.clone(),
            s.runtime.selection_epoch.clone(),
            s.projects.selected_id.clone(),
        )
    });
    use_effect(use_reactive!(|active| {
        let _ = refresh();
        let _ = identity.read().clone();
        if !active {
            return;
        }
        let source = run_view::capture(app);
        let generation = Edit::default();
        loads.set(generation.clone());
        spawn(async move {
            let result = match source.endpoint() {
                Ok(e) => e.list_extensions(None).await,
                Err(e) => Err(e),
            };
            if !source.current() || *loads.peek() != generation {
                return;
            }
            match result {
                Ok(page) => {
                    metadata_source.set(Some(source.clone()));
                    items.set(Some(page));
                    error.set(None)
                }
                Err(e) => {
                    items.set(None);
                    error.set(Some(e.to_string()))
                }
            }
        });
    }));
    let mut begin = move |wasm: bool| {
        if pending()
            || package.peek().is_some()
            || config.peek().as_ref().is_some_and(|d| d.dirty())
        {
            return;
        }
        editor_open.set(true);
        package.set(Some(PackageDraft {
            source: run_view::capture(app),
            activity: Default::default(),
            expected: None,
            id: format!("bundle-{}", crate::features::secrets::new_id()),
            name: String::new(),
            version: "1".into(),
            text: String::new(),
            json: String::new(),
            wasm,
        }));
    };
    let mut save_package = move |_: ()| {
        let Some(d) = package.peek().clone() else {
            return;
        };
        if pending() || !d.source.current() || d.activity.composing {
            return;
        }
        let request = match d.request() {
            Ok(r) => r,
            Err(e) => {
                error.set(Some(e));
                return;
            }
        };
        let source = d.source.clone();
        let edit = d.activity.edit.clone();
        let operation = Edit::default();
        flight.set(operation.clone());
        pending.set(true);
        error.set(None);
        spawn(async move {
            let result = match source.endpoint() {
                Ok(e) => e.install_extension(request).await,
                Err(e) => Err(e),
            };
            if !source.current()
                || *flight.peek() != operation
                || !package
                    .peek()
                    .as_ref()
                    .is_some_and(|d| d.activity.accepts(&edit))
            {
                return;
            }
            pending.set(false);
            match result {Ok(_)=>{package.set(None);config.set(None);refresh+=1},Err(e)=>error.set(Some(format!("{e} Your import text was kept. Check the installed extensions before importing again.")))}
        });
    };
    let mut save_config = move |_: ()| {
        let Some(d) = config.peek().clone() else {
            return;
        };
        if pending() || !d.dirty() || !d.source.current() || d.activity.composing {
            return;
        }
        let request = ConfigureExtension {
            reference: d.view.reference.clone(),
            enabled: d.enabled,
            granted_tools: d.grants.clone(),
            instructions_granted: d.instructions,
        };
        let edit = d.activity.edit.clone();
        let source = d.source.clone();
        let operation = Edit::default();
        flight.set(operation.clone());
        pending.set(true);
        spawn(async move {
            let result = match source.endpoint() {
                Ok(e) => e.configure_extension(request).await,
                Err(e) => Err(e),
            };
            if !source.current()
                || *flight.peek() != operation
                || !config
                    .peek()
                    .as_ref()
                    .is_some_and(|d| d.activity.accepts(&edit))
            {
                return;
            }
            pending.set(false);
            match result {
                Ok(v) => {
                    config.set(Some(ConfigDraft {
                        source,
                        activity: Default::default(),
                        enabled: v.enabled,
                        grants: v.granted_tools.clone(),
                        instructions: v.instructions_granted,
                        versions_more: v.versions.len() == 32,
                        view: v,
                    }));
                    refresh += 1
                }
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };
    let stale = package.read().as_ref().is_some_and(|d| !d.source.current())
        || config.read().as_ref().is_some_and(|d| !d.source.current());
    let busy = pending();
    let metadata_stale = metadata_source
        .read()
        .as_ref()
        .is_some_and(|s| !s.current());
    let blocked = busy || stale || metadata_stale;
    let retained = package.read().is_some() || config.read().as_ref().is_some_and(|d| d.dirty());
    // Update starts from the installed bundle; instruction text is read back first.
    let mut start_update = move |view: ExtensionView| {
        let source = run_view::capture(app);
        let operation = Edit::default();
        flight.set(operation.clone());
        pending.set(true);
        spawn(async move {
            let result = if view.kind == ExtensionKind::Instructions {
                match source.endpoint() {
                    Ok(e) => {
                        e.inspect_extension_instructions(view.reference.clone())
                            .await
                    }
                    Err(e) => Err(e),
                }
            } else {
                Ok(String::new())
            };
            if !source.current() || *flight.peek() != operation {
                return;
            }
            pending.set(false);
            match result {
                Ok(text) => {
                    editor_open.set(true);
                    package.set(Some(PackageDraft {
                        source,
                        activity: Default::default(),
                        expected: Some(view.reference.revision),
                        id: view.reference.id.clone(),
                        name: view.name.clone(),
                        version: view.version.clone(),
                        text,
                        json: String::new(),
                        wasm: view.kind == ExtensionKind::Wasm,
                    }))
                }
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };
    let mut load_versions = move |_: ()| {
        let Some(d) = config.peek().clone() else {
            return;
        };
        let source = d.source.clone();
        let reference = d.view.reference.clone();
        let before = d.view.versions.last().copied();
        if pending() || !source.current() {
            return;
        }
        let operation = Edit::default();
        flight.set(operation.clone());
        pending.set(true);
        spawn(async move {
            let result = match source.endpoint() {
                Ok(e) => e.extension_versions(reference.clone(), before).await,
                Err(e) => Err(e),
            };
            if !source.current() || *flight.peek() != operation {
                return;
            }
            pending.set(false);
            match result {
                Ok(page) => config.with_mut(|d| {
                    if let Some(d) = d {
                        if d.view.reference == reference {
                            d.view.versions.extend(page.revisions);
                            d.versions_more = page.next_before.is_some();
                        }
                    }
                }),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };
    let removal_dialog = rsx! {
        crate::primitives::motion::Presented { open: removal().is_some(),
        if let Some((action_source,action))=removal() {
            ConfirmSettingsActionDialog {title:"Change installed extension?".to_owned(),description:"Applies to your account on the selected machine. Uninstalling removes all versions.".to_owned(),action:"Confirm change".to_owned(),on_cancel:move |_|removal.set(None),on_confirm:move |_|{
                let source=action_source.clone();if pending() || stale || !source.current(){return}let action=action.clone();removal.set(None);pending.set(true);let operation=Edit::default();flight.set(operation.clone());
                spawn(async move {let result=match source.endpoint(){Ok(e)=>match action {Removal::Uninstall(r)=>e.uninstall_extension(r).await,Removal::Rollback(r,version_revision)=>e.rollback_extension(RollbackExtension {reference:r,version_revision}).await.map(|_|())},Err(e)=>Err(e)};
                    if !source.current() || *flight.peek()!=operation{return}pending.set(false);match result {Ok(())=>{config.set(None);refresh+=1},Err(e)=>error.set(Some(e.to_string()))}
                });
            }}
        }
        }
    };
    if !compact {
        return desktop::page(desktop::Page {
            app,
            active,
            items,
            search,
            package,
            editor_open,
            config,
            error,
            pending,
            refresh,
            flight,
            loads,
            removal,
            blocked,
            retained,
            stale: stale || metadata_stale,
            mcp_intent,
            begin: EventHandler::new(move |wasm: bool| begin(wasm)),
            save_package: EventHandler::new(save_package),
            save_config: EventHandler::new(save_config),
            start_update: EventHandler::new(start_update),
            load_versions: EventHandler::new(load_versions),
            removal_dialog,
        });
    }
    rsx! {Section {class:"grid gap-2",inert:if active{None}else{Some("")},aria_hidden:(!active).to_string(),
        oncompositionstart:move |_|{package.with_mut(|d|if let Some(d)=d{d.activity.composition(true)});config.with_mut(|d|if let Some(d)=d{d.activity.composition(true)})},
        oncompositionend:move |_|{package.with_mut(|d|if let Some(d)=d{d.activity.composition(false)});config.with_mut(|d|if let Some(d)=d{d.activity.composition(false)})},
        Div {class:"flex items-center justify-between gap-3",
            h2 {class:"text-xs font-medium text-kanto-muted","Extensions"}
            Button {class:"kanto-button",style:"background:var(--kanto-text-primary);color:var(--kanto-text-inverse)",disabled:blocked || retained,onclick:move |_|adding.set(true),if !compact {crate::components::shared::icons::IconPlus {}} else {"+ "} "Add extension"}
        }
        if let Some(e)=error(){p {role:"alert","{e}"}}
        if stale || metadata_stale {p {role:"alert","The machine or session changed. Discard your edits to continue."}}
        if items.read().as_ref().is_some_and(|p|p.items.len()>8) || !search().is_empty() {
            Input {class:"kanto-input",aria_label:"Search installed extensions",placeholder:"Search extensions",value:search(),oninput:move |e:FormEvent|search.set(e.value())}
        }
        if error().is_some() { Button {class:"kanto-button",disabled:busy,onclick:move |_|refresh+=1,"Retry"} }
        if !editor_open() && (package().is_some() || config().is_some()) {
            Button {class:"kanto-button",onclick:move |_|editor_open.set(true),"Continue editing"}
        }
        if let Some(page)=items() {
            if page.items.is_empty(){Div {class:"rounded-xl border border-kanto-border bg-kanto-panel p-8 text-center text-xs text-kanto-muted","Nothing installed"}}
            for v in page.items.into_iter().filter(|v|format!("{} {} {}",v.name,v.reference.id,v.version).to_lowercase().contains(&search().to_lowercase())) {
                Button {key:"{v.reference.id}",class:"kanto-setting-row w-full rounded-xl border border-kanto-border bg-kanto-panel px-3 text-left",disabled:blocked || retained,onclick:{let v=v.clone();move |_|{editor_open.set(true);config.set(Some(ConfigDraft {source:run_view::capture(app),activity:Default::default(),enabled:v.enabled,grants:v.granted_tools.clone(),instructions:v.instructions_granted,versions_more:v.versions.len()==32,view:v.clone()}));}},
                    span {class:"flex items-center gap-3",
                        span {class:"grid size-7 shrink-0 place-items-center rounded-md bg-kanto-raised",crate::features::settings_controls::SettingsMenuIcon {name:"extensions"}}
                        span {span {class:"block text-[13px] font-medium","{v.name}"} span {class:"text-xs text-kanto-muted",if v.kind==ExtensionKind::Instructions {"Instructions"}else{"{v.granted_tools.len()} of {v.available_tools.len()} tools allowed"}" · Version {v.version}"}}
                    }
                    if !v.enabled {span {class:"text-xs text-kanto-muted","Off"}}
                }
            }
            if let Some(after)=page.next_after {
                p {class:"text-xs text-kanto-muted","Searches loaded extensions only. Load more to search the rest."}
                Button {class:"kanto-button",disabled:busy,onclick:move |_|{
                    let source=run_view::capture(app);let after=after.clone();let generation=loads.peek().clone();
                    spawn(async move {let r=match source.endpoint(){Ok(e)=>e.list_extensions(Some(after)).await,Err(e)=>Err(e)};
                        if !source.current() || *loads.peek()!=generation{return}
                        match r {Ok(next)=>items.with_mut(|p|if let Some(p)=p {for row in next.items {if !p.items.iter().any(|v|v.reference.id==row.reference.id){p.items.push(row)}}p.next_after=next.next_after}),Err(e)=>error.set(Some(e.to_string()))}
                    });
                },"Load more"}
            }
        }else if error().is_none(){p {role:"status","Loading installed extensions…"}}
        if active && adding() {
            crate::features::dialogs::SettingsDialog {title:"Add extension",desktop:!compact,on_close:move |_|adding.set(false),
                Div {class:"overflow-hidden rounded-xl border border-kanto-border bg-kanto-panel",
                    Button {class:"kanto-setting-row w-full px-3 text-left",disabled:blocked || retained,onclick:move |_|{adding.set(false);begin(false);},if !compact {span {class:"settings-row-icon",crate::features::settings_controls::SettingsMenuIcon {name:"file-code"}}} "Add instruction bundle"}
                    Button {class:"kanto-setting-row w-full border-t border-kanto-border px-3 text-left",disabled:blocked || retained,onclick:move |_|{adding.set(false);begin(true);},if !compact {span {class:"settings-row-icon",crate::features::settings_controls::SettingsMenuIcon {name:"download"}}} "Import extension"}
                }
            }
        }
        if editor_open() {
        if let Some(d)=package() {
            crate::features::dialogs::SettingsDialog {title:if d.expected.is_some(){"Update bundle"}else if d.wasm{"Import extension"}else{"Add instruction bundle"},desktop:!compact,subtitle:if compact {""} else {"Starts off"},blocked:busy || d.activity.composing,on_close:move |_|editor_open.set(false),
                if let Some(e)=error(){p {role:"alert","{e}"}}
                p {class:"text-xs text-kanto-muted","Extensions add tools or instructions. Imported ones start off, with no permissions. Only import files you have reviewed."}
                if d.wasm {
                    ExtensionFileInput { package, error, disabled: blocked }
                    if !d.json.is_empty() {details {summary {"Extension JSON"}pre {class:"max-h-60 overflow-auto whitespace-pre-wrap break-words text-xs","{d.json}"}}}
                }else{
                    label {"Name",Input {class:"kanto-input",value:d.name.clone(),disabled:blocked,oninput:move |e:FormEvent|package.with_mut(|d|if let Some(d)=d{d.name=e.value();d.activity.edited()})}}
                    label {"Version",Input {class:"kanto-input",value:d.version.clone(),disabled:blocked,oninput:move |e:FormEvent|package.with_mut(|d|if let Some(d)=d{d.version=e.value();d.activity.edited()})}}
                    label {"Instructions",Textarea {class:"kanto-input min-h-40",value:d.text.clone(),disabled:blocked || d.text.contains('\r'),oninput:move |e:FormEvent|package.with_mut(|d|if let Some(d)=d{d.text=e.value();d.activity.edited()}),oncompositionstart:move |_|package.with_mut(|d|if let Some(d)=d{d.activity.composing=true}),oncompositionend:move |_|package.with_mut(|d|if let Some(d)=d{d.activity.composing=false})}}
                }
                if !d.wasm && d.text.contains('\r') {
                    p {class:"text-xs text-kanto-muted","These instructions use Windows line endings, so they're read-only here. Edit the extension JSON instead."}
                    Button {class:"kanto-button",disabled:blocked || d.activity.composing,onclick:move |_|package.with_mut(|d|if let Some(d)=d {if let Ok(request)=d.request() {if let Ok(json)=serde_json::to_string_pretty(&request.bundle){d.json=json;d.wasm=true;d.activity.edited();}}}),"Edit as JSON"}
                }
                p {class:"text-xs text-kanto-muted","Review the tools and code before installing. Updating clears permissions."}
                details {summary {"Review the import details"}
                    match d.request(){Ok(r)=>rsx!{p {class:"text-xs",{preview(&r.bundle)}}},Err(e)=>rsx!{p {"{e}"}}}
                }
                Div {class:if compact {"flex gap-2"} else {"settings-modal-actions"},Button {class:"kanto-button",disabled:busy && !stale,onclick:move |_|{flight.set(Default::default());pending.set(false);package.set(None);error.set(None);refresh+=1},if compact {"Discard import"} else {"Cancel"}}
                    Button {class:if compact {"kanto-button"} else {"kanto-button settings-primary"},disabled:blocked || d.activity.composing,onclick:move |_|save_package(()),"Install"}}
            }
        }
        }
        if editor_open() && package().is_none() {
        if let Some(d)=config() {
            crate::features::dialogs::SettingsDialog {title:d.view.name.clone(),desktop:!compact,blocked:busy || d.activity.composing,on_close:move |_|{if config.peek().as_ref().is_some_and(|d|!d.dirty()){config.set(None);}editor_open.set(false);},
                if let Some(e)=error(){p {role:"alert","{e}"}}
                p {class:"text-xs text-kanto-muted","Version {d.view.version} (install {d.view.reference.revision})"}
                label {class:"kanto-setting-row rounded-xl border border-kanto-border bg-kanto-panel px-3",span {"On"},Input {class:"settings-tool-switch",r#type:"checkbox",role:"switch",aria_label:"On",checked:d.enabled,disabled:blocked,onchange:move |e:FormEvent|config.with_mut(|d|if let Some(d)=d{d.enabled=e.checked();d.activity.edited()})}}
                if d.view.kind==ExtensionKind::Instructions {label {Input {class:"settings-tool-switch",r#type:"checkbox",role:"switch",checked:d.instructions,disabled:blocked,onchange:move |e:FormEvent|config.with_mut(|d|if let Some(d)=d{d.instructions=e.checked();d.activity.edited()})},"Allow its instructions to be included in context"}}
                for tool in d.view.available_tools.clone() {label {Input {class:"settings-tool-switch",r#type:"checkbox",role:"switch",checked:d.grants.contains(&tool),disabled:blocked,onchange:{let tool=tool.clone();move |e:FormEvent|config.with_mut(|d|if let Some(d)=d{d.grants.retain(|v|v!=&tool);if e.checked(){d.grants.push(tool.clone())}d.activity.edited()})}},"Allow {tool}"}}
                Div {class:"flex flex-wrap gap-2",
                    Button {class:"kanto-button",disabled:busy && !stale,onclick:move |_|{flight.set(Default::default());pending.set(false);config.set(None);refresh+=1},"Close extension"}
                    Button {class:"kanto-button",disabled:blocked || !d.dirty(),onclick:move |_|save_config(()),"Save"}
                    Button {class:"kanto-button",disabled:blocked || d.dirty() || package.peek().is_some(),onclick:{let view=d.view.clone();move |_|start_update(view.clone())},"Update"}
                    Button {class:"kanto-button",disabled:blocked || d.dirty(),onclick:{let r=d.view.reference.clone();move |_|removal.set(Some((run_view::capture(app),Removal::Uninstall(r.clone()))))},"Uninstall…"}
                }
                Section {class:"grid gap-2",h2 {class:"text-xs text-kanto-muted","Versions"}p {class:"text-xs text-kanto-muted","Rolling back reinstalls an earlier version, turned off with no permissions."}
                    for version in d.view.versions.clone() {Button {class:"kanto-button",disabled:blocked || d.dirty(),onclick:{let r=d.view.reference.clone();move |_|removal.set(Some((run_view::capture(app),Removal::Rollback(r.clone(),version))))},"Restore install {version}…"}}
                    if d.versions_more {Button {class:"kanto-button",disabled:blocked,onclick:move |_|load_versions(()),"Load older versions"}}
                }
            }
        }
        }
        {removal_dialog}
    }}
}
#[component]
fn ExtensionFileInput(
    package: Signal<Option<PackageDraft>>,
    error: Signal<Option<String>>,
    disabled: bool,
    /// Wide layout: a "Choose file" button and the chosen file's name.
    #[props(default)]
    desktop: bool,
) -> Element {
    use crate::features::attachments::acquisition;
    let mut name = use_signal(|| None::<String>);
    let mut reading = use_signal(|| false);
    let mut chosen = use_signal(String::new);
    use_effect(move || {
        if name.peek().is_none() {
            name.set(Some(acquisition::input_name()));
        }
    });
    let input_name = name();
    let picker = rsx! {
                Input { class: if desktop { "sk-visually-hidden" } else { "kanto-input" }, r#type: "file", name: name(), accept: ".json,application/json", disabled: disabled || reading() || name().is_none(),
                    onchange: move |event: FormEvent| {
                        if disabled || reading() { return; }
                        let Some(draft) = package.peek().clone().filter(|d| d.source.current()) else { return; };
                        let Some(input_name) = input_name.as_deref() else { return; };
                        let Some(mut files) = acquisition::returned_files(&event, input_name) else { return; };
                        name.set(Some(acquisition::input_name()));
                        if files.is_empty() { return; }
                        if files.len() != 1 { error.set(Some("Choose one extension file.".into())); return; }
                        let file = files.remove(0);
                        chosen.set(file.name());
                        if file.size() > 16 * 1024 * 1024 { error.set(Some("The extension file is over 16 MiB.".into())); return; }
                        reading.set(true);
                        spawn(async move {
                            let result = file.read_string().await;
                            reading.set(false);
                            if !draft.source.current() || !package.peek().as_ref().is_some_and(|d| d.id == draft.id && d.expected == draft.expected && d.activity.accepts(&draft.activity.edit)) { return; }
                            match result {
                                Ok(text) if text.len() <= 16 * 1024 * 1024 => {
                                    package.with_mut(|d| if let Some(d) = d { d.json = text; d.activity.edited(); });
                                    error.set(None);
                                }
                                _ => error.set(Some("Could not read the extension file as UTF-8 JSON (up to 16 MiB).".into())),
                            }
                        });
                    }
                }
    };
    rsx! {
        Form { onsubmit: move |e: FormEvent| e.prevent_default(),
            input { r#type: "hidden", name: acquisition::RETURN_TICKET, value: name() }
            if desktop {
                div { class: "sk-field", span { "File" }
                    div { class: "sk-inline ext-file",
                        label { class: "sk-btn", aria_disabled: (disabled || reading()).to_string(), "Choose file", {picker} }
                        span { class: "ext-file-name", "{chosen}" }
                    }
                }
            } else {
                label { "Extension file", {picker} }
            }
            if reading() { p { role: "status", class: if desktop { "sk-note" } else { "" }, "Reading extension file…" } }
        }
    }
}
fn preview(bundle: &ExtensionBundle) -> String {
    match bundle {
        ExtensionBundle::Instructions {id,name,version,text}=>format!("{name} ({id}) version {version}; {} bytes of text; its instructions stay off until you allow them.",text.len()),
        ExtensionBundle::Wasm {manifest,modules}=>format!("{} ({}) version {}; {} modules / {} bytes; declared tools: {}. Only restricted modules with no host access can be installed.",manifest.name,manifest.id,manifest.version,modules.len(),modules.iter().map(|m|m.bytes.len()).sum::<usize>(),manifest.contributes.tools.iter().map(|t|t.id.as_str()).collect::<Vec<_>>().join(", ")),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Probe {
        app: Option<Signal<AppState>>,
        scope: Option<ScopeId>,
    }
    impl PartialEq for Probe {
        fn eq(&self, o: &Self) -> bool {
            std::ptr::eq(self, o)
        }
    }
    fn root(p: std::rc::Rc<std::cell::RefCell<Probe>>) -> Element {
        let app = use_signal(AppState::default);
        let owner = dioxus::core::current_scope_id();
        use_context_provider(|| session::Connection {
            endpoint: Err(kanto_client::connection::ClientError::Offline),
            owner,
            run_observer: Default::default(),
        });
        use_hook(|| {
            p.borrow_mut().app = Some(app);
            p.borrow_mut().scope = Some(owner)
        });
        rsx! {}
    }
    #[test]
    fn exact_import_text_and_held_ack_survive_runtime_aba_without_touching_composer() {
        let p = std::rc::Rc::new(std::cell::RefCell::new(Probe::default()));
        let mut dom = VirtualDom::new_with_props(root, p.clone());
        dom.rebuild_in_place();
        let mut app = p.borrow().app.unwrap();
        let scope = p.borrow().scope.unwrap();
        dom.in_scope(scope, || {
            app.write().chat.input = "draft🦀\r\n".into();
            let mut d = PackageDraft {
                source: run_view::capture(app),
                activity: Default::default(),
                expected: None,
                id: "rules".into(),
                name: "Rules".into(),
                version: "1".into(),
                text: "\r\n字🦀\n".into(),
                json: String::new(),
                wasm: false,
            };
            let submitted = d.activity.edit.clone();
            d.activity.edited();
            assert!(!d.activity.accepts(&submitted));
            app.write().runtime.selection_epoch = Default::default();
            app.write().runtime.selection_epoch = Default::default();
            assert!(!d.source.current());
            assert_eq!(
                d.request().unwrap().bundle,
                ExtensionBundle::Instructions {
                    id: "rules".into(),
                    name: "Rules".into(),
                    version: "1".into(),
                    text: "\r\n字🦀\n".into()
                }
            );
            assert_eq!(app.peek().chat.input, "draft🦀\r\n");
        });
    }
}
