use crate::{
    components::shared::avatar::AgentFace,
    features::conversations::subagent_bar::{self, Faces, MainIcon, View},
    models::AppState,
    primitives::{
        controls::{Button, Div},
        focus,
    },
};
use dioxus::prelude::*;

#[component]
pub(crate) fn PhoneSubagentBar(app: Signal<AppState>) -> Element {
    let Some(view) = subagent_bar::view(app) else {
        return VNode::empty();
    };
    let chat = view.current.unwrap_or(view.owner as i64);
    rsx! { Switcher { key: "{chat}", app, view } }
}

#[component]
fn Switcher(app: Signal<AppState>, view: View) -> Element {
    let mut open = use_signal(|| false);
    let expanded = open();
    let View {
        owner,
        current,
        agents,
        label,
    } = view;
    rsx! {
        style { dangerous_inner_html: include_str!("subagent_bar.css") }
        Div { class: "agent-switch-phone",
            onkeydown: move |event: KeyboardEvent| {
                if *open.peek() && event.key() == Key::Escape {
                    event.prevent_default();
                    event.stop_propagation();
                    open.set(false);
                    focus::request("phone-agent-switch-toggle");
                }
            },
            if expanded {
                div { class: "agent-switch-dismiss", onclick: move |_| {
                    open.set(false);
                    focus::request("phone-agent-switch-toggle");
                } }
            }
            Button { id: "phone-agent-switch-toggle", class: "agent-switch-toggle",
                r#type: "button", aria_haspopup: "menu", aria_expanded: expanded,
                onclick: move |_| {
                    open.toggle();
                    if *open.peek() { focus::request("phone-agent-switch-main"); }
                },
                Faces { agents: agents.clone(), size: 20 }
                span { class: "agent-switch-label", "{label}" }
                crate::components::shared::icons::IconChevronDown {}
            }
            if current.is_some() {
                Button { class: "agent-switch-back", r#type: "button",
                    onclick: move |_| { open.set(false); subagent_bar::switch(app, owner, None); },
                    MainIcon { arrow: true } "Main chat"
                }
            }
            if expanded {
                Div { class: "agent-switch-list", role: "menu", aria_label: "Switch chat",
                    Button { id: "phone-agent-switch-main", r#type: "button", role: "menuitem",
                        class: if current.is_none() { "here" } else { "" },
                        onclick: move |_| { open.set(false); subagent_bar::switch(app, owner, None); },
                        span { class: "agent-switch-face", MainIcon { arrow: false } }
                        span { class: "agent-switch-copy", b { "Main chat" } }
                    }
                    for agent in agents {
                        Button { key: "{agent.run_id}", r#type: "button", role: "menuitem",
                            class: if current == Some(agent.chat_id) { "here" } else { "" },
                            onclick: move |_| { open.set(false); subagent_bar::switch(app, owner, Some(agent.chat_id)); },
                            AgentFace { name: agent.name.clone(), size: 20, done: !agent.live }
                            span { class: "agent-switch-copy", b { "{agent.name}" } small { "{agent.task}" } }
                            if !agent.live { span { class: "agent-switch-done", "Done" } }
                        }
                    }
                }
            }
        }
    }
}
