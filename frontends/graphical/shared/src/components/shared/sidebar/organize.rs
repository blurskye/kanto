use super::*;
use kanto_frontend_shared::presentation::row_status::RowStatus;

#[component]
pub(crate) fn StatusGlyph(raw: RowStatus) -> Element {
    let state = raw;
    if state == RowStatus::Idle {
        return VNode::empty();
    }
    let label = state.label();
    let (name, color) = match state {
        RowStatus::Ask => ("ask", "var(--orange,var(--kanto-warning))"),
        RowStatus::Question => ("question", "var(--purple,#c4a7d5)"),
        RowStatus::Limited => ("limited", "var(--muted,var(--kanto-text-muted))"),
        RowStatus::Working => ("working", "var(--accent,var(--kanto-accent))"),
        RowStatus::Failed => ("failed", "var(--red,var(--kanto-danger))"),
        RowStatus::Done => ("done", "var(--accent,var(--kanto-accent))"),
        RowStatus::Idle => unreachable!(),
    };
    let moving = !crate::features::appearance::motion_reduced();
    rsx! {
        if moving && state == RowStatus::Working { style { "@keyframes kanto-row-spin {{ to {{ transform:rotate(360deg) }} }}" } }
        span { class: "row-status-glyph", role: "img", aria_label: label, title: label, "data-state": name, style: "display:inline-grid;place-items:center;flex:none;width:14px;height:14px;color:{color}",
            svg { width: "14", height: "14", view_box: "0 0 14 14", "aria-hidden": "true",
                match state {
                    RowStatus::Ask => rsx! { circle { cx:"7", cy:"7", r:"3", fill:"currentColor" } },
                    RowStatus::Question => rsx! { circle { cx:"7", cy:"7", r:"3", fill:"none", stroke:"currentColor", stroke_width:"2" } },
                    RowStatus::Limited => rsx! { circle { cx:"7", cy:"7", r:"4.5", fill:"none", stroke:"currentColor" } path { d:"M7 4v3l2 1", fill:"none", stroke:"currentColor" } },
                    RowStatus::Working => rsx! {
                        circle { cx:"7", cy:"7", r:"4.5", fill:"none", stroke:"currentColor", opacity:".3" }
                        path { d:"M7 2.5A4.5 4.5 0 0 1 11.5 7", fill:"none", stroke:"currentColor", stroke_width:"1.5", style: if moving { "transform-origin:7px 7px;animation:kanto-row-spin .9s linear infinite" } else { "" },
                        }
                    },
                    RowStatus::Failed => rsx! { rect { x:"4", y:"4", width:"6", height:"6", rx:"1", fill:"currentColor" } },
                    RowStatus::Done => rsx! { circle { cx:"7", cy:"7", r:"2.5", fill:"currentColor" } },
                    RowStatus::Idle => rsx! {},
                }
            }
        }
    }
}
use crate::{
    features::conversations::organize::{Organizer, Target},
    models::AppState,
};

#[component]
pub(crate) fn DropArea(
    target: Target,
    children: Element,
    #[props(default)] class: String,
) -> Element {
    let organizer = try_consume_context::<Organizer>();
    let surface = dioxus::core::current_scope_id();
    let over = organizer.is_some_and(|o| o.hovering(target, surface));
    use_drop(move || {
        if let Some(mut o) = organizer {
            o.targets.write().remove(&surface);
        }
    });
    rsx! { Div { class:"sidebar-folder-drop {class}", "data-drop-active":over.to_string(),
        onmounted:move |e: MountedEvent| if let Some(mut o)=organizer { o.targets.write().insert(surface, (target, e.data())); },
        {children}
    } }
}

/// Provided by the wide sidebar: its chat rows show a status glyph, the title
/// and a relative time, with an options button on hover. Phone puts the same
/// glyph at the end of the row without a time.
#[derive(Clone, Copy)]
pub(crate) struct WideRows {
    /// Unix seconds, ticking so relative times stay current.
    pub now: Signal<i64>,
    pub attention: Memo<Option<kanto_contracts::attention::AttentionFeed>>,
}

#[component]
pub(crate) fn ChatRow(
    chat: SidebarChat,
    selected_chat: usize,
    on_load_chat: EventHandler<usize>,
    #[props(default)] group: Option<usize>,
) -> Element {
    let clicks = try_consume_context::<super::reorder::RowClicks>();
    let id = chat.id;
    let selected = selected_chat == id;
    let app = try_consume_context::<Signal<AppState>>();
    if try_consume_context::<WideRows>().is_some() {
        return rsx! { WideChatRow { chat, selected, on_load_chat, group } };
    }
    let live = try_consume_context::<crate::features::attention::Live>();
    let feed = live.as_ref().map(|live| live.feed.read());
    let status = app.map_or(RowStatus::Idle, |app| {
        crate::features::attention::sidebar_status(
            &app.read(),
            live,
            feed.as_deref().and_then(Option::as_ref),
            id,
            None,
        )
    });
    let title = chat.title.clone();
    rsx! {
        Div { class: if selected { "chat-row selected" } else { "chat-row" }, role: "group", aria_label: "{title}",
            "data-sidebar-chat": "{id}", "data-project-group": group.map(|id| id.to_string()),
            Button { class: "chat-link", r#type: "button", title: "{title}", "data-chat-id": "{id}",
                aria_current: selected.then_some("page"), aria_haspopup: "dialog", draggable: "false",
                "aria-description": "Drag to reorder. Hold for options.",
                onclick: move |event: MouseEvent| {
                    if clicks.is_some_and(|gate| *gate.0.peek()) { event.prevent_default(); event.stop_propagation(); return; }
                    if let Some(app) = app {
                        crate::features::conversations::navigation::select(app, chat.clone(), on_load_chat);
                    } else { on_load_chat.call(id) }
                },
                ondragstart: move |event: DragEvent| event.prevent_default(),
                span { class: "ellipsis", "{title}" }
                StatusGlyph { raw: status }
            }
        }
    }
}

#[component]
fn WideChatRow(
    chat: SidebarChat,
    selected: bool,
    on_load_chat: EventHandler<usize>,
    group: Option<usize>,
) -> Element {
    let clicks = try_consume_context::<super::reorder::RowClicks>();
    let menu = try_consume_context::<crate::features::conversations::menu::Menu>();
    let app = try_consume_context::<Signal<AppState>>();
    let wide = use_context::<WideRows>();
    let id = chat.id;
    let live = try_consume_context::<crate::features::attention::Live>();
    let (updated_at, status) = app.map_or((None, RowStatus::Idle), |app| {
        let state = app.read();
        (
            state
                .projects
                .chat_activity
                .get(&id)
                .and_then(|activity| activity.updated_at),
            crate::features::attention::sidebar_status(
                &state,
                live,
                wide.attention.read().as_ref(),
                id,
                None,
            ),
        )
    });
    // Rows under a project carry no time, as in the mock's project tree.
    let when = if group.is_some() {
        String::new()
    } else {
        kanto_frontend_shared::presentation::relative_time::relative_time(updated_at, (wide.now)())
    };
    let title = chat.title.clone();
    let selected_row = chat.clone();
    rsx! {
        Div { class: if selected { "chat-row selected" } else { "chat-row" }, role: "group", aria_label: "{title}",
            "data-sidebar-chat": "{id}", "data-project-group": group.map(|id| id.to_string()),
            Button { class: "chat-link", r#type: "button", title: "{title}", "data-chat-id": "{id}",
                aria_current: selected.then_some("page"), aria_haspopup: "dialog", draggable: "false",
                "aria-description": "Drag to reorder. Hold or right-click for options.",
                onclick: move |event: MouseEvent| {
                    if clicks.is_some_and(|gate| *gate.0.peek()) { event.prevent_default(); event.stop_propagation(); return; }
                    if let Some(app) = app {
                        crate::features::conversations::navigation::select(app, selected_row.clone(), on_load_chat);
                    } else { on_load_chat.call(id) }
                },
                ondragstart: move |event: DragEvent| event.prevent_default(),
                span { class: "ellipsis", "{title}" }
                StatusGlyph { raw: status }
                if !when.is_empty() { time { class: "chat-time", "{when}" } }
            }
            if let Some(menu) = menu {
                Button { class: "row-options", r#type: "button", aria_label: "Options for {title}", aria_haspopup: "dialog",
                    // The row below starts a drag on press; this button only opens options.
                    onpointerdown: move |event: PointerEvent| event.stop_propagation(),
                    onclick: move |event: MouseEvent| {
                        event.stop_propagation();
                        let point = event.client_coordinates();
                        menu.open(chat.clone(), false, crate::features::conversations::menu::Anchor::Point(point.x, point.y));
                    },
                    crate::components::desktop::sidebar::icons::Icon { name: "more" }
                }
            }
        }
    }
}

#[component]
pub(crate) fn OrganizationStatus() -> Element {
    let app = try_consume_context::<Signal<AppState>>();
    let message = app.and_then(|app| app.read().ui.project_load_error.clone());
    rsx! { if let Some(message)=message { p {class:"px-2 text-xs text-kanto-danger",role:"alert","{message}"} } }
}
