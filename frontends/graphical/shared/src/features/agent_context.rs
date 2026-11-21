//! Agent-owned prompt/tail drafts share the existing configuration save boundary.
use crate::{
    models::AppState,
    primitives::controls::{Div, Input},
};
use dioxus::prelude::*;
use kanto_contracts::configuration::TailFile;

fn edit(mut app: Signal<AppState>, id: &str, change: impl FnOnce(&mut Option<TailFile>)) {
    if app.peek().configuration_pending {
        return;
    }
    if let Some(agent) = app.write().agents.items.iter_mut().find(|a| a.id == id) {
        change(&mut agent.tail);
    }
    super::configuration::edited(app);
}
#[component]
pub(crate) fn AgentTailSettings(app: Signal<AppState>, agent_id: String) -> Element {
    let tail = app
        .read()
        .agents
        .items
        .iter()
        .find(|a| a.id == agent_id)
        .and_then(|a| a.tail.clone());
    let path_id = agent_id.clone();
    let interval_id = agent_id.clone();
    rsx! {
        Div { class: "grid gap-3 border-t border-kanto-border pt-4",
            label { class: "flex min-h-11 items-center gap-3 text-sm",
                Input { r#type: "checkbox", checked: tail.is_some(), disabled: app.read().configuration_pending,
                    onchange: move |_| edit(app, &agent_id, |tail| *tail = if tail.is_some() { None } else { Some(TailFile::default()) }) }
                "Periodic tail file"
            }
            if let Some(tail) = tail {
                label { class: "grid gap-2 text-xs", "Project-relative file",
                    Input { class: "kanto-field", value: tail.path, placeholder: "tail.md", disabled: app.read().configuration_pending,
                        oninput: move |event: FormEvent| edit(app, &path_id, |tail| if let Some(tail)=tail { tail.path=event.value(); }) }
                }
                label { class: "grid gap-2 text-xs", "Inject every N model turns",
                    Input { class: "kanto-field", r#type: "number", min: "1", max: "1000", value: tail.every_turns.to_string(), disabled: app.read().configuration_pending,
                        oninput: move |event: FormEvent| {
                            if let Ok(value)=event.value().parse::<u16>() { edit(app,&interval_id, |tail| if let Some(tail)=tail { tail.every_turns=value; }); }
                        } }
                }
                p { class: "text-xs text-kanto-muted", "Added on the first turn, then at this interval. Save agents to apply." }
            }
        }
    }
}
