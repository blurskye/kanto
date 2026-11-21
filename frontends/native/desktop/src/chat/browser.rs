//! The runtime's managed browser, with native controls and streamed page frames.
use crate::{
    composer::input::{InputEvent, TextInput},
    icons, net,
    session::Session,
    single_line::SingleLine,
    theme::{px, Theme},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{SinkExt, StreamExt};
use gpui::{
    canvas, div, img, prelude::*, AnyElement, Bounds, ClickEvent, Context, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Image, ImageFormat,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit, Pixels, Point, Render,
    RenderImage, ScrollWheelEvent, Subscription, Task, UTF16Selection, Window,
};
use kanto_client::browser_sessions::{BrowserEvents, BrowserSessionConnection};
use kanto_contracts::browser::*;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use tokio::io::AsyncWriteExt;

use crate::settings::browser::profile_label;

pub(super) type Controls = Rc<RefCell<HashMap<String, BrowserInputLease>>>;

pub(super) enum BrowserEvent {
    Profile(String),
    Quote(String),
    View(BrowserSessionView),
}

impl EventEmitter<BrowserEvent> for BrowserView {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BrowserAction {
    Input,
    Control,
    Grant,
}

impl BrowserAction {
    fn message(self) -> &'static str {
        match self {
            Self::Input => "Couldn't open the page. Try again.",
            Self::Control => "Couldn't take control. Try again.",
            Self::Grant => "Couldn't save. Try again.",
        }
    }
}

const QUOTE_FAILURE: &str = "Couldn't add to chat. Try again.";

#[derive(Default)]
struct PageSelection {
    generation: u64,
    available: bool,
    pending: bool,
    notice: Option<&'static str>,
    anchor: Option<Point<Pixels>>,
}
impl PageSelection {
    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.available = false;
        self.pending = false;
        self.notice = None;
    }

    fn complete(&mut self, text: Result<Option<String>, ()>) -> Option<String> {
        self.pending = false;
        match text {
            Ok(Some(text)) if !text.trim().is_empty() => {
                self.invalidate();
                Some(text)
            }
            Ok(_) => {
                self.available = false;
                self.notice = Some(super::SELECT_TEXT_NOTICE);
                None
            }
            Err(()) => {
                self.notice = Some(QUOTE_FAILURE);
                None
            }
        }
    }
}

pub struct BrowserView {
    profile: String,
    controls: Controls,
    menu: bool,
    profiles_open: bool,
    profiles: Vec<SavedBrowserProfile>,
    loading: bool,
    connected: bool,
    icon: Option<Arc<Image>>,
    session: Session,
    address: Entity<TextInput>,
    view: Option<BrowserSessionView>,
    tab: Option<u32>,
    closed: bool,
    active: bool,
    picture: Entity<BrowserPicture>,
    frame_size: Option<(u32, u32)>,
    viewport: Option<(u32, u32, f64)>,
    resize_task: Option<Task<()>>,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    focus: FocusHandle,
    opened: bool,
    busy: bool,
    action_failure: Option<BrowserAction>,
    pending_url: Option<String>,
    address_editing: bool,
    address_focus: Vec<Subscription>,
    page_focus: Vec<Subscription>,
    inputs: VecDeque<BrowserCommand>,
    stream: Option<Task<()>>,
    stream_ready: Option<tokio::sync::watch::Receiver<Option<u64>>>,
    composition: String,
    selection: PageSelection,
}

// Frame updates invalidate only the picture, not the toolbar, menu or panel tabs.
#[derive(Default)]
struct BrowserPicture {
    frame: Option<Arc<RenderImage>>,
}

impl Render for BrowserPicture {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .when_some(self.frame.clone(), |picture, frame| {
                picture.child(
                    img(frame)
                        .id("browser-frame")
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
            })
    }
}

impl BrowserView {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        // The toolbar paints the placeholder at its actual width; the space
        // keeps a shaped line for the caret even when the address is empty.
        let address = cx.new(|cx| TextInput::new(cx, " ", false, false));
        cx.subscribe(&address, |this: &mut Self, input, event, cx| {
            if *event == InputEvent::Changed {
                this.address_editing = true;
                cx.notify();
            }
            if *event == InputEvent::Submit {
                this.address_editing = false;
                if let Some(url) = resolve_address(input.read(cx).text()) {
                    this.navigate(url, cx);
                }
            }
        })
        .detach();
        Self {
            profile: String::new(),
            controls: Controls::default(),
            menu: false,
            profiles_open: false,
            profiles: Vec::new(),
            loading: false,
            connected: true,
            icon: None,
            session,
            address,
            view: None,
            tab: None,
            closed: false,
            active: true,
            picture: cx.new(|_| BrowserPicture::default()),
            frame_size: None,
            viewport: None,
            resize_task: None,
            bounds: Rc::new(Cell::new(None)),
            focus: cx.focus_handle(),
            opened: false,
            busy: false,
            action_failure: None,
            pending_url: None,
            address_editing: false,
            address_focus: Vec::new(),
            page_focus: Vec::new(),
            inputs: VecDeque::new(),
            stream: None,
            stream_ready: None,
            composition: String::new(),
            selection: PageSelection::default(),
        }
    }

    pub(super) fn with_profile(
        session: Session,
        profile: String,
        controls: Controls,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut browser = Self::new(session, cx);
        browser.profile = profile;
        browser.controls = controls;
        browser
    }

    fn selection_request(&self) -> Option<BrowserSelectionRequest> {
        if !self.active || self.closed {
            return None;
        }
        let view = self.view.as_ref()?;
        let tab = self.tab?;
        let lease = view.input_lease?;
        if self.controls.borrow().get(&self.profile) != Some(&lease)
            || !view
                .tabs
                .iter()
                .any(|entry| entry.id == tab && entry.active)
        {
            return None;
        }
        Some(BrowserSelectionRequest {
            profile: self.profile.clone(),
            session: view.session,
            tab,
            lease,
        })
    }

    pub(super) fn quote_with_shortcut(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        self.focus.is_focused(window) && self.add_selection(cx)
    }

    fn add_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(request) = self.selection_request() else {
            return false;
        };
        if self.selection.pending {
            return true;
        }
        self.selection.generation = self.selection.generation.wrapping_add(1);
        self.selection.pending = true;
        self.selection.notice = None;
        cx.notify();
        self.read_selection(request, true, cx);
        true
    }

    fn read_selection(
        &self,
        request: BrowserSelectionRequest,
        explicit: bool,
        cx: &mut Context<Self>,
    ) {
        let connection = self.session.connection.clone();
        let expected = request.clone();
        let generation = self.selection.generation;
        net::run(
            cx,
            async move {
                connection
                    .browser_selection(request)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .ok_or_else(|| QUOTE_FAILURE.to_owned())
            },
            move |this, result, cx| {
                if this.selection.generation != generation
                    || this.selection_request().as_ref() != Some(&expected)
                {
                    return;
                }
                if explicit {
                    if let Some(text) = this.selection.complete(result.map_err(|_| ())) {
                        cx.emit(BrowserEvent::Quote(text));
                    }
                } else {
                    this.selection.available =
                        matches!(result, Ok(Some(text)) if !text.trim().is_empty());
                }
                cx.notify();
            },
        );
    }

    fn selection_controls(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bounds = self.bounds.get()?;
        if self.selection_request().is_none()
            || !(self.selection.available || self.selection.notice.is_some())
        {
            return None;
        }
        let anchor = self
            .selection
            .anchor
            .unwrap_or_else(|| gpui::point(bounds.left() + px(8.), bounds.top()));
        let left = (anchor.x - bounds.left())
            .max(px(8.))
            .min((bounds.size.width - px(180.)).max(px(8.)));
        let above = anchor.y - bounds.top() - px(34.);
        let top = if above >= px(4.) {
            above
        } else {
            anchor.y - bounds.top() + px(8.)
        };
        let browser = cx.weak_entity();
        Some(
            div()
                .absolute()
                .left(left)
                .top(top.max(px(4.)))
                .flex()
                .flex_col()
                .items_start()
                .gap(px(4.))
                .children(self.selection.available.then(|| {
                    super::markdown::selection_pill_enabled(
                        "Add to chat",
                        icons::CHAT,
                        theme,
                        !self.selection.pending,
                        move |_, _, cx| {
                            let _ = browser.update(cx, |browser, cx| browser.add_selection(cx));
                        },
                    )
                }))
                .children(self.selection.notice.map(|message| {
                    div()
                        .rounded(px(6.))
                        .px(px(8.))
                        .py(px(4.))
                        .bg(theme.raised)
                        .text_size(px(12.))
                        .text_color(theme.danger)
                        .child(message)
                }))
                .into_any_element(),
        )
    }

    pub(super) fn binding(&self) -> (&str, Option<u32>) {
        (&self.profile, self.tab)
    }

    pub(super) fn bind(&mut self, view: BrowserSessionView, tab: u32, cx: &mut Context<Self>) {
        self.tab = Some(tab);
        self.active = false;
        self.accept_view(view, cx);
    }

    pub(super) fn icon(&self) -> Option<Arc<Image>> {
        self.icon.clone()
    }

    fn held_elsewhere(&self) -> bool {
        self.view.as_ref().is_some_and(|view| {
            view.input_owner == BrowserInputOwner::Person
                && view.input_lease.is_some()
                && view.input_lease != self.controls.borrow().get(&self.profile).copied()
        })
    }

    pub(super) fn focus_page(&self, window: &mut Window, cx: &gpui::App) {
        if self.frame_size.is_some() && !self.held_elsewhere() {
            window.focus(&self.focus);
        } else {
            window.focus(&self.address.focus_handle(cx));
        }
    }

    pub(crate) fn focus_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.address_editing = true;
        self.address
            .update(cx, |input, cx| input.select_all_text(cx));
        window.focus(&self.address.focus_handle(cx));
    }

    fn restore_address(&mut self, cx: &mut Context<Self>) {
        let url = self
            .view
            .as_ref()
            .and_then(|view| surface_tab(&view.tabs, self.tab))
            .map(|tab| tab.url.as_str())
            .filter(|url| *url != "about:blank")
            .unwrap_or("");
        self.address.update(cx, |input, cx| {
            if input.text() != url {
                input.set_text(url, cx);
            }
        });
        self.address_editing = false;
        cx.notify();
    }

    pub(crate) fn title(&self) -> &str {
        self.view
            .as_ref()
            .and_then(|view| surface_tab(&view.tabs, self.tab))
            .map(|tab| tab.title.as_str())
            .filter(|title| !title.is_empty() && *title != "about:blank")
            .unwrap_or("Browser")
    }

    pub(crate) fn activate(&mut self, cx: &mut Context<Self>) {
        self.active = true;
        self.schedule_resize(cx);
        if let Some(tab) = self.tab {
            self.input(BrowserCommand::SelectTab { tab }, cx);
            if self.stream.is_none() {
                self.start_stream(cx);
            }
        } else if self.opened {
            self.start(cx);
        }
    }

    pub(crate) fn deactivate(&mut self) {
        self.active = false;
        self.selection.invalidate();
        self.resize_task = None;
        self.stream = None;
        self.stream_ready = None;
    }

    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        self.closed = true;
        self.selection.invalidate();
        self.resize_task = None;
        self.inputs.clear();
        if let Some(tab) = self.tab {
            self.input(BrowserCommand::CloseTab { tab }, cx);
        }
        if !self.busy {
            self.stream = None;
            self.stream_ready = None;
        }
    }

    fn navigate(&mut self, url: String, cx: &mut Context<Self>) {
        self.action_failure = None;
        self.loading = true;
        self.address_editing = false;
        self.address
            .update(cx, |input, cx| input.set_text(&url, cx));
        if self.tab.is_some()
            && self
                .view
                .as_ref()
                .is_some_and(|view| view.phase == BrowserPhase::Running)
        {
            self.input(BrowserCommand::Navigate { url }, cx);
        } else {
            self.pending_url = Some(url);
            self.start(cx);
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if !self.connected {
            self.stream = None;
            self.stream_ready = None;
            self.connected = true;
        }
        self.busy = true;
        let connection = self.session.connection.clone();
        let profile = self.profile.clone();
        net::run(
            cx,
            async move {
                let opened = connection
                    .browser_session(BrowserSessionRequest {
                        profile: profile.clone(),
                        action: BrowserSessionAction::Open,
                    })
                    .await;
                match opened {
                    Ok(Ok(view)) => Ok(Some(view)),
                    // The reply may have been lost. Read the result instead of opening twice.
                    Err(_) | Ok(Err(BrowserError::Busy)) if !profile.is_empty() => Ok(connection
                        .browser_session(BrowserSessionRequest {
                            profile,
                            action: BrowserSessionAction::View,
                        })
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .filter(|view| view.phase == BrowserPhase::Running)),
                    _ => Ok(None),
                }
            },
            |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(Some(view)) => {
                        this.accept_view(view, cx);
                        if !this.closed && this.active {
                            this.start_stream(cx);
                            this.input(BrowserCommand::NewTab { url: None }, cx);
                        } else {
                            this.pending_url = None;
                        }
                    }
                    _ => {
                        if this.pending_url.take().is_some() {
                            this.action_failure = Some(BrowserAction::Input);
                        }
                        this.loading = false;
                        if this.active {
                            this.start_stream(cx);
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    pub(super) fn accept_view(&mut self, view: BrowserSessionView, cx: &mut Context<Self>) {
        if self.profile.is_empty() {
            self.profile = view.profile.clone();
        }
        let same_session = self
            .view
            .as_ref()
            .is_some_and(|known| known.session == view.session);
        if self.view.is_some() && !same_session {
            self.selection.invalidate();
            self.tab = None;
            self.inputs.clear();
        }
        if let Some(tab) = view.created_tab {
            self.tab = Some(tab);
        }
        if same_session
            && view.created_tab.is_none()
            && self.view.as_ref().unwrap().revision >= view.revision
        {
            return;
        }
        // A newer push view may already include the new tab, but not the reply's binding.
        let view = self
            .view
            .as_ref()
            .filter(|known| same_session && known.revision > view.revision)
            .cloned()
            .unwrap_or(view);
        if !self.address_editing {
            if let Some(tab) = surface_tab(&view.tabs, self.tab) {
                let url = if tab.url == "about:blank" {
                    ""
                } else {
                    &tab.url
                };
                self.address.update(cx, |input, cx| {
                    if input.text() != url {
                        input.set_text(url, cx);
                    }
                });
            }
        }
        self.loading |= surface_tab(&view.tabs, self.tab).is_some_and(|tab| tab.loading);
        self.icon = surface_tab(&view.tabs, self.tab)
            .and_then(|tab| tab.icon.as_deref())
            .and_then(site_icon);
        let mut view = view;
        view.created_tab = None;
        cx.emit(BrowserEvent::View(view.clone()));
        self.view = Some(view);
        cx.notify();
    }

    fn start_stream(&mut self, cx: &mut Context<Self>) {
        if self.stream.is_some() || self.closed {
            return;
        }
        let (ready, waiting) = tokio::sync::watch::channel(None);
        self.stream_ready = Some(waiting);
        let connection = self.session.connection.clone();
        let profile = self.profile.clone();
        let svg_renderer = cx.svg_renderer().clone();
        self.stream = Some(cx.spawn(async move |this, cx| {
            let mut readiness = Some(ready);
            let mut retry_in = Duration::from_millis(500);
            loop {
                let ready = if let Some(ready) = readiness.take() {
                    ready
                } else {
                    let (ready, waiting) = tokio::sync::watch::channel(None);
                    if this
                        .update(cx, |this, _| this.stream_ready = Some(waiting))
                        .is_err()
                    {
                        return;
                    }
                    ready
                };
                let connection = connection.clone();
                let profile = profile.clone();
                let svg_renderer = svg_renderer.clone();
                let (mut sender, mut receiver) = futures_channel::mpsc::channel(4);
                let Ok(work) = this.update(cx, |_, cx| {
                    net::spawn(cx, async move {
                        let Ok(mut events) =
                            connection.browser_session_stream(profile.clone()).await
                        else {
                            // The browser may really have ended, rather than just the connection.
                            if let Ok(Ok(view)) = connection
                                .browser_session(BrowserSessionRequest {
                                    profile,
                                    action: BrowserSessionAction::View,
                                })
                                .await
                            {
                                let _ = sender
                                    .send((false, BrowserStreamEvent::Status { view }, None))
                                    .await;
                            }
                            return;
                        };
                        let mut audio = None;
                        let mut audio_retry = tokio::time::Instant::now();
                        while let Ok(Ok(Some(event))) =
                            tokio::time::timeout(Duration::from_secs(20), events.next()).await
                        {
                            if matches!(event, BrowserStreamEvent::Ended { .. }) {
                                let _ = sender.send((false, event, None)).await;
                                break;
                            }
                            if let BrowserStreamEvent::Sound { data } = &event {
                                if tokio::time::Instant::now() >= audio_retry
                                    && play_audio(&mut audio, data).await.is_err()
                                {
                                    audio = None;
                                    audio_retry =
                                        tokio::time::Instant::now() + Duration::from_secs(1);
                                }
                                continue;
                            }
                            let picture = if let BrowserStreamEvent::Frame { data, .. } = &event {
                                let Some(picture) = STANDARD.decode(data).ok().and_then(|bytes| {
                                    Image::from_bytes(ImageFormat::Jpeg, bytes)
                                        .to_image_data(svg_renderer.clone())
                                        .ok()
                                }) else {
                                    continue;
                                };
                                Some(picture)
                            } else {
                                None
                            };
                            if sender.send((true, event, picture)).await.is_err() {
                                return;
                            }
                        }
                    })
                }) else {
                    return;
                };
                // Each attempt gets its own readiness gate. An input waiting for this
                // attempt never follows it to the next connection.
                let mut attached = false;
                while let Some((watching, event, picture)) = receiver.next().await {
                    let started = match &event {
                        BrowserStreamEvent::Status { view }
                            if watching && view.phase == BrowserPhase::Running =>
                        {
                            Some(view.session)
                        }
                        _ => None,
                    };
                    if this
                        .update(cx, |this, cx| {
                            match event {
                                BrowserStreamEvent::Ended { .. } => {
                                    // Status (or the read on reattach) supplies the actual state.
                                }
                                BrowserStreamEvent::Status { view }
                                    if view.phase == BrowserPhase::Ended =>
                                {
                                    // Keep the last tabs and picture when the browser has gone away.
                                    if let Some(known) = &mut this.view {
                                        known.phase = BrowserPhase::Ended;
                                    }
                                    this.loading = false;
                                    cx.notify();
                                }
                                BrowserStreamEvent::Status { view } => {
                                    this.accept_view(view, cx);
                                }
                                BrowserStreamEvent::Frame {
                                    width, height, tab, ..
                                } => {
                                    if this.tab == Some(tab)
                                        && this
                                            .view
                                            .as_ref()
                                            .and_then(|view| surface_tab(&view.tabs, this.tab))
                                            .is_some_and(|tab| {
                                                !tab.url.is_empty() && tab.url != "about:blank"
                                            })
                                    {
                                        this.show_frame(picture.unwrap(), (width, height), cx);
                                    }
                                }
                                _ => {}
                            }
                        })
                        .is_err()
                    {
                        return;
                    }
                    if let Some(started) = started {
                        if attached && *ready.borrow() == Some(started) {
                            continue;
                        }
                        attached = true;
                        let _ = this.update(cx, |this, cx| {
                            this.connected = true;
                            cx.notify();
                        });
                        ready.send_replace(Some(started));
                    }
                }
                work.await;
                ready.send_replace(None);
                drop(ready);
                if this
                    .update(cx, |this, cx| {
                        this.connected = false;
                        this.inputs.clear();
                        this.pending_url = None;
                        this.loading = false;
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
                if attached {
                    retry_in = Duration::from_millis(500);
                }
                cx.background_executor().timer(retry_in).await;
                retry_in = (retry_in * 2).min(Duration::from_secs(30));
            }
        }));
    }

    fn page_has_keyboard(&mut self, focused: bool, cx: &mut Context<Self>) {
        let held = self.controls.borrow().get(&self.profile).copied();
        if held.is_some()
            && self
                .view
                .as_ref()
                .is_some_and(|view| view.input_lease == held)
        {
            self.input(BrowserCommand::Focus { focused }, cx);
        }
    }

    fn input(&mut self, command: BrowserCommand, cx: &mut Context<Self>) {
        let user_input = !matches!(
            &command,
            BrowserCommand::Resize { .. }
                | BrowserCommand::Focus { .. }
                | BrowserCommand::SelectTab { .. }
                | BrowserCommand::CloseTab { .. }
                | BrowserCommand::NewTab { url: None }
        );
        let probe_selection = matches!(
            &command,
            BrowserCommand::ClickAt { .. } | BrowserCommand::Press { .. }
        );
        if user_input {
            self.selection.invalidate();
            self.action_failure = None;
        }
        if command.validate().is_err() {
            self.input_not_sent(user_input, cx);
            return;
        }
        if !self.connected && self.stream.is_some() {
            self.loading = false;
            cx.notify();
            return;
        }
        if self.busy {
            if self.inputs.len() < 128 {
                self.inputs.push_back(command);
            } else {
                self.input_not_sent(user_input, cx);
            }
            return;
        }
        let Some(view) = self.view.as_ref() else {
            return;
        };
        if self.held_elsewhere() {
            return;
        }
        if view.input_lease.is_none()
            && view.agent_grant == BrowserGrant::Full
            && !matches!(command, BrowserCommand::NewTab { .. })
        {
            self.input_not_sent(user_input, cx);
            return;
        }
        let lease = self
            .controls
            .borrow()
            .get(&self.profile)
            .copied()
            .filter(|lease| Some(*lease) == view.input_lease);
        let tab = self.tab;
        if tab.is_none() && !matches!(command, BrowserCommand::NewTab { .. }) {
            self.input_not_sent(user_input, cx);
            return;
        }
        let session = view.session;
        if self.stream.is_none() {
            self.start_stream(cx);
        }
        let Some(ready) = self.stream_ready.clone() else {
            return;
        };
        let connection = self.session.connection.clone();
        let profile = self.profile.clone();
        self.loading |= navigates(&command);
        self.busy = true;
        net::run(
            cx,
            async move {
                if !wait_for_stream(ready, Some(session)).await {
                    return Ok(None);
                }
                let lease = match lease {
                    Some(lease) => lease,
                    None => connection
                        .browser_session(BrowserSessionRequest {
                            profile: profile.clone(),
                            action: BrowserSessionAction::Control {
                                control: BrowserControl::Take,
                            },
                        })
                        .await
                        .map_err(|e| e.to_string())?
                        .map_err(|e| e.to_string())?
                        .input_lease
                        .ok_or_else(|| "Couldn't take browser control.".to_owned())?,
                };
                if let Some(tab) = tab {
                    if !matches!(
                        command,
                        BrowserCommand::SelectTab { .. } | BrowserCommand::CloseTab { .. }
                    ) {
                        connection
                            .browser_session(BrowserSessionRequest {
                                profile: profile.clone(),
                                action: BrowserSessionAction::Input {
                                    lease,
                                    command: BrowserCommand::SelectTab { tab },
                                },
                            })
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| e.to_string())?;
                    }
                }
                connection
                    .browser_session(BrowserSessionRequest {
                        profile,
                        action: BrowserSessionAction::Input { lease, command },
                    })
                    .await
                    .map_err(|e| e.to_string())?
                    .map(Some)
                    .map_err(|e| e.to_string())
            },
            move |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(Some(view)) => {
                        if let Some(lease) = view.input_lease {
                            this.controls
                                .borrow_mut()
                                .insert(this.profile.clone(), lease);
                        }
                        let created = view.created_tab;
                        this.accept_view(view, cx);
                        if this.closed {
                            if created.is_some() {
                                this.close(cx);
                            } else {
                                this.stream = None;
                                this.stream_ready = None;
                            }
                        } else if this.tab.is_some() && this.pending_url.is_some() {
                            let url = this.pending_url.take().unwrap();
                            this.input(BrowserCommand::Navigate { url }, cx);
                        } else if let Some(command) = this.inputs.pop_front() {
                            this.input(command, cx);
                        } else if probe_selection {
                            if let Some(request) = this.selection_request() {
                                this.read_selection(request, false, cx);
                            }
                        }
                    }
                    result => {
                        this.inputs.clear();
                        let pending_url = this.pending_url.take().is_some();
                        if this.closed {
                            this.stream = None;
                            this.stream_ready = None;
                        }
                        this.input_not_sent(result.is_err() && (user_input || pending_url), cx);
                    }
                }
                cx.notify();
            },
        );
    }

    fn input_not_sent(&mut self, show: bool, cx: &mut Context<Self>) {
        if show {
            self.loading = false;
            self.action_failure = Some(BrowserAction::Input);
        }
        cx.notify();
    }

    fn take_control(&mut self, cx: &mut Context<Self>) {
        if self.busy || (!self.connected && self.stream.is_some()) {
            return;
        }
        if self.stream.is_none() {
            self.start_stream(cx);
        }
        let Some(ready) = self.stream_ready.clone() else {
            return;
        };
        self.action_failure = None;
        self.busy = true;
        let connection = self.session.connection.clone();
        let profile = self.profile.clone();
        net::run(
            cx,
            async move {
                if !wait_for_stream(ready, None).await {
                    return Ok(None);
                }
                connection
                    .browser_session(BrowserSessionRequest {
                        profile,
                        action: BrowserSessionAction::Control {
                            control: BrowserControl::Take,
                        },
                    })
                    .await
                    .map_err(|e| e.to_string())?
                    .map(Some)
                    .map_err(|e| e.to_string())
            },
            Self::control_finished,
        );
    }

    fn control_finished(
        &mut self,
        result: Result<Option<BrowserSessionView>, String>,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        match result {
            Ok(Some(view)) => {
                if let Some(lease) = view.input_lease {
                    self.controls
                        .borrow_mut()
                        .insert(self.profile.clone(), lease);
                    self.accept_view(view, cx);
                    if let Some(tab) = self.tab {
                        self.input(BrowserCommand::SelectTab { tab }, cx);
                    } else {
                        self.start(cx);
                    }
                } else {
                    self.action_failure = Some(BrowserAction::Control);
                }
            }
            Ok(None) => {}
            Err(_) => self.action_failure = Some(BrowserAction::Control),
        }
        cx.notify();
    }

    fn set_grant(&mut self, grant: BrowserGrant, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.action_failure = None;
        self.busy = true;
        let connection = self.session.connection.clone();
        let profile = self.profile.clone();
        net::run(
            cx,
            async move {
                connection
                    .set_browser_grant(profile, grant)
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())
            },
            |this, result, cx| {
                this.busy = false;
                this.grant_finished(result);
                cx.notify();
            },
        );
    }

    fn grant_finished(&mut self, result: Result<BrowserGrant, String>) {
        match result {
            Ok(grant) => {
                if let Some(view) = &mut self.view {
                    view.agent_grant = grant;
                }
            }
            Err(_) => self.action_failure = Some(BrowserAction::Grant),
        }
    }

    fn dismiss_menu_failure(&mut self) {
        if matches!(
            self.action_failure,
            Some(BrowserAction::Grant | BrowserAction::Control)
        ) {
            self.action_failure = None;
        }
    }

    fn action_message(&self, action: BrowserAction, theme: Theme) -> Option<gpui::Div> {
        (self.action_failure == Some(action)).then(|| {
            div()
                .text_size(px(12.))
                .text_color(theme.danger)
                .child(action.message())
        })
    }

    fn load_profiles(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        net::run(
            cx,
            async move {
                connection
                    .browser_profiles()
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .map(|roster| roster.profiles)
                    .ok_or_else(String::new)
            },
            |this, result, cx| {
                if let Ok(profiles) = result {
                    this.profiles = profiles;
                    cx.notify();
                }
            },
        );
    }

    fn preferences(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let trigger = div()
            .id("browser-settings")
            .size(px(30.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(self.menu, |button| button.bg(theme.hover))
            .hover(move |s| s.bg(theme.hover))
            .child(icons::icon(icons::MORE, px(16.), theme.secondary))
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu = !this.menu;
                if this.menu {
                    this.load_profiles(cx);
                } else {
                    this.dismiss_menu_failure();
                }
                cx.notify();
            }));
        let menu = self.menu.then(|| {
            let mut profile = div().flex().flex_col().gap(px(2.)).child(
                div()
                    .id("browser-profile")
                    .w(px(120.))
                    .h(px(30.))
                    .px(px(6.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(theme.line)
                    .bg(theme.content)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        self.profiles
                            .iter()
                            .find(|entry| entry.id == self.profile)
                            .map(|entry| profile_label(&entry.name))
                            .unwrap_or_else(|| {
                                if self.profile == DEFAULT_PROFILE {
                                    "Sandbox".into()
                                } else {
                                    "Profile".into()
                                }
                            }),
                    )
                    .child(icons::icon(icons::CHEVRON_DOWN, px(12.), theme.secondary))
                    .when(!self.busy, |row| {
                        row.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                            this.profiles_open = !this.profiles_open;
                            cx.notify();
                        }))
                    }),
            );
            if self.profiles_open {
                let options = self
                    .profiles
                    .iter()
                    .map(|entry| (entry.id.clone(), profile_label(&entry.name)))
                    .chain(std::iter::once((
                        DEFAULT_PROFILE.to_owned(),
                        "Sandbox".into(),
                    )));
                let mut picker = div()
                    .id("browser-saved-profile-options")
                    .max_h(px(240.))
                    .overflow_y_scroll();
                for (id, name) in options {
                    picker = picker.child(
                        div()
                            .id(gpui::SharedString::from(id.clone()))
                            .h(px(30.))
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .rounded(px(4.))
                            .when(id == self.profile, |row| row.bg(theme.selected))
                            .hover(move |s| s.bg(theme.hover))
                            .cursor_pointer()
                            .child(name)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = false;
                                this.profiles_open = false;
                                if id != this.profile {
                                    cx.emit(BrowserEvent::Profile(id.clone()));
                                }
                                cx.notify();
                            })),
                    );
                }
                profile = profile.child(picker);
            }
            let mut grants = div()
                .flex()
                .rounded(px(6.))
                .border_1()
                .border_color(theme.line)
                .overflow_hidden();
            for (index, (grant, label)) in [
                (BrowserGrant::None, "Off"),
                (BrowserGrant::ReadOnly, "Watch"),
                (BrowserGrant::Full, "Use"),
            ]
            .into_iter()
            .enumerate()
            {
                grants = grants.child(
                    div()
                        .id(("browser-grant", index))
                        .h(px(30.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .when(index > 0, |button| {
                            button.border_l_1().border_color(theme.line)
                        })
                        .when(
                            self.view
                                .as_ref()
                                .is_some_and(|view| view.agent_grant == grant),
                            |button| button.bg(theme.selected),
                        )
                        .when(!self.busy && self.view.is_some(), |button| {
                            button
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.hover))
                                .active(move |s| s.bg(theme.hover))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.set_grant(grant, cx)),
                                )
                        })
                        .child(label),
                );
            }
            let mut menu = crate::dropdown::surface(theme)
                .w(px(272.))
                .gap(px(10.))
                .text_size(px(12.))
                .text_color(theme.secondary)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .min_h(px(30.))
                        .child("Profile")
                        .child(profile),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .min_h(px(30.))
                        .child("Agent access")
                        .child(grants),
                )
                .children(self.action_message(BrowserAction::Grant, theme));
            if self.view.as_ref().is_some_and(|view| {
                view.phase == BrowserPhase::Running
                    && (view.input_owner == BrowserInputOwner::Agent || self.held_elsewhere())
            }) {
                menu = menu
                    .child(
                        div()
                            .id("browser-take-control")
                            .hover(move |s| s.bg(theme.hover))
                            .active(move |s| s.bg(theme.hover))
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .border_1()
                            .border_color(theme.line)
                            .rounded(px(4.))
                            .cursor_pointer()
                            .child("Take control")
                            .on_click(cx.listener(|this, _, _, cx| this.take_control(cx))),
                    )
                    .children(self.action_message(BrowserAction::Control, theme));
            }
            if !self.connected
                || self
                    .view
                    .as_ref()
                    .is_some_and(|view| view.phase == BrowserPhase::Ended)
            {
                menu = menu.child(
                    div()
                        .id("browser-reconnect")
                        .hover(move |s| s.bg(theme.hover))
                        .active(move |s| s.bg(theme.hover))
                        .h(px(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_1()
                        .border_color(theme.line)
                        .rounded(px(4.))
                        .cursor_pointer()
                        .child(if !self.connected {
                            "Reconnect"
                        } else {
                            "Refresh"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this
                                .view
                                .as_ref()
                                .is_none_or(|view| view.phase == BrowserPhase::Ended)
                            {
                                this.start(cx);
                            } else {
                                // The explicit retry can skip the automatic retry delay.
                                this.stream = None;
                                this.start_stream(cx);
                            }
                            cx.notify();
                        })),
                );
            }
            menu.into_any_element()
        });
        crate::dropdown::floating(
            trigger,
            menu,
            crate::dropdown::Placement::Below { end: true },
            px(6.),
            cx.listener(|this, _, _, cx| {
                this.menu = false;
                this.profiles_open = false;
                this.dismiss_menu_failure();
                cx.notify();
            }),
        )
    }

    fn button(
        &self,
        id: &'static str,
        icon: &'static str,
        command: BrowserCommand,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let enabled = !self.busy
            && !self.held_elsewhere()
            && self.view.as_ref().is_some_and(|view| {
                view.phase == BrowserPhase::Running && surface_tab(&view.tabs, self.tab).is_some()
            });
        div()
            .id(id)
            .size(px(30.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .text_color(theme.secondary)
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.input(command.clone(), cx)
                    }))
            })
            .child(icons::icon(
                icon,
                px(16.),
                if enabled {
                    theme.secondary
                } else {
                    theme.muted
                },
            ))
            .into_any_element()
    }

    fn show_frame(&mut self, frame: Arc<RenderImage>, size: (u32, u32), cx: &mut Context<Self>) {
        let first = self.frame_size.is_none();
        let loading = self.loading;
        self.frame_size = Some(size);
        self.loading = false;
        self.picture.update(cx, |picture, cx| {
            picture.frame = Some(frame);
            cx.notify();
        });
        if first || loading {
            cx.notify();
        }
    }

    fn measure_viewport(&mut self, bounds: Bounds<Pixels>, scale: f64, cx: &mut Context<Self>) {
        let width = f32::from(bounds.size.width);
        let height = f32::from(bounds.size.height);
        if width <= 0. || height <= 0. {
            return;
        }
        let viewport = (
            (width.round() as u32).clamp(MIN_VIEWPORT_WIDTH, MAX_VIEWPORT_WIDTH),
            (height.round() as u32).clamp(MIN_VIEWPORT_HEIGHT, MAX_VIEWPORT_HEIGHT),
            scale.clamp(1., 4.),
        );
        if self.viewport != Some(viewport) {
            self.viewport = Some(viewport);
            self.schedule_resize(cx);
        }
    }

    fn schedule_resize(&mut self, cx: &mut Context<Self>) {
        if self.viewport.is_none() || !self.active || self.closed {
            return;
        }
        self.resize_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(120))
                .await;
            let waiting = this.update(cx, |this, cx| {
                if this.busy || this.view.is_none() {
                    return true;
                }
                this.resize(cx);
                false
            });
            if !matches!(waiting, Ok(true)) {
                break;
            }
        }));
    }

    fn resize(&mut self, cx: &mut Context<Self>) {
        let Some((width, height, device_scale_factor)) = self.viewport else {
            return;
        };
        if !self.active || self.closed || self.held_elsewhere() {
            return;
        }
        let lease = self
            .controls
            .borrow()
            .get(&self.profile)
            .copied()
            .filter(|lease| {
                self.view
                    .as_ref()
                    .is_some_and(|view| view.input_lease == Some(*lease))
            });
        if lease.is_some() {
            self.input(
                BrowserCommand::Resize {
                    width,
                    height,
                    device_scale_factor,
                },
                cx,
            );
        } else {
            let connection = self.session.connection.clone();
            let profile = self.profile.clone();
            net::run(
                cx,
                async move {
                    connection
                        .browser_session(BrowserSessionRequest {
                            profile,
                            action: BrowserSessionAction::Resize {
                                width,
                                height,
                                device_scale_factor,
                            },
                        })
                        .await
                        .map_err(|e| e.to_string())?
                        .map_err(|e| e.to_string())
                },
                |this, result, cx| {
                    if let Ok(view) = result {
                        this.accept_view(view, cx);
                    }
                },
            );
        }
    }

    fn page_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if app_key(event) || self.held_elsewhere() || key.key == "tab" {
            return;
        }
        let command = if key.modifiers.control && key.key == "v" {
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .map(|text| BrowserCommand::Type { text })
        } else {
            None
        };
        // Printable text goes through the platform input method, including composed text.
        if command.is_none()
            && !key.modifiers.control
            && !key.modifiers.alt
            && !key.modifiers.platform
            && (key.key_char.as_ref().is_some_and(|text| !text.is_empty())
                || !self.composition.is_empty())
        {
            return;
        }
        let command = command.unwrap_or_else(|| {
            let name = match key.key.as_str() {
                "enter" => "Enter",
                "backspace" => "Backspace",
                "tab" => "Tab",
                "escape" => "Escape",
                "left" => "ArrowLeft",
                "right" => "ArrowRight",
                "up" => "ArrowUp",
                "down" => "ArrowDown",
                "delete" => "Delete",
                "home" => "Home",
                "end" => "End",
                "pageup" => "PageUp",
                "pagedown" => "PageDown",
                "f5" => "F5",
                other => other,
            };
            let mut parts = Vec::new();
            if key.modifiers.control {
                parts.push("Control");
            }
            if key.modifiers.platform {
                parts.push("Meta");
            }
            if key.modifiers.alt {
                parts.push("Alt");
            }
            if key.modifiers.shift {
                parts.push("Shift");
            }
            parts.push(name);
            BrowserCommand::Press {
                key: parts.join("+"),
            }
        });
        self.input(command, cx);
        cx.stop_propagation();
    }
}

impl Render for BrowserView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if !self.opened {
            self.opened = true;
            let focus = self.address.focus_handle(cx);
            self.address_focus
                .push(cx.on_focus(&focus, window, |this, _, cx| {
                    this.address_editing = true;
                    this.address
                        .update(cx, |input, cx| input.select_all_text(cx));
                    cx.notify();
                }));
            self.address_focus
                .push(cx.on_blur(&focus, window, |this, _, cx| {
                    // Submit already replaced the address with the requested URL.
                    if this.address_editing {
                        this.restore_address(cx);
                    }
                }));
            // The page shows a caret only while its view has the keyboard, as in a browser.
            let page = self.focus.clone();
            self.page_focus
                .push(cx.on_focus(&page, window, |this, _, cx| {
                    this.page_has_keyboard(true, cx)
                }));
            self.page_focus
                .push(cx.on_blur(&page, window, |this, _, cx| {
                    this.page_has_keyboard(false, cx)
                }));
            self.focus_address(window, cx);
            if self.tab.is_none() {
                self.start(cx);
            }
        }
        let toolbar = div()
            .flex_none()
            .min_h(px(40.))
            .pl(px(7.))
            .pr(px(76.))
            .flex()
            .items_center()
            .gap(px(2.))
            .bg(theme.content)
            .border_b_1()
            .border_color(theme.line)
            .child(self.button(
                "browser-back",
                icons::SET_BACK,
                BrowserCommand::Press {
                    key: "Alt+ArrowLeft".into(),
                },
                theme,
                cx,
            ))
            .child(self.button(
                "browser-forward",
                icons::FORWARD,
                BrowserCommand::Press {
                    key: "Alt+ArrowRight".into(),
                },
                theme,
                cx,
            ))
            .child(self.button(
                "browser-reload",
                icons::RELOAD,
                BrowserCommand::Press { key: "F5".into() },
                theme,
                cx,
            ))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .mx(px(5.))
                    .child(
                        div()
                            .h(px(29.))
                            .px(px(11.))
                            .text_size(px(11.7))
                            .rounded_full()
                            .border_1()
                            .border_color(if self.address.focus_handle(cx).is_focused(window) {
                                theme.accent
                            } else {
                                gpui::transparent_black()
                            })
                            .bg(theme.bg)
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(icons::icon(icons::SEARCH, px(14.), theme.muted))
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_w_0()
                                    .when(self.address.read(cx).text().is_empty(), |field| {
                                        field.child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .single_line()
                                                .text_color(theme.muted)
                                                .child("Search or enter address"),
                                        )
                                    })
                                    .child(self.address.clone()),
                            )
                            .capture_key_down(cx.listener(
                                |this, event: &KeyDownEvent, window, cx| {
                                    if event.keystroke.key == "escape" {
                                        this.restore_address(cx);
                                        window.focus(&this.focus);
                                        cx.stop_propagation();
                                    } else if event.keystroke.key == "enter" {
                                        let url = resolve_address(this.address.read(cx).text());
                                        this.address_editing = false;
                                        if let Some(url) = url {
                                            this.navigate(url, cx);
                                        }
                                        window.focus(&this.focus);
                                        cx.stop_propagation();
                                    }
                                },
                            )),
                    )
                    .children(
                        self.action_message(BrowserAction::Input, theme)
                            .map(|line| {
                                gpui::deferred(
                                    line.absolute()
                                        .top(px(34.))
                                        .left_0()
                                        .w_full()
                                        .px(px(11.))
                                        .py(px(4.))
                                        .bg(theme.content),
                                )
                            }),
                    ),
            )
            .child(self.preferences(theme, cx));
        let body = if self.held_elsewhere() {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .text_color(theme.secondary)
                .child("Another Kanto window is using this browser.")
                .child(
                    div()
                        .id("browser-use-here")
                        .hover(move |s| s.bg(theme.hover))
                        .active(move |s| s.bg(theme.hover))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(theme.line)
                        .bg(theme.raised)
                        .cursor_pointer()
                        .child("Use here")
                        .on_click(cx.listener(|this, _, _, cx| this.take_control(cx))),
                )
                .children(
                    (!self.menu)
                        .then(|| self.action_message(BrowserAction::Control, theme))
                        .flatten(),
                )
                .into_any_element()
        } else if self.frame_size.is_some() {
            let bounds = self.bounds.clone();
            let input = cx.entity();
            let focus = self.focus.clone();
            div()
                .id("browser-page")
                .relative()
                .flex_1()
                .min_h_0()
                .track_focus(&self.focus)
                .child(self.picture.clone())
                .child(
                    canvas(
                        move |rect, _, _| bounds.set(Some(rect)),
                        move |rect, _, window, cx| {
                            window.handle_input(
                                &focus,
                                ElementInputHandler::new(rect, input.clone()),
                                cx,
                            );
                        },
                    )
                    .absolute()
                    .size_full(),
                )
                .when(!self.composition.is_empty(), |page| {
                    page.child(
                        div()
                            .absolute()
                            .bottom(px(8.))
                            .left(px(8.))
                            .px(px(8.))
                            .py(px(4.))
                            .bg(theme.raised)
                            .text_color(theme.text)
                            .child(self.composition.clone()),
                    )
                })
                .children(self.selection_controls(theme, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, window, cx| {
                        window.focus(&this.focus);
                        if let (Some(bounds), Some(size)) = (this.bounds.get(), this.frame_size) {
                            if let Some((x, y)) = page_point(bounds, size, event.position) {
                                this.selection.anchor = Some(event.position);
                                this.input(BrowserCommand::ClickAt { x, y }, cx);
                            }
                        }
                    }),
                )
                .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                    let delta = event.delta.pixel_delta(px(20.));
                    this.input(
                        BrowserCommand::Wheel {
                            dx: (-f32::from(delta.x)) as i64,
                            dy: (-f32::from(delta.y)) as i64,
                        },
                        cx,
                    );
                }))
                .on_key_down(
                    cx.listener(|this, event: &KeyDownEvent, _, cx| this.page_key(event, cx)),
                )
                .into_any_element()
        } else {
            let mut tiles = div()
                .flex_1()
                .min_h_0()
                .pt(px(50.))
                .flex()
                .justify_center()
                .items_start()
                .gap(px(4.));
            for (index, (label, url)) in [
                ("Google", "https://www.google.com"),
                ("Wikipedia", "https://en.wikipedia.org"),
                ("GitHub", "https://github.com"),
                ("YouTube", "https://www.youtube.com"),
            ]
            .into_iter()
            .enumerate()
            {
                tiles = tiles.child(
                    div()
                        .id(("browser-shortcut", index))
                        .w(px(76.))
                        .pt(px(9.))
                        .pb(px(7.))
                        .rounded(px(9.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.hover))
                        .child(
                            div()
                                .size(px(40.))
                                .rounded_full()
                                .bg(theme.content)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(shortcut_icon(index, theme)),
                        )
                        .child(
                            div()
                                .text_size(px(10.8))
                                .text_color(theme.secondary)
                                .child(label),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.navigate(url.into(), cx);
                            window.focus(&this.focus);
                        })),
                );
            }
            tiles.into_any_element()
        };
        let bounds = self.bounds.clone();
        let browser = cx.weak_entity();
        div()
            .size_full()
            .bg(theme.bg)
            .text_size(px(13.))
            .flex()
            .flex_col()
            .child(toolbar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(body)
                    .child(
                        canvas(
                            move |rect, window, cx| {
                                bounds.set(Some(rect));
                                let browser = browser.clone();
                                let scale = window.scale_factor() as f64;
                                cx.defer(move |cx| {
                                    browser
                                        .update(cx, |browser, cx| {
                                            browser.measure_viewport(rect, scale, cx);
                                        })
                                        .ok();
                                });
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .when(self.loading && !self.held_elsewhere(), |surface| {
                        use gpui::AnimationExt;
                        surface.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .w_full()
                                .h(px(3.))
                                .bg(theme.line)
                                .child({
                                    let bar = div().h_full().w_full().bg(theme.accent);
                                    if let Some(animation) = loading_animation(theme.motion) {
                                        bar.w_1_3()
                                            .with_animation(
                                                "browser-loading",
                                                animation,
                                                |bar, progress| {
                                                    bar.relative().left(gpui::relative(progress))
                                                },
                                            )
                                            .into_any_element()
                                    } else {
                                        bar.into_any_element()
                                    }
                                }),
                        )
                    }),
            )
    }
}

fn loading_animation(motion: bool) -> Option<gpui::Animation> {
    motion.then(|| gpui::Animation::new(std::time::Duration::from_millis(1200)).repeat())
}

/// Page input leaves the same editable shortcuts with the app as the web viewer.
pub(super) fn app_key(event: &KeyDownEvent) -> bool {
    crate::settings::resolve_shortcut(
        event,
        kanto_frontend_shared::commands::shortcuts::ShortcutContext {
            editable: true,
            ..Default::default()
        },
    ) != kanto_client::shortcut_bindings::Resolution::Pass
}

async fn wait_for_stream(
    mut ready: tokio::sync::watch::Receiver<Option<u64>>,
    session: Option<u64>,
) -> bool {
    let started = ready
        .wait_for(Option::is_some)
        .await
        .ok()
        .and_then(|started| *started);
    started.is_some() && (session.is_none() || session == started) && ready.has_changed().is_ok()
}

fn navigates(command: &BrowserCommand) -> bool {
    matches!(
        command,
        BrowserCommand::Navigate { .. } | BrowserCommand::NewTab { url: Some(_) }
    ) || matches!(command, BrowserCommand::Press { key } if matches!(key.as_str(), "F5" | "Alt+ArrowLeft" | "Alt+ArrowRight"))
}

fn site_icon(source: &str) -> Option<Arc<Image>> {
    let (header, data) = source.split_once(',')?;
    let format = match header {
        "data:image/png;base64" => ImageFormat::Png,
        "data:image/jpeg;base64" => ImageFormat::Jpeg,
        "data:image/webp;base64" => ImageFormat::Webp,
        "data:image/gif;base64" => ImageFormat::Gif,
        _ => return None,
    };
    Some(Arc::new(Image::from_bytes(
        format,
        STANDARD.decode(data).ok()?,
    )))
}

fn shortcut_icon(index: usize, theme: Theme) -> AnyElement {
    let mark = match index {
        0 => icons::icon(icons::SEARCH, px(15.), gpui::rgb(0x006ac3).into()).into_any_element(),
        1 => div()
            .text_color(gpui::rgb(0x111111))
            .text_size(px(16.))
            .font_family("serif")
            .child("W")
            .into_any_element(),
        2 => icons::icon(icons::GITHUB, px(18.), gpui::rgb(0x111111).into()).into_any_element(),
        _ => icons::icon(icons::YOUTUBE, px(18.), gpui::rgb(0xff0033).into()).into_any_element(),
    };
    div()
        .size(px(20.))
        .rounded(px(4.))
        .bg(gpui::rgb(0xffffff))
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme.text)
        .child(mark)
        .into_any_element()
}

// The runtime streams 48 kHz stereo PCM. paplay also works with PipeWire's Pulse server.
async fn play_audio(output: &mut Option<tokio::process::Child>, data: &str) -> Result<(), ()> {
    if data.len() > MAX_SOUND_DATA {
        return Ok(());
    }
    let Ok(bytes) = STANDARD.decode(data) else {
        return Ok(());
    };
    if bytes.len() % 4 != 0 {
        return Ok(());
    }
    if output.is_none() {
        *output = Some(
            tokio::process::Command::new("paplay")
                .args([
                    "--raw",
                    "--format=s16le",
                    "--rate=48000",
                    "--channels=2",
                    "--client-name=Kanto Browser",
                ])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(|_| ())?,
        );
    }
    let stdin = output
        .as_mut()
        .and_then(|child| child.stdin.as_mut())
        .ok_or(())?;
    tokio::time::timeout(Duration::from_secs(1), stdin.write_all(&bytes))
        .await
        .map_err(|_| ())?
        .map_err(|_| ())
}

impl EntityInputHandler for BrowserView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        *actual = Some(0..self.composition.encode_utf16().count());
        Some(self.composition.clone())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.composition.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.composition.is_empty()).then(|| 0..self.composition.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composition.clear();
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composition.clear();
        if !text.is_empty() {
            self.input(BrowserCommand::Type { text: text.into() }, cx);
        }
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composition = text.into();
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.bounds.get()
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

fn surface_tab(tabs: &[BrowserTab], id: Option<u32>) -> Option<&BrowserTab> {
    tabs.iter().find(|tab| Some(tab.id) == id)
}

fn resolve_address(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_URL {
        return None;
    }
    if text.starts_with("https://") || text.starts_with("http://") {
        Some(text.into())
    } else if text.contains("://") {
        None
    } else if !text.contains(char::is_whitespace)
        && (text
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default()
            .contains('.')
            || text.starts_with("localhost"))
    {
        let hostname = text
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default()
            .split(':')
            .next()
            .unwrap_or_default();
        let scheme = if hostname.eq_ignore_ascii_case("localhost")
            || hostname.parse::<std::net::Ipv4Addr>().is_ok()
        {
            "http"
        } else {
            "https"
        };
        Some(format!("{scheme}://{text}"))
    } else {
        let query: String = text
            .bytes()
            .map(|byte| {
                if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                    (byte as char).to_string()
                } else {
                    format!("%{byte:02X}")
                }
            })
            .collect();
        Some(format!("https://www.google.com/search?q={query}"))
    }
}

fn page_point(
    bounds: Bounds<Pixels>,
    (width, height): (u32, u32),
    point: gpui::Point<Pixels>,
) -> Option<(f64, f64)> {
    if width == 0 || height == 0 {
        return None;
    }
    let scale = (f32::from(bounds.size.width) / width as f32)
        .min(f32::from(bounds.size.height) / height as f32);
    let x = (f32::from(point.x - bounds.origin.x)
        - (f32::from(bounds.size.width) - width as f32 * scale) / 2.)
        / scale;
    let y = (f32::from(point.y - bounds.origin.y)
        - (f32::from(bounds.size.height) - height as f32 * scale) / 2.)
        / scale;
    ((0. ..width as f32).contains(&x) && (0. ..height as f32).contains(&y))
        .then_some((x as f64, y as f64))
}

#[cfg(test)]
mod connection_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn focusing_the_address_selects_the_whole_url(cx: &mut gpui::TestAppContext) {
        static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
            std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
        cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
        let window = cx.add_window(|_, cx| {
            BrowserView::new(
                Session {
                    connection: kanto_client::http::HttpConnection::new(
                        "http://localhost:9",
                        "test-token",
                    )
                    .unwrap()
                    .into(),
                    runtime_id: "test-runtime".into(),
                },
                cx,
            )
        });
        window
            .update(cx, |browser, window, cx| {
                let url = "https://example.org/日本語";
                browser
                    .address
                    .update(cx, |input, cx| input.set_text(url, cx));
                browser.focus_address(window, cx);
                assert!(browser.address.focus_handle(cx).is_focused(window));
                let selected = browser.address.update(cx, |input, cx| {
                    input.selected_text_range(false, window, cx).unwrap().range
                });
                assert_eq!(selected, 0..url.encode_utf16().count());
                browser.restore_address(cx);
                assert_eq!(browser.address.read(cx).text(), "");
                assert!(!browser.address_editing);
            })
            .unwrap();
    }

    #[gpui::test]
    fn rejected_control_keeps_the_other_windows_control(cx: &mut gpui::TestAppContext) {
        let browser = cx.new(|cx| BrowserView::new(session(), cx));
        browser.update(cx, |browser, cx| {
            let mut prior = view(Some(BrowserInputLease([2; 16])));
            prior.input_owner = BrowserInputOwner::Person;
            browser.accept_view(prior.clone(), cx);
            browser.control_finished(Err("raw control refusal".into()), cx);
            assert_eq!(browser.view, Some(prior));
            assert!(browser.held_elsewhere());
            assert_eq!(
                browser.action_failure.map(BrowserAction::message),
                Some("Couldn't take control. Try again.")
            );
        });
    }

    #[gpui::test]
    fn rejected_grant_keeps_the_saved_permission(cx: &mut gpui::TestAppContext) {
        let browser = cx.new(|cx| BrowserView::new(session(), cx));
        browser.update(cx, |browser, cx| {
            let mut prior = view(None);
            prior.agent_grant = BrowserGrant::ReadOnly;
            browser.accept_view(prior.clone(), cx);
            browser.grant_finished(Err("raw save refusal".into()));
            assert_eq!(browser.view, Some(prior));
            assert_eq!(
                browser.action_failure.map(BrowserAction::message),
                Some("Couldn't save. Try again.")
            );
        });
    }

    fn session() -> Session {
        Session {
            connection: kanto_client::http::HttpConnection::new("http://localhost:9", "test-token")
                .unwrap()
                .into(),
            runtime_id: "test-runtime".into(),
        }
    }

    pub(super) fn view(lease: Option<BrowserInputLease>) -> BrowserSessionView {
        serde_json::from_value(serde_json::json!({
            "profile": "sandbox", "session": 7, "revision": 1, "phase": "running", "detail": null,
            "agent_grant": "read_only", "input_owner": if lease.is_some() { "person" } else { "agent" }, "input_lease": lease,
            "file_chooser": null, "url": "about:blank", "title": "", "tabs": [],
            "viewport_width": 1280, "viewport_height": 800
        })).unwrap()
    }

    #[gpui::test]
    fn another_windows_lease_is_not_ours_but_tabs_share_this_windows_control(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::AppContext;
        let controls = Controls::default();
        let lease = BrowserInputLease([1; 16]);
        let browser = cx
            .new(|cx| BrowserView::with_profile(session(), "sandbox".into(), controls.clone(), cx));
        browser.update(cx, |browser, cx| {
            browser.accept_view(view(Some(lease)), cx);
            assert!(browser.held_elsewhere());
            controls.borrow_mut().insert("sandbox".into(), lease);
            assert!(!browser.held_elsewhere());
            let mut taken = view(Some(BrowserInputLease([2; 16])));
            taken.revision = 2;
            browser.accept_view(taken, cx);
            assert!(browser.held_elsewhere());
            browser.accept_view(view(Some(lease)), cx);
            assert!(
                browser.held_elsewhere(),
                "an older reply cannot return control"
            );
        });
    }

    #[gpui::test]
    fn page_keys_leave_app_shortcuts_local_and_preserve_browser_input(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::AppContext;
        let browser = cx.new(|cx| BrowserView::new(session(), cx));
        browser.update(cx, |browser, cx| {
            browser.busy = true;
            let key = |value| KeyDownEvent {
                keystroke: gpui::Keystroke::parse(value).unwrap(),
                is_held: false,
            };
            for value in [
                "ctrl-h",
                "ctrl-j",
                "ctrl-k",
                "ctrl-l",
                "ctrl-space",
                "ctrl-t",
                "ctrl-shift-p",
                "tab",
            ] {
                browser.page_key(&key(value), cx);
            }
            assert!(browser.inputs.is_empty());
            browser.page_key(&key("ctrl-a"), cx);
            browser.page_key(&key("alt-left"), cx);
            browser.page_key(&key("f5"), cx);
            assert_eq!(
                browser.inputs.drain(..).collect::<Vec<_>>(),
                vec![
                    BrowserCommand::Press {
                        key: "Control+a".into()
                    },
                    BrowserCommand::Press {
                        key: "Alt+ArrowLeft".into()
                    },
                    BrowserCommand::Press { key: "F5".into() },
                ]
            );
        });
    }

    #[test]
    fn reduced_motion_loading_bar_has_no_animation() {
        assert!(loading_animation(false).is_none());
        assert!(loading_animation(true).is_some());
    }

    #[test]
    fn only_navigation_starts_the_loading_bar() {
        for key in ["F5", "Alt+ArrowLeft", "Alt+ArrowRight"] {
            assert!(navigates(&BrowserCommand::Press { key: key.into() }));
        }
        assert!(navigates(&BrowserCommand::Navigate {
            url: "https://example.org".into()
        }));
        assert!(!navigates(&BrowserCommand::Type {
            text: "draft".into()
        }));
        assert!(!navigates(&BrowserCommand::SelectTab { tab: 1 }));
    }

    #[test]
    fn browser_surfaces_keep_their_own_page_when_another_tab_is_active() {
        let tabs = vec![
            BrowserTab {
                id: 1,
                url: "https://example.org".into(),
                title: "First".into(),
                active: false,
                can_go_back: None,
                can_go_forward: None,
                opener: None,
                loading: false,
                audible: false,
                muted: false,
                icon: None,
            },
            BrowserTab {
                id: 2,
                url: "https://example.com".into(),
                title: "Second".into(),
                active: true,
                can_go_back: None,
                can_go_forward: None,
                opener: None,
                loading: false,
                audible: false,
                muted: false,
                icon: None,
            },
        ];
        assert_eq!(surface_tab(&tabs, Some(1)).unwrap().title, "First");
        assert_eq!(
            surface_tab(&tabs, Some(2)).unwrap().url,
            "https://example.com"
        );
        assert!(surface_tab(&tabs, None).is_none());
        assert!(surface_tab(&tabs, Some(3)).is_none());
    }

    #[test]
    fn addresses_and_searches_are_resolved_without_changing_explicit_urls() {
        assert_eq!(
            resolve_address(" https://example.org/a?q=b "),
            Some("https://example.org/a?q=b".into())
        );
        assert_eq!(
            resolve_address("example.org"),
            Some("https://example.org".into())
        );
        assert_eq!(
            resolve_address("a & b"),
            Some("https://www.google.com/search?q=a%20%26%20b".into())
        );
        assert_eq!(resolve_address(" "), None);
        assert_eq!(
            resolve_address("localhost:3000"),
            Some("http://localhost:3000".into())
        );
        assert_eq!(
            resolve_address("127.0.0.1:8080/a"),
            Some("http://127.0.0.1:8080/a".into())
        );
        assert_eq!(resolve_address("file:///etc/passwd"), None);
        assert_eq!(
            resolve_address("日本語"),
            Some("https://www.google.com/search?q=%E6%97%A5%E6%9C%AC%E8%AA%9E".into())
        );
    }
    #[test]
    fn page_input_excludes_letterboxing_and_maps_to_frame_pixels() {
        let rect = Bounds {
            origin: gpui::point(gpui::px(0.), gpui::px(0.)),
            size: gpui::size(gpui::px(600.), gpui::px(400.)),
        };
        assert_eq!(
            page_point(
                rect,
                (600, 200),
                gpui::point(gpui::px(300.), gpui::px(200.))
            ),
            Some((300., 100.))
        );
        assert_eq!(
            page_point(rect, (600, 200), gpui::point(gpui::px(300.), gpui::px(50.))),
            None
        );
    }
}

#[cfg(test)]
mod quote_tests {
    use super::*;

    #[test]
    fn browser_quote_preserves_selection_on_failure_but_clears_on_success() {
        let mut selection = PageSelection {
            available: true,
            pending: true,
            ..Default::default()
        };
        assert!(selection.available && selection.pending);
        assert_eq!(selection.complete(Err(())), None);
        assert!(selection.available && !selection.pending);
        assert_eq!(selection.notice, Some("Couldn't add to chat. Try again."));

        selection.pending = true;
        assert_eq!(
            selection
                .complete(Ok(Some("From the page".into())))
                .as_deref(),
            Some("From the page")
        );
        assert!(!selection.available && !selection.pending && selection.notice.is_none());
        assert_eq!(selection.complete(Ok(None)), None);
        assert_eq!(selection.notice, Some("Select some text first."));
    }
}
