//! MCP settings owns retained drafts and explicitly authorized discovery. No automatic installs or grants.
use crate::{
    features::{
        dialogs::ConfirmSettingsActionDialog,
        draft::{Activity, Edit},
        run_view, session,
    },
    models::AppState,
    primitives::controls::{Button, Div, Input, Section, Select, Textarea},
};
use dioxus::prelude::*;
use kanto_client::{mcp_settings::McpSettingsConnection, secrets::SecretsConnection};
use kanto_contracts::{mcp_settings::*, secrets::*};
mod desktop;
pub(crate) use desktop::tool_label;
/// Plain help text. RSX text is a format string, so these braces must not appear inline.
const ENVIRONMENT_EXAMPLE: &str = r#"Example: [{"name":"API_KEY","secret":{"id":"my-key","revision":1}}]. Commands run in the run's project directory, or the runtime data directory without a project."#;
#[derive(Clone)]
struct Draft {
    source: run_view::Source,
    activity: Activity,
    expected: Option<i64>,
    definition: McpDefinition,
    json: Option<String>,
    arguments: String,
    environment: String,
}
impl Draft {
    fn request(&self) -> Result<SaveMcpServer, String> {
        let mut definition = match &self.json {
            Some(s) => serde_json::from_str::<McpDefinition>(s)
                .map_err(|_| "Paste an MCP server definition without secrets.".to_owned())?,
            None => self.definition.clone(),
        };
        if self.json.is_none() {
            if let McpTransport::Stdio {
                arguments,
                environment,
                ..
            } = &mut definition.transport
            {
                *arguments = self
                    .arguments
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .map(str::to_owned)
                    .collect();
                *environment = serde_json::from_str(&self.environment).map_err(|_| {
                    "Environment must be a JSON array of secret names, not values.".to_owned()
                })?;
            }
        }
        if self.expected.is_some() && definition.id != self.definition.id {
            return Err("Update must retain the saved server ID.".into());
        }
        Ok(SaveMcpServer {
            expected_revision: self.expected,
            definition,
        })
    }
}
#[derive(Clone)]
struct Grants {
    source: run_view::Source,
    activity: Activity,
    view: McpServerView,
    enabled: bool,
    tools: Vec<String>,
}
impl Grants {
    fn dirty(&self) -> bool {
        self.enabled != self.view.enabled || self.tools != self.view.granted_tools
    }
}
#[derive(Clone)]
enum Action {
    Remove(McpRef),
    Discover(McpRef, String),
}
#[component]
pub(crate) fn McpSettingsPanel(
    app: Signal<AppState>,
    #[props(default = true)] active: bool,
    #[props(default = true)] compact: bool,
    /// Wide layout: the Extensions "Add" menu asks for a new server (`false`) or a JSON import (`true`).
    #[props(default)]
    intent: Option<Signal<Option<bool>>>,
) -> Element {
    session::provide();
    let mut page = use_signal(|| None::<McpPage>);
    let mut refs = use_signal(Vec::<SecretView>::new);
    let mut partial = use_signal(|| false);
    let mut draft = use_signal(|| None::<Draft>);
    let mut editor_open = use_signal(|| false);
    let mut grants = use_signal(|| None::<Grants>);
    let mut search = use_signal(String::new);
    let mut error = use_signal(|| None::<String>);
    let mut pending = use_signal(|| false);
    let mut refresh = use_signal(|| 0u64);
    let mut loads = use_signal(Edit::default);
    let mut flight = use_signal(Edit::default);
    let mut metadata_source = use_signal(|| None::<run_view::Source>);
    let mut action = use_signal(|| None::<(run_view::Source, Action)>);
    let mut last_discovery = use_signal(|| None::<(run_view::Source, String)>);
    let mut discovery_receipt = use_signal(|| None::<McpDiscoveryView>);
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
        refs.set(vec![]);
        spawn(async move {
            let r = match source.endpoint() {
                Ok(e) => e.list_mcp_settings(None).await,
                Err(e) => Err(e),
            };
            if !source.current() || *loads.peek() != generation {
                return;
            }
            match r {
                Ok(v) => {
                    metadata_source.set(Some(source.clone()));
                    page.set(Some(v));
                    error.set(None)
                }
                Err(e) => {
                    page.set(None);
                    error.set(Some(e.to_string()))
                }
            }
            let r = match source.endpoint() {
                Ok(e) => e.list_secrets(None, None).await,
                Err(e) => Err(e),
            };
            if !source.current() || *loads.peek() != generation {
                return;
            }
            match r {
                Ok(v) => {
                    partial.set(v.next_after.is_some());
                    refs.set(v.items)
                }
                Err(e) => {
                    refs.set(vec![]);
                    error.set(Some(format!("Couldn't load secrets: {e}")))
                }
            }
        });
    }));
    let stale = draft.read().as_ref().is_some_and(|d| !d.source.current())
        || grants.read().as_ref().is_some_and(|g| !g.source.current());
    let busy = pending();
    let metadata_stale = metadata_source
        .read()
        .as_ref()
        .is_some_and(|s| !s.current());
    let blocked = busy || stale || metadata_stale;
    let retained = draft.read().is_some() || grants.read().as_ref().is_some_and(|g| g.dirty());
    let mut add = move |import: bool, local: bool| {
        if pending() || retained {
            return;
        }
        editor_open.set(true);
        let definition = McpDefinition {
            id: format!("mcp-{}", crate::features::secrets::new_id()),
            label: String::new(),
            transport: if local {
                McpTransport::Stdio {
                    executable: String::new(),
                    arguments: vec![],
                    project_id: String::new(),
                    environment: vec![],
                }
            } else {
                McpTransport::StreamableHttp {
                    endpoint: String::new(),
                    bearer: None,
                }
            },
        };
        draft.set(Some(Draft {
            source: run_view::capture(app),
            activity: Default::default(),
            expected: None,
            json: import.then(String::new),
            definition,
            arguments: String::new(),
            environment: "[]".into(),
        }));
    };
    let mut save = move |_: ()| {
        let Some(d) = draft.peek().clone() else {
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
        spawn(async move {
            let result = match source.endpoint() {
                Ok(e) => e.save_mcp_settings(request).await,
                Err(e) => Err(e),
            };
            if !source.current()
                || *flight.peek() != operation
                || !draft
                    .peek()
                    .as_ref()
                    .is_some_and(|d| d.activity.accepts(&edit))
            {
                return;
            }
            pending.set(false);
            match result {Ok(_)=>{draft.set(None);grants.set(None);refresh+=1;error.set(None)},Err(e)=>error.set(Some(format!("{e} Couldn't confirm the change. Your edits were kept; refresh before continuing.")))}
        });
    };
    let mut save_grants = move |_: ()| {
        let Some(g) = grants.peek().clone() else {
            return;
        };
        if pending() || !g.source.current() || !g.dirty() || g.activity.composing {
            return;
        }
        let source = g.source.clone();
        let edit = g.activity.edit.clone();
        let operation = Edit::default();
        flight.set(operation.clone());
        pending.set(true);
        spawn(async move {
            let result = match source.endpoint() {
                Ok(e) => {
                    e.configure_mcp_settings(ConfigureMcpServer {
                        reference: g.view.reference,
                        enabled: g.enabled,
                        granted_tools: g.tools,
                    })
                    .await
                }
                Err(e) => Err(e),
            };
            if !source.current()
                || *flight.peek() != operation
                || !grants
                    .peek()
                    .as_ref()
                    .is_some_and(|g| g.activity.accepts(&edit))
            {
                return;
            }
            pending.set(false);
            match result {
                Ok(v) => {
                    grants.set(Some(Grants {
                        source,
                        activity: Default::default(),
                        enabled: v.enabled,
                        tools: v.granted_tools.clone(),
                        view: v,
                    }));
                    refresh += 1;
                    error.set(None)
                }
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };
    // The Extensions "Add" menu opens the add or import dialog here.
    use_effect(move || {
        let Some(mut intent) = intent else {
            return;
        };
        let Some(import) = intent() else {
            return;
        };
        intent.set(None);
        // `add` keeps the first render's view; check the live state here.
        if *pending.peek()
            || draft.peek().is_some()
            || grants.peek().as_ref().is_some_and(|g| g.dirty())
        {
            return;
        }
        let mut add = add;
        add(import, false);
    });
    // Discovery status and the confirm step, shared by both layouts.
    let operations = rsx! {
        if let Some((receipt_source,operation_id))=last_discovery() {
            details {summary {"Discovery status"}
                if let Some(receipt)=discovery_receipt(){p {role:"status","Discovery {receipt.state:?} for version {receipt.reference.revision}"}}else{p {role:"status","Discovery hasn't finished. Check its status below."}}
                Button {class:"kanto-button",disabled:busy || !receipt_source.current(),onclick:move |_|{
                    let source=receipt_source.clone();let id=operation_id.clone();if !source.current() || pending(){return}let operation=Edit::default();flight.set(operation.clone());pending.set(true);
                    spawn(async move {let result=match source.endpoint(){Ok(e)=>e.inspect_mcp_discovery(id).await,Err(e)=>Err(e)};
                        if !source.current() || *flight.peek()!=operation{return}pending.set(false);match result {Ok(view)=>discovery_receipt.set(Some(view)),Err(e)=>error.set(Some(format!("Couldn't confirm discovery: {e}")))}
                    });
                },"Check discovery status"}
            }
        }
        crate::primitives::motion::Presented { open: action().is_some(),
        if let Some((action_source,selected))=action() {
            ConfirmSettingsActionDialog {title:"MCP operation on selected machine?".to_owned(),description:match &selected {Action::Remove(_)=>"Removes this server. Tool calls already running may finish.".to_owned(),Action::Discover(_,_)=>"Connects to this server (or starts its local command) to list its tools. Local commands aren't sandboxed.".to_owned()},action:"Confirm operation".to_owned(),on_cancel:move |_|action.set(None),on_confirm:move |_|{
                if pending() || stale || !action_source.current(){return}let selected=selected.clone();let source=action_source.clone();
                if let Action::Discover(_,id)=&selected {last_discovery.set(Some((source.clone(),id.clone())));discovery_receipt.set(None);}
                action.set(None);pending.set(true);let operation=Edit::default();flight.set(operation.clone());
                spawn(async move {let result=match source.endpoint(){Ok(e)=>match selected {Action::Remove(r)=>e.remove_mcp_settings(r).await,Action::Discover(reference,operation_id)=>e.discover_mcp_settings(DiscoverMcpTools {reference,operation_id}).await.map(|_|())},Err(e)=>Err(e)};
                    if !source.current() || *flight.peek()!=operation{return}pending.set(false);match result {Ok(())=>{grants.set(None);refresh+=1;error.set(None)},Err(e)=>error.set(Some(format!("{e} Refresh before trying again.")))}
                });
            }}
        }
        }
    };
    if !compact {
        return desktop::page(desktop::Page {
            app,
            active,
            page,
            refs,
            partial,
            draft,
            editor_open,
            grants,
            search,
            error,
            pending,
            refresh,
            loads,
            flight,
            action,
            last_discovery,
            discovery_receipt,
            blocked,
            retained,
            stale: stale || metadata_stale,
            save: EventHandler::new(save),
            save_grants: EventHandler::new(save_grants),
            operations,
        });
    }
    rsx! {Section {class:"grid gap-2",inert:if active{None}else{Some("")},aria_hidden:(!active).to_string(),
        oncompositionstart:move |_|{draft.with_mut(|d|if let Some(d)=d{d.activity.composition(true)});grants.with_mut(|g|if let Some(g)=g{g.activity.composition(true)})},
        oncompositionend:move |_|{draft.with_mut(|d|if let Some(d)=d{d.activity.composition(false)});grants.with_mut(|g|if let Some(g)=g{g.activity.composition(false)})},
        Div {class:"flex items-center justify-between gap-3",
            h2 {class:"text-xs font-medium text-kanto-muted","MCP servers"}
            Button {class:"kanto-button",disabled:blocked || retained,onclick:move |_|add(false,false),if !compact {crate::components::shared::icons::IconPlus {}} else {"+ "} "Add server"}
        }
        if let Some(e)=error(){p {role:"alert","{e}"}}
        if stale || metadata_stale {p {role:"alert","The machine or session changed. Discard your edits to continue."}}
        if page.read().as_ref().is_some_and(|p|p.items.len()>4) || !search().is_empty() {
            Input {class:"kanto-input",aria_label:"Search configured MCP servers",placeholder:"Search servers",value:search(),oninput:move |e:FormEvent|search.set(e.value())}
        }
        if error().is_some() { Button {class:"kanto-button",disabled:busy,onclick:move |_|refresh+=1,"Retry"} }
        if !editor_open() && (draft().is_some() || grants().is_some()) {
            Button {class:"kanto-button",onclick:move |_|editor_open.set(true),"Continue editing"}
        }
        if let Some(p)=page() {
            if p.items.is_empty(){Div {class:"rounded-xl border border-kanto-border bg-kanto-panel p-8 text-center text-xs text-kanto-muted","No servers yet"}}
            for v in p.items.into_iter().filter(|v|format!("{} {}",v.definition.label,v.reference.id).to_lowercase().contains(&search().to_lowercase())) {
                Button {key:"{v.reference.id}",class:"kanto-setting-row w-full rounded-xl border border-kanto-border bg-kanto-panel px-3 text-left",disabled:blocked || retained,onclick:{let v=v.clone();move |_|{editor_open.set(true);grants.set(Some(Grants {source:run_view::capture(app),activity:Default::default(),enabled:v.enabled,tools:v.granted_tools.clone(),view:v.clone()}));}},
                    span {class:"grid gap-1",span {class:"text-[13px] font-medium","{v.definition.label}"}span {class:"text-xs text-kanto-muted","{v.granted_tools.len()} of {v.tools.len()} tools allowed"}}
                    if !v.enabled {span {class:"text-xs text-kanto-muted","Off"}} span {aria_hidden:"true","›"}
                }
            }
            if let Some(after)=p.next_after {p {class:"text-xs text-kanto-muted","Searches loaded servers only. Load more to search the rest."}
                Button {class:"kanto-button",disabled:busy,onclick:move |_|{let source=run_view::capture(app);let after=after.clone();let generation=loads.peek().clone();spawn(async move {let r=match source.endpoint(){Ok(e)=>e.list_mcp_settings(Some(after)).await,Err(e)=>Err(e)};if !source.current() || *loads.peek()!=generation{return}match r {Ok(next)=>page.with_mut(|p|if let Some(p)=p{for row in next.items {if !p.items.iter().any(|v|v.reference.id==row.reference.id){p.items.push(row)}}p.next_after=next.next_after}),Err(e)=>error.set(Some(e.to_string()))}});},"Load more"}
            }
        }
        if editor_open() {
        if let Some(d)=draft() {
            crate::features::dialogs::SettingsDialog {title:if d.expected.is_some(){"Edit definition"}else if d.json.is_some(){"Import server"}else{"Add server"},desktop:!compact,subtitle:if compact {""} else {"Starts off"},blocked:busy || d.activity.composing,on_close:move |_|editor_open.set(false),
                if let Some(e)=error(){p {role:"alert","{e}"}}
                if compact { p {class:"text-xs text-kanto-muted","Starts off"} }
                Div {class:"grid gap-4",
                if d.json.is_none() {
                    label {class:"grid gap-1","Name",Input {class:"kanto-input",value:d.definition.label.clone(),disabled:blocked,oninput:move |e:FormEvent|edit(draft,|d|d.definition.label=e.value())}}
                    label {class:"grid gap-1","Runs",Select {class:"kanto-input",disabled:blocked,value:if matches!(d.definition.transport,McpTransport::Stdio{..}){"local"}else{"https"},
                        onchange:move |e:FormEvent|edit(draft,|d|{d.definition.transport=if e.value()=="local" {McpTransport::Stdio {executable:String::new(),arguments:vec![],project_id:String::new(),environment:vec![]}} else {McpTransport::StreamableHttp{endpoint:String::new(),bearer:None}};}),
                        option {value:"https","Remote"} option {value:"local","Local command"}
                    }}
                }
                if let Some(json)=d.json.clone() {
                    label {class:"grid gap-1","Server JSON",Textarea {class:"kanto-input min-h-40",value:json,disabled:blocked,oninput:move |e:FormEvent|draft.with_mut(|d|if let Some(d)=d{d.json=Some(e.value());d.activity.edited()})}}
                    p {class:"text-xs text-kanto-muted","Use secret names for credentials; never put them in arguments. Servers aren't sandboxed."}
                }else{
                    if let McpTransport::StreamableHttp {endpoint,bearer}=d.definition.transport.clone() {
                        label {class:"grid gap-1","Address",Input {class:"kanto-input",value:endpoint,disabled:blocked,oninput:move |e:FormEvent|edit(draft,|d|if let McpTransport::StreamableHttp {endpoint,..}=&mut d.definition.transport{*endpoint=e.value()})}}
                        label {class:"grid gap-1","Sign in with",Select {class:"kanto-input",value:bearer.as_ref().map(|r|format!("{}:{}",r.id,r.revision)).unwrap_or_default(),disabled:blocked,
                            onchange:move |e:FormEvent|edit(draft,|d|if let McpTransport::StreamableHttp {bearer,..}=&mut d.definition.transport{*bearer=e.value().rsplit_once(':').and_then(|(id,rev)|rev.parse().ok().map(|revision|SecretRef {id:id.into(),revision}))}),
                            option {value:"","Nothing"}
                            if let Some(r)=bearer.clone().filter(|r|!eligible(&refs(),&d.definition.id).iter().any(|v|v.reference==*r)){option {value:"{r.id}:{r.revision}",disabled:true,"Saved secret is no longer available"}}
                            for secret in eligible(&refs(),&d.definition.id){option {value:"{secret.reference.id}:{secret.reference.revision}","{secret.definition.name}"}}
                        }}
                    }
                    if let McpTransport::Stdio {executable,project_id,..}=d.definition.transport.clone() {
                        label {class:"grid gap-1","Command",Input {class:"kanto-input",value:executable,disabled:blocked,oninput:move |e:FormEvent|edit(draft,|d|if let McpTransport::Stdio {executable,..}=&mut d.definition.transport{*executable=e.value()})}}
                        label {class:"grid gap-1","Arguments (one per line)",Textarea {class:"kanto-input",value:d.arguments.clone(),disabled:blocked,oninput:move |e:FormEvent|edit(draft,|d|d.arguments=e.value())}}
                        details {class:"settings-release-more",summary {"Advanced"}
                        label {class:"grid gap-1","Discovery project ID (optional)",Input {class:"kanto-input",value:project_id,disabled:blocked,oninput:move |e:FormEvent|edit(draft,|d|if let McpTransport::Stdio {project_id,..}=&mut d.definition.transport{*project_id=e.value()})}}
                        label {"Environment secrets (JSON array of names)",Textarea {class:"kanto-input",value:d.environment.clone(),disabled:blocked,oninput:move |e:FormEvent|edit(draft,|d|d.environment=e.value())}}
                        p {class:"text-xs text-kanto-muted","{ENVIRONMENT_EXAMPLE}"}
                        }
                    }
                    p {class:"text-xs text-kanto-muted","Save first, then choose this server under Secrets."}
                    if partial(){p {class:"text-xs text-kanto-muted","Only the first 100 secrets are listed here; use Secrets to see the rest."}}
                }
                }
                Div {class:if compact {"mt-5 flex justify-end gap-2"} else {"settings-modal-actions"},
                    if d.expected.is_none() && d.json.is_none() {Button {class:"kanto-button mr-auto",disabled:blocked,onclick:move |_|edit(draft,|d|d.json=Some(String::new())),"Import JSON"}}
                    Button {class:"kanto-button",disabled:busy && !stale,onclick:move |_|{flight.set(Default::default());pending.set(false);draft.set(None);editor_open.set(false);refresh+=1},"Cancel"}
                    Button {class:if compact {"kanto-button"} else {"kanto-button settings-primary"},disabled:blocked || d.activity.composing,onclick:move |_|save(()),"Save"}
                }
            }
        }
        }
        if editor_open() && draft().is_none() {
        if let Some(g)=grants() {
            crate::features::dialogs::SettingsDialog {title:g.view.definition.label.clone(),desktop:!compact,blocked:busy || g.activity.composing,on_close:move |_|{if grants.peek().as_ref().is_some_and(|g|!g.dirty()){grants.set(None);}editor_open.set(false);},
                if let Some(e)=error(){p {role:"alert","{e}"}}
                Div {class:"overflow-hidden rounded-xl border border-kanto-border bg-kanto-panel",
                    label {class:"settings-tool-row flex items-center justify-between",span {"On"},Input {class:"settings-tool-switch",r#type:"checkbox",role:"switch",checked:g.enabled,disabled:blocked,onchange:move |e:FormEvent|grants.with_mut(|g|if let Some(g)=g{g.enabled=e.checked();g.activity.edited()})}}
                    Div {class:"settings-tool-row flex items-center justify-between",
                        span {"Tools",small {class:"block text-kanto-muted",if g.view.discovery==DiscoveryState::Confirmed{"{g.view.tools.len()} found"}else{"Not checked yet"}}}
                        Button {class:"kanto-button",disabled:blocked || g.dirty() || !g.view.enabled || g.view.discovery==DiscoveryState::Pending,onclick:{let r=g.view.reference.clone();move |_|action.set(Some((run_view::capture(app),Action::Discover(r.clone(),crate::features::secrets::new_id()))))},"Find tools"}
                    }
                }
                for tool in g.view.tools.clone(){label {class:"settings-tool-row flex items-center justify-between",Input {class:"settings-tool-switch",r#type:"checkbox",role:"switch",checked:g.tools.contains(&tool.name),disabled:blocked || g.view.discovery!=DiscoveryState::Confirmed,onchange:{let name=tool.name.clone();move |e:FormEvent|grants.with_mut(|g|if let Some(g)=g{g.tools.retain(|v|v!=&name);if e.checked(){g.tools.push(name.clone())}g.activity.edited()})}},"{tool.name}"}details {summary {"{tool.name} schema / description"}p {"{tool.description}"}pre {class:"whitespace-pre-wrap break-all text-xs","{tool.input_schema}"}}}
                Div {class:"flex flex-wrap gap-2",
                    Button {class:"kanto-button",disabled:busy && !stale,onclick:move |_|{flight.set(Default::default());pending.set(false);grants.set(None);refresh+=1},"Discard / close"}
                    Button {class:"kanto-button",disabled:blocked || !g.dirty() || g.activity.composing,onclick:move |_|save_grants(()),"Save"}
                    Button {class:"kanto-button",disabled:blocked || g.dirty() || draft.peek().is_some(),onclick:{let view=g.view.clone();move |_|{let (arguments,environment)=match &view.definition.transport {McpTransport::Stdio {arguments,environment,..}=>(arguments.join("\n"),serde_json::to_string_pretty(environment).unwrap()),_=>(String::new(),"[]".into())};draft.set(Some(Draft {source:run_view::capture(app),activity:Default::default(),expected:Some(view.reference.revision),definition:view.definition.clone(),json:None,arguments,environment}))}},"Edit definition"}
                    Button {class:"kanto-button",disabled:blocked || g.dirty(),onclick:{let r=g.view.reference.clone();move |_|action.set(Some((run_view::capture(app),Action::Remove(r.clone()))))},"Remove…"}
                }
            }
        }
        }
        {operations}
    }}
}
fn edit(mut draft: Signal<Option<Draft>>, f: impl FnOnce(&mut Draft)) {
    draft.with_mut(|d| {
        if let Some(d) = d {
            if d.source.current() {
                f(d);
                d.activity.edited()
            }
        }
    })
}
fn eligible(refs: &[SecretView], server: &str) -> Vec<SecretView> {
    refs.iter()
        .filter(|s| {
            s.state == SecretState::Configured
                && s.definition.project_id.is_none()
                && s.definition.consumers.contains(&SecretConsumer {
                    kind: SecretConsumerKind::McpEnvironment,
                    id: server.into(),
                    slot: "BEARER_TOKEN".into(),
                })
        })
        .cloned()
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_consumer_slot_cannot_select_another_server_secret() {
        let s = SecretView {
            reference: SecretRef {
                id: "secret".into(),
                revision: 1,
            },
            definition: SecretDefinition {
                name: "Token".into(),
                project_id: None,
                consumers: vec![SecretConsumer {
                    kind: SecretConsumerKind::McpEnvironment,
                    id: "a".into(),
                    slot: "BEARER_TOKEN".into(),
                }],
                expires_at: None,
            },
            source: SecretSource::Stored,
            state: SecretState::Configured,
            updated_at: 1,
        };
        assert_eq!(eligible(&[s.clone()], "a").len(), 1);
        assert!(eligible(&[s], "b").is_empty());
    }
}
