//! Window-local focus ownership. Mounted handles, never DOM indices or scripts.
// These mocks require the WebView renderer's serialized event feature.
// Browser fixture builds do not enable that feature.
#[cfg(all(test, target_os = "linux", feature = "webview"))]
mod queued_tests;
#[cfg(all(test, target_os = "linux", feature = "webview"))]
mod tests;
use dioxus::core::AttributeValue;
use dioxus::prelude::*;
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    rc::Rc,
};

type Id = u64;
#[derive(Clone, Default)]
pub(crate) struct Focus(Rc<RefCell<State>>, Signal<u64>, Signal<u64>);
#[derive(Default)]
struct State {
    next: Id,
    nodes: BTreeMap<Id, Node>,
    active: Option<Id>,
    history: VecDeque<Id>,
    saved: Option<Id>,
    generation: u64,
    pending: Option<Pending>,
    shortcut: Option<(Id, EventHandler<KeyboardEvent>)>,
    #[cfg(test)]
    observer: Option<EventHandler<String>>,
}
struct Pending {
    target: Target,
    generation: u64,
    source: Signal<()>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        if self.source.try_peek().is_ok() {
            self.source.manually_drop();
        }
    }
}
#[derive(Clone)]
enum Target {
    Id(Id),
    Name(String),
}
impl State {
    /// Descendants may mount after later siblings. Traverse the registered tree,
    /// not the global allocation sequence, to keep Tab in document order.
    fn tab_order(&self, modal: Id) -> Vec<Id> {
        let mut nodes: Vec<_> = self
            .nodes
            .iter()
            .filter(|(id, node)| node.chain.contains(&modal) && node.tab && self.can_focus(**id))
            .collect();
        nodes.sort_by(|(_, a), (_, b)| a.chain.cmp(&b.chain));
        nodes.into_iter().map(|(id, _)| *id).collect()
    }

    fn can_focus(&self, id: Id) -> bool {
        self.nodes.get(&id).is_some_and(|node| {
            node.chain
                .iter()
                .all(|ancestor| self.nodes.get(ancestor).is_none_or(|n| !n.disabled))
        })
    }
}
#[derive(Clone)]
struct Node {
    element: Option<MountedEvent>,
    chain: Vec<Id>,
    name: String,
    label: String,
    editable: bool,
    autofocus: bool,
    disabled: bool,
    tab: bool,
}
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Branch(Vec<Id>);
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Modal {
    chain: Vec<Id>,
    return_to: Option<Id>,
}
#[derive(Clone, Copy)]
pub(crate) struct Modals(Signal<Vec<Modal>>);
impl Modals {
    fn remove(mut self, id: Id, focus: &Focus) {
        let modal = self
            .0
            .try_peek()
            .ok()
            .and_then(|stack| stack.iter().find(|m| m.chain.last() == Some(&id)).cloned());
        let Some(modal) = modal else { return };
        self.0.write().retain(|m| m.chain.last() != Some(&id));
        let restore = {
            let s = focus.0.borrow();
            s.pending.is_none()
                && s.active
                    .and_then(|active| s.nodes.get(&active))
                    .is_none_or(|n| n.chain.contains(&id))
        };
        if restore && focus.1.try_peek().is_ok() {
            if let Some(target) = modal.return_to {
                focus.focus(target);
            } else if let Some(parent) = self.0.peek().last().and_then(|m| m.chain.last()).copied()
            {
                focus.focus(parent);
            } else {
                focus.request("kanto-focus-root");
            }
        }
    }
}

pub(crate) fn provide() -> Focus {
    let focus = use_context_provider(Focus::default);
    use_context_provider(|| Modals(Signal::new(Vec::new())));
    use_context_provider(Branch::default);
    focus
}

impl Focus {
    /// A deliberate editor action uses its registered mounted receiver. An
    /// arbitrary DOM query or the currently focused settings field cannot be
    /// substituted for the requested retained editor. Returns that receiver, so a
    /// native insert can name the same element.
    pub(crate) async fn focus_editor(
        &self,
        name: &str,
    ) -> Result<MountedEvent, kanto_client::connection::ClientError> {
        use kanto_client::connection::ClientError;
        if modal_open() {
            return Err(ClientError::StaleContext);
        }
        let (id, element) = {
            let state = self.0.borrow();
            state
                .nodes
                .iter()
                .find_map(|(id, node)| {
                    (node.name == name && node.editable && state.can_focus(*id))
                        .then(|| node.element.clone().map(|e| (*id, e)))
                        .flatten()
                })
                .ok_or(ClientError::StaleContext)?
        };
        self.invalidate();
        element
            .set_focus(true)
            .await
            .map_err(|_| ClientError::StaleContext)?;
        let state = self.0.borrow();
        if state.active != Some(id) || !state.can_focus(id) || modal_open() {
            return Err(ClientError::StaleContext);
        }
        Ok(element)
    }
    fn next(&self) -> Id {
        let mut state = self.0.borrow_mut();
        state.next = state.next.checked_add(1).expect("focus identity exhausted");
        state.next
    }
    pub(crate) fn within(&self, name: &str) -> bool {
        let state = self.0.borrow();
        state
            .active
            .and_then(|id| state.nodes.get(&id))
            .is_some_and(|node| {
                node.chain.iter().any(|id| {
                    state
                        .nodes
                        .get(id)
                        .is_some_and(|ancestor| ancestor.name == name || ancestor.label == name)
                })
            })
    }
    pub(crate) fn shortcut_focus(&self) -> u64 {
        (self.2)()
    }

    pub(crate) fn shortcut_focus_id(&self) -> u64 {
        *self.2.peek()
    }

    pub(crate) fn editable(&self) -> bool {
        let s = self.0.borrow();
        s.active.and_then(|id| s.nodes.get(&id)).is_some_and(|n| {
            n.chain
                .iter()
                .any(|id| s.nodes.get(id).is_some_and(|ancestor| ancestor.editable))
        })
    }
    #[cfg(all(test, feature = "webview", target_os = "linux"))]
    pub(crate) fn observe(&self, observer: EventHandler<String>) {
        self.0.borrow_mut().observer = Some(observer);
    }
    pub(crate) fn initial_focus(&self) {
        let needs_focus = {
            let s = self.0.borrow();
            s.active.is_none() && s.pending.is_none()
        };
        if needs_focus {
            self.request("kanto-focus-root");
        }
    }
    pub(crate) fn invalidate(&self) {
        let mut s = self.0.borrow_mut();
        #[cfg(test)]
        trace(format_args!("invalidate {}", s.generation));
        s.generation += 1;
        s.pending = None;
    }
    pub(crate) fn restore_element(&self, element: MountedEvent) {
        let id = self.0.borrow().nodes.iter().find_map(|(id, node)| {
            node.element
                .as_ref()
                .filter(|mounted| Rc::ptr_eq(&mounted.data(), &element.data()))
                .map(|_| *id)
        });
        if let Some(id) = id {
            self.focus(id);
        }
    }
    pub(crate) fn dispatch(&self, event: KeyboardEvent) {
        let handler = self.0.borrow().shortcut.map(|(_, handler)| handler);
        if let Some(handler) = handler {
            handler.call(event);
        }
    }
    pub(crate) fn remember(&self) {
        let mut s = self.0.borrow_mut();
        s.saved = s.active;
    }
    pub(crate) fn restore(&self) {
        let saved = self.0.borrow_mut().saved.take();
        if let Some(id) = saved {
            self.focus(id);
        }
    }
    pub(crate) fn request(&self, name: &str) {
        self.queue(Target::Name(name.to_owned()));
    }
    fn focus(&self, id: Id) {
        self.queue(Target::Id(id));
    }
    fn queue(&self, target: Target) {
        let generation = {
            let mut s = self.0.borrow_mut();
            s.generation += 1;
            let generation = s.generation;
            s.pending = Some(Pending {
                target,
                generation,
                source: Signal::new_in_scope((), self.1.origin_scope()),
            });
            generation
        };
        let mut wake = self.1;
        wake.set(generation);
    }
    /// A retained child does not rerender when its ancestor loses inertness.
    /// Reconsider ONLY the current queued target after an ancestor's registered
    /// eligibility changes; no new request, focus history or modal owner.
    fn apply_pending(&self) {
        let target = {
            let state = self.0.borrow();
            state
                .pending
                .as_ref()
                .and_then(|pending| match &pending.target {
                    Target::Id(id) => Some(*id),
                    Target::Name(name) => state
                        .nodes
                        .iter()
                        .find(|(id, node)| {
                            (node.name == *name || node.label == *name) && state.can_focus(**id)
                        })
                        .map(|(id, _)| *id),
                })
        };
        if let Some(id) = target {
            self.apply(id);
        }
    }
    fn apply(&self, id: Id) {
        let Some((element, generation)) = ({
            let s = self.0.borrow();
            s.pending.as_ref().and_then(|pending| {
                let node = s.nodes.get(&id)?;
                let matches = match &pending.target {
                    Target::Id(target) => *target == id,
                    Target::Name(name) => *name == node.name || *name == node.label,
                };
                (matches
                    && s.can_focus(id)
                    && pending.generation == s.generation
                    && pending.source.try_peek().is_ok())
                .then(|| node.element.clone().map(|e| (e, pending.generation)))
                .flatten()
            })
        }) else {
            return;
        };
        let this = self.clone();
        spawn(async move {
            let current = {
                let mut s = this.0.borrow_mut();
                let current = s.generation == generation
                    && s.pending
                        .as_ref()
                        .is_some_and(|p| p.source.try_peek().is_ok())
                    && s.can_focus(id);
                if current {
                    s.pending = None;
                }
                current
            };
            if current {
                #[cfg(test)]
                trace(format_args!("apply {id} {generation}"));
                let _ = element.set_focus(true).await;
            }
        });
    }
    pub(crate) fn branch_active(&self, branch: &Branch) -> bool {
        let state = self.0.borrow();
        branch
            .0
            .iter()
            .all(|id| state.nodes.get(id).is_none_or(|node| !node.disabled))
    }
    /// Only live registered controls can provide a transition origin. Recheck
    /// ownership after the asynchronous renderer query; IDs are never reused.
    pub(crate) async fn rect(&self, name: &str) -> Option<super::motion::Rect> {
        let (id, element) = {
            let state = self.0.borrow();
            let (id, node) = state.nodes.iter().find(|(_, n)| n.name == name)?;
            (*id, node.element.clone()?)
        };
        let rect = element.get_client_rect().await.ok()?;
        let rect = super::motion::Rect {
            x: rect.origin.x,
            y: rect.origin.y,
            w: rect.size.width,
            h: rect.size.height,
        };
        (self.0.borrow().nodes.contains_key(&id) && rect.valid()).then_some(rect)
    }
    pub(crate) fn listen(&self, handler: EventHandler<KeyboardEvent>) -> Id {
        let id = self.next();
        self.0.borrow_mut().shortcut = Some((id, handler));
        id
    }
    pub(crate) fn unlisten(&self, id: Id) {
        let mut s = self.0.borrow_mut();
        if s.shortcut.is_some_and(|(owner, _)| owner == id) {
            s.shortcut = None;
        }
    }
}

pub(crate) fn current() -> Focus {
    if let Some(focus) = try_consume_context() {
        return focus;
    }
    // Standalone component/SSR fixtures still share one VDOM-lifetime owner.
    // Never allocate the fallback in a transient field's scope.
    dioxus::core::Runtime::current().in_scope(ScopeId::ROOT, || {
        let focus = Focus::default();
        dioxus::core::provide_root_context(focus.clone());
        dioxus::core::provide_root_context(Modals(Signal::new(Vec::new())));
        focus
    })
}
pub(crate) fn request(name: &str) {
    current().request(name);
}
pub(crate) fn modal_open() -> bool {
    try_consume_context::<Modals>().is_some_and(|m| !m.0.peek().is_empty())
}

#[derive(Clone)]
pub(crate) struct Control {
    pub(crate) blocked: bool,
    pub(crate) modal: bool,
    pub(crate) focus: Focus,
    pub(crate) id: Id,
    modals: Modals,
}

fn text<'a>(attributes: &'a [Attribute], name: &str) -> Option<&'a str> {
    attributes.iter().rev().find_map(|a| {
        if a.name != name {
            return None;
        }
        match &a.value {
            AttributeValue::Text(s) => Some(s.as_str()),
            _ => None,
        }
    })
}
fn flag(attributes: &[Attribute], name: &str) -> bool {
    attributes
        .iter()
        .rev()
        .find(|a| a.name == name)
        .is_some_and(|a| match &a.value {
            AttributeValue::Bool(value) => *value,
            AttributeValue::Text(value) => value != "false",
            _ => false,
        })
}

pub(crate) fn use_control(attributes: &[Attribute], tag: &str) -> Control {
    // Isolated unit/SSR compositions also get a scoped owner, not a process global.
    let focus = use_hook(current);
    let modals = use_context::<Modals>();
    let parent = use_hook(|| try_consume_context::<Branch>().unwrap_or_default());
    let id = use_hook(|| focus.next());
    let branch = use_context_provider(|| {
        let mut b = parent;
        b.0.push(id);
        b
    });
    // Only the first unrelated branch needs inertness. Descendants inherit it
    // in the DOM and through Node.chain in can_focus; do not rerender every
    // transcript control whenever the navigation/dialog stack changes.
    let blocking_branch = branch.clone();
    let blocked_branch = use_memo(move || {
        modals.0.read().last().is_some_and(|m| {
            !m.chain.contains(&id)
                && !blocking_branch
                    .0
                    .iter()
                    .any(|ancestor| m.chain.last() == Some(ancestor))
                && blocking_branch
                    .0
                    .iter()
                    .filter(|ancestor| **ancestor != id)
                    .all(|ancestor| m.chain.contains(ancestor))
        })
    });
    let backdrop = tag == "button"
        && text(attributes, "tabindex") == Some("-1")
        && text(attributes, "aria-hidden") == Some("true");
    let blocked = !backdrop && blocked_branch();
    let exit = use_hook(|| try_consume_context::<super::motion::Exit>());
    let modal = matches!(text(attributes, "role"), Some("dialog" | "alertdialog"))
        && text(attributes, "aria-modal") == Some("true")
        && text(attributes, "aria-hidden") != Some("true")
        && !exit.is_some_and(|exit| (exit.0)());
    let mut active = use_signal(|| false);
    let modal_branch = branch.clone();
    let entering = focus.clone();
    use_effect(use_reactive!(|(modal)| {
        if modal != *active.peek() {
            let mut stack = modals.0;
            if modal {
                let return_to = {
                    let s = entering.0.borrow();
                    s.active
                        .into_iter()
                        .chain(s.history.iter().rev().copied())
                        .find(|candidate| {
                            s.nodes
                                .get(candidate)
                                .is_some_and(|n| !n.chain.contains(&id))
                        })
                };
                stack.write().push(Modal {
                    chain: modal_branch.0.clone(),
                    return_to,
                });
                let needs_focus = {
                    let s = entering.0.borrow();
                    s.pending.is_none()
                        && !s
                            .active
                            .and_then(|active| s.nodes.get(&active))
                            .is_some_and(|n| n.chain.contains(&id))
                };
                if needs_focus {
                    let target = entering
                        .0
                        .borrow()
                        .nodes
                        .iter()
                        .find(|(_, node)| {
                            node.chain.contains(&id) && node.autofocus && !node.disabled
                        })
                        .map(|(id, _)| *id)
                        .unwrap_or(id);
                    entering.focus(target);
                }
            } else {
                modals.remove(id, &entering);
            }
            active.set(modal);
        }
    }));
    let disabled = blocked
        || flag(attributes, "disabled")
        || flag(attributes, "hidden")
        || flag(attributes, "inert")
        || text(attributes, "aria-hidden") == Some("true")
        || text(attributes, "type") == Some("hidden")
        || (matches!(text(attributes, "role"), Some("dialog" | "alertdialog"))
            && text(attributes, "aria-modal") == Some("false"));
    let editable = matches!(tag, "input" | "textarea" | "select")
        || flag(attributes, "contenteditable")
        || text(attributes, "role") == Some("textbox");
    let tab = text(attributes, "tabindex") != Some("-1")
        && (matches!(tag, "button" | "input" | "textarea" | "select" | "summary")
            || text(attributes, "tabindex").is_some()
            || (tag == "a" && text(attributes, "href").is_some()));
    let label = text(attributes, "aria-label").unwrap_or("").to_owned();
    let name = text(attributes, "id").unwrap_or(&label).to_owned();
    {
        let mut s = focus.0.borrow_mut();
        let element = s.nodes.get(&id).and_then(|n| n.element.clone());
        s.nodes.insert(
            id,
            Node {
                element,
                chain: branch.0,
                name,
                label,
                editable,
                autofocus: flag(attributes, "autofocus"),
                disabled,
                tab,
            },
        );
    }
    let autofocus = flag(attributes, "autofocus");
    let generation = focus.0.borrow().generation;
    let initial = focus.clone();
    use_effect(use_reactive!(|(autofocus)| {
        let eligible = {
            let s = initial.0.borrow();
            autofocus && s.generation == generation && s.pending.is_none() && s.can_focus(id)
        };
        if eligible {
            initial.focus(id);
        }
    }));
    let apply = focus.clone();
    use_effect(use_reactive!(|(disabled)| {
        let _ = (apply.1)();
        if !disabled {
            // This node may be the ancestor of the requested retained receiver.
            // `apply` still requires its exact live generation/source/branch.
            apply.apply_pending();
        }
    }));
    let cleanup = focus.clone();
    use_drop(move || {
        modals.remove(id, &cleanup);
        let mut s = cleanup.0.borrow_mut();
        s.nodes.remove(&id);
        if s.active == Some(id) {
            s.active = None;
        }
        if s.saved == Some(id) {
            s.saved = None;
        }
        s.history.retain(|old| *old != id);
    });
    Control {
        blocked,
        modal,
        focus,
        id,
        modals,
    }
}
impl Control {
    pub(crate) fn mount(&self, element: MountedEvent) {
        if let Some(node) = self.focus.0.borrow_mut().nodes.get_mut(&self.id) {
            node.element = Some(element);
        }
        self.focus.apply(self.id);
    }
    pub(crate) fn can_focus(&self) -> bool {
        let state = self.focus.0.borrow();
        state.can_focus(self.id)
            && self
                .modals
                .0
                .peek()
                .last()
                .and_then(|m| m.chain.last())
                .is_none_or(|modal| {
                    state
                        .nodes
                        .get(&self.id)
                        .is_some_and(|node| node.chain.contains(modal))
                })
    }
    pub(crate) fn focused(&self, event: FocusEvent) {
        event.stop_propagation();
        let mut s = self.focus.0.borrow_mut();
        // Native callbacks may have been queued before this receiver became
        // hidden/inert or unregistered. They cannot cancel B's pending focus.
        if !s.can_focus(self.id) {
            return;
        }
        if let Some(modal) = self
            .modals
            .0
            .peek()
            .last()
            .and_then(|m| m.chain.last())
            .copied()
        {
            if !s
                .nodes
                .get(&self.id)
                .is_some_and(|n| n.chain.contains(&modal))
            {
                // Clicking inert content can focus its still-visible ancestor.
                // Keep both actual and registered focus in the active dialog.
                let target = s
                    .active
                    .filter(|id| s.nodes.get(id).is_some_and(|n| n.chain.contains(&modal)))
                    .unwrap_or(modal);
                drop(s);
                self.focus.focus(target);
                return;
            }
        }
        if let Some(old) = s.active.filter(|old| *old != self.id) {
            s.history.push_back(old);
            while s.history.len() > 16 {
                s.history.pop_front();
            }
        }
        #[cfg(test)]
        trace(format_args!("focused {} {}", self.id, s.generation));
        let changed = s.active != Some(self.id);
        s.active = Some(self.id);
        s.generation += 1;
        s.pending = None;
        #[cfg(test)]
        let notification = s.observer.map(|callback| {
            (
                callback,
                s.nodes
                    .get(&self.id)
                    .map(|n| n.name.clone())
                    .unwrap_or_default(),
            )
        });
        drop(s);
        if changed {
            let mut focus = self.focus.2;
            focus += 1;
        }
        #[cfg(test)]
        if let Some((callback, name)) = notification {
            callback.call(name);
        }
    }
    pub(crate) fn key(&self, event: &KeyboardEvent) {
        #[cfg(test)]
        trace(format_args!(
            "key id={} kind={} physical_tab={} default={} shift={}",
            self.id,
            match event.key() {
                Key::Tab => "tab",
                Key::Shift => "shift",
                Key::Unidentified => "unidentified",
                Key::Character(ref key) if key == "ISO_Left_Tab" => "iso_left_tab",
                Key::Character(_) => "character",
                _ => "other",
            },
            event.code() == Code::Tab,
            event.default_action_enabled(),
            event.modifiers().contains(Modifiers::SHIFT)
        ));
        // WebKitGTK reports Shift+Tab as an unidentified logical key while
        // retaining the physical Tab code (real-window regression fixture).
        let tab = event.key() == Key::Tab
            || (event.key() == Key::Unidentified && event.code() == Code::Tab);
        if !tab || event.is_composing() || !event.default_action_enabled() {
            return;
        }
        let Some(modal) = self
            .modals
            .0
            .peek()
            .last()
            .and_then(|m| m.chain.last())
            .copied()
        else {
            return;
        };
        // Only consume Tab when the modal's focused control has a mounted
        // handle; a key delivered before the mount is reported is left alone.
        if self
            .focus
            .0
            .borrow()
            .nodes
            .get(&modal)
            .and_then(|n| n.element.as_ref())
            .is_none()
        {
            return;
        }
        event.prevent_default();
        let backwards = event.modifiers().contains(Modifiers::SHIFT);
        let focus = self.focus.clone();
        let modals = self.modals;
        let mut candidates: Vec<_> = {
            let s = focus.0.borrow();
            s.tab_order(modal)
                .into_iter()
                .filter_map(|id| s.nodes[&id].element.clone().map(|element| (id, element)))
                .collect()
        };
        if backwards {
            candidates.reverse();
        }
        // Keydown identifies its focused control even when the renderer's focus
        // notification has not arrived. Do not restart Tab at the first button.
        let active = if candidates.iter().any(|(id, _)| *id == self.id) {
            Some(self.id)
        } else {
            focus.0.borrow().active
        };
        if let Some(index) = candidates.iter().position(|(id, _)| Some(*id) == active) {
            let len = candidates.len();
            candidates.rotate_left((index + 1) % len);
        }
        let generation = {
            let mut s = focus.0.borrow_mut();
            s.generation += 1;
            s.generation
        };
        #[cfg(test)]
        trace(format_args!(
            "tab {generation} reverse={backwards} active={active:?} candidates={:?}",
            candidates.iter().map(|(id, _)| id).collect::<Vec<_>>()
        ));
        spawn(async move {
            for (id, element) in candidates {
                if focus.0.borrow().generation != generation
                    || modals.0.peek().last().and_then(|m| m.chain.last()) != Some(&modal)
                {
                    return;
                }
                if element
                    .get_client_rect()
                    .await
                    .is_ok_and(|r| r.size.width > 0.0 && r.size.height > 0.0)
                {
                    let valid = {
                        let s = focus.0.borrow();
                        s.generation == generation
                            && s.can_focus(id)
                            && modals.0.peek().last().and_then(|m| m.chain.last()) == Some(&modal)
                    };
                    #[cfg(test)]
                    trace(format_args!(
                        "candidate {id} valid={valid} generation={}",
                        focus.0.borrow().generation
                    ));
                    if valid {
                        focus.focus(id);
                    }
                    return;
                }
            }
            if focus.0.borrow().generation == generation {
                focus.focus(modal);
            }
        });
    }
}

#[cfg(test)]
mod order_tests;

#[cfg(test)]
fn trace(message: std::fmt::Arguments<'_>) {
    use std::io::Write;
    if std::env::var_os("KANTO_FOCUS_TRACE").is_none() {
        return;
    }
    if let Some(path) = std::env::var_os("KANTO_FOCUS_FIXTURE_STATE") {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(std::path::PathBuf::from(path).with_extension("trace"))
        {
            let _ = writeln!(file, "{message}");
        }
    }
}

#[cfg(test)]
mod registration_tests {
    use super::*;
    use crate::primitives::controls::{Button, Div, Video};
    #[component]
    fn Player() -> Element {
        let controls = true;
        rsx! { Video { controls, tabindex: if controls { "0" } else { "-1" }, aria_label: "Play fixture" } }
    }
    fn fixture(capture: Rc<RefCell<Option<Focus>>>) -> Element {
        let focus = provide();
        use_hook(|| *capture.borrow_mut() = Some(focus));
        rsx! { Div { role: "dialog", aria_modal: "true", aria_label: "Video preview",
            Div { Button { aria_label: "Close video preview", autofocus: true, "Close" } }
            Div { Player {} }
        } }
    }
    #[derive(Clone, Default)]
    struct InertHarness(Rc<RefCell<InertState>>);
    #[derive(Default)]
    struct InertState {
        focus: Option<Focus>,
        open: Option<Signal<bool>>,
        renders: usize,
        child: Option<Id>,
    }
    #[component]
    fn CountedControl() -> Element {
        let capture = use_context::<InertHarness>();
        let control = use_control(&[], "button");
        let mut state = capture.0.borrow_mut();
        state.renders += 1;
        state.child = Some(control.id);
        rsx! { button { "Retained transcript control" } }
    }
    fn inert_fixture(capture: InertHarness) -> Element {
        use_context_provider(|| capture.clone());
        let focus = provide();
        let open = use_signal(|| false);
        use_hook(|| {
            let mut state = capture.0.borrow_mut();
            state.focus = Some(focus);
            state.open = Some(open);
        });
        rsx! {
            Div { id: "retained-branch", CountedControl {} }
            if open() { Div { role: "dialog", aria_modal: "true", Button { "Close" } } }
        }
    }
    #[test]
    fn modal_inerts_one_branch_without_rerendering_its_descendants() {
        let capture = InertHarness::default();
        let mut dom = VirtualDom::new_with_props(inert_fixture, capture.clone());
        dom.rebuild_in_place();
        for _ in 0..16 {
            dom.render_immediate_to_vec();
        }
        let (focus, mut open, child, renders) = {
            let state = capture.0.borrow();
            (
                state.focus.clone().unwrap(),
                state.open.unwrap(),
                state.child.unwrap(),
                state.renders,
            )
        };
        for shown in [true, false, true, false] {
            open.set(shown);
            for _ in 0..16 {
                dom.render_immediate_to_vec();
            }
            assert_eq!(
                capture.0.borrow().renders,
                renders,
                "retained descendants rerendered"
            );
            let state = focus.0.borrow();
            let parent = state
                .nodes
                .values()
                .find(|n| n.name == "retained-branch")
                .unwrap();
            assert_eq!(parent.disabled, shown);
            assert!(!state.nodes[&child].disabled, "parent supplies inertness");
            assert_eq!(state.can_focus(child), !shown);
            let html = dioxus::ssr::render(&dom);
            let branch = html
                .split("id=\"retained-branch\"")
                .nth(1)
                .unwrap()
                .split('>')
                .next()
                .unwrap();
            assert_eq!(branch.contains("inert"), shown);
        }
    }
    #[test]
    fn native_video_control_remains_in_the_preview_tab_order() {
        let capture = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new_with_props(fixture, capture.clone());
        dom.rebuild_in_place();
        for _ in 0..16 {
            dom.render_immediate_to_vec();
        }
        let f = capture.borrow().clone().unwrap();
        let s = f.0.borrow();
        let modal = *s
            .nodes
            .iter()
            .find(|(_, n)| n.name == "Video preview")
            .unwrap()
            .0;
        let names: Vec<_> = s
            .tab_order(modal)
            .iter()
            .map(|id| s.nodes[id].name.clone())
            .collect();
        assert!(names.contains(&"Play fixture".into()), "{names:?}");
    }
}
