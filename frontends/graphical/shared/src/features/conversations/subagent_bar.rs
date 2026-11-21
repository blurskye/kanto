//! The composer follows a selected worker without replacing any chat's draft.
use crate::{
    components::shared::avatar::AgentFace,
    features::{attention::Live, run_view, session::OwnerIdentity},
    models::AppState,
    primitives::{
        controls::{Button, Div},
        focus,
    },
};
use dioxus::prelude::*;
use kanto_client::connection::{ClientError, RuntimeConnection};
use kanto_contracts::runs::workers::WorkerTree;
use kanto_frontend_shared::presentation::subagent_bar::{
    bar_agents, bar_label, next_agent, AgentMove, BarAgent,
};

#[derive(Clone, PartialEq)]
struct Key {
    machine: OwnerIdentity,
    authority: crate::features::draft::Edit,
    owner: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct Bar(Signal<Option<(Key, WorkerTree)>>);

fn owner(state: &AppState) -> (usize, Option<usize>) {
    let current = state.chat.selected_chat;
    state
        .subagent_view
        .iter()
        .find(|(_, worker)| **worker == current)
        .map_or((current, None), |(parent, worker)| (*parent, Some(*worker)))
}

fn key(state: &AppState) -> Option<Key> {
    let (owner, _) = owner(state);
    (owner > 0).then_some(())?;
    Some(Key {
        machine: state.auth.owner_identity()?,
        authority: state.chat_sessions.authority.clone(),
        owner,
    })
}

/// A read in progress may finish before the next read starts. All intervening
/// changes coalesce into one latest key; other chats do not wake this reader.
pub(crate) fn provide(app: Signal<AppState>, live: Live, enabled: bool) {
    let mut cache = use_signal(|| None);
    use_context_provider(|| Bar(cache));
    let wanted = use_memo(move || {
        enabled.then_some(())?;
        let key = key(&app.read())?;
        let revision = live.worker_revision(key.owner as i64);
        Some((key, revision))
    });
    let mut busy = use_signal(|| false);
    let mut requested = use_signal(|| None);
    use_effect(move || {
        let desired = wanted();
        if busy() {
            return;
        }
        if desired == *requested.peek() {
            return;
        }
        requested.set(desired.clone());
        let Some((key, _)) = desired else {
            cache.set(None);
            return;
        };
        busy.set(true);
        let source = run_view::capture(app);
        spawn(async move {
            let result = async {
                source.revalidate_runtime().await?;
                let tree = source
                    .retained_endpoint()?
                    .workers(key.owner as i64)
                    .await?;
                source.revalidate_runtime().await?;
                Ok::<_, ClientError>(tree)
            }
            .await;
            if source.runtime_current() && self::key(&app.peek()).as_ref() == Some(&key) {
                match result {
                    Ok(tree) => cache.set(Some((key, tree))),
                    Err(ClientError::Unauthorized | ClientError::Forbidden) => cache.set(None),
                    Err(_) => {}
                }
            }
            busy.set(false);
        });
    });
}

#[derive(Clone, PartialEq)]
pub(crate) struct View {
    pub owner: usize,
    pub current: Option<i64>,
    pub agents: Vec<BarAgent>,
    pub label: String,
}

pub(crate) fn view(app: Signal<AppState>) -> Option<View> {
    let state = app.read();
    let key = key(&state)?;
    let (_, current) = owner(&state);
    let bar = try_consume_context::<Bar>()?;
    let cache = bar.0.read();
    let (_, tree) = cache.as_ref().filter(|(cached, _)| cached == &key)?;
    let agents = bar_agents(tree);
    let current = current.map(|chat| chat as i64);
    // Completed workers normally leave the list. A selected worker still names
    // the composer until the person switches back.
    let selected = current
        .and_then(|id| {
            tree.workers
                .iter()
                .rev()
                .find(|worker| worker.chat_id == id)
        })
        .map(|worker| BarAgent {
            run_id: worker.run_id.clone(),
            chat_id: worker.chat_id,
            name: worker.name.clone(),
            task: String::new(),
            live: worker.status.is_active(),
        });
    if agents.is_empty() && selected.is_none() {
        return None;
    }
    let label = bar_label(&agents, selected.as_ref());
    Some(View {
        owner: key.owner,
        current,
        agents,
        label,
    })
}

pub(crate) fn switch(mut app: Signal<AppState>, parent: usize, worker: Option<i64>) {
    let Some(view) = view(app).filter(|view| view.owner == parent) else {
        return;
    };
    let chat = match worker {
        Some(id) if view.agents.iter().any(|agent| agent.chat_id == id) => {
            let Ok(chat) = usize::try_from(id) else {
                return;
            };
            chat
        }
        Some(id) if view.current == Some(id) => app.peek().chat.selected_chat,
        Some(_) => return,
        None => parent,
    };
    super::load_chat_by_id(app, chat);
    if app.peek().chat.selected_chat != chat {
        return;
    }
    if worker.is_some() {
        app.write().subagent_view.insert(parent, chat);
    } else {
        app.write().subagent_view.remove(&parent);
    }
    crate::features::projects::editor::show_chat(app);
    focus::request("Message Kanto Bot");
}

pub(crate) fn move_current(app: Signal<AppState>, step: AgentMove) {
    if let Some(view) = view(app) {
        if view.current.is_some() || !view.agents.is_empty() {
            switch(
                app,
                view.owner,
                next_agent(&view.agents, view.current, step),
            );
        }
    } else if step == AgentMove::Main {
        crate::features::projects::editor::show_chat(app);
        focus::request("Message Kanto Bot");
    }
}

enum Pick {
    Move(AgentMove),
    Number(usize),
}
fn pick(key: KeyEvent) -> Option<Pick> {
    Some(match key {
        KeyEvent::ArrowDown | KeyEvent::ArrowRight => Pick::Move(AgentMove::Next),
        KeyEvent::ArrowLeft => Pick::Move(AgentMove::Previous),
        KeyEvent::ArrowUp => Pick::Move(AgentMove::Main),
        KeyEvent::Character(number) if number.len() == 1 => {
            let index = number.parse::<usize>().ok()?.checked_sub(1)?;
            Pick::Number(index)
        }
        _ => return None,
    })
}

type KeyEvent = dioxus::prelude::Key;

#[cfg(target_arch = "wasm32")]
fn has_caret() -> bool {
    use wasm_bindgen::JsCast;
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|doc| doc.active_element())
        .and_then(|el| el.dyn_into::<web_sys::HtmlTextAreaElement>().ok())
        .is_some_and(|editor| {
            let start = editor.selection_start().ok().flatten();
            start.is_some() && start == editor.selection_end().ok().flatten()
        })
}

#[cfg(not(target_arch = "wasm32"))]
fn has_caret() -> bool {
    false
}

pub(crate) fn composer_key(
    app: Signal<AppState>,
    mut armed: Signal<bool>,
    event: &KeyboardEvent,
) -> bool {
    if event.is_composing() || !event.default_action_enabled() {
        return false;
    }
    let key = event.key();
    if event.modifiers() == Modifiers::CONTROL
        && matches!(&key, KeyEvent::Character(s) if s.eq_ignore_ascii_case("x"))
    {
        if view(app).is_some() && has_caret() {
            armed.set(true);
            event.prevent_default();
            event.stop_propagation();
            return true;
        }
        armed.set(false);
        return false;
    }
    if !*armed.peek() {
        return false;
    }
    armed.set(false);
    if !event.modifiers().is_empty() || event.is_auto_repeating() {
        return false;
    }
    let Some(view) = view(app) else {
        return false;
    };
    match pick(key) {
        Some(Pick::Move(step)) => switch(
            app,
            view.owner,
            next_agent(&view.agents, view.current, step),
        ),
        Some(Pick::Number(index)) => {
            if let Some(agent) = view.agents.get(index) {
                switch(app, view.owner, Some(agent.chat_id));
            }
        }
        None => return false,
    }
    event.prevent_default();
    event.stop_propagation();
    true
}

#[component]
pub(crate) fn MainIcon(arrow: bool) -> Element {
    let d = if arrow {
        "M19 12H5m7 7-7-7 7-7"
    } else {
        "M21 15a2 2 0 0 1-2 2H7l-4 4V7a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"
    };
    rsx! {
        svg { width:"14", height:"14", view_box:"0 0 24 24", "aria-hidden":"true", style: crate::components::shared::icons::OUTLINE_ICON_STYLE,
            path { d }
        }
    }
}

#[component]
pub(crate) fn Faces(agents: Vec<BarAgent>, size: u32) -> Element {
    rsx! {
        span { class: "agent-switch-faces", aria_hidden: "true",
            for agent in agents.into_iter().take(3) {
                AgentFace { key: "{agent.run_id}", name: agent.name, size, done: !agent.live }
            }
        }
    }
}

#[component]
pub(crate) fn SubagentBar(app: Signal<AppState>, armed: Signal<bool>) -> Element {
    let Some(view) = view(app) else {
        return VNode::empty();
    };
    let chat = view.current.unwrap_or(view.owner as i64);
    rsx! { DesktopSwitcher { key: "{chat}", app, armed, view } }
}

#[component]
fn DesktopSwitcher(app: Signal<AppState>, armed: Signal<bool>, view: View) -> Element {
    let mut open = use_signal(|| false);
    let mut active = use_signal(|| 0_usize);
    let View {
        owner,
        current,
        agents,
        label,
    } = view;
    let ids: Vec<_> = agents.iter().map(|agent| agent.chat_id).collect();
    let expanded = open();
    rsx! {
        style { dangerous_inner_html: include_str!("subagent_bar.css") }
        Div { class: "agent-switch-desktop",
            onkeydown: move |event: KeyboardEvent| {
                if !*open.peek() || event.is_composing() || !event.modifiers().is_empty() { return; }
                let index = *active.peek();
                let next = match event.key() {
                    KeyEvent::Escape => { open.set(false); focus::request("agent-switch-toggle"); None }
                    KeyEvent::ArrowDown => Some((index + 1).min(ids.len())),
                    KeyEvent::ArrowUp => Some(index.saturating_sub(1)),
                    KeyEvent::Character(value) if value == "j" => Some((index + 1).min(ids.len())),
                    KeyEvent::Character(value) if value == "k" => Some(index.saturating_sub(1)),
                    key => match pick(key) {
                        Some(Pick::Number(i)) => {
                            if let Some(id) = ids.get(i) { open.set(false); switch(app, owner, Some(*id)); }
                            None
                        }
                        _ => return,
                    },
                };
                if let Some(next) = next { focus::request(&format!("agent-switch-row-{next}")); }
                event.prevent_default();
                event.stop_propagation();
            },
            if expanded {
                div { class: "agent-switch-dismiss", onclick: move |_| { open.set(false); focus::request("agent-switch-toggle"); } }
            }
            Button { id: "agent-switch-toggle", class: "agent-switch-toggle", r#type: "button",
                aria_haspopup: "menu", aria_expanded: expanded,
                onclick: move |_| {
                    open.toggle();
                    if *open.peek() { focus::request("agent-switch-row-0"); }
                },
                Faces { agents: agents.clone(), size: 20 }
                span { class: "agent-switch-label", "{label}" }
                crate::components::shared::icons::IconChevronDown {}
            }
            if current.is_some() {
                Button { class: "agent-switch-back", r#type: "button",
                    onclick: move |_| { open.set(false); switch(app, owner, None); },
                    MainIcon { arrow: true } "Main chat"
                }
            }
            span { class: "agent-switch-spacer" }
            span { class: if armed() { "agent-switch-keys armed" } else { "agent-switch-keys" },
                if armed() { kbd { "↓" } " next " kbd { "↑" } " main" }
                else { kbd { "Ctrl+X" } " " kbd { "↓" } }
            }
            if expanded {
                Div { class: "agent-switch-list", role: "menu", aria_label: "Switch chat",
                    Button { id: "agent-switch-row-0", r#type: "button", role: "menuitem",
                        class: if current.is_none() { "here" } else { "" }, onfocus: move |_| active.set(0),
                        onclick: move |_| { open.set(false); switch(app, owner, None); },
                        span { class: "agent-switch-face", MainIcon { arrow: false } }
                        span { class: "agent-switch-copy", b { "Main chat" } }
                    }
                    for (number, agent) in (1..).zip(agents) {
                        Button { key: "{agent.run_id}", id: "agent-switch-row-{number}", r#type: "button", role: "menuitem",
                            class: if current == Some(agent.chat_id) { "here" } else { "" },
                            onfocus: move |_| active.set(number),
                            onclick: move |_| { open.set(false); switch(app, owner, Some(agent.chat_id)); },
                            AgentFace { name: agent.name.clone(), size: 20, done: !agent.live }
                            span { class: "agent-switch-copy", b { "{agent.name}" } small { "{agent.task}" } }
                            if !agent.live { span { class: "agent-switch-done", "Done" } }
                            if number <= 9 { kbd { "{number}" } }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[test]
fn composer_commands_distinguish_switches_from_typing() {
    assert!(matches!(
        pick(KeyEvent::ArrowDown),
        Some(Pick::Move(AgentMove::Next))
    ));
    assert!(matches!(
        pick(KeyEvent::ArrowUp),
        Some(Pick::Move(AgentMove::Main))
    ));
    assert!(matches!(
        pick(KeyEvent::Character("9".into())),
        Some(Pick::Number(8))
    ));
    assert!(pick(KeyEvent::Character("x".into())).is_none());
}
