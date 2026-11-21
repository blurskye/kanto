//! Desktop web selection actions use the active pane and the current composer.
#![cfg(target_arch = "wasm32")]

use crate::{features::chat_sessions, models::AppState};
use dioxus::prelude::*;
use kanto_frontend_shared::{
    commands::shortcuts::ShortcutAction,
    conversations::chips::{self, Chip, ChipKind},
};
use wasm_bindgen::{closure::Closure, JsCast};
use web_sys::{Document, Element as DomElement, HtmlElement, HtmlTextAreaElement, Node};

fn document() -> Option<Document> {
    web_sys::window()?.document()
}

pub(crate) fn add(mut app: Signal<AppState>, kind: ChipKind) -> bool {
    let Some(mut shortcuts) = super::current() else {
        return false;
    };
    let snapshot = app.peek();
    let Some(owner) = chat_sessions::active_owner(&snapshot) else {
        return false;
    };
    let field_id = format!("chat-message-editor-{owner}");
    let Some(field) = document()
        .and_then(|doc| doc.get_element_by_id(&field_id))
        .and_then(|field| field.dyn_into::<HtmlTextAreaElement>().ok())
        .filter(|field| visible(field) && !field.read_only() && !field.disabled())
    else {
        return false;
    };
    if snapshot.chat.draft_activity.composing {
        return false;
    }
    let mut draft = chips::parse(&snapshot.chat.input);
    let chip = Chip::new(kind, &draft.chips);
    let offset = field.selection_end().ok().flatten().unwrap_or(0) as usize;
    let mut units = 0;
    let at = draft
        .text
        .char_indices()
        .find_map(|(byte, ch)| {
            if units >= offset {
                return Some(byte);
            }
            units += ch.len_utf16();
            None
        })
        .unwrap_or(draft.text.len());
    let spans = chips::spans(&draft.text, &draft.chips);
    let at = spans
        .iter()
        .find(|(range, _)| range.contains(&at))
        .map_or(at, |(range, _)| range.end);
    let index = spans.iter().filter(|(range, _)| range.end <= at).count();
    chips::insert_token(&mut draft.text, at..at, &chip);
    draft.chips.push(chip);
    let markdown = chips::expand(&draft.text, &draft.chips);
    let Some(token) = chips::parse(&markdown)
        .chips
        .get(index)
        .map(|chip| chip.token().to_owned())
    else {
        return false;
    };
    drop(snapshot);
    app.with_mut(|state| chat_sessions::state::edit(state, owner, markdown));
    let _ = field.focus();
    shortcuts.selection_peek.set(Some((field_id, token)));
    true
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Source {
    Answer,
    Terminal,
}

type Picked = (ChipKind, f64, f64);

fn closest(element: &DomElement, selector: &str) -> Option<DomElement> {
    element.closest(selector).ok().flatten()
}

fn visible(element: &DomElement) -> bool {
    closest(element, "[hidden], [inert]").is_none()
        && element.get_bounding_client_rect().width() > 0.0
}

fn node_element(node: Node) -> Option<DomElement> {
    node.dyn_ref::<DomElement>()
        .cloned()
        .or_else(|| node.parent_element())
}

fn read(doc: &Document, source: Source, focused: bool) -> Option<Picked> {
    let (row, pane) = match source {
        Source::Answer => (
            "[data-answer-text] .transcript-markdown",
            ".chat-scroll-area",
        ),
        Source::Terminal => (".kanto-terminal-row", "[data-terminal-selection]"),
    };
    let selection = doc.get_selection().ok()??;
    let range = selection.get_range_at(0).ok()?;
    if range.collapsed() {
        return None;
    }
    let start = closest(&node_element(range.start_container().ok()?)?, row)?;
    let end = closest(&node_element(range.end_container().ok()?)?, row)?;
    let host = closest(&start, pane)?;
    if !visible(&host) || closest(&end, pane)? != host {
        return None;
    }
    if source == Source::Answer && start != end {
        return None;
    }
    let phone = source == Source::Answer && closest(&host, ".kanto-app[data-phone=true]").is_some();
    if focused {
        if phone {
            return None;
        }
        let active = doc.active_element()?;
        if !host.contains(Some(&active)) {
            return None;
        }
    }
    let text = String::from(selection.to_string()).replace("\r\n", "\n");
    if text.trim().is_empty() {
        return None;
    }
    let rect = range.get_bounding_client_rect();
    let bounds = host.get_bounding_client_rect();
    if rect.bottom() < bounds.top() || rect.top() > bounds.bottom() {
        return None;
    }
    match source {
        Source::Answer => Some((
            ChipKind::Quote {
                text: text.trim().into(),
                note: String::new(),
            },
            (rect.left() + rect.width() / 2.0)
                .max(bounds.left() + if phone { 52.0 } else { 96.0 })
                .min(bounds.right() - if phone { 52.0 } else { 96.0 }),
            rect.top(),
        )),
        Source::Terminal => Some((
            ChipKind::Terminal {
                source: None,
                text: text
                    .lines()
                    .map(str::trim_end)
                    .collect::<Vec<_>>()
                    .join("\n"),
                note: String::new(),
            },
            bounds.right() - 8.0,
            (rect.top() - 4.0).max(bounds.top() + 4.0),
        )),
    }
}

fn import_dom(app: Signal<AppState>, doc: &Document, source: Source, focused: bool) -> bool {
    let Some((kind, _, _)) = read(doc, source, focused) else {
        return false;
    };
    if !add(app, kind) {
        return false;
    }
    if let Ok(Some(selection)) = doc.get_selection() {
        let _ = selection.remove_all_ranges();
    }
    true
}

pub(crate) fn terminal_selected() -> bool {
    document().is_some_and(|doc| read(&doc, Source::Terminal, false).is_some())
}

pub(crate) fn import_focused(app: Signal<AppState>) -> bool {
    let Some(doc) = document() else { return false };
    if let Some(active) = doc.active_element() {
        if active
            .matches(".kanto-editor-input-receiver")
            .unwrap_or(false)
        {
            if let Some(button) = closest(&active, ".kanto-editor-viewport")
                .filter(visible)
                .and_then(|pane| {
                    pane.query_selector(".editor-selection-action")
                        .ok()
                        .flatten()
                })
                .and_then(|button| button.dyn_into::<HtmlElement>().ok())
            {
                button.click();
                return true;
            }
            return false;
        }
    }
    import_dom(app, &doc, Source::Answer, true) || import_dom(app, &doc, Source::Terminal, true)
}

struct SelectionListener {
    document: Document,
    callback: Closure<dyn FnMut(web_sys::Event)>,
    quote_row: std::rc::Rc<std::cell::RefCell<Option<DomElement>>>,
}

impl Drop for SelectionListener {
    fn drop(&mut self) {
        if let Some(row) = self.quote_row.borrow_mut().take() {
            let _ = row.remove_attribute("data-quote-room");
        }
        for event in ["selectionchange", "scroll", "focusin", "focusout"] {
            let _ = self.document.remove_event_listener_with_callback_and_bool(
                event,
                self.callback.as_ref().unchecked_ref(),
                true,
            );
        }
    }
}

#[component]
pub(crate) fn DomSelection(
    app: Signal<AppState>,
    source: Source,
    #[props(default)] phone: bool,
) -> Element {
    let mut spot = use_signal(|| None::<(f64, f64)>);
    let _listener = use_hook(move || {
        let document = document()?;
        let doc = document.clone();
        let quote_row = std::rc::Rc::new(std::cell::RefCell::new(None::<DomElement>));
        let selected = quote_row.clone();
        let callback = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
            if source == Source::Answer && event.type_() == "selectionchange" {
                let row = read(&doc, source, false).and_then(|_| {
                    let anchor = node_element(doc.get_selection().ok()??.anchor_node()?)?;
                    closest(&anchor, "[data-answer-text] .transcript-markdown")
                });
                let mut selected = selected.borrow_mut();
                if *selected != row {
                    if let Some(old) = selected.take() {
                        let _ = old.remove_attribute("data-quote-room");
                    }
                    if let Some(row) = &row {
                        let _ = row.set_attribute("data-quote-room", "true");
                    }
                    *selected = row;
                }
            }
            let next = read(&doc, source, false)
                .map(|(_, x, y)| (x, y))
                .filter(|&(_, y)| {
                    source != Source::Answer
                        || selected
                            .borrow()
                            .as_ref()
                            .and_then(|row| closest(row, ".chat-scroll-area"))
                            .is_some_and(|pane| {
                                y - (if phone { 52.0 } else { 36.0 })
                                    >= pane.get_bounding_client_rect().top()
                            })
                });
            if *spot.peek() != next {
                spot.set(next);
            }
        });
        let listener = std::rc::Rc::new(SelectionListener {
            document,
            callback,
            quote_row,
        });
        for event in ["selectionchange", "scroll", "focusin", "focusout"] {
            listener
                .document
                .add_event_listener_with_callback_and_bool(
                    event,
                    listener.callback.as_ref().unchecked_ref(),
                    true,
                )
                .ok()?;
        }
        Some(listener)
    });
    let Some((x, y)) = spot() else {
        return rsx! { if source == Source::Answer { style { {include_str!("selection.css")} } } };
    };
    let import = move || {
        if let Some(doc) = document() {
            import_dom(app, &doc, source, false);
        }
    };
    let style = format!("left:{x}px;top:{y}px");
    if phone {
        return rsx! {
            style { {include_str!("selection.css")} }
            button { class: "selection-pill selection-quote-phone", r#type: "button", style,
                // Keep the range through pointerdown; only activation imports it.
                onpointerdown: move |event: PointerEvent| event.prevent_default(),
                onclick: move |_| import(),
                "Quote"
            }
        };
    }
    let quote = source == Source::Answer;
    rsx! {
        SelectionPill {
            class: if quote { "selection-quote" } else { "selection-terminal" },
            style,
            quote,
            onclick: move |_| import(),
        }
    }
}

#[component]
pub(crate) fn SelectionPill(
    class: String,
    style: String,
    #[props(default)] quote: bool,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    let label = super::effective().label(
        ShortcutAction::AddSelection,
        crate::platform::input::shortcut_platform(),
    );
    rsx! {
        style { {include_str!("selection.css")} }
        button { class: "selection-pill {class}", r#type: "button", style,
            onmousedown: move |event: MouseEvent| { event.prevent_default(); event.stop_propagation(); },
            onclick: move |event: MouseEvent| { event.stop_propagation(); onclick.call(event); },
            svg { width: "12", height: "12", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "2", "aria-hidden": "true",
                path { d: if quote { "M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2Z" } else { "M12 5v14M5 12h14" } }
            }
            if quote { "Quote" } else { "Add to chat" }
            if let Some(label) = label { kbd { "{label}" } }
        }
    }
}
