//! Browser navigation, local start page and the runtime's live picture.
use super::{
    input,
    operations::{self, Identity, Sessions},
    state::{profile_name, Audio, Link, State},
    viewer::{self, Handles, Job, Live},
};
use crate::{
    features::workspace::{PhoneWebAction, PhoneWebMenu, Scope},
    models::AppState,
    platform::browser_video::{self, LiveVideo},
};
use dioxus::prelude::*;
use kanto_client::browser_sessions::BrowserSessionConnection;
use kanto_contracts::browser::{
    BrowserCommand, BrowserControl, BrowserGrant, BrowserInputEvent, BrowserProfiles,
    BrowserSessionAction, DEFAULT_PROFILE, MAX_URL,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

mod recent;
pub(crate) use recent::provide as provide_recent;

/// Keys a person can send without a physical keyboard: label and Press name.
const KEYS: [(&str, &str); 8] = [
    ("Esc", "Escape"),
    ("Tab", "Tab"),
    ("Enter", "Enter"),
    ("Backspace", "Backspace"),
    ("←", "ArrowLeft"),
    ("↑", "ArrowUp"),
    ("↓", "ArrowDown"),
    ("→", "ArrowRight"),
];
/// One scroll-button step, in viewport pixels.
const SCROLL_STEP: i64 = 600;

/// Sends one human input under the lease held right now. Refused when none is held.
fn act(handles: Handles, command: BrowserCommand) -> bool {
    let lease = handles.state.peek().input_lease();
    let navigation = input::navigates(&command);
    let sent = lease.is_some_and(|lease| {
        command.validate().is_ok() && viewer::send(handles, Job::Input { lease, command })
    });
    if sent && navigation {
        let mut state = handles.state;
        state.write().loading = true;
    }
    sent
}

/// Workspace tab gestures take control and use the same runtime input checks as the page.
fn workspace_command(
    mut app: Signal<AppState>,
    scope: Scope,
    handles: Handles,
    live: Live,
    command: BrowserCommand,
) {
    let mut state = handles.state;
    state.write().busy = true;
    let ticket = viewer::ticket(handles, &live);
    let profile = state.peek().profile.clone();
    let page = app
        .peek()
        .workspace
        .get(&scope)
        .and_then(|entry| entry.pending_browser());
    spawn(async move {
        let result = async {
            let held = state.peek().input_lease();
            let lease = match held {
                Some(lease) => lease,
                None => {
                    let view = match operations::session(
                        &ticket,
                        profile.clone(),
                        BrowserSessionAction::Control {
                            control: BrowserControl::Take,
                        },
                    )
                    .await?
                    {
                        Ok(view) => view,
                        Err(error) => return Ok(Err(error)),
                    };
                    if !viewer::is_current(handles, ticket.generation)
                        || !scope.current(&app.peek())
                    {
                        if let Some(lease) = view.input_lease {
                            let _ = operations::session(
                                &ticket,
                                profile.clone(),
                                BrowserSessionAction::Control {
                                    control: BrowserControl::Release { lease },
                                },
                            )
                            .await;
                        }
                        return Err(kanto_client::connection::ClientError::Incompatible);
                    }
                    let lease = view
                        .input_lease
                        .ok_or(kanto_client::connection::ClientError::Incompatible)?;
                    state.write().apply_view(view);
                    state.write().hold(Some(lease));
                    lease
                }
            };
            operations::session(
                &ticket,
                profile.clone(),
                BrowserSessionAction::Input {
                    lease,
                    command: command.clone(),
                },
            )
            .await
        }
        .await;
        if !viewer::is_current(handles, ticket.generation) || !scope.current(&app.peek()) {
            return;
        }
        if let Ok(Ok(view)) = &result {
            if matches!(command, BrowserCommand::NewTab { .. }) {
                if let Some(page) = page {
                    crate::features::workspace::browser_created(
                        &mut app.write(),
                        &scope,
                        page,
                        view,
                    );
                }
            }
            if let BrowserCommand::CloseTab { tab } = command {
                crate::features::workspace::browser_closed(&mut app.write(), &scope, &profile, tab);
            }
        }
        // Selecting the active runtime tab is also part of restoring a workspace.
        let requested = !matches!(command, BrowserCommand::SelectTab { .. });
        if !requested && !matches!(result, Ok(Ok(_))) {
            state.write().sync_failed = Some(command);
        }
        viewer::request_view(handles, ticket.generation, result, requested);
        state.write().busy = false;
    });
}

fn take_control(handles: Handles, requested: bool) {
    let mut state = handles.state;
    if !state.peek().can_take() {
        return;
    }
    state.write().busy = true;
    let job = if requested {
        Job::Control(BrowserControl::Take)
    } else {
        Job::AutoTake
    };
    if !viewer::send(handles, job) {
        let mut shown = state.write();
        shown.busy = false;
        shown.auto_take_failed |= !requested;
    }
}

fn open_browser(handles: Handles, live: Option<Live>, retry: Signal<u64>) {
    start_browser(handles, live, retry, true);
}

/// A restored tab may start a session, but only an explicit action reports a failure.
fn start_browser(handles: Handles, live: Option<Live>, retry: Signal<u64>, requested: bool) {
    let Some(live) = live else {
        return;
    };
    let mut state = handles.state;
    if state.peek().busy {
        return;
    }
    state.write().busy = true;
    let ticket = viewer::ticket(handles, &live);
    let generation = ticket.generation;
    let profile = state.peek().profile.clone();
    spawn(async move {
        let outcome = operations::session(&ticket, profile, BrowserSessionAction::Open).await;
        let changed = matches!(outcome, Ok(Ok(_)));
        viewer::request_view(handles, generation, outcome, requested);
        if viewer::is_current(handles, generation) {
            {
                let mut shown = state.write();
                shown.auto_open_failed = !changed;
                shown.busy = false;
            }
            if changed {
                // The run restarts to read the new session and attach its stream.
                let mut retry = retry;
                let next = retry.peek().saturating_add(1);
                retry.set(next);
            }
        }
    });
}

fn set_grant(handles: Handles, live: Option<Live>, grant: BrowserGrant) {
    let Some(live) = live else {
        return;
    };
    let mut state = handles.state;
    if state.peek().busy {
        return;
    }
    state.write().busy = true;
    let ticket = viewer::ticket(handles, &live);
    let generation = ticket.generation;
    let profile = state.peek().profile.clone();
    spawn(async move {
        let outcome = operations::grant(&ticket, profile, grant).await;
        if !viewer::is_current(handles, generation) {
            return;
        }
        state.write().busy = false;
        match outcome {
            Ok(Ok(view)) => {
                state.write().apply_view(view);
            }
            Ok(Err(error)) => state.write().error = viewer::refusal(&error),
            Err(error) => state.write().error = viewer::client_error(&error),
        }
    });
}

/// Live video, once it shows the page.
fn shown_video(handles: Handles) -> Option<Rc<LiveVideo>> {
    handles
        .video
        .peek()
        .clone()
        .filter(|_| *handles.video_shown.peek())
}

/// Sends a pointer button over live video. The first press takes control instead.
fn pointer_button(handles: Handles, event: &PointerEvent, down: bool) {
    let Some(video) = shown_video(handles) else {
        return;
    };
    event.prevent_default();
    let Some(button) = input::pointer_button(event.trigger_button()) else {
        return;
    };
    let client = event.client_coordinates();
    // A release outside the picture still ends the drag at its edge.
    let Some((x, y)) = video.point((client.x, client.y), !down) else {
        return;
    };
    if down {
        video.capture_pointer(event.pointer_id());
        // A press is a user gesture, so sound the browser refused earlier can start now.
        video.resume_sound();
    }
    viewer::send_live(handles, BrowserInputEvent::Button { x, y, button, down });
}

/// Keys this window sent down over live video, by code, with the key they produced.
type Pressed = Rc<RefCell<HashMap<String, String>>>;

/// Lets go of every key sent down, as when the keyboard leaves the page.
fn release_keys(handles: Handles, pressed: &Pressed) {
    for (code, key) in pressed.borrow_mut().drain() {
        viewer::send_live(
            handles,
            BrowserInputEvent::Key {
                code,
                key,
                down: false,
            },
        );
    }
}

/// Switching profile stops the current viewer first, so its lease and audio end here.
fn select_profile(handles: Handles, next: String) {
    if !kanto_contracts::browser::valid_profile(&next) || handles.state.peek().profile == next {
        return;
    }
    viewer::stop(handles, Audio::Off);
    // Composed text was written for this profile's page, so it does not carry over.
    let mut draft = handles.draft;
    draft.set(String::new());
    let mut state = handles.state;
    let mut shown = state.write();
    shown.profile = next;
    shown.reset_run();
}

/// Addresses open web pages; other text searches Google.
fn normalized_url(address: &str) -> Result<String, String> {
    let trimmed = address.trim();
    let url = if trimmed.is_empty() {
        return Err("Enter an address.".into());
    } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_owned()
    } else if trimmed.contains("://") {
        return Err("Use an http or https address.".into());
    } else {
        let host = trimmed.split(['/', '?', '#']).next().unwrap_or_default();
        let hostname = host.split(':').next().unwrap_or_default();
        let local = hostname.eq_ignore_ascii_case("localhost")
            || hostname.parse::<std::net::Ipv4Addr>().is_ok();
        if !trimmed.contains(char::is_whitespace) && (local || hostname.contains('.')) {
            format!("{}://{trimmed}", if local { "http" } else { "https" })
        } else {
            let query: String = trimmed
                .bytes()
                .map(|byte| match byte {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        char::from(byte).to_string()
                    }
                    _ => format!("%{byte:02X}"),
                })
                .collect();
            format!("https://www.google.com/search?q={query}")
        }
    };
    if url.len() > MAX_URL {
        return Err(format!("Address exceeds {MAX_URL} bytes."));
    }
    Ok(url)
}

/// Phone address entry also accepts search terms, like the browser start page.
fn phone_address(address: &str) -> Result<String, String> {
    let text = address.trim();
    if text.is_empty() || text.starts_with("http://") || text.starts_with("https://") {
        return normalized_url(text);
    }
    let host = text.split(['/', '?', '#']).next().unwrap_or_default();
    let name = host.split(':').next().unwrap_or_default();
    let local =
        name.eq_ignore_ascii_case("localhost") || name.parse::<std::net::Ipv4Addr>().is_ok();
    if !text.chars().any(char::is_whitespace)
        && !text.contains("://")
        && (local
            || (name.contains('.')
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')))
    {
        return normalized_url(&format!(
            "{}://{text}",
            if local { "http" } else { "https" }
        ));
    }
    let query: String = text
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect();
    normalized_url(&format!("https://www.google.com/search?q={query}"))
}

fn navigate(handles: Handles, address: &str) {
    let url = match normalized_url(address) {
        Ok(url) => url,
        Err(message) => {
            let mut state = handles.state;
            state.write().error = Some(message.into());
            return;
        }
    };
    if handles.state.peek().input_lease().is_none() {
        let mut state = handles.state;
        state.write().error = Some("Take control to open an address.".into());
        return;
    }
    if act(handles, BrowserCommand::Navigate { url: url.clone() }) {
        let mut state = handles.state;
        let mut shown = state.write();
        shown.address_edited = false;
        // A browser that just started cleared the typed address.
        if shown.address.is_empty() {
            shown.address = url;
        }
    }
}

/// True only after this workspace page has its own selected runtime tab.
fn navigation_ready(desktop: bool, selected: Option<u32>, target: Option<u32>, busy: bool) -> bool {
    !busy && (!desktop || selected.is_some_and(|selected| target == Some(selected)))
}

/// Types the composed text into the page's focused field. The draft stays until the runtime
/// accepts exactly this text, so a refusal or a lost lease never discards what was written.
fn send_text(handles: Handles) {
    let mut state = handles.state;
    let text = handles.draft.peek().clone();
    if text.is_empty() || state.peek().busy {
        return;
    }
    if state.peek().input_lease().is_none() {
        state.write().error = Some("Take control to type into the page.".into());
        return;
    }
    let command = BrowserCommand::Type { text };
    if command.validate().is_err() {
        state.write().error = Some("The text is too long to send at once.".to_owned().into());
        return;
    }
    if act(handles, command) {
        state.write().busy = true;
    }
}

/// Status is shown only when it changes what the person can do.
fn status_text(shown: &State, connected: bool) -> Option<&'static str> {
    if !connected {
        Some("Not connected.")
    } else if shown.link == Link::Connecting {
        Some("Connecting…")
    } else if shown.link == Link::Lost {
        Some("Connection ended.")
    } else if shown.held.is_some() && shown.input_lease().is_some() {
        None
    } else if shown.held_elsewhere() {
        Some("Control is in another tab or device. Open Browser to take control here.")
    } else if shown.running() && shown.link == Link::Live && !shown.can_auto_take() && !shown.busy {
        Some("The agent can use this browser. Open Browser to take control.")
    } else {
        None
    }
}

/// What the agent may do with this profile's browser, as the owner chooses it.
const GRANTS: [(BrowserGrant, &str); 3] = [
    (BrowserGrant::None, "Off"),
    (BrowserGrant::ReadOnly, "Watch"),
    (BrowserGrant::Full, "Use"),
];

/// Shown where the picture goes until a frame arrives. When an error already says why
/// the browser is not running, that error is the only message.
fn picture_hint(running: bool, error: bool) -> Option<&'static str> {
    if running {
        Some("Waiting for the picture…")
    } else if error {
        None
    } else {
        Some("Start the browser to see it here.")
    }
}

/// A tab shows its title, or its address while the page has no title yet.
fn tab_label(title: &str, url: &str) -> String {
    if url.is_empty() || url == "about:blank" {
        "New tab".to_owned()
    } else if title.trim().is_empty() {
        url.to_owned()
    } else {
        title.to_owned()
    }
}

#[component]
pub(crate) fn BrowserPane(
    app: Signal<AppState>,
    scope: Scope,
    pane: u64,
    tab: u64,
    active: bool,
    #[props(default)] phone: bool,
    #[props(default)] desktop: bool,
) -> Element {
    let mut controls = use_signal(|| false);
    let mut settings = use_signal(|| false);
    let settings_gate = crate::components::mobile::sheet::use_sheet_gate();
    crate::features::back::use_back_handler(move || {
        if !phone || !active || !controls() {
            return false;
        }
        controls.set(false);
        true
    });
    let mut pending_address = use_signal(|| None::<String>);
    // The phone's address pill: the site and its address at rest; tap it to type.
    let mut editing = use_signal(|| false);
    let mut address_mount = use_signal(|| None::<Rc<MountedData>>);
    let phone_web = try_use_context::<crate::features::workspace::PhoneWeb>().filter(|_| phone);
    let mut control_requested = use_signal(|| false);
    let endpoint = crate::features::session::current_endpoint();
    let sessions = use_hook(|| Rc::new(Sessions::default()));
    let retained_profile = app
        .peek()
        .workspace
        .get(&scope)
        .and_then(|entry| entry.tab(entry.active))
        .and_then(|tab| tab.browser.binding.as_ref())
        .map(|binding| binding.profile.clone());
    let mut initial_profile_pending = use_signal(|| retained_profile.is_none());
    let mut roster = use_signal(|| None::<BrowserProfiles>);
    let state = use_signal(|| {
        State::for_profile(retained_profile.unwrap_or_else(|| DEFAULT_PROFILE.to_owned()))
    });
    let generation = use_signal(|| 0_u64);
    let surface_mount = use_signal(|| None::<Rc<MountedData>>);
    let video = use_signal(|| None::<Rc<LiveVideo>>);
    let video_element = use_signal(|| None::<Rc<MountedData>>);
    let video_shown = use_signal(|| false);
    let pressed: Pressed = use_hook(Pressed::default);
    let run = use_signal(|| None::<viewer::Run>);
    let retry = use_signal(|| 0_u64);
    let draft = use_signal(String::new);
    let visible = use_signal(|| active);
    let handles = Handles {
        visible,
        state,
        surface: surface_mount,
        video,
        video_element,
        video_shown,
        generation,
        run,
        draft,
    };
    use_drop(move || viewer::stop(handles, Audio::Off));
    // Hiding the pane pauses pictures, not its connection or sound.
    let scope_current = scope.current(&app.read())
        && (!desktop
            || app
                .read()
                .workspace
                .get(&scope)
                .is_some_and(|entry| entry.keeps_browser()));
    use_effect(use_reactive!(|active| viewer::set_visible(handles, active)));
    let live = if scope_current {
        let identity = Identity::capture(&app.read());
        sessions.client(&endpoint, &scope, &identity).ok().map(Live)
    } else {
        None
    };
    let roster_live = live.clone();
    let roster_scope = scope.clone();
    let browser_menu = settings() || controls();
    use_effect(use_reactive!(|roster_live, browser_menu, roster_scope| {
        let _ = browser_menu;
        let Some(live) = roster_live else {
            return;
        };
        let identity = Identity::capture(&app.peek());
        spawn(async move {
            let result = live.0.connection().browser_profiles().await;
            let current = app.peek();
            if !roster_scope.current(&current) || Identity::capture(&current) != identity {
                return;
            }
            drop(current);
            if let Ok(Ok(saved)) = result {
                if *initial_profile_pending.peek() {
                    select_profile(handles, saved.default_profile.clone());
                }
                if roster
                    .peek()
                    .as_ref()
                    .is_none_or(|known| known.revision <= saved.revision)
                {
                    roster.set(Some(saved));
                }
            }
            initial_profile_pending.set(false);
        });
    }));
    let live = live.filter(|_| !initial_profile_pending());
    let profile = state.read().profile.clone();
    let retry_now = retry();
    let effect_live = live.clone();
    let effect_profile = profile.clone();
    let selected_binding = app
        .read()
        .workspace
        .get(&scope)
        .and_then(|entry| entry.tab(entry.active))
        .and_then(|tab| tab.browser.binding.clone());
    let target = if desktop {
        selected_binding
            .as_ref()
            .map(|binding| (binding.session, binding.tab))
    } else {
        None
    };
    use_effect(use_reactive!(|(effect_live, effect_profile, retry_now)| {
        let _ = retry_now;
        viewer::stop(handles, Audio::Off);
        if let Some(effect_live) = effect_live {
            viewer::start(
                handles,
                effect_live.0,
                effect_profile,
                target.map(|(_, id)| id),
                desktop,
            );
        }
    }));

    use_effect(use_reactive!(|target| {
        if let Some((_, id)) = target {
            viewer::set_target(handles, id);
        }
    }));

    // Some(true) once another page took the browser from this one.
    let mut elsewhere = use_signal(|| None::<bool>);
    let mut take_over = use_signal(|| false);
    let mut panel_size = use_signal(|| None::<(u32, u32)>);
    let resize = use_memo(move || {
        let shown = state.read();
        (
            panel_size(),
            shown.link == Link::Live && shown.running(),
            shown
                .view
                .as_ref()
                .map(|view| (view.viewport_width, view.viewport_height)),
        )
    });
    use_resource(move || {
        let (size, running, current) = resize();
        async move {
            if let (Some((width, height)), true) = (size, running) {
                if current == Some((width, height)) {
                    return;
                }
                futures_timer::Delay::new(std::time::Duration::from_millis(250)).await;
                // Only the page using the browser fits it to its panel.
                let shown = handles.state.peek();
                if shown.link != Link::Live || (shown.used_elsewhere() && !*take_over.peek()) {
                    return;
                }
                drop(shown);
                viewer::send(handles, Job::Resize { width, height });
            }
        }
    });

    // Pages of one owner share each browser, and one page uses it at a time. A panel takes
    // a free browser; when another page or device holds it, the panel asks before taking it.
    // A page that loses it stops watching, so it neither steers the browser nor plays sound.
    // A new chat claims nothing until it is created; using the page still takes it.
    let claims = scope.chat_id != 0;
    use_effect(use_reactive!(|claims| {
        let shown = state.read();
        if !desktop || shown.link != Link::Live || !shown.running() {
            return;
        }
        if shown.input_lease().is_some() {
            if *take_over.peek() {
                take_over.set(false);
            }
            if elsewhere.peek().is_some() {
                elsewhere.set(None);
            }
            return;
        }
        if shown.used_elsewhere() && !take_over() {
            let taken = !shown.own_leases.is_empty();
            drop(shown);
            elsewhere.set(Some(taken));
            viewer::stop(handles, Audio::Off);
            return;
        }
        let free = claims && shown.grant() != Some(BrowserGrant::Full) && !shown.used_elsewhere();
        let requested = take_over();
        if shown.can_take()
            && shown.error.is_none()
            && (requested || (free && !shown.auto_take_failed))
        {
            drop(shown);
            take_control(handles, requested);
        }
    }));

    let sync_scope = scope.clone();
    let sync_live = live.clone();
    use_effect(use_reactive!(|desktop, active, sync_scope, sync_live| {
        let snapshot = state.read().clone();
        let workspace = app.read().workspace.get(&sync_scope).cloned();
        if !desktop || snapshot.busy || !sync_scope.current(&app.peek()) {
            return;
        }
        let Some(entry) = workspace else {
            return;
        };
        if let Some(binding) = entry.browser_closed.first().or_else(|| {
            entry
                .tab(entry.active)
                .and_then(|tab| tab.browser.binding.as_ref())
        }) {
            if binding.profile != snapshot.profile {
                select_profile(handles, binding.profile.clone());
                return;
            }
        }
        let Some(view) = snapshot
            .view
            .as_ref()
            .filter(|view| view.phase == kanto_contracts::browser::BrowserPhase::Running)
        else {
            if snapshot.loaded {
                let mut app = app;
                crate::features::workspace::browser_missing(
                    &mut app.write(),
                    &sync_scope,
                    &snapshot.profile,
                );
            }
            if snapshot.error.is_none()
                && !snapshot.auto_open_failed
                && snapshot.loaded
                && entry.tabs.iter().any(|tab| {
                    tab.tool == Some(crate::features::workspace::Tool::Browser)
                        && tab.visited
                        && tab.browser.binding.is_none()
                })
            {
                start_browser(handles, sync_live.clone(), retry, false);
            }
            return;
        };
        let mut next = app.peek().clone();
        let command = crate::features::workspace::sync_browser(&mut next, &sync_scope, view);
        if next.workspace != app.peek().workspace {
            let mut app = app;
            app.write().workspace = next.workspace;
        }
        let mine = !snapshot.used_elsewhere() || *take_over.peek();
        if mine && snapshot.link == Link::Live && snapshot.error.is_none() {
            if let (Some(command), Some(live)) = (command, sync_live) {
                if snapshot.sync_failed.as_ref() != Some(&command) {
                    workspace_command(app, sync_scope, handles, live, command);
                }
            }
        }
    }));

    let mut surface_mount = surface_mount;
    let mut composer_mount = use_signal(|| None::<Rc<MountedData>>);

    let shown = state.read();
    let view = shown.view.clone();
    let running = shown.running();
    let start_failed = shown.auto_open_failed;
    let link = shown.link;
    let lease = shown.input_lease();
    let grant = shown.grant();
    let busy = shown.busy;
    let following = !desktop
        || target.is_some_and(|(session, id)| {
            shown.target == Some(id)
                && shown
                    .view
                    .as_ref()
                    .is_some_and(|view| view.session == session)
        });
    let live_video = following && video_shown();
    let waiting = desktop && (!following || (!live_video && shown.frame.is_none()));
    let loading = shown.error.is_none()
        && (waiting
            || shown.loading
            || view.as_ref().is_some_and(|view| {
                view.tabs
                    .iter()
                    .any(|tab| shown.target.map_or(tab.active, |id| tab.id == id) && tab.loading)
            })
            || pending_address.read().is_some()
            || (busy && !running)
            || (running && shown.frame.is_none() && !live_video));
    let error = shown.error.clone();
    let status = status_text(&shown, endpoint.is_ok());
    let needs_take = lease.is_none() && !shown.can_auto_take() && shown.can_take();
    // On desktop the live picture is the page; a still taken before the display fitted the
    // panel has the wrong shape and cannot be used, so the panel says what it waits for.
    let live_only = desktop && browser_video::supported();
    let frame_src = shown
        .frame
        .as_ref()
        .filter(|frame| following && !live_only && (!desktop || shown.target == Some(frame.tab)))
        .map(|frame| format!("data:image/jpeg;base64,{}", frame.data));
    let tabs: Vec<(u32, String, bool)> = view
        .as_ref()
        .map(|view| {
            view.tabs
                .iter()
                .map(|tab| (tab.id, tab_label(&tab.title, &tab.url), tab.active))
                .collect()
        })
        .unwrap_or_default();
    let has_tabs = !tabs.is_empty();
    // A page asked for replaces the start tiles at once, even while the browser starts.
    let opening = pending_address.read().is_some() || shown.loading;
    let selected_tab = selected_binding.as_ref().and_then(|binding| {
        view.as_ref()
            .and_then(|view| view.tabs.iter().find(|tab| tab.id == binding.tab))
    });
    let navigating = opening || selected_tab.is_some_and(|tab| tab.loading);
    // Like a browser's new tab page, the tiles stay until the asked page draws instead of a
    // blank picture or a placeholder; only a browser still starting says so instead.
    let blank_page = desktop
        && (running || !opening)
        && (selected_tab.is_none_or(|tab| tab.url.is_empty() || tab.url == "about:blank")
            || (navigating && !live_video));
    let elsewhere_now = elsewhere();
    let loading = loading && (!blank_page || navigating) && elsewhere_now.is_none();
    // A new page has no address yet; never show the previous page's. Starting the browser
    // clears the typed address, so the one asked for shows until its tab reports one.
    let address = if let Some(asked) = pending_address
        .read()
        .clone()
        .filter(|_| shown.address.is_empty() || shown.address == "about:blank")
    {
        asked
    } else if shown.address == "about:blank" || (blank_page && !navigating && !shown.address_edited)
    {
        String::new()
    } else {
        shown.address.clone()
    };
    let keyboard = desktop && (frame_src.is_some() || live_video) && !blank_page;
    let draft_text = draft.read().clone();
    let can_act = lease.is_some();
    let can_send = can_act && !busy && !draft_text.is_empty();
    let picture_hint = picture_hint(running, shown.error.is_some());
    drop(shown);
    // Only the exact, still-visible pane/tab may consume a bottom-bar action.
    use_effect(use_reactive!(|active,
                              can_act,
                              running,
                              needs_take,
                              scope_current| {
        let Some(mut web) = phone_web else { return };
        if active && scope_current {
            let menu = Some(PhoneWebMenu {
                pane,
                tab,
                running,
                needs_take,
            });
            if *web.menu.peek() != menu {
                web.menu.set(menu);
            }
            let ready = can_act.then_some((pane, tab));
            if *web.ready.peek() != ready {
                web.ready.set(ready);
            }
        } else {
            if web
                .menu
                .peek()
                .is_some_and(|menu| (menu.pane, menu.tab) == (pane, tab))
            {
                web.menu.set(None);
            }
            if *web.ready.peek() == Some((pane, tab)) {
                web.ready.set(None);
            }
            controls.set(false);
            settings.set(false);
        }
    }));
    use_effect({
        let scope = scope.clone();
        move || {
            let Some(mut web) = phone_web else { return };
            let Some((asked_pane, asked_tab, action)) = (web.asked)() else {
                return;
            };
            if (asked_pane, asked_tab) != (pane, tab) {
                return;
            }
            web.asked.set(None);
            let app_state = app.peek();
            if !*handles.visible.peek()
                || !scope.current(&app_state)
                || !app_state.workspace.get(&scope).is_some_and(|entry| {
                    entry.open
                        && entry.id == pane
                        && entry.active == tab
                        && entry.tool() == Some(crate::features::workspace::Tool::Browser)
                })
            {
                return;
            }
            match action {
                PhoneWebAction::Back | PhoneWebAction::Forward => {
                    act(
                        handles,
                        BrowserCommand::Press {
                            key: if action == PhoneWebAction::Forward {
                                "Alt+ArrowRight"
                            } else {
                                "Alt+ArrowLeft"
                            }
                            .into(),
                        },
                    );
                }
                PhoneWebAction::Keyboard => {
                    if handles.state.peek().running() {
                        controls.toggle();
                    }
                }
                PhoneWebAction::Settings => {
                    settings.set(true);
                    crate::primitives::focus::request(&format!(
                        "phone-browser-settings-{pane}-{tab}"
                    ));
                }
                PhoneWebAction::TakeControl => take_control(handles, true),
            }
        }
    });
    use_drop(move || {
        if let Some(mut web) = phone_web {
            if web
                .asked
                .peek()
                .is_some_and(|(asked_pane, asked_tab, _)| (asked_pane, asked_tab) == (pane, tab))
            {
                web.asked.set(None);
            }
            if *web.ready.peek() == Some((pane, tab)) {
                web.ready.set(None);
            }
            if web
                .menu
                .peek()
                .is_some_and(|menu| (menu.pane, menu.tab) == (pane, tab))
            {
                web.menu.set(None);
            }
        }
    });
    // The phone's address pill shows the page on screen (the workspace tab
    // already takes its name from the same view).
    let page = view
        .as_ref()
        .and_then(|view| view.tabs.iter().find(|tab| tab.active))
        .map(|tab| (tab.url.clone(), tab.icon.clone()));
    let page_url = page
        .as_ref()
        .map(|(url, _)| url.clone())
        .filter(|url| !url.is_empty() && url != "about:blank")
        .unwrap_or_default();
    let page_icon = page.and_then(|(_, icon)| icon);
    let recent = try_use_context::<recent::Store>();
    let recent_key = (phone && scope_current).then(|| recent::Key {
        machine: scope.runtime_id.clone(),
        principal: scope.principal_id.clone(),
        profile: profile.clone(),
    });
    let recent_pages = recent
        .zip(recent_key.as_ref())
        .map(|(store, key)| store.pages(key))
        .unwrap_or_default();
    let visit_live = live.clone();
    let visit_key = recent_key.clone();
    let visit_url = view
        .as_ref()
        .filter(|view| view.phase == kanto_contracts::browser::BrowserPhase::Running)
        .and_then(|view| view.tabs.iter().find(|tab| tab.active && !tab.loading))
        .map(|tab| tab.url.clone());
    use_effect(use_reactive!(|active, visit_live, visit_key, visit_url| {
        if !active {
            return;
        }
        let (Some(store), Some(key), Some(url), Some(live)) =
            (recent, visit_key, visit_url, visit_live)
        else {
            return;
        };
        if viewer::follows(handles, &live, &key.profile) && handles.state.read().error.is_none() {
            store.remember(key, url);
        }
    }));
    let phone_blank = phone
        && page_url.is_empty()
        && pending_address.read().is_none()
        && (address.is_empty() || !opening);
    // As in a browser, the shown page has the keyboard, unless a text field elsewhere has it.
    use_effect(use_reactive!(|active, keyboard, can_act| {
        if !(active && keyboard && can_act) || crate::primitives::focus::current().editable() {
            return;
        }
        if let Some(surface) = surface_mount.peek().clone() {
            spawn(async move {
                let _ = surface.set_focus(true).await;
            });
        }
    }));

    let navigation_owner = (
        Identity::capture(&app.read()),
        scope.clone(),
        profile.clone(),
        active,
    );
    use_effect(use_reactive!(|navigation_owner| {
        let _ = navigation_owner;
        pending_address.set(None);
        control_requested.set(false);
    }));
    let pending_profile = profile.clone();
    use_effect(use_reactive!(|active, pending_profile| {
        let shown = handles.state.read();
        if !active || shown.profile != pending_profile || shown.error.is_some() {
            pending_address.set(None);
            control_requested.set(false);
            return;
        }
        let Some(address) = pending_address() else {
            return;
        };
        // Creation and selection must finish before navigating this workspace page.
        if !navigation_ready(desktop, target.map(|(_, id)| id), shown.target, shown.busy) {
            return;
        }
        if desktop
            && !shown.view.as_ref().is_some_and(|view| {
                view.tabs
                    .iter()
                    .any(|tab| Some(tab.id) == shown.target && tab.active)
            })
        {
            return;
        }
        let can_navigate = shown.input_lease().is_some();
        let can_take = shown.can_take() && (!shown.used_elsewhere() || take_over());
        drop(shown);
        if can_navigate {
            pending_address.set(None);
            control_requested.set(false);
            navigate(handles, &address);
        } else if can_take && !control_requested() {
            control_requested.set(true);
            take_control(handles, true);
        }
    }));
    let live_for_address = live.clone();
    let live_for_grant = live.clone();
    let retry_signal = retry;
    let connected = live.is_some();
    let menu_live = live.clone();
    let profile_options = roster().map(|saved| saved.profiles).unwrap_or_default();
    let profiles_disabled = busy || profile_options.is_empty();
    let shown_as_option = profile_options.iter().any(|option| option.id == profile);
    let menu_content = rsx! {
            div { class: "kanto-browser-menu",
                div { class: "kanto-browser-menu-row",
                    span { "Profile" }
                    select {
                        class: "kanto-browser-profile",
                        aria_label: "Browser profile",
                        disabled: profiles_disabled,
                        onchange: { let scope = scope.clone(); move |event: FormEvent| {
                            let id = event.value();
                            if !roster.peek().as_ref().is_some_and(|profiles| profiles.profiles.iter().any(|p| p.id == id)) { return; }
                            if desktop {
                                let mut app = app;
                                if app.write().workspace.add(&scope, crate::features::workspace::Tool::Browser).is_none() { return; }
                            }
                            select_profile(handles, id);
                        } },
                        if !shown_as_option {
                            option { value: "{profile}", selected: true, disabled: true, {profile_name(&profile)} }
                        }
                        for option in profile_options {
                            option { key: "{option.id}", value: "{option.id}", selected: option.id == profile, {profile_name(&option.name)} }
                        }
                    }
                }
                div { class: "kanto-browser-menu-row",
                    span { "Agent access" }
                    div { class: "kanto-browser-grant", role: "group", aria_label: "Agent access",
                        for (value, label) in GRANTS {
                            {
                                let live_grant = live_for_grant.clone();
                                rsx! {
                                    button { key: "{label}", r#type: "button", aria_label: "Agent access: {label}",
                                        aria_pressed: (grant == Some(value)).to_string(),
                                        disabled: busy || menu_live.is_none() || view.is_none(),
                                        onclick: move |_| set_grant(handles, live_grant.clone(), value),
                                        "{label}"
                                    }
                                }
                            }
                        }
                    }
                }
                if !phone && needs_take {
                    button { class: "kanto-browser-button primary", r#type: "button",
                        onclick: move |_| take_control(handles, true), "Take control"
                    }
                }
                if phone && !running {
                    button { class: "kanto-browser-button primary", r#type: "button", disabled: busy || menu_live.is_none(),
                        onclick: { let live = live.clone(); move |_| open_browser(handles, live.clone(), retry_signal) },
                        "Start browser"
                    }
                }
                if link == Link::Lost || (menu_live.is_some() && !running && view.is_some()) {
                    button { class: "kanto-browser-button primary", r#type: "button", disabled: busy || menu_live.is_none(),
                        onclick: move |_| {
                            let mut retry = retry_signal;
                            let next = retry.peek().saturating_add(1);
                            retry.set(next);
                        },
                        if link == Link::Lost { "Reconnect" } else { "Refresh" }
                    }
                }
            }
    };
    let actions = rsx! {
        div { class: "kanto-browser-actions",
            details { class: "kanto-browser-preferences",
                summary { aria_label: "Browser settings", title: "Browser settings",
                    svg { view_box: "0 0 24 24", width: "16", height: "16", fill: "currentColor", "aria-hidden": "true",
                        circle { cx: "5", cy: "12", r: "1.7" } circle { cx: "12", cy: "12", r: "1.7" } circle { cx: "19", cy: "12", r: "1.7" }
                    }
                }
                {menu_content.clone()}
            }
        }
    };
    rsx! {
        style { {include_str!("style.css")} }
        div { class: "kanto-browser", id: "browser-{pane}-{tab}", "data-phone": phone.to_string(), "data-desktop": desktop.to_string(),
            if let Some(error) = error {
                crate::features::errors::ErrorDialog { error,
                    on_close: move |_| { let mut state = handles.state; state.write().error = None; },
                    on_retry: { let live = live.clone(); move |_| {
                        if !handles.state.peek().running() { open_browser(handles, live.clone(), retry_signal); }
                        else if handles.state.peek().link == Link::Lost {
                            let mut retry = retry_signal; let next = retry.peek().saturating_add(1); retry.set(next);
                        } else { let address = handles.state.peek().address.clone(); navigate(handles, &address); }
                    } },
                }
            }
            if phone {
                div { class: "phone-tool-top phone-address",
                    div { class: "phone-address-pill", "data-editing": editing().to_string(),
                        span { class: "phone-address-site", aria_hidden: "true",
                            if editing() || page_url.is_empty() {
                                svg { view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE,
                                    path { d: "m21 21-4.34-4.34" } circle { cx: "11", cy: "11", r: "8" }
                                }
                            } else if let Some(icon) = page_icon.clone() {
                                img { class: "phone-site-icon", src: "{icon}", alt: "" }
                            } else {
                                svg { view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE,
                                    circle { cx: "12", cy: "12", r: "10" }
                                    path { d: "M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20" }
                                    path { d: "M2 12h20" }
                                }
                            }
                        }
                        input {
                            class: "phone-address-input",
                            r#type: "text",
                            aria_label: "Search or enter address",
                            placeholder: "Search or enter address",
                            value: if editing() { address.clone() } else { crate::features::workspace::shown_url(&address).to_owned() },
                            spellcheck: "false",
                            autocomplete: "off",
                            autocapitalize: "off",
                            enterkeyhint: "go",
                            inputmode: "url",
                            disabled: live.is_none(),
                            onmounted: {
                                let blank = page_url.is_empty() && address.is_empty() && active;
                                move |event: MountedEvent| {
                                    address_mount.set(Some(event.data()));
                                    // A new tab opens with its address field ready to type.
                                    if blank { spawn(async move { let _ = event.data().set_focus(true).await; }); }
                                }
                            },
                            onfocus: move |_| editing.set(true),
                            onblur: move |_| editing.set(false),
                            oninput: move |event: FormEvent| {
                                let mut state = handles.state;
                                let mut shown = state.write();
                                shown.address = event.value();
                                shown.address_edited = true;
                            },
                            onkeydown: {
                                let live = live.clone();
                                let page_url = page_url.clone();
                                move |event: KeyboardEvent| {
                                    if event.is_composing() { return; }
                                    if event.key() == Key::Enter {
                                        event.prevent_default();
                                        let address = handles.state.peek().address.trim().to_owned();
                                        editing.set(false);
                                        if let Some(field) = address_mount.peek().clone() {
                                            spawn(async move { let _ = field.set_focus(false).await; });
                                        }
                                        if address.is_empty() || address == page_url { return; }
                                        match phone_address(&address) {
                                            Ok(url) => {
                                                pending_address.set(Some(url));
                                                control_requested.set(false);
                                                if !running { open_browser(handles, live.clone(), retry_signal); }
                                            }
                                            Err(error) => { let mut state = handles.state; state.write().error = Some(error.into()); }
                                        }
                                    } else if event.key() == Key::Escape {
                                        event.prevent_default(); event.stop_propagation();
                                        editing.set(false);
                                        let mut state = handles.state;
                                        let mut shown = state.write();
                                        shown.address = page_url.clone();
                                        shown.address_edited = false;
                                        drop(shown);
                                        if let Some(field) = address_mount.peek().clone() {
                                            spawn(async move { let _ = field.set_focus(false).await; });
                                        }
                                    }
                                }
                            },
                        }
                        if editing() {
                            if !address.is_empty() {
                                button { class: "phone-address-action", r#type: "button", aria_label: "Clear",
                                    onpointerdown: move |event: PointerEvent| event.prevent_default(),
                                    onclick: move |_| {
                                        let mut state = handles.state;
                                        let mut shown = state.write();
                                        shown.address = String::new();
                                        shown.address_edited = true;
                                    },
                                    svg { view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
                                        path { d: "M18 6 6 18" } path { d: "m6 6 12 12" }
                                    }
                                }
                            }
                        } else if !page_url.is_empty() {
                            button { class: "phone-address-action", r#type: "button", aria_label: "Reload", disabled: !can_act,
                                onclick: move |_| { act(handles, BrowserCommand::Press { key: "F5".into() }); },
                                svg { view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
                                    path { d: "M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8" } path { d: "M21 3v5h-5" }
                                }
                            }
                        }
                    }
                    if loading && !phone_blank { div { class: "phone-address-progress", role: "progressbar", aria_label: "Loading" } }
                }
            }
            if desktop || phone || view.is_some() {
                div { class: "kanto-browser-tabs", role: "tablist", aria_label: "Browser tabs",
                    hidden: desktop || (phone && (!has_tabs || !controls())),
                    for (id, label, selected) in tabs {
                        div { key: "{id}", class: "kanto-browser-tab-row",
                            button { class: "kanto-browser-tab", r#type: "button", role: "tab",
                                aria_selected: selected.to_string(),
                                disabled: !can_act,
                                onclick: move |_| { act(handles, BrowserCommand::SelectTab { tab: id }); },
                                "{label}"
                            }
                            button { class: "kanto-browser-tab-close", r#type: "button",
                                aria_label: "Close browser tab",
                                disabled: !can_act,
                                onclick: move |_| { act(handles, BrowserCommand::CloseTab { tab: id }); },
                                "×"
                            }
                        }
                    }
                    button { class: "kanto-browser-tab-new", r#type: "button", aria_label: "New browser tab",
                        disabled: !can_act,
                        onclick: move |_| { act(handles, BrowserCommand::NewTab { url: None }); },
                        "+"
                    }
                }
                if !phone {
                div { class: "kanto-browser-address", "data-navigation": "true",
                    button { class: "kanto-browser-icon", r#type: "button", aria_label: "Back", title: "Back",
                        disabled: !can_act,
                        onclick: move |_| { act(handles, BrowserCommand::Press { key: "Alt+ArrowLeft".into() }); },
                        if desktop { NavigationArrow { forward: false } } else { "←" }
                    }
                    button { class: "kanto-browser-icon", r#type: "button", aria_label: "Forward", title: "Forward",
                        disabled: !can_act,
                        onclick: move |_| { act(handles, BrowserCommand::Press { key: "Alt+ArrowRight".into() }); },
                        if desktop { NavigationArrow { forward: true } } else { "→" }
                    }
                    button { class: "kanto-browser-icon", r#type: "button", aria_label: "Reload", title: "Reload",
                        disabled: !can_act,
                        onclick: move |_| { act(handles, BrowserCommand::Press { key: "F5".into() }); },
                        svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE,
                            view_box: "0 0 24 24", class: "size-4", "aria-hidden": "true",
                            path { d: "M21 12a9 9 0 1 1-2.64-6.36L21 8M21 3v5h-5" }
                        }
                    }
                    label { class: if desktop { "kanto-browser-address-field" } else { "kanto-browser-address-inline" },
                    if desktop { crate::components::shared::icons::MatchIcon { name: "search" } }
                    input {
                        class: "kanto-browser-url",
                        r#type: "text",
                        aria_label: if desktop { "Search or enter address" } else { "Address" },
                        placeholder: "Search or enter address",
                        value: "{address}",
                        spellcheck: "false",
                        autocomplete: "off",
                        disabled: live.is_none(),
                        onmounted: move |event: MountedEvent| {
                            if blank_page {
                                spawn(async move { let _ = event.data().set_focus(true).await; });
                            }
                        },
                        oninput: move |event: FormEvent| {
                            let mut state = handles.state;
                            let mut shown = state.write();
                            shown.address = event.value();
                            shown.address_edited = true;
                        },
                        onkeydown: move |event: KeyboardEvent| {
                            if event.is_composing() { return; }
                            if event.key() == Key::Enter {
                                event.prevent_default();
                                let address = handles.state.peek().address.clone();
                                if desktop {
                                    match phone_address(&address) {
                                        Ok(url) => {
                                            pending_address.set(Some(url));
                                            control_requested.set(false);
                                            if !running { open_browser(handles, live_for_address.clone(), retry_signal); }
                                            // As in a browser, the keyboard moves from the address to the page.
                                            if let Some(surface) = surface_mount.peek().clone().filter(|_| desktop) {
                                                spawn(async move { let _ = surface.set_focus(true).await; });
                                            }
                                        }
                                        Err(error) => { let mut state = handles.state; state.write().error = Some(error.into()); }
                                    }
                                } else { navigate(handles, &address); }
                            } else if desktop && event.key() == Key::Escape {
                                event.prevent_default(); event.stop_propagation();
                                let mut state = handles.state;
                                let mut shown = state.write();
                                shown.address = shown.view.as_ref().and_then(|view| view.tabs.iter().find(|tab| tab.active)).map(|tab| tab.url.clone()).unwrap_or_default();
                                shown.address_edited = false;
                            }
                        },
                    }
                    }
                    super::files::BrowserFiles { app, scope: scope.clone(), handles, connected: live.is_some() }
                    button { class: "kanto-browser-button", r#type: "button", hidden: desktop, disabled: !can_act,
                        onclick: move |_| {
                            let address = handles.state.peek().address.clone();
                            navigate(handles, &address);
                        },
                        "Go"
                    }
                    {actions}
                }
                }
            }
            div { class: "kanto-browser-surface", aria_busy: loading.to_string(),
                onresize: move |event: ResizeEvent| {
                    if let Ok(size) = event.data().get_border_box_size() {
                        panel_size.set(input::viewport_size(size.width, size.height));
                    }
                },
                tabindex: if desktop && can_act { "0" } else { "-1" },
                aria_label: "Browser page",
                onmounted: move |event: MountedEvent| surface_mount.set(Some(event.data())),
                onkeydown: {
                    let pressed = pressed.clone();
                    move |event: KeyboardEvent| {
                        if !keyboard || !can_act || event.is_composing() || event.key() == Key::Tab { return; }
                        // Ctrl+T opens a workspace tab, as it opens a tab in a browser; pane moves and
                        // app shortcuts stay with the app.
                        if desktop && (crate::features::workspace::opens_new_tab(&event)
                            || crate::components::shared::command_picker::app_key(&event)) { return; }
                        if live_video {
                            if let Some((code, key)) = input::live_key(&event.key(), &event.code(), event.modifiers()) {
                                event.prevent_default(); event.stop_propagation();
                                pressed.borrow_mut().insert(code.clone(), key.clone());
                                viewer::send_live(handles, BrowserInputEvent::Key { code, key, down: true });
                            }
                        } else if let Some(command) = input::key_command(event.key(), event.modifiers()) {
                            event.prevent_default(); event.stop_propagation();
                            act(handles, command);
                        }
                    }
                },
                onkeyup: {
                    let pressed = pressed.clone();
                    move |event: KeyboardEvent| {
                        let code = event.code().to_string();
                        if let Some(key) = pressed.borrow_mut().remove(&code) {
                            event.prevent_default(); event.stop_propagation();
                            viewer::send_live(handles, BrowserInputEvent::Key { code, key, down: false });
                        }
                    }
                },
                // The page shows a caret only while its view has the keyboard, as in a browser.
                onfocus: move |_| { if keyboard && can_act { act(handles, BrowserCommand::Focus { focused: true }); } },
                onblur: {
                    let pressed = pressed.clone();
                    move |_| {
                        release_keys(handles, &pressed);
                        if keyboard && can_act { act(handles, BrowserCommand::Focus { focused: false }); }
                    }
                },
                oncompositionend: move |event: CompositionEvent| {
                    if keyboard && can_act {
                        let text = event.data().data();
                        if !text.is_empty() { act(handles, BrowserCommand::Type { text }); }
                    }
                },
                onclick: move |event: MouseEvent| {
                    let Some(surface) = surface_mount.peek().clone() else {
                        return;
                    };
                    let lease = handles.state.peek().input_lease();
                    if live_video {
                        spawn(async move { let _ = surface.set_focus(true).await; });
                        return;
                    }
                    if !viewer::auto_control(handles) { return; }
                    let point = event.element_coordinates();
                    let size = handles.state.peek().picture_size();
                    viewer::send(
                        handles,
                        Job::Click {
                            lease,
                            point: (point.x, point.y),
                            frame: size,
                            surface,
                        },
                    );
                    let focus = if desktop { surface_mount.peek().clone() } else { composer_mount.peek().clone() };
                    if let Some(element) = focus {
                        spawn(async move {
                            let _ = element.set_focus(true).await;
                        });
                    }
                },
                onwheel: move |event: WheelEvent| {
                    event.prevent_default();
                    if let Some(video) = shown_video(handles) {
                        let point = event.client_coordinates();
                        if let Some((x, y)) = video.point((point.x, point.y), false) {
                            viewer::wheel_live(handles, x, y, event.delta());
                        }
                    } else {
                        if viewer::auto_control(handles) {
                            viewer::send(handles, Job::AutoInput(input::wheel_command(event.delta())));
                        }
                    }
                },
                // Over the page, as in a browser: a bar that took its own row would resize the
                // page at every load, and a resize hides the picture until the page fits again.
                if loading && !phone {
                    div { class: "kanto-browser-loading", role: "progressbar", aria_label: "Loading page" }
                }
                if browser_video::supported() && running {
                    canvas {
                        class: if live_video && !blank_page && !phone_blank { "kanto-browser-video" } else { "kanto-browser-video kanto-browser-video-waiting" },
                        onmounted: move |event: MountedEvent| {
                            let element = event.data();
                            let mut slot = handles.video_element;
                            slot.set(Some(element.clone()));
                            if let Some(video) = handles.video.peek().as_ref() { video.attach(&element); }
                        },
                        onpointerdown: move |event: PointerEvent| pointer_button(handles, &event, true),
                        onpointerup: move |event: PointerEvent| pointer_button(handles, &event, false),
                        onpointermove: move |event: PointerEvent| {
                            if let Some(video) = shown_video(handles) {
                                let point = event.client_coordinates();
                                if let Some((x, y)) = video.point((point.x, point.y), false) {
                                    viewer::send_live(handles, BrowserInputEvent::Move { x, y });
                                }
                            }
                        },
                        oncontextmenu: move |event| event.prevent_default(),
                    }
                }
                if let Some(taken) = elsewhere_now {
                    div { class: "kanto-browser-start kanto-browser-elsewhere", role: "status",
                        p { if taken { "Another Kanto window took this browser." } else { "Another Kanto window is using this browser." } }
                        button { class: "kanto-browser-button primary", r#type: "button", disabled: live.is_none(),
                            onclick: move |event: MouseEvent| {
                                event.stop_propagation();
                                // The other page loses the browser once this one takes it.
                                elsewhere.set(None);
                                take_over.set(true);
                                let mut retry = retry_signal;
                                let next = retry.peek().saturating_add(1);
                                retry.set(next);
                            },
                            "Use here"
                        }
                    }
                } else if phone_blank {
                    recent::Recent { pages: recent_pages, disabled: live.is_none(),
                        onaddress: { let live = live.clone(); move |url: String| {
                            pending_address.set(Some(url));
                            control_requested.set(false);
                            if !running { open_browser(handles, live.clone(), retry_signal); }
                        } },
                    }
                } else if live_video && !blank_page {
                } else if blank_page {
                    div { class: "kanto-browser-blank",
                        for (name, url) in [("Google", "https://www.google.com"), ("Wikipedia", "https://en.wikipedia.org"), ("GitHub", "https://github.com"), ("YouTube", "https://www.youtube.com")] {
                            button { class: "kanto-browser-tile", r#type: "button", disabled: live.is_none(),
                                onclick: { let live = live.clone(); move |event: MouseEvent| {
                                    event.stop_propagation();
                                    pending_address.set(Some(url.into()));
                                    control_requested.set(false);
                                    if !running { open_browser(handles, live.clone(), retry_signal); }
                                } },
                                span { class: "kanto-browser-tile-icon", SiteMark { name } }
                                span { "{name}" }
                            }
                        }
                    }
                } else if let Some(src) = frame_src {
                    img { class: "kanto-browser-frame", alt: "Browser page", src: "{src}", draggable: "false" }
                } else if desktop && !running && (start_failed || !waiting && !loading) {
                    div { class: "kanto-browser-start",
                        button { class: "kanto-browser-button primary", r#type: "button", disabled: busy || live.is_none(),
                            onclick: move |event: MouseEvent| { event.stop_propagation(); open_browser(handles, live.clone(), retry_signal); },
                            "Start browser"
                        }
                    }
                } else if waiting || loading {
                } else if let Some(hint) = picture_hint {
                    p { class: "kanto-browser-placeholder", "{hint}" }
                }
            }
            if running && !desktop {
                details { class: "kanto-browser-input-controls", open: !phone || controls(), hidden: phone && !controls(),
                summary { hidden: !desktop, "Page input" }
                div { class: "kanto-browser-address",
                    input {
                        class: "kanto-browser-url",
                        r#type: "text",
                        aria_label: "Text for the page",
                        placeholder: "Text for the page",
                        value: "{draft_text}",
                        spellcheck: "false",
                        autocomplete: "off",
                        autocapitalize: "off",
                        onmounted: move |event: MountedEvent| composer_mount.set(Some(event.data())),
                        oninput: move |event: FormEvent| {
                            let mut draft = handles.draft;
                            draft.set(event.value());
                        },
                        onkeydown: move |event: KeyboardEvent| {
                            if event.key().to_string() == "Enter" && !event.is_composing() {
                                send_text(handles);
                            }
                        },
                    }
                    button { class: "kanto-browser-button primary", r#type: "button", disabled: !can_send,
                        onclick: move |_| send_text(handles),
                        "Send to page"
                    }
                }
                div { class: "kanto-browser-keys", role: "toolbar", aria_label: "Page keys", hidden: phone && !controls(),
                    for (label, key) in KEYS {
                        button { key: "{key}", class: "kanto-browser-key", r#type: "button", aria_label: "{key}",
                            disabled: !can_act,
                            onclick: move |_| { act(handles, BrowserCommand::Press { key: key.into() }); },
                            "{label}"
                        }
                    }
                    button { class: "kanto-browser-key", r#type: "button", aria_label: "Scroll up",
                        disabled: !can_act,
                        onclick: move |_| { act(handles, BrowserCommand::Wheel { dx: 0, dy: -SCROLL_STEP }); },
                        "Scroll up"
                    }
                    button { class: "kanto-browser-key", r#type: "button", aria_label: "Scroll down",
                        disabled: !can_act,
                        onclick: move |_| { act(handles, BrowserCommand::Wheel { dx: 0, dy: SCROLL_STEP }); },
                        "Scroll down"
                    }
                }
            }
            }
            if !phone {
                if let Some(text) = status {
                    p { class: "kanto-browser-status", role: "status", "{text}" }
                }
            }
            if phone && active && scope_current && settings() {
                crate::components::mobile::sheet::Sheet { label: "Browser settings", gate: settings_gate, variant: "tools", id: format!("phone-browser-settings-{pane}-{tab}"),
                    on_close: move |_| {
                        settings.set(false);
                        crate::primitives::focus::request(&format!("phone-tools-more-{pane}"));
                    },
                    div { class: "phone-browser-settings",
                        {menu_content}
                        super::files::BrowserFiles { app, scope: scope.clone(), handles, connected }
                    }
                }
            }
        }
    }
}

#[component]
fn NavigationArrow(forward: bool) -> Element {
    rsx! {
        svg { width: "16", height: "16", view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
            path { d: if forward { "M5 12h14m-6-6 6 6-6 6" } else { "M19 12H5m6-6-6 6 6 6" } }
        }
    }
}

/// Local marks avoid contacting third-party sites before the user opens them.
#[component]
fn SiteMark(name: &'static str) -> Element {
    rsx! {
        svg { width: "20", height: "20", view_box: "0 0 24 24", "aria-hidden": "true",
            match name {
                "GitHub" => rsx! {
                    rect { width: "24", height: "24", rx: "4", fill: "#fff" }
                    path { fill: "#181818", d: "M12 2a10 10 0 0 0-3.16 19.49c.5.09.68-.22.68-.48v-1.86c-2.78.6-3.37-1.18-3.37-1.18-.45-1.16-1.11-1.47-1.11-1.47-.91-.62.07-.61.07-.61 1 .07 1.53 1.03 1.53 1.03.89 1.53 2.34 1.09 2.91.83.09-.65.35-1.09.64-1.34-2.22-.25-4.55-1.11-4.55-4.94 0-1.09.39-1.98 1.03-2.68-.1-.25-.45-1.27.1-2.65 0 0 .84-.27 2.75 1.02a9.58 9.58 0 0 1 5 0c1.91-1.29 2.75-1.02 2.75-1.02.55 1.38.2 2.4.1 2.65.64.7 1.03 1.59 1.03 2.68 0 3.84-2.34 4.69-4.57 4.94.36.31.68.92.68 1.85v2.75c0 .27.18.58.69.48A10 10 0 0 0 12 2Z" }
                },
                "YouTube" => rsx! {
                    rect { width: "24", height: "24", rx: "4", fill: "#fff" }
                    rect { x: "3", y: "6", width: "18", height: "12", rx: "4", fill: "#f03" }
                    path { d: "m10 9 6 3-6 3Z", fill: "#fff" }
                },
                "Wikipedia" => rsx! {
                    rect { width: "24", height: "24", rx: "3", fill: "#fff" }
                    text { x: "12", y: "18", text_anchor: "middle", font_family: "serif", font_size: "20", fill: "#181818", "W" }
                },
                _ => rsx! {
                    rect { width: "24", height: "24", rx: "4", fill: "#fff" }
                    circle { cx: "10.5", cy: "10.5", r: "4", fill: "none", stroke: "#0878e8", stroke_width: "2" }
                    path { d: "m14 14 4 4", stroke: "#0878e8", stroke_width: "2" }
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_tab_navigation_waits_for_its_binding_and_selection() {
        assert!(!navigation_ready(true, None, None, false));
        assert!(!navigation_ready(true, Some(8), Some(7), false));
        assert!(!navigation_ready(true, Some(8), Some(8), true));
        assert!(navigation_ready(true, Some(8), Some(8), false));
        assert!(navigation_ready(false, None, None, false));
    }

    #[test]
    fn start_sites_use_local_marks_without_network_requests() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                for name in ["Google", "Wikipedia", "GitHub", "YouTube"] { SiteMark { name } }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert_eq!(html.matches("<svg").count(), 4);
        assert!(!html.contains("<img"));
        assert!(!html.contains("https://"));
    }

    #[test]
    fn addresses_support_searches_local_hosts_and_secure_sites() {
        assert_eq!(
            normalized_url(" kanto rust UI ").unwrap(),
            "https://www.google.com/search?q=kanto%20rust%20UI"
        );
        assert_eq!(
            normalized_url("研究 & notes").unwrap(),
            "https://www.google.com/search?q=%E7%A0%94%E7%A9%B6%20%26%20notes"
        );
        assert_eq!(
            normalized_url("localhost:3000/path").unwrap(),
            "http://localhost:3000/path"
        );
        assert_eq!(
            normalized_url("127.0.0.1:8080").unwrap(),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            normalized_url("example.com/a?q=b").unwrap(),
            "https://example.com/a?q=b"
        );
        assert!(normalized_url("file:///etc/passwd").is_err());
        assert!(normalized_url(" ").is_err());
    }

    #[test]
    fn oversized_addresses_have_feedback_before_navigation_is_sent() {
        let address = format!("https://example.com/{}", "x".repeat(MAX_URL));
        assert_eq!(
            normalized_url(&address).unwrap_err(),
            format!("Address exceeds {MAX_URL} bytes.")
        );
        let bare = "x".repeat(MAX_URL);
        assert!(
            normalized_url(&bare).is_err(),
            "the https prefix counts toward the limit"
        );
        let exact = format!("https://{}", "x".repeat(MAX_URL - 8));
        assert_eq!(normalized_url(&exact).unwrap(), exact);
    }

    #[test]
    fn phone_addresses_open_hosts_and_encode_search_terms() {
        for (input, expected) in [
            (" example.com/path ", "https://example.com/path"),
            ("localhost:8080", "http://localhost:8080"),
            ("127.0.0.1:3000/x", "http://127.0.0.1:3000/x"),
            ("https://example.com/?x=1", "https://example.com/?x=1"),
            (
                "sample size",
                "https://www.google.com/search?q=sample%20size",
            ),
            (
                "a&b + café",
                "https://www.google.com/search?q=a%26b%20%2B%20caf%C3%A9",
            ),
            (
                "javascript:alert(1)",
                "https://www.google.com/search?q=javascript%3Aalert(1)",
            ),
        ] {
            assert_eq!(phone_address(input).unwrap(), expected);
        }
        assert!(phone_address(" ").is_err());
        assert!(phone_address(&"é".repeat(MAX_URL)).is_err());
    }

    #[test]
    fn agent_access_choices_use_plain_words() {
        let labels: Vec<_> = GRANTS.iter().map(|(_, label)| *label).collect();
        assert_eq!(labels, ["Off", "Watch", "Use"]);
        assert_eq!(
            GRANTS.map(|(grant, _)| grant),
            [
                BrowserGrant::None,
                BrowserGrant::ReadOnly,
                BrowserGrant::Full
            ]
        );
    }

    #[test]
    fn the_picture_area_says_what_to_expect_without_repeating_an_error() {
        assert_eq!(picture_hint(true, false), Some("Waiting for the picture…"));
        assert_eq!(
            picture_hint(false, false),
            Some("Start the browser to see it here.")
        );
        assert_eq!(picture_hint(false, true), None);
    }
}
