//! One viewer run owns its event stream and its daemon input peer. While the peer is
//! connected, the stream carries the live picture and sound. Stopping the run closes the
//! peer and releases its input lease. Builds without a live receiver use the silent
//! picture stream instead.
use super::{
    input,
    operations::{self, Client, Outcome, Ticket},
    state::{Audio, Frame, Link, State},
};
use crate::{
    features::errors::{self, Error},
    platform::browser_video::{self, LiveVideo, VideoEvent},
};
use dioxus::{core::Task, prelude::*};
use futures_channel::mpsc::{Receiver, Sender};
use futures_util::StreamExt;
use kanto_client::{browser_sessions::BrowserEvents, connection::ClientError};
use kanto_contracts::browser::{
    BrowserCommand, BrowserControl, BrowserError, BrowserInput, BrowserInputEvent,
    BrowserInputLease, BrowserPhase, BrowserSessionAction, BrowserStreamEvent,
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc, time::Duration};

const INPUT_QUEUE_LIMIT: usize = 64;

/// Copy handles to everything a run reads or writes.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Handles {
    pub state: Signal<State>,
    pub visible: Signal<bool>,
    pub generation: Signal<u64>,
    pub run: Signal<Option<Run>>,
    /// The picture area. The page follows its size without taking input.
    pub surface: Signal<Option<Rc<MountedData>>>,
    /// Text composed for the page, cleared only after acceptance.
    pub draft: Signal<String>,
    /// Live video, once connected.
    pub video: Signal<Option<Rc<LiveVideo>>>,
    /// The `canvas` element live video is drawn in.
    pub video_element: Signal<Option<Rc<MountedData>>>,
    /// Whether live video has drawn its first picture, so it replaces the picture stream.
    pub video_shown: Signal<bool>,
}

/// A client session compared by identity, so a new machine, account or sign-in restarts the run.
#[derive(Clone)]
pub(super) struct Live(pub Rc<Client>);

impl PartialEq for Live {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// Human input and control, executed in order. Each lease is the one captured when the
/// person acted, and is only echoed back to the runtime.
pub(super) enum Job {
    Input {
        lease: BrowserInputLease,
        command: BrowserCommand,
    },
    /// A pointer position in the picture surface, mapped against the surface's size
    /// when the job runs, so a resize between press and send cannot shift the click.
    Click {
        lease: Option<BrowserInputLease>,
        point: (f64, f64),
        frame: (f64, f64),
        surface: Rc<MountedData>,
    },
    /// Sizes the page to the picture area, measured when the job runs.
    Fit {
        lease: BrowserInputLease,
        surface: Rc<MountedData>,
    },
    Control(BrowserControl),
    AutoTake,
    Live(BrowserInputEvent),
    AutoInput(BrowserCommand),
    Resize {
        width: u32,
        height: u32,
    },
}

/// The tasks and identity of the active run.
pub(super) struct Run {
    tasks: Vec<Task>,
    ticket: Ticket,
    profile: String,
    queue: Rc<InputQueue>,
}

struct InputQueue {
    closed: std::cell::Cell<bool>,
    pending: RefCell<VecDeque<Job>>,
    wake: RefCell<Sender<()>>,
}
impl InputQueue {
    fn close(&self) {
        self.closed.set(true);
        self.pending.borrow_mut().clear();
        let _ = self.wake.borrow_mut().try_send(());
    }
    fn push(&self, job: Job) -> bool {
        if self.closed.get() {
            return false;
        }
        let mut pending = self.pending.borrow_mut();
        if matches!(&job, Job::Control(BrowserControl::Release { .. })) {
            // The in-flight request still settles. Discard actions that have not
            // been sent so Release follows it, rather than a stale input backlog.
            pending.clear();
        } else if matches!(&job, Job::Fit { .. })
            && pending
                .iter()
                .any(|queued| matches!(queued, Job::Fit { .. }))
        {
            // One queued fit measures the latest size, so a resize drag sends one request.
            return true;
        } else if pending.len() >= INPUT_QUEUE_LIMIT {
            return false;
        }
        pending.push_back(job);
        let _ = self.wake.borrow_mut().try_send(());
        true
    }
}

pub(super) fn is_current(handles: Handles, generation: u64) -> bool {
    *handles.generation.peek() == generation
}

/// Whether this projection belongs to the exact currently authorized client and profile.
pub(super) fn follows(handles: Handles, live: &Live, profile: &str) -> bool {
    handles
        .run
        .read()
        .as_ref()
        .is_some_and(|run| Rc::ptr_eq(&run.ticket.client, &live.0) && run.profile == profile)
}

/// A ticket for a direct request. It is valid only while the current run is.
pub(super) fn ticket(handles: Handles, live: &Live) -> Ticket {
    Ticket {
        client: live.0.clone(),
        generation: *handles.generation.peek(),
    }
}

/// Starts a run for `profile` on `client`. The caller stopped any previous run first.
pub(super) fn start(
    handles: Handles,
    client: Rc<Client>,
    profile: String,
    target: Option<u32>,
    workspace: bool,
) {
    let mut generation = handles.generation;
    let next = handles.generation.peek().saturating_add(1);
    generation.set(next);
    // Every run re-reads the session, so the previous projection is never shown again.
    let mut state = handles.state;
    state.write().reset_projection();
    state.write().target = target;
    let ticket = Ticket {
        client,
        generation: next,
    };
    let (wake, jobs) = futures_channel::mpsc::channel(1);
    let queue = Rc::new(InputQueue {
        closed: std::cell::Cell::new(false),
        pending: RefCell::new(VecDeque::new()),
        wake: RefCell::new(wake),
    });
    let tasks = vec![spawn(run_stream(
        handles,
        ticket.clone(),
        profile.clone(),
        queue.clone(),
        workspace,
    ))];
    // A dispatched Take must settle even if the pane is disposed, so its returned
    // lease can be released. The closed queue prevents any further input.
    dioxus::core::spawn_forever(run_jobs(
        handles,
        queue.clone(),
        jobs,
        ticket.clone(),
        profile.clone(),
    ));
    let mut run = handles.run;
    run.set(Some(Run {
        tasks,
        ticket,
        profile,
        queue,
    }));
}

/// Ends the active run: cancels its tasks, releases a lease this client holds, and
/// drops the audio device. The browser itself keeps running in the runtime.
pub(super) fn stop(handles: Handles, audio: Audio) {
    let mut run_slot = handles.run;
    let previous = run_slot.write().take();
    let mut generation = handles.generation;
    let next = handles.generation.peek().saturating_add(1);
    generation.set(next);
    let held = handles.state.peek().held;
    if let Some(run) = previous {
        run.queue.close();
        for task in run.tasks {
            task.cancel();
        }
        if let Some(lease) = held {
            dioxus::core::spawn_forever(release(run.ticket, run.profile, lease));
        }
    }
    stop_audio(handles, audio);
    end_video(handles);
    let mut state_slot = handles.state;
    let mut state = state_slot.write();
    state.link = Link::Idle;
    state.held = None;
    state.busy = false;
}

/// Hands one human input or control to the active run. False when no run is live.
pub(super) fn send(handles: Handles, job: Job) -> bool {
    let releasing = matches!(&job, Job::Control(BrowserControl::Release { .. }));
    let automatic = matches!(&job, Job::Fit { .. } | Job::Resize { .. } | Job::AutoTake);
    let sent = handles
        .run
        .peek()
        .as_ref()
        .is_some_and(|run| run.queue.push(job));
    if sent && releasing {
        let mut state = handles.state;
        state.write().held = None;
    }
    if !sent && !automatic {
        let mut state = handles.state;
        state.write().error = Some(
            "Browser input is busy. Wait for the pending action before sending more input.".into(),
        );
    }
    sent
}

/// Applies a direct request's reply (view or refusal) to the state of the current run.
pub(super) fn request_view(
    handles: Handles,
    generation: u64,
    outcome: Outcome<kanto_contracts::browser::BrowserSessionView>,
    requested: bool,
) {
    if !is_current(handles, generation) {
        return;
    }
    let mut state = handles.state;
    match outcome {
        Ok(Ok(view)) => {
            state.write().apply_view(view);
            if requested {
                state.write().error = None;
            }
        }
        Ok(Err(error)) if requested => state.write().error = refusal(&error),
        Err(error) if requested => state.write().error = client_error(&error),
        _ => {}
    }
}

/// Refusals that describe a normal state are not errors: nothing is running yet.
pub(super) fn refusal(error: &BrowserError) -> Option<Error> {
    match error {
        BrowserError::NotRunning => None,
        BrowserError::Unauthorized if errors::session(&ClientError::Unauthorized) => None,
        other => Some(Error::browser(other)),
    }
}

pub(super) fn client_error(error: &ClientError) -> Option<Error> {
    if errors::session(error) {
        None
    } else {
        Some(Error::client(error))
    }
}

async fn release(ticket: Ticket, profile: String, lease: BrowserInputLease) {
    let request = operations::session(
        &ticket,
        profile,
        BrowserSessionAction::Control {
            control: BrowserControl::Release { lease },
        },
    );
    futures_util::pin_mut!(request);
    let _ =
        futures_util::future::select(request, futures_timer::Delay::new(Duration::from_secs(10)))
            .await;
}

async fn run_stream(
    handles: Handles,
    ticket: Ticket,
    profile: String,
    queue: Rc<InputQueue>,
    _workspace: bool,
) {
    let mut state = handles.state;
    let generation = ticket.generation;
    let outcome = operations::session(&ticket, profile.clone(), BrowserSessionAction::View).await;
    if !is_current(handles, generation) {
        return;
    }
    state.write().loaded = true;
    match outcome {
        Ok(Ok(view)) => {
            let running = view.phase == BrowserPhase::Running;
            state.write().apply_view(view);
            if !running || !is_current(handles, generation) {
                state.write().link = Link::Idle;
                return;
            }
        }
        _ => {
            state.write().link = Link::Idle;
            return;
        }
    }
    state.write().link = Link::Connecting;
    let events = operations::events(&ticket, profile.clone()).await;
    if !is_current(handles, generation) {
        return;
    }
    let mut events = match events {
        Ok(events) => events,
        Err(_) => {
            state.write().link = Link::Lost;
            queue.close();
            return;
        }
    };
    state.write().link = Link::Live;
    // The runtime answers live video only for a client that is watching, so it
    // connects once the stream is open.
    if browser_video::supported() {
        let video = spawn(run_video(handles, ticket.clone(), profile.clone()));
        let current = is_current(handles, generation);
        let mut run = handles.run;
        let mut slot = run.write();
        match slot.as_mut() {
            Some(run) if current => run.tasks.push(video),
            _ => video.cancel(),
        }
    }
    loop {
        let next = BrowserEvents::next(&mut events).await;
        if !is_current(handles, generation) {
            return;
        }
        match next {
            Ok(Some(event)) => {
                if !apply_event(handles, event) {
                    break;
                }
            }
            Ok(None) | Err(_) => break,
        }
    }
    // Let the in-flight action settle, but never send its queued successors.
    queue.close();
    let held = state.write().held.take();
    if let Some(lease) = held {
        dioxus::core::spawn_forever(release(ticket, profile, lease));
    }
    stop_audio(handles, Audio::Off);
    end_video(handles);
    let mut shown = state.write();
    shown.link = Link::Lost;
    if let Some(view) = shown.view.as_mut() {
        view.phase = BrowserPhase::Ended;
    }
    shown.frame = None;
}

/// Returns false when the stream has ended.
fn apply_event(handles: Handles, event: BrowserStreamEvent) -> bool {
    let mut state = handles.state;
    match event {
        BrowserStreamEvent::Status { view } => {
            let running = view.phase == BrowserPhase::Running;
            state.write().apply_view(view);
            if !running {
                return false;
            }
        }
        // Live video already shows the page.
        BrowserStreamEvent::Frame { .. } if *handles.video_shown.peek() => {}
        BrowserStreamEvent::Frame {
            sequence,
            tab,
            width,
            height,
            data,
            ..
        } => {
            state.write().apply_frame(Frame {
                tab,
                sequence,
                width,
                height,
                data,
            });
        }
        BrowserStreamEvent::Video {
            part, hidden, data, ..
        } => {
            if let Some(video) = handles.video.peek().as_ref() {
                video.picture(part, hidden, &data);
            }
        }
        BrowserStreamEvent::Sound { data } => {
            if let Some(video) = handles.video.peek().as_ref() {
                video.sound(&data);
            }
        }
        BrowserStreamEvent::Gap { .. } => {
            if let Some(video) = handles.video.peek().as_ref() {
                video.gap();
            }
        }
        BrowserStreamEvent::Ended { .. } => {
            let mut shown = state.write();
            if let Some(view) = shown.view.as_mut() {
                view.phase = BrowserPhase::Ended;
            }
            shown.frame = None;
            shown.link = Link::Lost;
            return false;
        }
    }
    true
}

/// Connects live video for this run and connects again when it is refused or drops, since
/// the desktop panel shows only the live picture. Retries back off while it keeps failing.
async fn run_video(handles: Handles, ticket: Ticket, profile: String) {
    let mut wait = VIDEO_RETRY;
    loop {
        let shown = connect_video(handles, &ticket, profile.clone()).await;
        if !is_current(handles, ticket.generation) || handles.state.peek().link != Link::Live {
            return;
        }
        end_video(handles);
        wait = if shown {
            VIDEO_RETRY
        } else {
            (wait * 2).min(VIDEO_RETRY_MAX)
        };
        futures_timer::Delay::new(wait).await;
        if !is_current(handles, ticket.generation) {
            return;
        }
    }
}

const VIDEO_RETRY: Duration = Duration::from_millis(500);
const VIDEO_RETRY_MAX: Duration = Duration::from_secs(8);

/// One live video connection. True once it showed the page.
async fn connect_video(handles: Handles, ticket: &Ticket, profile: String) -> bool {
    let generation = ticket.generation;
    let Ok((video, input_offer)) = LiveVideo::offer().await else {
        return false;
    };
    // The runtime starts recording as it answers, and decoding needs the first parts, so
    // the receiver is in place before the request.
    let video = Rc::new(video);
    video.set_visible(*handles.visible.peek());
    if let Some(element) = handles.video_element.peek().as_ref() {
        video.attach(element);
    }
    let mut slot = handles.video;
    slot.set(Some(video.clone()));
    let answer = operations::video(ticket, profile, input_offer).await;
    if !is_current(handles, generation) {
        return false;
    }
    let connected = match answer {
        Ok(Ok(answer)) => video.accept(&answer).await.is_ok(),
        _ => false,
    };
    if !connected || !is_current(handles, generation) {
        return false;
    }
    // Like a normal browser, page sound plays; pages are muted one by one from their tabs.
    let mut state = handles.state;
    state.write().audio = Audio::Playing;
    let mut shown = false;
    while let Some(VideoEvent::Shown) = video.next_event().await {
        shown = true;
        let mut video_shown = handles.video_shown;
        video_shown.set(true);
    }
    shown
}

/// Drops live video, so the picture stream shows again.
fn end_video(handles: Handles) {
    let mut video = handles.video;
    let mut shown = handles.video_shown;
    let had_video = video.write().take().is_some();
    shown.set(false);
    // Sound that came from the video stopped with it.
    if had_video && handles.state.peek().audio == Audio::Playing {
        let mut state = handles.state;
        state.write().audio = Audio::Off;
    }
}

/// A hidden panel keeps its sound and stops drawing.
pub(super) fn set_visible(handles: Handles, visible: bool) {
    let mut slot = handles.visible;
    slot.set(visible);
    if let Some(video) = handles.video.peek().as_ref() {
        video.set_visible(visible);
    }
}

pub(super) fn set_target(handles: Handles, target: u32) {
    let mut state = handles.state;
    let mut shown = state.write();
    // An address typed on one page is not carried to another.
    if shown.target != Some(target) {
        shown.address.clear();
        shown.address_edited = false;
    }
    shown.target = Some(target);
}

/// Mutes or unmutes live video. False when no live video is connected.
pub(super) fn mute_video(handles: Handles, muted: bool) -> bool {
    let Some(video) = handles.video.peek().clone() else {
        return false;
    };
    video.set_muted(muted);
    let mut state = handles.state;
    state.write().audio = if muted { Audio::Off } else { Audio::Playing };
    true
}

/// Sends one pointer or key event over live video under the lease held right now.
pub(super) fn send_live(handles: Handles, event: BrowserInputEvent) -> bool {
    send_live_input(handles, event)
}

pub(super) fn wheel_live(
    handles: Handles,
    x: f64,
    y: f64,
    delta: dioxus::html::geometry::WheelDelta,
) -> bool {
    let (dx, dy) = super::input::wheel_pixels(delta);
    send_live_input(handles, BrowserInputEvent::Wheel { x, y, dx, dy })
}

/// Without a lease, the first gesture queues behind an automatic Take.
fn send_live_input(handles: Handles, event: BrowserInputEvent) -> bool {
    if handles.state.peek().input_lease().is_none() {
        let gesture = matches!(
            event,
            BrowserInputEvent::Button { down: true, .. } | BrowserInputEvent::Wheel { .. }
        );
        if gesture && handles.state.peek().can_auto_take() {
            let mut state = handles.state;
            state.write().busy = true;
            if !send(handles, Job::Control(BrowserControl::Take)) {
                return false;
            }
        } else if !handles.state.peek().busy {
            return false;
        }
        return send(handles, Job::Live(event));
    }
    send_live_held(handles, event)
}

/// Queue the first gesture behind an automatic Take, without replacing another holder.
pub(super) fn auto_control(handles: Handles) -> bool {
    if handles.state.peek().input_lease().is_some() {
        return true;
    }
    if !handles.state.peek().can_auto_take() {
        return false;
    }
    let mut state = handles.state;
    state.write().busy = true;
    send(handles, Job::Control(BrowserControl::Take))
}

fn send_live_held(handles: Handles, event: BrowserInputEvent) -> bool {
    let Some(lease) = handles.state.peek().input_lease() else {
        return false;
    };
    let Some(video) = handles.video.peek().clone() else {
        return false;
    };
    if event.validate().is_err() {
        return false;
    }
    video.send(BrowserInput { lease, event })
}

pub(super) fn stop_audio(handles: Handles, status: Audio) {
    if let Some(video) = handles.video.peek().as_ref() {
        video.set_muted(true);
    }
    let mut state = handles.state;
    state.write().audio = status;
}

async fn run_jobs(
    handles: Handles,
    queue: Rc<InputQueue>,
    mut wake: Receiver<()>,
    ticket: Ticket,
    profile: String,
) {
    let mut state = handles.state;
    loop {
        if queue.closed.get() {
            return;
        }
        let pending = queue.pending.borrow_mut().pop_front();
        let job = match pending {
            Some(job) => job,
            None => {
                if wake.next().await.is_none() {
                    return;
                } else {
                    continue;
                }
            }
        };
        if !is_current(handles, ticket.generation) {
            return;
        }
        let (control, taken, released) = match &job {
            Job::Control(BrowserControl::Take) | Job::AutoTake => (true, true, None),
            Job::Control(BrowserControl::Release { lease }) => (true, false, Some(*lease)),
            _ => (false, false, None),
        };
        let sent = match &job {
            Job::Input {
                command: BrowserCommand::Type { text },
                ..
            } => Some(text.clone()),
            _ => None,
        };
        let navigation = matches!(&job, Job::Input { command, .. } if input::navigates(command));
        let auto_take = matches!(&job, Job::AutoTake);
        let automatic = auto_take || matches!(&job, Job::Fit { .. } | Job::Resize { .. });
        let outcome = match job {
            Job::AutoInput(command) => {
                let Some(lease) = state.peek().input_lease() else {
                    continue;
                };
                operations::session(
                    &ticket,
                    profile.clone(),
                    BrowserSessionAction::Input { lease, command },
                )
                .await
            }
            Job::Live(event) => {
                send_live_held(handles, event);
                continue;
            }
            Job::Resize { width, height } => {
                operations::session(
                    &ticket,
                    profile.clone(),
                    BrowserSessionAction::Resize {
                        width,
                        height,
                        device_scale_factor: browser_video::device_scale_factor(),
                    },
                )
                .await
            }
            Job::Input { lease, command } => {
                operations::session(
                    &ticket,
                    profile.clone(),
                    BrowserSessionAction::Input { lease, command },
                )
                .await
            }
            Job::Click {
                lease,
                point,
                frame,
                surface,
            } => {
                let Some(lease) = lease.or_else(|| state.peek().input_lease()) else {
                    continue;
                };
                if !state.peek().picture_current(frame) {
                    continue;
                }
                let rect = surface.get_client_rect().await;
                if queue.closed.get() {
                    return;
                }
                let Ok(rect) = rect else {
                    state.write().error = Some("The picture is not on screen.".into());
                    continue;
                };
                let size = (rect.size.width, rect.size.height);
                let Some((x, y)) = input::frame_point(point, size, frame) else {
                    // A click in the letterbox is not part of the page.
                    continue;
                };
                operations::session(
                    &ticket,
                    profile.clone(),
                    BrowserSessionAction::Input {
                        lease,
                        command: BrowserCommand::ClickAt { x, y },
                    },
                )
                .await
            }
            Job::Fit { lease, surface } => {
                let Ok(rect) = surface.get_client_rect().await else {
                    continue;
                };
                let Some((width, height)) = input::viewport_size(rect.size.width, rect.size.height)
                else {
                    continue;
                };
                operations::session(
                    &ticket,
                    profile.clone(),
                    BrowserSessionAction::Input {
                        lease,
                        command: BrowserCommand::Resize {
                            width,
                            height,
                            device_scale_factor: browser_video::device_scale_factor(),
                        },
                    },
                )
                .await
            }
            Job::AutoTake | Job::Control(BrowserControl::Take) => {
                operations::session(
                    &ticket,
                    profile.clone(),
                    BrowserSessionAction::Control {
                        control: BrowserControl::Take,
                    },
                )
                .await
            }
            Job::Control(control) => {
                operations::session(
                    &ticket,
                    profile.clone(),
                    BrowserSessionAction::Control { control },
                )
                .await
            }
        };
        if queue.closed.get() {
            if taken {
                if let Ok(Ok(view)) = outcome {
                    if let Some(lease) = view.input_lease {
                        release(ticket, profile, lease).await;
                    }
                }
            }
            return;
        }
        if !is_current(handles, ticket.generation) {
            return;
        }
        match outcome {
            Ok(Ok(view)) => {
                let lease = view.input_lease;
                state.write().apply_view(view);
                if taken {
                    state.write().hold(lease);
                    let surface = handles.surface.peek().clone();
                    if let (Some(lease), Some(surface)) = (lease, surface) {
                        queue.push(Job::Fit { lease, surface });
                    }
                }
                if released.is_some() {
                    state.write().held = None;
                }
                if !automatic {
                    state.write().error = None;
                }
                if let Some(text) = &sent {
                    let mut draft = handles.draft;
                    if draft.peek().as_str() == text.as_str() {
                        draft.set(String::new());
                    }
                }
            }
            Ok(Err(error)) if !automatic => {
                state.write().error = refusal(&error);
                keep_lease_after_failed_release(state, released);
            }
            Err(error) if !automatic => {
                state.write().error = client_error(&error);
                keep_lease_after_failed_release(state, released);
            }
            _ if auto_take => state.write().auto_take_failed = true,
            _ => {}
        }
        if navigation {
            state.write().loading = false;
        }
        if control || sent.is_some() {
            state.write().busy = false;
        }
    }
}

/// A Release that failed may still leave the runtime holding its lease. The lease comes back
/// for a retry only while the shown view still carries it, so input is never re-enabled for
/// a lease the runtime has already moved past.
fn keep_lease_after_failed_release(mut state: Signal<State>, released: Option<BrowserInputLease>) {
    let Some(lease) = released else {
        return;
    };
    let shown = state.peek().view.as_ref().and_then(|view| view.input_lease);
    if shown == Some(lease) {
        state.write().held = Some(lease);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lease() -> BrowserInputLease {
        serde_json::from_value(serde_json::json!(vec![7_u8; 16])).expect("lease fixture")
    }

    fn wheel_job() -> Job {
        Job::Input {
            lease: lease(),
            command: BrowserCommand::Wheel { dx: 0, dy: 1 },
        }
    }

    #[test]
    fn closing_a_viewer_discards_input_and_refuses_new_jobs() {
        let (wake, _jobs) = futures_channel::mpsc::channel(1);
        let queue = InputQueue {
            closed: std::cell::Cell::new(false),
            pending: RefCell::new(VecDeque::new()),
            wake: RefCell::new(wake),
        };
        assert!(queue.push(wheel_job()));
        queue.close();
        assert!(queue.pending.borrow().is_empty());
        assert!(!queue.push(wheel_job()));
    }

    #[test]
    fn a_full_queue_refuses_input_but_release_is_never_refused_and_drops_the_backlog() {
        let (wake, _jobs) = futures_channel::mpsc::channel(1);
        let queue = InputQueue {
            closed: std::cell::Cell::new(false),
            pending: RefCell::new(VecDeque::new()),
            wake: RefCell::new(wake),
        };
        for _ in 0..INPUT_QUEUE_LIMIT {
            assert!(queue.push(wheel_job()));
        }
        assert!(
            !queue.push(wheel_job()),
            "input beyond the bound is refused"
        );
        assert!(queue.push(Job::Control(BrowserControl::Release { lease: lease() })));
        assert_eq!(
            queue.pending.borrow().len(),
            1,
            "only the Release remains queued"
        );
    }
}
