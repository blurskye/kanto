#[cfg(all(
    test,
    target_os = "linux",
    feature = "webview",
    not(feature = "server")
))]
mod native_mount_tests;

pub(super) mod run_notice;
use run_notice::{LimitNotice, Retry, RetryLabel};

use crate::primitives::controls::{Button, Div, Summary};
use std::collections::HashMap;

use dioxus::prelude::*;

use crate::features::conversations::plan::{
    classify_plan_documents, plan_tool_content, PlanDocument,
};
use crate::features::conversations::state::{
    ChatMessage, MessageRole, ToolCallDisplay, ToolStatus,
};
use crate::features::tool_message::{ToolDetails, ToolOutput};
use crate::models::AppState;
use kanto_contracts::device_preferences::{ThinkingView, ToolCallView};
use kanto_contracts::tools::ToolPresentationKind;
use kanto_frontend_shared::conversations::activity;
use kanto_frontend_shared::conversations::chips::{self, ChipKind};

#[cfg(test)]
use crate::components::shared::icons::ToolIcon;
#[cfg(test)]
use crate::features::tool_message::{
    build_diff_rows, intra_line_parts, parse_tool_presentation, tool_status_label, tool_summary,
    visible_diff_rows, DiffKind, FileWriteMessage,
};
#[cfg(test)]
use kanto_contracts::tools::ToolPresentation;
#[cfg(test)]
use std::collections::HashSet;

/// Layout tokens owned by the desktop/mobile chat shells. The transcript body
/// itself is shared; only the container classes differ per platform.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct TranscriptStyle {
    pub scroll_class: &'static str,
    pub column_class: &'static str,
    /// Extra inline style for the scroll container (e.g. keyboard-aware
    /// `scroll-padding-bottom` driven by a measured composer height).
    pub scroll_style: &'static str,
}

#[cfg(test)]
thread_local! {
    static TRANSCRIPT_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Test-only render counter. Thread-local so parallel tests stay isolated.
#[cfg(test)]
pub(crate) fn transcript_renders() -> usize {
    TRANSCRIPT_RENDERS.with(std::cell::Cell::get)
}

#[cfg(test)]
thread_local! {
    static MESSAGE_PAGES_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn message_pages_renders() -> usize {
    MESSAGE_PAGES_RENDERS.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) fn message_pages_renders_add() {
    MESSAGE_PAGES_RENDERS.with(|count| count.set(count.get() + 1));
}

#[component]
pub(crate) fn TranscriptParityStyle() -> Element {
    #[cfg(all(target_os = "android", feature = "remote-client"))]
    {
        // Match the existing Android app stylesheet bridge. Application CSS is
        // static text; no runtime scripts or document evaluation are involved.
        return rsx! { style { dangerous_inner_html: include_str!("../../../assets/transcript-parity.css") } };
    }
    #[cfg(not(all(target_os = "android", feature = "remote-client")))]
    rsx! { document::Stylesheet { href: asset!("/assets/transcript-parity.css") } }
}

#[derive(Clone, Copy)]
struct ReasoningMemory(Signal<HashMap<(bool, usize), (ThinkingView, bool)>>);

fn reading_scope(state: &AppState) -> String {
    // Binding is a public scope expectation, not a bearer credential. Include
    // the actual principal/session/project so reused numeric chat IDs cannot
    // reuse another authority's reading/disclosure state.
    serde_json::to_string(&(
        &state.auth.binding,
        &state.projects.selected_id,
        state.chat.selected_chat,
    ))
    .expect("public scope serialization")
}

#[component]
pub(crate) fn ChatTranscript(
    app: Signal<AppState>,
    messages: Vec<ChatMessage>,
    style: TranscriptStyle,
    on_scroll_edge: Option<EventHandler<bool>>,
) -> Element {
    let scope = reading_scope(&app.read());
    rsx! { TranscriptBody { key: "{scope}", app, messages, style, on_scroll_edge, reading_scope: scope } }
}

#[component]
fn TranscriptBody(
    app: Signal<AppState>,
    messages: Vec<ChatMessage>,
    style: TranscriptStyle,
    on_scroll_edge: Option<EventHandler<bool>>,
    reading_scope: String,
) -> Element {
    // The phone keeps each thought's own open state across re-renders; wide reads the setting.
    use_context_provider(|| ReasoningMemory(Signal::new(HashMap::new())));
    tool::provide_workers(
        app,
        messages.iter().any(|message| {
            message
                .tool
                .as_ref()
                .is_some_and(|tool| tool.name == "subagent_start")
        }),
    );
    let mut activity_choices = use_signal(HashMap::<(bool, usize), (u64, bool)>::new);
    let wide = crate::routes::use_wide_layout();
    let mut scroll = crate::features::conversations::transcript::use_transcript_scroll(
        reading_scope,
        app.read().chat.selected_chat,
        on_scroll_edge,
    );
    #[cfg(all(
        any(
            feature = "webview",
            all(target_os = "android", feature = "remote-client")
        ),
        not(feature = "server")
    ))]
    let port = use_context::<crate::platform::scroll::webview::Port>();
    #[cfg(all(
        any(
            feature = "webview",
            all(target_os = "android", feature = "remote-client")
        ),
        not(feature = "server")
    ))]
    let (mount_port, scroll_port, resize_port, content_port, gesture_port) =
        (port.clone(), port.clone(), port.clone(), port.clone(), port);
    // The browser owns its DOM observers; both native WebViews use typed events.
    #[cfg(all(
        any(
            feature = "webview",
            all(target_os = "android", feature = "remote-client")
        ),
        not(feature = "server")
    ))]
    let (resize_handler, content_handler) = (
        Some(EventHandler::new(move |_: ResizeEvent| {
            resize_port.request(false)
        })),
        Some(EventHandler::new(move |_: ResizeEvent| {
            content_port.request(false)
        })),
    );
    #[cfg(not(all(
        any(
            feature = "webview",
            all(target_os = "android", feature = "remote-client")
        ),
        not(feature = "server")
    )))]
    let (resize_handler, content_handler) = (
        None::<EventHandler<ResizeEvent>>,
        None::<EventHandler<ResizeEvent>>,
    );
    let scroll_id = scroll.id.clone();
    let revision = scroll.revision;
    let show_latest = scroll.show_latest;
    let scroll_class = style.scroll_class;
    let column_class = style.column_class;
    #[cfg(test)]
    TRANSCRIPT_RENDERS.with(|count| count.set(count.get() + 1));
    let snapshot = app.read();
    // The live tail is rendered by its own subscriber (`LiveTail`) so token
    // deltas never rebuild the durable transcript. The placeholder row pushed
    // for the in-flight message is empty and filtered out below.
    let has_live_tail =
        try_consume_context::<Signal<crate::features::live_run::LiveRun>>().is_some();
    // Empty assistant turns carry provider tool calls, not visible chat messages.
    let mut messages = visible_messages(messages);
    #[cfg(target_arch = "wasm32")]
    let mut new_at = unread::use_opening(app, &messages);
    #[cfg(not(target_arch = "wasm32"))]
    let mut new_at = None::<usize>;
    if let Some(pending) = crate::features::chat_sessions::pending_send::pending_message(&snapshot)
    {
        messages.push(pending);
    }

    let run_active = snapshot.chat.pending_run_chat_id == Some(snapshot.chat.selected_chat as i64);
    let live_thinking = snapshot.chat.run_activity.as_deref() == Some("Thinking")
        && messages
            .last()
            .is_none_or(|message| message.role != MessageRole::Assistant);
    let (plan_documents, actionable_plan) = classify_plan_documents(&messages);
    let action_visibility = messages
        .iter()
        .enumerate()
        .map(|(index, message)| {
            (
                message.id,
                show_assistant_actions(&messages, index, run_active),
            )
        })
        .collect::<HashMap<_, _>>();
    let page_state = messages
        .iter()
        .map(|message| {
            (
                message.id,
                crate::features::conversations::history::page_metadata(&snapshot, message.id),
            )
        })
        .collect::<HashMap<usize, (Option<(u64, bool)>, u32)>>();
    let rendered_messages = messages
        .into_iter()
        .map(|message| {
            let show_actions = action_visibility.get(&message.id).copied().unwrap_or(false);
            (message, show_actions)
        })
        .collect::<Vec<_>>();
    let tool_view = snapshot.chat.tool_calls;
    let (rendered_messages, scripts) =
        codemode::arrange(rendered_messages, snapshot.chat.codemode_calls);
    let rows: Vec<_> =
        rendered_messages
            .iter()
            .map(|(message, _)| match message.role {
                MessageRole::User => activity::Row::User,
                MessageRole::Error => activity::Row::Notice,
                _ if stopped_note(message) => activity::Row::Notice,
                MessageRole::Thinking => activity::Row::Thinking { has_text: true },
                MessageRole::Tool if question_row(message) => activity::Row::Answer,
                MessageRole::Tool => message.tool.as_ref().map_or(activity::Row::Answer, |call| {
                    activity::Row::Tool {
                        call,
                        children: scripts.get(&message.id).map_or(&[], Vec::as_slice),
                    }
                }),
                _ => activity::Row::Answer,
            })
            .collect();
    let pinned: std::collections::HashSet<_> = rendered_messages
        .iter()
        .zip(&rows)
        .filter(|((message, _), row)| message.role == MessageRole::Tool && row.pinned())
        .map(|((message, _), _)| message.id)
        .collect();
    let mut tool_runs = HashMap::new();
    // A pinned card must not be swallowed by an inner Compressed group.
    if tool_view == ToolCallView::Compressed || (!wide && tool_view != ToolCallView::Full) {
        for rows in rendered_messages.split(|(message, _)| pinned.contains(&message.id)) {
            tool_runs.extend(if wide {
                compressed_runs(rows, &snapshot.chat.opened_tool_runs, &scripts, run_active)
            } else {
                self::tool_runs(rows, true, &snapshot.chat.opened_tool_runs)
            });
        }
    }
    let tool_epoch = snapshot.chat.tool_toggle_epoch;
    let mut activity_heads = HashMap::new();
    let mut activity_members = HashMap::new();
    let mut trailing_activity = None;
    let waiting_for_answer = rendered_messages
        .iter()
        .rev()
        .take_while(|(message, _)| message.role != MessageRole::User)
        .any(|(message, _)| waiting_for_answer(message));
    let mut question_stopped = false;
    let stop_notes_with_question: std::collections::HashSet<_> = rendered_messages
        .iter()
        .filter_map(|(message, _)| {
            if message.role == MessageRole::User {
                question_stopped = false;
            } else if question_row(message) {
                question_stopped |= question_status(message)
                    == Some(kanto_contracts::runs::questions::QuestionStatus::Cancelled);
            }
            (question_stopped && stopped_note(message)).then_some(message.id)
        })
        .collect();
    let mut show_thought =
        snapshot.chat.thinking != ThinkingView::Compressed || tool_view == ToolCallView::Full;
    let choices = activity_choices.read();
    let retry = snapshot
        .chat
        .activity_retry
        .filter(|(chat, _)| *chat == snapshot.chat.selected_chat as i64)
        .map(|(_, retry)| retry);
    let latest_limit = rendered_messages
        .iter()
        .rev()
        .find(|(message, _)| run_notice::is_limit(message))
        .map(|(message, _)| message.id);
    let activity_start = snapshot
        .chat
        .activity_run
        .as_ref()
        .and_then(|(chat, _, start)| {
            (*chat == snapshot.chat.selected_chat as i64)
                .then_some(*start)
                .flatten()
        });
    for fold in activity::activity_folds(&rows, run_active) {
        let label = if fold.live {
            activity::current_step(&rows[fold.members.clone()], live_thinking)
        } else {
            activity::fold_summary(&fold)
        };
        if fold.members.is_empty() {
            if !waiting_for_answer {
                trailing_activity = Some(label);
            }
            continue;
        }
        let anchor = rendered_messages[fold.members.start].0.id;
        if rendered_messages[fold.members.clone()]
            .iter()
            .any(|(message, _)| Some(message.id) == new_at)
        {
            new_at = Some(anchor);
        }
        let key = (page_state[&anchor].0.is_some(), anchor);
        let open = choices
            .get(&key)
            .filter(|(epoch, _)| *epoch == tool_epoch)
            .map_or(tool_view == ToolCallView::Full, |(_, open)| *open);
        // Keep a single otherwise-hidden tool visible beside pinned cards,
        // just as an isolated tool is kept in the ordinary tool fold.
        let members = &rendered_messages[fold.members.clone()];
        let lone_tool = !fold.live
            && choices
                .get(&key)
                .is_none_or(|(epoch, _)| *epoch != tool_epoch)
            && members
                .iter()
                .any(|(message, _)| pinned.contains(&message.id))
            && members
                .iter()
                .filter(|(message, _)| {
                    message.role == MessageRole::Tool
                        && !question_row(message)
                        && !pinned.contains(&message.id)
                })
                .count()
                == 1;
        show_thought |= fold.live && open;
        activity_heads.insert(anchor, (key, open, fold.live, label));
        for (message, _) in &rendered_messages[fold.members] {
            if matches!(message.role, MessageRole::Tool | MessageRole::Thinking)
                && !question_row(message)
            {
                activity_members.insert(
                    message.id,
                    (
                        open,
                        open || pinned.contains(&message.id)
                            || (lone_tool && message.role == MessageRole::Tool),
                    ),
                );
            }
        }
    }
    drop(choices);

    let retry_run = retry::failed_run_id(&snapshot).map(str::to_owned);
    let retry_row = retry_run.as_ref().and_then(|_| {
        retry::saved_failure(&snapshot)
            .map(|(id, _)| id)
            .or_else(|| {
                rendered_messages
                    .iter()
                    .rev()
                    .take_while(|(message, _)| message.role != MessageRole::User)
                    .find(|(message, _)| assistant_message_is_error(message))
                    .map(|(message, _)| message.id)
            })
    });
    let timeline = crate::features::developer::timeline(app, rendered_messages);
    // Row state is passed as plain props so settled `Message` rows memoize and
    // do not re-render when unrelated AppState fields (e.g. the draft) change.
    let history_epoch = snapshot.chat.history.epoch;
    let selected_chat = snapshot.chat.selected_chat as i64;
    let fork_pending = snapshot.chat.conversation_pending;
    let thinking = snapshot.chat.thinking;
    rsx! {
        TranscriptParityStyle {}
        Div { class: "chat-transcript relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden",
            crate::features::appearance::background::ChatBackdrop {}
            {
                #[cfg(target_arch = "wasm32")]
                let quote = rsx! { crate::features::shortcuts::selection::DomSelection { app, source: crate::features::shortcuts::selection::Source::Answer, phone: !wide } };
                #[cfg(not(target_arch = "wasm32"))]
                let quote = VNode::empty();
                quote
            }
            Div {
                id: scroll_id,
                class: "chat-scroll-area {scroll_class}",
                role: "region",
                aria_label: "Conversation",
                tabindex: "0",
                style: "overflow-anchor:none;{style.scroll_style}",
                "data-scroll-revision": "{revision}",
                onmounted: move |event: MountedEvent| {
                    #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] mount_port.mount(event);
                    #[cfg(not(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server"))))] let _ = event;
                },
                onwheel: {
                    #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] let port = gesture_port.clone();
                    move |_| { #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] port.interrupt(); }
                },
                onpointerdown: {
                    #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] let port = gesture_port.clone();
                    move |_| { #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] port.interrupt(); }
                },
                ontouchstart: {
                    #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] let port = gesture_port.clone();
                    move |_| { #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] port.touch(true); }
                },
                ontouchend: {
                    #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] let port = gesture_port.clone();
                    move |_| { #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] port.touch(false); }
                },
                ontouchcancel: {
                    #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] let port = gesture_port.clone();
                    move |_| { #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] port.touch(false); }
                },
                onkeydown: move |event: KeyboardEvent| {
                    if !event.modifiers().intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META)
                        && (matches!(event.key(), Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown | Key::Home | Key::End)
                            || event.key() == Key::Character(" ".into()))
                    {
                        #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] gesture_port.interrupt();
                    }
                },
                onscroll: move |event: ScrollEvent| {
                    #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] scroll_port.scrolled(event.scroll_top());
                    if let Some(on_edge) = on_scroll_edge {
                        let remaining = f64::from(event.scroll_height() - event.client_height()) - event.scroll_top();
                        on_edge.call(remaining <= 2.0);
                    }
                },
                onresize: resize_handler,
                // A static clip keeps compositor translation out of scrollHeight.
                Div { style: "overflow:clip;",
                Div { class: "chat-message-column {column_class}",
                    onresize: content_handler,
                    crate::features::conversations::history::OlderMessages { app }
                    crate::features::developer::ContextControls { app }
                    for item in timeline {
                        {
                            let (tool_run, script_calls) = match &item {
                                crate::features::developer::Item::Message(message, _) => (tool_runs.get(&message.id).cloned(), scripts.get(&message.id).cloned()),
                                crate::features::developer::Item::Context(_, _) => (None, None),
                            };
                            let (page, page_offset) = match &item {
                                crate::features::developer::Item::Message(message, _) => {
                                    page_state.get(&message.id).copied().unwrap_or((None, 0))
                                }
                                crate::features::developer::Item::Context(_, _) => (None, 0),
                            };
                            let row_key = match &item {
                                crate::features::developer::Item::Message(_, _) => format!("{}-{}", if page.is_some() { "canonical" } else { "received" }, item.key()),
                                _ => item.key(),
                            };
                            let (activity_head, activity_member) = match &item {
                                crate::features::developer::Item::Message(message, _) =>
                                    (activity_heads.remove(&message.id), activity_members.get(&message.id).copied()),
                                _ => (None, None),
                            };
                            let new_here = match &item {
                                crate::features::developer::Item::Message(message, _) => Some(message.id) == new_at,
                                crate::features::developer::Item::Context(event, false) => Some(event.id as usize) == new_at,
                                _ => false,
                            };
                            let hide_stop_note = matches!(&item, crate::features::developer::Item::Message(message, _) if stop_notes_with_question.contains(&message.id));
                            let replaced_by_retry = match &item {
                                crate::features::developer::Item::Message(message, _) =>
                                    Some(message.id) == retry_row,
                                _ => false,
                            };
                            rsx! {
                                if new_here {
                                    div { class: "new-divider", role: "separator", aria_label: "New messages",
                                        "data-scroll-anchor": unread::ANCHOR,
                                        span { "New" }
                                    }
                                }
                                if let Some((choice, open, live, label)) = activity_head {
                                    ActivityLine { key: "activity-{row_key}", label, live, open,
                                        started_at: if live { activity_start } else { None },
                                        retry: if live { retry } else { None },
                                        toggle: Some(EventHandler::new(move |_| { activity_choices.write().insert(choice, (tool_epoch, !open)); }))
                                    }
                                }
                                if !replaced_by_retry {
                                TimelineRow {
                                    key: "{row_key}",
                                    app,
                                    item,
                                    tool_run,
                                    script_calls,
                                    activity_member,
                                    latest_limit,
                                    hide_stop_note,
                                    plan_documents: plan_documents.iter().copied().collect::<Vec<_>>(),
                                    actionable_plan,
                                    history_epoch,
                                    selected_chat,
                                    fork_pending,
                                    thinking,
                                    run_active,
                                    page,
                                    page_offset,
                                }
                                }
                            }
                        }
                    }
                    if let Some(label) = trailing_activity {
                        ActivityLine { label, live: true, started_at: activity_start, retry }
                    }
                    if has_live_tail {
                        LiveTail { app, show_thought }
                    }
                    // The card owns its retry attempt. Do not remount it when the
                    // same failure transitions from a live row to saved history.
                    if let Some(run_id) = retry_run.as_ref() {
                        retry::RetryTurn { key: "{run_id}", app, id: run_id.clone() }
                    }
                }
                }
            }
            // Stays mounted so it can fade and rise in or out; inert while hidden.
            Button {
                class: "chat-jump-latest absolute self-center z-10 inline-flex h-11 items-center gap-1.5 rounded-full border border-kanto-border bg-kanto-content px-3 text-xs font-medium text-kanto-secondary shadow-sm hover:bg-kanto-hover hover:text-kanto-primary focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-kanto-accent",
                style: "bottom: 14px;",
                "data-visible": show_latest().to_string(),
                inert: (!show_latest()).then_some("true"),
                aria_hidden: (!show_latest()).then_some("true"),
                aria_label: "Jump to latest message",
                onclick: move |_| scroll.jump(),
                span { aria_hidden: "true", "↓" }
                span { "Latest" }
            }
        }
    }
}

#[component]
fn TimelineRow(
    app: Signal<AppState>,
    item: crate::features::developer::Item,
    tool_run: Option<ToolRun>,
    /// For an exec row in Script view: the calls its script made.
    #[props(default)]
    script_calls: Option<Vec<ToolCallDisplay>>,
    #[props(default)] activity_member: Option<(bool, bool)>,
    #[props(default)] latest_limit: Option<usize>,
    #[props(default)] hide_stop_note: bool,
    plan_documents: Vec<usize>,
    actionable_plan: Option<usize>,
    history_epoch: u64,
    selected_chat: i64,
    fork_pending: bool,
    thinking: ThinkingView,
    run_active: bool,
    page: Option<(u64, bool)>,
    page_offset: u32,
) -> Element {
    // A folding run header keeps its last summary while it collapses away.
    let header_memory = use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(None)));
    let wide = crate::routes::use_wide_layout();
    match item {
        crate::features::developer::Item::Message(message, show_actions) => {
            if (stopped_note(&message) && hide_stop_note) || waiting_for_answer(&message) {
                return VNode::empty();
            }
            if run_notice::is_limit(&message) {
                return rsx! { LimitNotice { app, chat_id: selected_chat, latest: latest_limit == Some(message.id) } };
            }
            let plan_document = plan_documents.contains(&message.id);
            let plan_actionable = actionable_plan == Some(message.id);
            let (header, hidden) = match &tool_run {
                Some(ToolRun::Head {
                    summary,
                    failed,
                    open,
                    running,
                }) => (Some((summary.clone(), *failed, *open, *running)), !*open),
                Some(ToolRun::Member { open }) => (None, !*open),
                None => (None, false),
            };
            let (in_fold, shown) = activity_member.unwrap_or((false, true));
            // An opened compressed run lists its calls indented under its line.
            let tool_class = if in_fold {
                "-my-2 tool-row activity-step"
            } else {
                "-my-2 tool-row"
            };
            let member = match (wide && tool_run.is_some(), in_fold) {
                (true, true) => "-my-2 tool-row tool-run-member activity-step",
                (true, false) => "-my-2 tool-row tool-run-member",
                _ => tool_class,
            };
            // New rows of this session rise in once; settled and history rows never do.
            let arriving = !message.persisted
                && (message.id == usize::MAX || message.role == MessageRole::Tool);
            if message.role != MessageRole::Tool {
                let row = rsx! {
                    Message { app, message, show_actions, plan_document, plan_actionable, history_epoch, selected_chat, fork_pending, thinking, run_active, page, page_offset, arriving }
                };
                return if activity_member.is_some() {
                    let class = if in_fold {
                        "activity-thought activity-step"
                    } else {
                        "activity-thought"
                    };
                    rsx! { crate::primitives::motion::Collapse { open: shown, class, {row} } }
                } else {
                    row
                };
            }
            // Tool rows fold into runs (click or Ctrl+O): they grow and shrink in place.
            if header.is_some() {
                *header_memory.borrow_mut() = header.clone();
            }
            let shown_header = header.clone().or_else(|| header_memory.borrow().clone());
            rsx! {
                crate::primitives::motion::Collapse { open: shown && header.is_some(), class: tool_class,
                    if let Some((summary, failed, open, running)) = shown_header {
                        ToolRunHeader { app, first_message: message.id, summary, failed, open, running }
                    }
                }
                crate::primitives::motion::Collapse { open: shown && !hidden, class: member,
                    Message { app, message, show_actions, plan_document, plan_actionable, history_epoch, selected_chat, fork_pending, thinking, run_active, page, page_offset, arriving, script_calls }
                }
            }
        }
        crate::features::developer::Item::Context(entry, position_pending) => {
            rsx! { crate::features::developer::InjectionRow { app, entry, position_pending } }
        }
    }
}

/// A folded run of tool calls: the first call carries the summary line and the rest follow it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ToolRun {
    Head {
        summary: String,
        failed: usize,
        open: bool,
        /// A call of the run is still working (wide layout only).
        running: bool,
    },
    Member {
        open: bool,
    },
}

/// Which messages belong to a folded run. Empty when the chat shows every call in full.
fn tool_runs(
    rows: &[(ChatMessage, bool)],
    folded: bool,
    opened: &std::collections::BTreeSet<usize>,
) -> HashMap<usize, ToolRun> {
    let mut found = HashMap::new();
    if !folded {
        return found;
    }
    let runs = kanto_frontend_shared::tool_fold::runs(rows.iter().map(|(message, _)| {
        message
            .tool
            .as_ref()
            .filter(|_| message.role == MessageRole::Tool)
            .and_then(kanto_frontend_shared::tool_fold::call)
    }));
    for run in runs {
        let open = opened.contains(&rows[run.start].0.id);
        for (index, (message, _)) in rows.iter().enumerate().take(run.end).skip(run.start) {
            let id = message.id;
            let row = if index == run.start {
                ToolRun::Head {
                    summary: run.summary.clone(),
                    failed: run.failed,
                    open,
                    running: false,
                }
            } else {
                ToolRun::Member { open }
            };
            found.insert(id, row);
        }
    }
    found
}

/// The wide layout's Compressed view: every stretch of tool calls up to the next text
/// is one line, even a single call. Thinking does not end a stretch; a call that must
/// stay on screen does. An exec counts as the calls its script made.
fn compressed_runs(
    rows: &[(ChatMessage, bool)],
    opened: &std::collections::BTreeSet<usize>,
    scripts: &HashMap<usize, Vec<ToolCallDisplay>>,
    run_active: bool,
) -> HashMap<usize, ToolRun> {
    use kanto_frontend_shared::tool_fold;
    let mut found = HashMap::new();
    let mut close = |run: &mut Vec<&ChatMessage>| {
        let Some(first) = run.first() else { return };
        let open = opened.contains(&first.id);
        let tools: Vec<&ToolCallDisplay> = run
            .iter()
            .filter_map(|message| message.tool.as_ref().map(|tool| (message.id, tool)))
            .flat_map(
                |(id, tool)| match scripts.get(&id).filter(|calls| !calls.is_empty()) {
                    Some(calls) => calls.iter().collect::<Vec<_>>(),
                    None => vec![tool],
                },
            )
            .collect();
        let calls: Vec<_> = tools
            .iter()
            .filter_map(|tool| tool_fold::call(tool))
            .collect();
        found.insert(
            first.id,
            ToolRun::Head {
                summary: tool_fold::listing(&calls),
                failed: tools
                    .iter()
                    .filter(|tool| {
                        matches!(
                            tool.status,
                            ToolStatus::Failed | ToolStatus::Interrupted | ToolStatus::Unknown
                        )
                    })
                    .count(),
                open,
                running: run_active
                    && run.iter().any(|message| {
                        message
                            .tool
                            .as_ref()
                            .is_some_and(|tool| tool.status.is_running())
                    }),
            },
        );
        for message in &run[1..] {
            found.insert(message.id, ToolRun::Member { open });
        }
        run.clear();
    };
    let mut run = Vec::new();
    for (message, _) in rows {
        match message.role {
            MessageRole::Thinking => {}
            MessageRole::Tool
                if message.tool.as_ref().is_some_and(|tool| {
                    tool_fold::call(tool).is_some_and(|call| !call.visible)
                        || scripts.contains_key(&message.id)
                }) =>
            {
                run.push(message)
            }
            _ => close(&mut run),
        }
    }
    close(&mut run);
    found
}

#[component]
fn ToolRunHeader(
    app: Signal<AppState>,
    first_message: usize,
    summary: String,
    failed: usize,
    open: bool,
    #[props(default)] running: bool,
) -> Element {
    if crate::routes::use_wide_layout() {
        let toggle = move |_| {
            app.with_mut(|state| {
                if !state.chat.opened_tool_runs.remove(&first_message) {
                    state.chat.opened_tool_runs.insert(first_message);
                }
            });
        };
        return rsx! {
            article { class: "tool transcript-tool tool-run", "data-tool-run": "true", aria_label: "{summary}",
                Button { class: "tool-head", aria_expanded: open, onclick: toggle,
                    aria_label: format!("{summary}. {}", if open { "Hide tool calls" } else { "Show tool calls" }),
                    span { class: if running { "tool-icon tool-spinner" } else { "tool-icon" },
                        if running { codemode::LoaderIcon {} } else { codemode::ChecksIcon {} }
                    }
                    span { class: "tool-summary", "{summary}" }
                    if failed > 0 { span { class: "tool-status tool-failed", "{failed} failed" } }
                    codemode::ChevronIcon { open }
                }
            }
        };
    }
    let failures = format!(" · {failed} failed");
    let text = summary
        .strip_suffix(&failures)
        .unwrap_or(&summary)
        .to_owned();
    rsx! {
        Div { class: "flex w-full justify-start", "data-tool-run": "true",
            article { class: "tool-message min-w-0 flex-1 py-1", aria_label: "{summary}",
                Button {
                    class: "tool-disclosure flex min-h-8 w-full cursor-pointer items-start gap-2 rounded-md border-0 bg-transparent px-1 py-1 text-left text-[13px] text-kanto-secondary hover:bg-kanto-hover focus-visible:outline-2 focus-visible:outline-kanto-accent max-[768px]:min-h-11",
                    title: "{summary}",
                    aria_label: format!("{summary}. {}", if open { "Hide tool calls" } else { "Show tool calls" }),
                    aria_expanded: open,
                    onclick: move |_| {
                        app.with_mut(|state| {
                            if !state.chat.opened_tool_runs.remove(&first_message) {
                                state.chat.opened_tool_runs.insert(first_message);
                            }
                        });
                    },
                    span { class: "min-w-0 flex-1 whitespace-pre-wrap [overflow-wrap:anywhere]", "{text}" }
                    if failed > 0 {
                        span { class: "shrink-0 text-xs text-kanto-danger", "{failed} failed" }
                    }
                    svg { width: "14", height: "18", view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
                        path { d: if open { "m6 15 6-6 6 6" } else { "m9 6 6 6-6 6" } }
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn ChatLoadingState(class: &'static str) -> Element {
    rsx! {
        crate::primitives::controls::Section {
            class,
            role: "status",
            aria_live: "polite",
            Div { class: "w-[min(840px,100%)] animate-pulse space-y-3",
                Div { class: "h-3 w-28 rounded-full bg-kanto-raised" }
                Div { class: "h-3 w-[min(520px,72%)] rounded-full bg-kanto-raised" }
                Div { class: "h-3 w-[min(420px,58%)] rounded-full bg-kanto-raised" }
                span { class: "sr-only", "Loading conversation" }
            }
        }
    }
}

fn visible_messages(messages: Vec<ChatMessage>) -> Vec<ChatMessage> {
    messages
        .into_iter()
        .filter(|message| {
            !(matches!(message.role, MessageRole::Assistant | MessageRole::Error)
                && !message.persisted
                && message.content.starts_with("Could not load chat:"))
                && (!matches!(message.role, MessageRole::Assistant | MessageRole::Thinking)
                    || !message.content.trim().is_empty())
        })
        .collect()
}

/// A plan is a tool call, not assistant prose: `propose_plan` carries the body.

/// The note a run leaves when the user stops it. A stop is not a failure.
fn stopped_note(message: &ChatMessage) -> bool {
    matches!(message.role, MessageRole::Error | MessageRole::Assistant)
        && message.content.trim() == "Run cancelled."
}

fn assistant_message_is_error(message: &ChatMessage) -> bool {
    (message.role == MessageRole::Error && !stopped_note(message))
        || (message.role == MessageRole::Assistant
            && !message.persisted
            && (message.content
                == kanto_frontend_shared::conversations::run_projection::RUN_FAILED_TEXT
                || message.content.starts_with("Agent request failed:")
                || message.content.starts_with("Could not load chat:")))
}

#[cfg(test)]
thread_local! {
    static MESSAGE_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Test-only render counters. Thread-local so parallel tests stay isolated.
#[cfg(test)]
pub(crate) fn message_renders() -> usize {
    MESSAGE_RENDERS.with(std::cell::Cell::get)
}

#[component]
fn Message(
    app: Signal<AppState>,
    message: ChatMessage,
    show_actions: bool,
    plan_document: bool,
    plan_actionable: bool,
    history_epoch: u64,
    selected_chat: i64,
    fork_pending: bool,
    thinking: ThinkingView,
    run_active: bool,
    page: Option<(u64, bool)>,
    page_offset: u32,
    /// Plays the one-time rise for a row that just arrived in this session.
    #[props(default)]
    arriving: bool,
    /// An exec row in Script view: drawn as its script with these calls listed.
    #[props(default)]
    script_calls: Option<Vec<ToolCallDisplay>>,
) -> Element {
    // Only a thought draws differently by width. Every other row keeps its
    // render across a resize; its tool card follows the width on its own.
    let wide = crate::routes::use_wide_layout_when(message.role == MessageRole::Thinking);
    #[cfg(all(
        any(
            feature = "webview",
            all(target_os = "android", feature = "remote-client")
        ),
        not(feature = "server")
    ))]
    let anchor_port = {
        let port = use_context::<crate::platform::scroll::webview::Port>();
        let cleanup = port.clone();
        let key = format!(
            "{}-{}",
            if page.is_some() {
                "canonical"
            } else {
                "received"
            },
            message.id
        );
        use_drop(move || cleanup.remove(&key));
        port
    };
    #[cfg(test)]
    MESSAGE_RENDERS.with(|count| count.set(count.get() + 1));
    let class = match message.role {
        MessageRole::Assistant | MessageRole::Compaction | MessageRole::Error => "flex w-full",
        MessageRole::Thinking if wide => "thought-row flex w-full",
        MessageRole::Thinking => "-my-1.5 flex w-full text-kanto-secondary",
        // Its run's collapse wrapper owns the tight tool-row margins.
        MessageRole::Tool => "flex w-full justify-start",
        MessageRole::User => "flex w-full items-end",
    };
    let anchor_key = format!(
        "{}-{}",
        if page.is_some() {
            "canonical"
        } else {
            "received"
        },
        message.id
    );
    // Stable role hook for renderer acceptance; canonical and received anchors
    // cannot alias merely because their numeric IDs happen to match.
    let role_attr = match message.role {
        MessageRole::Compaction => "compaction",
        MessageRole::Assistant => "assistant",
        MessageRole::Error => "error",
        MessageRole::Thinking => "thinking",
        MessageRole::Tool => "tool",
        MessageRole::User => "user",
    };
    // The pager's shown range must match the body actually in the DOM.
    let body_chars = message.content.chars().count() as u64;
    let actions_visible = show_actions
        && message.role == MessageRole::Assistant
        && message.persisted
        && !message.content.trim().is_empty();
    let assistant_error = assistant_message_is_error(&message);
    let stopped = stopped_note(&message);
    let assistant_class = "w-full py-0.5 text-sm leading-[1.62] text-kanto-primary max-[768px]:text-base max-[768px]:leading-[1.6]";
    let copy_content = message.content.clone();
    let fork_message_id = message.id;
    let streaming = !message.persisted && run_active;
    let mut disclosure = use_signal(|| (thinking, None::<bool>));
    let memory = try_consume_context::<ReasoningMemory>();
    // Canonical and received IDs are separate namespaces. A live block can keep
    // its override when it settles into the received transcript, but a backend
    // row never adopts state by matching a guessed stream ID.
    let disclosure_key = (page.is_some(), message.id);
    let local = memory
        .filter(|_| !wide)
        .and_then(|m| m.0.read().get(&disclosure_key).copied())
        .map(|(global, open)| (global, Some(open)))
        .unwrap_or(disclosure());
    let thinking_open = reasoning_open(local, thinking, streaming);
    // The details element stays open until the body has finished folding away.
    let thinking_shown = crate::primitives::motion::use_presence(thinking_open).mounted();
    let display = crate::features::stream::use_reveal(
        if assistant_error {
            "Couldn't finish.".into()
        } else {
            message.content.clone()
        },
        streaming,
        !assistant_error
            && (message.role == MessageRole::Assistant
                || (message.role == MessageRole::Thinking && thinking_open)),
    );
    let thinking_summary_class = "transcript-thinking-toggle inline-flex min-h-8 w-fit cursor-pointer list-none items-center gap-[7px] rounded font-medium text-kanto-secondary focus-visible:outline-2 focus-visible:outline-offset-3 focus-visible:outline-kanto-accent [@media(max-width:768px)]:min-h-11";

    rsx! {
        Div { class: "{class} flex-col", "data-scroll-anchor": anchor_key.clone(), "data-message-role": role_attr,
            "data-arriving": arriving.then_some("true"),
            onmounted: move |event: MountedEvent| {
                #[cfg(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server")))] anchor_port.anchor(anchor_key.clone(), event);
                #[cfg(not(all(any(feature = "webview", all(target_os = "android", feature = "remote-client")), not(feature = "server"))))] let _ = event;
            },
            match message.role {
                MessageRole::Compaction => rsx! {
                    crate::features::developer::CompactionMarker {app, id:message.id as i64, label:message.content.clone()}
                },
                MessageRole::Tool => rsx! {
                    if let (Some(calls), Some(tool)) = (script_calls.clone(), message.tool.clone()) {
                        codemode::CodemodeCall { tool, calls, row_id: Some(message.id) }
                    } else if plan_document {
                        if let Some(plan) = plan_tool_content(&message) {
                            PlanDocument {
                                app,
                                content: plan.clone(),
                                copy_content: plan,
                                drafting: streaming,
                                actionable: plan_actionable && message.persisted && !run_active,
                            }
                        } else if let Some(tool) = message.tool.clone() {
                            ToolMessage { tool, message_id: message.persisted.then_some(message.id), row_id: Some(message.id), history_epoch, page, page_offset }
                        }
                    } else if let Some(tool) = message.tool.clone() {
                        ToolMessage { tool, message_id: message.persisted.then_some(message.id), row_id: Some(message.id), history_epoch, page, page_offset }
                    }
                },
                MessageRole::Thinking if wide => rsx! {
                    // A marker, and when shown the text, quieter than the answer. No box, rule or actions.
                    div { class: if thinking_open && !copy_content.trim().is_empty() { "thought shown" } else { "thought" },
                        Button { class: "thought-marker", aria_expanded: thinking_open, disabled: copy_content.trim().is_empty(),
                            onclick: move |_| disclosure.set((thinking, Some(!thinking_open))),
                            span { class: if streaming { "transcript-thinking-label active" } else { "transcript-thinking-label" },
                                if streaming { "Thinking…" } else { "Thought" }
                            }
                        }
                        crate::primitives::motion::Collapse { open: thinking_open && !copy_content.trim().is_empty(),
                            div { class: "thought-text",
                                Markdown { content: reasoning_paragraphs(&display), class: "transcript-markdown select-text" }
                                if message.persisted {
                                    if let Some((total, _)) = page {
                                        crate::features::conversations::history::ContinueMessage { key: "{selected_chat}-{history_epoch}-reasoning", app, message_id: message.id, total, loaded: body_chars, epoch: history_epoch }
                                    }
                                }
                            }
                        }
                    }
                },
                MessageRole::Thinking => rsx! {
                    details { class: "transcript-thinking w-full text-[13px]", open: thinking_shown,
                        Summary {
                            class: thinking_summary_class,
                            aria_expanded: thinking_open,
                            onclick: move |event: MouseEvent| {
                                event.prevent_default();
                                if let Some(mut memory) = memory {
                                    memory.0.with_mut(|rows| { rows.insert(disclosure_key, (thinking, !thinking_open)); });
                                } else { disclosure.set((thinking, Some(!thinking_open))); }
                            },
                            if streaming { ThinkingGrid {} }
                            span { class: if streaming { "transcript-thinking-label active" } else { "transcript-thinking-label" },
                                if streaming { "Thinking" } else { "Thought" }
                            }
                        }
                        // Grows open and folds closed; the details element waits for it.
                        crate::primitives::motion::Collapse { open: thinking_open,
                        Markdown { content: reasoning_paragraphs(&display), class: "transcript-thinking-body ml-[15px] mt-2 max-h-none select-text overflow-visible border-l border-kanto-border pl-3 text-kanto-secondary [&_p]:text-[13px] [&_p]:leading-[1.55] [&_p]:text-inherit" }
                        if message.persisted {
                            if let Some((total, _)) = page {
                                crate::features::conversations::history::ContinueMessage { key: "{selected_chat}-{history_epoch}-reasoning", app, message_id: message.id, total, loaded: body_chars, epoch: history_epoch }
                            }
                        }
                        if !copy_content.trim().is_empty() {
                            Div { class: "ml-[15px] mt-1 flex items-center gap-0.5", aria_label: "Reasoning actions",
                                crate::features::conversations::history::MessageCopy {
                                    key: "{selected_chat}-{history_epoch}-copy-reasoning", app, message_id: message.id, content: copy_content.clone(), metadata: page,
                                    epoch: history_epoch, offset: page_offset, label: "Copy reasoning",
                                }
                            }
                        }
                        }
                    }
                },
                MessageRole::Assistant | MessageRole::Error => rsx! {
                    if stopped {
                        p { class: "m-0 text-[13px] text-kanto-muted", "Stopped." }
                    } else if assistant_error {
                        div { class: "activity-line text-kanto-primary", role: "alert",
                            span { class: "text-kanto-danger", aria_hidden: "true",
                                svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, view_box: "0 0 24 24", class: "size-3",
                                    circle { cx: "12", cy: "12", r: "9" }
                                    path { d: "M12 8v4m0 4h.01" }
                                }
                            }
                            "{display}"
                        }
                    } else if plan_document {
                        PlanDocument {
                            app,
                            content: display.clone(),
                            copy_content: copy_content.clone(),
                            drafting: streaming,
                            actionable: plan_actionable && message.persisted && !run_active,
                        }
                    } else {
                    Div { class: "min-h-8 {assistant_class}", "data-answer-text": (!assistant_error).then_some("true"), role: if assistant_error { "alert" } else { "article" },
                        Markdown { content: display, class: if assistant_error { "transcript-markdown text-kanto-danger" } else { "transcript-markdown text-kanto-primary" } }
                        if actions_visible {
                            Div { class: "answer-actions mt-2 flex items-center gap-0.5", aria_label: "Message actions",
                                crate::features::conversations::history::MessageCopy {
                                    key: "{selected_chat}-{history_epoch}-copy-response", app, message_id: message.id, content: copy_content, metadata: page,
                                    epoch: history_epoch, offset: page_offset, label: "Copy response",
                                }
                                Button {
                                    class: "grid size-[30px] cursor-pointer place-items-center rounded-lg border-0 bg-transparent text-kanto-secondary transition-colors duration-150 hover:bg-kanto-hover hover:text-kanto-primary focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-kanto-accent disabled:cursor-wait disabled:opacity-50 max-[768px]:size-11 [&_svg]:size-[17px] [&_svg]:fill-none [&_svg]:stroke-[1.6]",
                                    aria_label: if fork_pending { "Conversation change pending" } else { "Fork conversation from this response" },
                                    title: "Fork",
                                    disabled: fork_pending || selected_chat == 0 || page.is_none(),
                                    onclick: move |_| crate::features::conversations::fork(app, fork_message_id as i64),
                                    IconFork {}
                                }
                            }
                        }
                    }
                    }
                },
                MessageRole::User => rsx! {
                    if !message.attachments.is_empty() {
                        crate::features::attachments::MessageAttachments { app, message_id: message.id, attachments: message.attachments.clone() }
                    }
                    if !message.content.is_empty() {
                        UserText { content: message.content, plan_request: message.plan_request }
                    }
                },
            }
            if message.persisted && matches!(message.role, MessageRole::Assistant | MessageRole::User) {
                if let Some((total, _)) = page {
                    crate::features::conversations::history::ContinueMessage { key: "{selected_chat}-{history_epoch}-continuation", app, message_id: message.id, total, loaded: body_chars, epoch: history_epoch }
                }
            }
        }
    }
}

const USER_BUBBLE: &str = "user-bubble max-w-[76%] whitespace-pre-wrap [overflow-wrap:anywhere] rounded-xl border border-kanto-border bg-kanto-raised px-3.5 py-2.5 text-sm leading-[1.6] text-kanto-primary max-[768px]:max-w-[86%] max-[768px]:text-base";

#[component]
fn UserText(content: String, plan_request: bool) -> Element {
    use crate::models::AppPlatform;

    let web = matches!(
        try_consume_context::<AppPlatform>(),
        None | Some(AppPlatform::Web)
    );
    let parsed = web.then(|| chips::parse(&content));
    let Some(draft) = parsed.filter(|draft| !draft.chips.is_empty()) else {
        return rsx! { Div { class: USER_BUBBLE, if plan_request { "/plan " } "{content}" } };
    };

    let mut context = Vec::new();
    let mut parts = Vec::new();
    let mut at = 0;
    for (range, chip) in chips::spans(&draft.text, &draft.chips) {
        let before = &draft.text[at..range.start];
        let before = if parts.is_empty() && !plan_request {
            before.trim_start()
        } else {
            before
        };
        if !before.is_empty() {
            parts.push(rsx! { "{before}" });
        }
        at = range.end;
        let label = chip.label();
        let face = sent_chip_face(&chip.kind);
        let (source, excerpt, note) = match &chip.kind {
            ChipKind::File { path, .. } | ChipKind::Agent { name: path } => {
                let rest = &draft.text[at..];
                let trimmed = rest.trim_start_matches(' ');
                let punctuation: String = trimmed
                    .chars()
                    .take_while(|c| matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']'))
                    .collect();
                if !punctuation.is_empty() {
                    at += rest.len() - trimmed.len() + punctuation.len();
                }
                parts.push(rsx! {
                    span { class: "sent-inline-token",
                        mark { class: "sent-mark", title: path.clone(),
                            {face}
                            span { "{label}" }
                        }
                        "{punctuation}"
                    }
                });
                continue;
            }
            ChipKind::Paste { text } => (label, text, ""),
            ChipKind::Editor { text, note, .. } => (label, text, note.as_str()),
            ChipKind::Terminal { source, text, note } => (
                source.as_deref().unwrap_or("Terminal").to_owned(),
                text,
                note.as_str(),
            ),
            ChipKind::Browser { source, text, note } => (
                source.as_deref().unwrap_or("Page").to_owned(),
                text,
                note.as_str(),
            ),
            ChipKind::Quote { text, note } => ("Quote".to_owned(), text, note.as_str()),
        };
        if draft.text[at..].starts_with(' ') {
            at += 1;
        }
        let title: String = excerpt.chars().take(600).collect();
        let excerpt = (!matches!(chip.kind, ChipKind::Paste { .. }))
            .then(|| excerpt.split_whitespace().collect::<Vec<_>>().join(" "));
        context.push(rsx! {
            div { class: "sent-context", title,
                {face}
                span { class: "sent-context-source", "{source}" }
                if let Some(excerpt) = excerpt {
                    span { class: "sent-context-quote", "“"
                        span { class: "sent-context-text", "{excerpt}" }
                        "”"
                    }
                }
                if !note.is_empty() {
                    span { class: "sent-context-note", "{note}" }
                }
            }
        });
    }
    let after = &draft.text[at..];
    let after = if parts.is_empty() && !plan_request {
        after.trim_start()
    } else {
        after
    };
    rsx! {
        Div { class: "{USER_BUBBLE} sent-bubble",
            {context.into_iter()}
            if plan_request || !parts.is_empty() || !after.is_empty() {
                p { class: "sent-text",
                    if plan_request { "/plan " }
                    {parts.into_iter()}
                    "{after}"
                }
            }
        }
    }
}

fn sent_chip_face(kind: &ChipKind) -> Element {
    let path = match kind {
        ChipKind::File { .. } | ChipKind::Editor { .. } => "M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8l6 6v12a2 2 0 0 1-2 2Z M14 2v6h6 M10 13l-2 2 2 2m4-4 2 2-2 2",
        ChipKind::Paste { .. } => "M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8l6 6v12a2 2 0 0 1-2 2Z M14 2v6h6 M8 13h8m-8 4h8",
        ChipKind::Terminal { .. } => "M4 3h16a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1Z M7 8l4 4-4 4m6 0h4",
        ChipKind::Browser { .. } => "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM2 12h20M12 2a15 15 0 0 1 0 20 15 15 0 0 1 0-20Z",
        ChipKind::Quote { .. } => "M3 21c3 0 7-2 7-9V5c0-1-.6-2-2-2H4C3 3 2 4 2 5v5c0 1 1 2 2 2h1c0 3-1 5-3 6v2c0 1 0 1 1 1Zm12 0c3 0 7-2 7-9V5c0-1-.6-2-2-2h-4c-1 0-2 1-2 2v5c0 1 1 2 2 2h1c0 3-1 5-3 6v2c0 1 0 1 1 1Z",
        ChipKind::Agent { name } => {
            let hues = ["#6aa5ff", "#5fd0a4", "#e0a458", "#b994f7", "#d98ad6", "#58c4dc", "#c7c76a"];
            let hash = name.chars().fold(7usize, |hash, ch| (hash * 31 + ch as usize) % hues.len());
            let hue = hues[hash];
            let initial = name.trim().chars().next().unwrap_or('?').to_uppercase().to_string();
            return rsx! { span { class: "sent-agent", style: "--hue:{hue}", aria_hidden: "true", "{initial}" } };
        }
    };
    rsx! {
        svg { width: "12", height: "12", view_box: "0 0 24 24", "aria-hidden": "true",
            fill: "none", stroke: "currentColor", stroke_width: "1.9", stroke_linecap: "round", stroke_linejoin: "round",
            path { d: path }
        }
    }
}

// Manual disclosure belongs to this keyed block, not every reasoning row.
/// Full is open, Compact is open while it streams, Compressed stays a marker.
fn reasoning_open(local: (ThinkingView, Option<bool>), global: ThinkingView, active: bool) -> bool {
    let by_view = match global {
        ThinkingView::Full => true,
        ThinkingView::Compact => active,
        ThinkingView::Compressed => false,
    };
    if local.0 != global {
        by_view
    } else {
        local.1.unwrap_or(by_view)
    }
}

/// Reasoning saved before summary parts were split on arrival reads as
/// `**One****Two**`; show each part as its own paragraph.
fn reasoning_paragraphs(text: &str) -> String {
    text.replace("****", "**\n\n**")
}

#[component]
fn ThinkingGrid() -> Element {
    rsx! { span { class: "transcript-thinking-grid me-[7px] inline-grid shrink-0 grid-cols-[repeat(3,3px)] grid-rows-[repeat(3,3px)] gap-0.5", aria_hidden: "true",
        for index in 0..9 { i { key: "{index}", style: "--pixel-delay:{index * 70}ms;" } }
    } }
}

fn question_row(message: &ChatMessage) -> bool {
    question_status(message).is_some()
}

fn waiting_for_answer(message: &ChatMessage) -> bool {
    question_status(message) == Some(kanto_contracts::runs::questions::QuestionStatus::Pending)
}

fn question_status(
    message: &ChatMessage,
) -> Option<kanto_contracts::runs::questions::QuestionStatus> {
    message
        .tool
        .as_ref()
        .filter(|tool| tool.name == "ask_user")
        .and_then(crate::features::tool_message::parse_tool_presentation)
        .and_then(|presentation| presentation.question)
        .map(|question| question.status)
}

#[component]
fn ActivityLine(
    label: String,
    live: bool,
    #[props(default)] open: bool,
    #[props(default)] started_at: Option<(u64, f64)>,
    #[props(default)] retry: Option<Retry>,
    #[props(default)] toggle: Option<EventHandler<MouseEvent>>,
) -> Element {
    let title = if open { "Hide steps" } else { "Show steps" };
    let contents = rsx! {
        if live {
            span { class: "activity-icon", codemode::LoaderIcon { size: 14 } }
        }
        if let Some(retry) = retry {
            RetryLabel { key: "{retry.deadline}-{retry.attempt}", retry }
        } else {
            span { class: "activity-label", aria_live: live.then_some("polite"), "{label}" }
            if let Some(started_at) = started_at { ActivityTime { started_at } }
        }
        if toggle.is_some() {
            codemode::ChevronIcon { open }
        }
    };
    rsx! {
        div { class: "activity",
            if let Some(toggle) = toggle {
                Button { class: "activity-line", title, aria_expanded: open, onclick: toggle, {contents} }
            } else {
                div { class: "activity-line", {contents} }
            }
        }
    }
}

#[component]
fn ActivityTime(started_at: (u64, f64)) -> Element {
    let mut now = use_signal(crate::platform::frame::now);
    use_future(move || async move {
        loop {
            futures_timer::Delay::new(std::time::Duration::from_secs(1)).await;
            now.set(crate::platform::frame::now());
        }
    });
    let (sample, observed_at) = started_at;
    let ms = sample
        .saturating_add((now() - observed_at).max(0.0) as u64)
        .min(kanto_contracts::runs::MAX_LIVE_ELAPSED_MS);
    rsx! { span { class: "activity-time", {activity::duration(ms)} } }
}

/// The in-flight row is the only subscriber to `LiveRun`: a token delta
/// re-renders this component and the growing message, never the transcript.
#[component]
fn LiveTail(app: Signal<AppState>, show_thought: bool) -> Element {
    let Some(live) = try_consume_context::<Signal<crate::features::live_run::LiveRun>>() else {
        return rsx! {};
    };
    let current = live.read();
    if current.is_streaming() {
        let (history_epoch, selected_chat, fork_pending, thinking, run_active) = {
            let state = app.peek();
            let selected_chat = state.chat.selected_chat as i64;
            (
                state.chat.history.epoch,
                selected_chat,
                state.chat.conversation_pending,
                state.chat.thinking,
                state.chat.pending_run_chat_id == Some(state.chat.selected_chat as i64),
            )
        };
        if current.chat_id == selected_chat
            && (show_thought || current.role != MessageRole::Thinking)
        {
            let message = ChatMessage {
                plan_request: false,
                attachments: Vec::new(),
                id: current.message_id,
                role: current.role,
                content: current.content.clone(),
                tool: None,
                persisted: false,
            };
            return rsx! {
                Message { key: "live-{message.id}", app, message, show_actions: false, plan_document: false, plan_actionable: false, history_epoch, selected_chat, fork_pending, thinking, run_active, page: None, page_offset: 0, arriving: true }
            };
        }
        return rsx! {};
    }
    rsx! {}
}

const MARKDOWN_TW: &str = "w-full max-w-none whitespace-normal [overflow-wrap:anywhere] \
[&>*:first-child]:mt-0 [&>*:last-child]:mb-0 \
[&_p]:mb-3 \
[&_h1]:mb-3 [&_h1]:mt-7 [&_h1]:text-2xl [&_h1]:font-semibold [&_h1]:leading-[1.25] [&_h1]:tracking-[-0.015em] [&_h1]:text-kanto-primary \
[&_h2]:mb-2.5 [&_h2]:mt-6 [&_h2]:text-xl [&_h2]:font-semibold [&_h2]:leading-[1.3] [&_h2]:tracking-[-0.012em] [&_h2]:text-kanto-primary \
[&_h3]:mb-2 [&_h3]:mt-5 [&_h3]:text-[1.0625rem] [&_h3]:font-semibold [&_h3]:leading-[1.4] [&_h3]:text-kanto-primary \
[&_h4]:mb-1.5 [&_h4]:mt-4 [&_h4]:text-base [&_h4]:font-semibold [&_h4]:leading-[1.5] [&_h4]:text-kanto-primary \
[&_strong]:font-semibold [&_em]:italic [&_del]:text-kanto-secondary \
[&_ul]:my-3 [&_ul]:list-disc [&_ul]:pl-6 [&_ol]:my-3 [&_ol]:list-decimal [&_ol]:pl-6 \
[&_li]:my-1 [&_li]:pl-1 [&_li]:leading-[1.6] [&_li::marker]:text-kanto-muted [&_li>p]:mb-1 \
[&_li>ul]:my-1 [&_li>ol]:my-1 [&_.task-list-item]:list-none [&_input[type=checkbox]]:mr-2 [&_input[type=checkbox]]:accent-kanto-accent \
[&_blockquote]:my-4 [&_blockquote]:border-l [&_blockquote]:border-kanto-border [&_blockquote]:py-0.5 [&_blockquote]:pl-4 [&_blockquote]:text-kanto-secondary [&_blockquote>p]:mb-0 \
[&_code]:rounded-[5px] [&_code]:bg-kanto-raised [&_code]:px-[0.35em] [&_code]:py-[0.12em] [&_code]:font-mono [&_code]:text-[0.88em] \
[&_pre]:my-4 [&_pre]:max-w-full [&_pre]:overflow-x-auto [&_pre]:whitespace-pre [&_pre]:rounded-[10px] [&_pre]:border [&_pre]:border-kanto-border [&_pre]:bg-kanto-panel [&_pre]:px-[15px] [&_pre]:py-[13px] [&_pre]:font-mono [&_pre]:text-xs [&_pre]:leading-[1.6] [&_pre]:text-kanto-primary \
[&_pre_code]:bg-transparent [&_pre_code]:p-0 [&_pre_code]:text-inherit \
[&_a]:text-kanto-link [&_a]:underline [&_a]:decoration-kanto-link/60 [&_a]:underline-offset-[3px] \
[&_hr]:my-5 [&_hr]:border-0 [&_hr]:border-t [&_hr]:border-kanto-border \
[&_table]:my-4 [&_table]:block [&_table]:max-w-full [&_table]:overflow-x-auto [&_table]:border-collapse [&_table]:text-[13px] \
[&_th]:border-b [&_th]:border-kanto-border [&_th]:px-2.5 [&_th]:py-2 [&_th]:text-left [&_th]:align-top [&_th]:font-semibold [&_th]:text-kanto-secondary \
[&_td]:border-b [&_td]:border-kanto-border [&_td]:px-2.5 [&_td]:py-2 [&_td]:text-left [&_td]:align-top \
[&_img]:my-4 [&_img]:h-auto [&_img]:max-w-full [&_img]:rounded-xl [&_img]:border [&_img]:border-kanto-border";

#[component]
pub(crate) fn Markdown(content: String, class: String) -> Element {
    let rendered = crate::components::shared::markdown::render(&content);
    let class = format!("{class} {MARKDOWN_TW}");
    rsx! { Div { class, {rendered} } }
}

/// The Settings preview: fixed sample calls drawn by the transcript's own rows in the
/// chosen views. `script` is the exec that made `calls`, shown in Script view.
#[component]
pub(crate) fn ToolViewPreview(
    app: Signal<AppState>,
    calls: Vec<ToolCallDisplay>,
    script: ToolCallDisplay,
) -> Element {
    let (view, script_view) = {
        let state = app.read();
        (state.chat.tool_calls, state.chat.codemode_calls)
    };
    if view == ToolCallView::Compressed {
        let found: Vec<_> = calls
            .iter()
            .filter_map(kanto_frontend_shared::tool_fold::call)
            .collect();
        let summary = kanto_frontend_shared::tool_fold::listing(&found);
        return rsx! { TranscriptParityStyle {} ToolRunHeader { app, first_message: usize::MAX, summary, failed: 0, open: false } };
    }
    rsx! {
        TranscriptParityStyle {}
        if script_view == kanto_contracts::device_preferences::CodemodeCallView::Script {
            codemode::CodemodeCall { tool: script, calls }
        } else {
            for tool in calls {
                ToolMessage { key: "{tool.id}", tool }
            }
        }
    }
}

pub(crate) mod captured_syntax;
mod codemode;
pub(super) mod retry;
mod tool;
pub(crate) use tool::QuestionCard;
use tool::ToolMessage;

/// Transcript reading position, follow/anchor behavior and the shared scroll
/// context. Owned by this feature, not the wide or compact shell.
pub(crate) mod scroll;
mod unread;
pub(crate) use scroll::{provide, use_transcript_scroll, TranscriptScroll};

// Single-node keys do not reset hook state. Ignore local overrides from older
// global view revisions immediately, rather than repairing them in an effect.

#[component]
fn IconFork() -> Element {
    rsx! {
        svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, view_box: "0 0 24 24",
            circle { cx: "6", cy: "5", r: "2" }
            circle { cx: "18", cy: "5", r: "2" }
            circle { cx: "12", cy: "19", r: "2" }
            path { d: "M6 7v2c0 3 2 5 6 5s6-2 6-5V7M12 14v3" }
        }
    }
}

fn show_assistant_actions(messages: &[ChatMessage], index: usize, run_active: bool) -> bool {
    messages.get(index).is_some_and(|message| {
        message.role == MessageRole::Assistant
            // A new run must not remove every historical action row (and
            // collapse hundreds of pixels of the reader's transcript).
            && (!run_active || (message.persisted && messages[index + 1..].iter().any(|next| next.role == MessageRole::User)))
            && messages.get(index + 1).is_none_or(|next| next.role != MessageRole::Tool)
    })
}

#[cfg(test)]
mod fixture_context;
#[cfg(test)]
mod tests;

#[test]
fn application_failure_is_safe_but_assistant_prose_and_fork_stay_intact() {
    let mut dom = VirtualDom::new(|| {
        use_context_provider(crate::platform::clipboard::Clipboard::default);
        let app = use_context_provider(|| Signal::new(AppState::default()));
        fixture_context::provide_row_context(app);
        let messages = vec![
            ChatMessage {
                id: 1,
                role: MessageRole::Error,
                content: "RAW_FAILURE_SENTINEL".into(),
                plan_request: false,
                attachments: Vec::new(),
                tool: None,
                persisted: true,
            },
            ChatMessage {
                id: 2,
                role: MessageRole::Assistant,
                content: "An ordinary error in the calculation".into(),
                plan_request: false,
                attachments: Vec::new(),
                tool: None,
                persisted: true,
            },
            ChatMessage {
                id: 3,
                role: MessageRole::Assistant,
                content: "Could not load chat: PRIVATE_LOAD_SENTINEL".into(),
                plan_request: false,
                attachments: Vec::new(),
                tool: None,
                persisted: false,
            },
        ];
        rsx! {
            for message in visible_messages(messages) {
                Message { app, message, show_actions: true, plan_document: false, plan_actionable: false,
                    history_epoch: 0, selected_chat: 7, fork_pending: false, thinking: ThinkingView::Compact,
                    run_active: false, page: None, page_offset: 0 }
            }
        }
    });
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    let text = html.replace("&#39;", "'").replace("&#x27;", "'");
    assert!(text.contains("Couldn't finish."), "{html}");
    assert!(!html.contains("RAW_FAILURE_SENTINEL") && !html.contains("PRIVATE_LOAD_SENTINEL"));
    assert!(html.contains("An ordinary error in the calculation"));
    assert!(html.contains("title=\"Fork\""));
    assert!(!html.contains("Canonical history is syncing"));
}
