//! One runtime-owned browser per owner and profile, independent of its viewers.
//! The command queue serializes actions and human takeovers; permissions are
//! checked before effects. Releasing control also stops uploads still being staged.
//! While someone watches live, the daemon records the browser's hidden display and
//! sends its pictures and sound on the session stream; viewers' input arrives over a
//! WebRTC data channel and is applied through the helper after the lease check.
use super::{downloads, live::Live, navigation, profiles, webrtc};
use crate::{
    execution::browser::{
        audio, display,
        helper::{Caller, Helper, Refused},
        screen::{self, Packet, Screen},
        BrowserRuntime, DisplayTools,
    },
    projects::effect::LiveAuthority,
    resources::{OwnedWork, RuntimeLifecycle},
    storage::db::{queries::browser as grants, Database},
};
use anyhow::{ensure, Context as _, Result};
use base64::Engine as _;
use kanto_contracts::browser::*;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::Write,
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};
use tokio::{
    sync::{broadcast, mpsc, oneshot, Mutex as AsyncMutex, Notify},
    task::{JoinHandle, JoinSet},
};

const MAX_SESSIONS: usize = 4;
const COMMAND_QUEUE: usize = 16;
/// About two seconds of live pictures and sound; a viewer further behind gets a gap and a
/// new key picture.
const EVENT_QUEUE: usize = 256;
const START_DEADLINE: Duration = Duration::from_secs(120);
const COMMAND_DEADLINE: Duration = Duration::from_secs(60);
const STOP_GRACE: Duration = Duration::from_secs(3);
/// Return idle human control to the agent.
const PERSON_IDLE: Duration = Duration::from_secs(300);
/// A quiet stream repeats the current view this often, so a closed page is noticed when
/// the write fails and its control is freed for the next page.
const STREAM_KEEPALIVE: Duration = Duration::from_secs(5);
/// The largest site icon data URL a tab carries.
const ICON_LIMIT: usize = 48 * 1024;
const VIEWPORT_WIDTH: u32 = 1280;
const VIEWPORT_HEIGHT: u32 = 800;
const TITLE_LIMIT: usize = 512;
/// Largest frame dimension the helper may report, and the largest display.
const DIMENSION_LIMIT: u64 = 4096;
/// Chromium keeps its window at least this many CSS pixels wide.
const CHROMIUM_MIN_WIDTH: u32 = 500;
/// How soon the live picture is checked again after the page was not ready to show.
const SHOW_RETRY: Duration = Duration::from_millis(500);

type Key = (String, String);

/// The runtime's browser sessions. Each runtime has one pool; nothing is process-global.
#[derive(Default)]
pub struct Sessions {
    runtime: Option<BrowserRuntime>,
    sessions: Mutex<HashMap<Key, Arc<Session>>>,
    /// Serializes starts so two requests for one profile never launch two browsers.
    pub(super) opening: AsyncMutex<()>,
    /// Orders saved grants with session initialization and view publication.
    grant_changes: AsyncMutex<()>,
}

/// One running session as the rest of the runtime sees it.
pub struct Session {
    shared: Arc<Shared>,
    commands: mpsc::Sender<Envelope>,
}

/// State shared by the session task, requests and stream subscribers. Every event is
/// sent while the lock is held, so a subscriber's snapshot and its receiver agree.
struct Shared {
    state: Mutex<State>,
    events: broadcast::Sender<BrowserStreamEvent>,
    /// Wakes the session task to start, stop or re-show the live picture.
    screen: Notify,
    /// Live pictures are sent hidden while false: the page is changing size or tab.
    shown: Arc<AtomicBool>,
}

struct State {
    starting: bool,
    view: BrowserSessionView,
    sequence: u64,
    latest_frame: Option<BrowserStreamEvent>,
    person: Option<PersonControl>,
    /// Input ends when the controlling client's last viewer disconnects.
    viewers: HashMap<u64, String>,
    next_id: u64,
    /// Live input peers, once the browser has started.
    live: Option<Live>,
    /// Connected input peers. The display is recorded while there is one.
    watchers: usize,
    /// A viewer needs a new key picture to start decoding.
    key_wanted: bool,
    helper: Option<Caller>,
}

struct PersonControl {
    client: String,
    lease: BrowserInputLease,
    last: Instant,
}

/// The client or run asking for an action.
pub enum Actor {
    Person(Person),
    Agent {
        run: String,
        authority: Option<LiveAuthority>,
    },
}

/// Rechecks the client's session or paired device before each effect.
pub struct Person {
    client: String,
    authority: LiveAuthority,
    lease: Option<BrowserInputLease>,
}

impl Person {
    pub fn new(client: String, authority: LiveAuthority) -> Self {
        Self {
            client,
            authority,
            lease: None,
        }
    }

    pub fn input(client: String, authority: LiveAuthority, lease: BrowserInputLease) -> Self {
        Self {
            client,
            authority,
            lease: Some(lease),
        }
    }
}

pub struct Outcome {
    pub(crate) view: BrowserSessionView,
    pub(crate) text: Option<String>,
    /// The caller publishes this file as an attachment, then removes it.
    pub(crate) screenshot: Option<TemporaryScreenshot>,
}

/// Removes an unpublished screenshot even if its reply or publication is abandoned.
pub(crate) struct TemporaryScreenshot(PathBuf);
impl std::ops::Deref for TemporaryScreenshot {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}
impl Drop for TemporaryScreenshot {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// An authorized attachment, privately copied before reaching the browser.
pub struct UploadSource {
    pub name: String,
    pub size: u64,
    pub file: Arc<File>,
}

/// A viewer's starting snapshot followed by live events.
pub struct Subscription {
    initial: VecDeque<BrowserStreamEvent>,
    events: broadcast::Receiver<BrowserStreamEvent>,
    done: bool,
    shared: Arc<Shared>,
    viewer: u64,
}

impl Subscription {
    /// The next event, or `None` after the session ended. A slow viewer receives a gap
    /// marker instead of silently missing frames.
    pub async fn next(&mut self) -> Option<BrowserStreamEvent> {
        if self.done {
            return None;
        }
        let event = match self.initial.pop_front() {
            Some(event) => event,
            None => match tokio::time::timeout(STREAM_KEEPALIVE, self.events.recv()).await {
                Err(_) => BrowserStreamEvent::Status {
                    view: self.shared.view(),
                },
                Ok(Ok(event)) => event,
                Ok(Err(broadcast::error::RecvError::Lagged(missed))) => {
                    self.shared.want_key();
                    BrowserStreamEvent::Gap { missed }
                }
                Ok(Err(broadcast::error::RecvError::Closed)) => return None,
            },
        };
        if matches!(event, BrowserStreamEvent::Ended { .. }) {
            self.done = true;
        }
        Some(event)
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.shared.end_stream(self.viewer);
    }
}

enum Envelope {
    Command {
        actor: Actor,
        command: BrowserCommand,
        /// Attachments a file chooser may receive. Empty for every other command.
        sources: Vec<UploadSource>,
        reply: oneshot::Sender<BrowserResult<Outcome>>,
    },
    /// A queued take requires its original viewer to remain connected.
    Control {
        person: Person,
        viewer: Option<u64>,
        control: BrowserControl,
        reply: oneshot::Sender<BrowserResult<BrowserSessionView>>,
    },
    /// Ends the session after the browser has shut down, then replies with its final view.
    Close {
        authority: LiveAuthority,
        reply: oneshot::Sender<BrowserResult<BrowserSessionView>>,
    },
}

/// Shown when this runtime was installed without the browser toolchain.
const NOT_INSTALLED: &str =
    "The browser is not installed on the computer running Kanto. Reinstall Kanto to add it.";

impl Sessions {
    pub(crate) fn new(runtime: Option<BrowserRuntime>) -> Self {
        Self {
            runtime,
            ..Self::default()
        }
    }

    /// Starts the owner's browser for `profile`, or returns the running one. Returns
    /// once the browser answers, so a failed start is reported to the caller.
    pub(crate) async fn open(
        &self,
        database: &Database,
        lifecycle: &Arc<RuntimeLifecycle>,
        data_dir: &Path,
        owner: &str,
        profile: &str,
    ) -> BrowserResult<BrowserSessionView> {
        let runtime = self
            .runtime
            .clone()
            .ok_or_else(|| BrowserError::Unavailable {
                detail: NOT_INSTALLED.into(),
            })?;
        let _opening = self.opening.lock().await;
        super::service::require_profile(database, owner, profile).await?;
        if let Some(session) = self.live(owner, profile)? {
            if session.shared.lock().starting {
                return Err(BrowserError::Busy);
            }
            return Ok(session.view());
        }
        let grant_change = self.grant_changes.lock().await;
        let agent_grant = grants::profile_grant(database, owner, profile)
            .await
            .map_err(|_| BrowserError::Failed {
                detail: "The browser grant could not be read.".into(),
            })?;
        let key = (owner.to_owned(), profile.to_owned());
        let shared = Arc::new(Shared::new(initial_view(profile, agent_grant)));
        let (commands, receiver) = mpsc::channel(COMMAND_QUEUE);
        {
            let mut sessions = self.registry()?;
            sessions.retain(|_, session| !session.ended());
            let running = sessions.len();
            if running >= MAX_SESSIONS {
                return Err(BrowserError::Busy);
            }
            sessions.insert(
                key.clone(),
                Arc::new(Session {
                    shared: shared.clone(),
                    commands,
                }),
            );
        }
        drop(grant_change);
        let (ready, started) = oneshot::channel();
        let task = Task {
            runtime,
            database: database.clone(),
            owner: owner.to_owned(),
            profile: profile.to_owned(),
            data_dir: data_dir.to_owned(),
            dirs: profiles::dirs(data_dir, owner, profile),
            shared: shared.clone(),
            commands: receiver,
        };
        let spawned = lifecycle.spawn(OwnedWork::Effect, None, run(lifecycle.clone(), task, ready));
        // A runtime that is stopping never starts the browser; the caller sees no session.
        let Some(handle) = spawned else {
            self.forget(&key, &shared);
            return Err(BrowserError::Unavailable {
                detail: "The runtime is stopping.".into(),
            });
        };
        // Joined by the lifecycle at shutdown; dropping the handle only detaches it.
        drop(handle);
        let outcome = match tokio::time::timeout(START_DEADLINE, started).await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(_)) | Err(_) => Err(BrowserError::Unavailable {
                detail: "The browser did not start.".into(),
            }),
        };
        match outcome {
            Ok(()) => Ok(shared.view()),
            // The task retains profile exclusion until physical shutdown finishes,
            // even if this waiter times out or is cancelled.
            Err(error) => Err(error),
        }
    }

    pub(crate) fn view(&self, owner: &str, profile: &str) -> BrowserResult<BrowserSessionView> {
        self.live(owner, profile)?
            .map(|session| session.view())
            .ok_or(BrowserError::NotRunning)
    }

    /// Streams the session to `client`. Watching never grants input.
    pub(crate) fn subscribe(
        &self,
        owner: &str,
        profile: &str,
        client: &str,
    ) -> BrowserResult<Subscription> {
        let session = self.live(owner, profile)?.ok_or(BrowserError::NotRunning)?;
        Ok(session.subscribe(client))
    }

    /// Answers a viewer's WebRTC input offer. Only a client that is watching the session
    /// may connect; its input still needs the current lease. While it is connected, the
    /// session stream carries the live picture and sound.
    pub(crate) async fn video(
        &self,
        owner: &str,
        profile: &str,
        client: &str,
        authority: LiveAuthority,
        input_offer: &str,
    ) -> BrowserResult<BrowserVideoAnswer> {
        if input_offer.len() > MAX_SDP {
            return Err(BrowserError::InvalidRequest);
        }
        let session = self.live(owner, profile)?.ok_or(BrowserError::NotRunning)?;
        if session.shared.viewer_of(client).is_none() {
            return Err(BrowserError::ViewRequired);
        }
        authority().await.map_err(|_| BrowserError::Unauthorized)?;
        let (live, helper) = {
            let state = session.shared.lock();
            (state.live.clone(), state.helper.clone())
        };
        let (Some(live), Some(helper)) = (live, helper) else {
            return Err(BrowserError::NotRunning);
        };
        let shared = session.shared.clone();
        let client = client.to_owned();
        let may_input: webrtc::InputCheck = Arc::new(move |lease, activity| {
            expire_person_input(&shared);
            let mut state = shared.lock();
            if activity {
                person_holds_input(&mut state, &client, Some(lease), Instant::now())
            } else {
                state
                    .person
                    .as_ref()
                    .is_some_and(|held| held.client == client && held.lease == lease)
            }
        });
        let (input_answer, viewer) = webrtc::answer(input_offer, helper, authority, may_input)
            .await
            .map_err(|error| BrowserError::Failed {
                detail: error.to_string(),
            })?;
        let watching = Watching::start(session.shared.clone());
        let viewer = Box::pin(async move {
            viewer.await;
            drop(watching);
        });
        if !live.attach(viewer) {
            return Err(BrowserError::Busy);
        }
        Ok(BrowserVideoAnswer { input_answer })
    }

    /// Sends one action to the session. Authority is checked by the session task.
    pub(crate) async fn command(
        &self,
        owner: &str,
        profile: &str,
        actor: Actor,
        command: BrowserCommand,
        sources: Vec<UploadSource>,
    ) -> BrowserResult<Outcome> {
        command.validate()?;
        let session = self.live(owner, profile)?.ok_or(BrowserError::NotRunning)?;
        let (reply, answer) = oneshot::channel();
        session.send(Envelope::Command {
            actor,
            command,
            sources,
            reply,
        })?;
        answer.await.map_err(|_| BrowserError::NotRunning)?
    }

    /// Changes input control after already-queued commands finish.
    pub(crate) async fn control(
        &self,
        owner: &str,
        profile: &str,
        person: Person,
        control: BrowserControl,
    ) -> BrowserResult<BrowserSessionView> {
        let session = self.live(owner, profile)?.ok_or(BrowserError::NotRunning)?;
        let viewer = session.shared.viewer_of(&person.client);
        // Refuse uploads still being staged, but wait for dispatched commands before replying.
        if matches!(control, BrowserControl::Release { .. }) {
            session
                .shared
                .take_control(&person.client, viewer, control)?;
        }
        let (reply, answer) = oneshot::channel();
        session.send(Envelope::Control {
            person,
            viewer,
            control,
            reply,
        })?;
        match answer.await {
            Ok(outcome) => outcome,
            Err(_) => Err(BrowserError::NotRunning),
        }
    }

    pub(crate) async fn set_agent_grant(
        &self,
        database: &Database,
        owner: &str,
        profile: &str,
        grant: BrowserGrant,
    ) -> BrowserResult<()> {
        let _opening = self.opening.lock().await;
        let _change = self.grant_changes.lock().await;
        super::service::require_profile(database, owner, profile).await?;
        grants::set_profile_grant(database, owner, profile, grant)
            .await
            .map_err(|_| BrowserError::Failed {
                detail: "The browser grant could not be saved.".into(),
            })?;
        if let Some(session) = self.registry()?.get(&(owner.into(), profile.into())) {
            session.shared.set_grant(grant);
        }
        Ok(())
    }

    /// Saved access is visible and editable even when no browser is running.
    pub(crate) async fn profile_view(
        &self,
        database: &Database,
        owner: &str,
        profile: &str,
    ) -> BrowserResult<BrowserSessionView> {
        let _change = self.grant_changes.lock().await;
        if let Some(session) = self.registry()?.get(&(owner.into(), profile.into())) {
            // A browser still starting has no stream or video yet, so a viewer that saw it
            // running would connect too early; it opens and waits for the start instead.
            if !session.shared.lock().starting {
                return Ok(session.view());
            }
        }
        let grant = grants::profile_grant(database, owner, profile)
            .await
            .map_err(|_| BrowserError::Failed {
                detail: "The browser grant could not be read.".into(),
            })?;
        let mut view = initial_view(profile, grant);
        view.phase = BrowserPhase::Ended;
        Ok(view)
    }

    pub(super) async fn stop_deleted_profile(
        &self,
        owner: &str,
        profile: &str,
        authority: LiveAuthority,
    ) -> BrowserResult<()> {
        // A timed-out opener can still be preparing the browser while holding its slot.
        // Leave its tombstone for recovery rather than cleaning a directory in use.
        let Some(session) = self.live(owner, profile)? else {
            return Ok(());
        };
        if session.shared.lock().starting {
            return Err(BrowserError::Busy);
        }
        self.close(owner, profile, authority).await.map(|_| ())
    }

    pub(crate) async fn close(
        &self,
        owner: &str,
        profile: &str,
        authority: LiveAuthority,
    ) -> BrowserResult<BrowserSessionView> {
        let session = self.live(owner, profile)?.ok_or(BrowserError::NotRunning)?;
        let (reply, answer) = oneshot::channel();
        session.send(Envelope::Close { authority, reply })?;
        let view = answer.await.map_err(|_| BrowserError::NotRunning)??;
        self.forget(&(owner.to_owned(), profile.to_owned()), &session.shared);
        Ok(view)
    }

    fn registry(&self) -> BrowserResult<MutexGuard<'_, HashMap<Key, Arc<Session>>>> {
        self.sessions.lock().map_err(|_| BrowserError::Failed {
            detail: "The browser registry is unavailable.".into(),
        })
    }

    /// The running session for an owner and profile. An ended session is dropped here.
    fn live(&self, owner: &str, profile: &str) -> BrowserResult<Option<Arc<Session>>> {
        let key = (owner.to_owned(), profile.to_owned());
        let mut sessions = self.registry()?;
        let found = sessions
            .get(&key)
            .map(|session| (session.clone(), session.ended()));
        match found {
            Some((session, false)) => Ok(Some(session)),
            Some((_, true)) => {
                sessions.remove(&key);
                Ok(None)
            }
            None => Ok(None),
        }
    }

    fn forget(&self, key: &Key, shared: &Arc<Shared>) {
        if let Ok(mut sessions) = self.sessions.lock() {
            if sessions
                .get(key)
                .is_some_and(|session| Arc::ptr_eq(&session.shared, shared))
            {
                sessions.remove(key);
            }
        }
    }
}

impl Session {
    fn send(&self, envelope: Envelope) -> BrowserResult<()> {
        self.commands
            .try_send(envelope)
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => BrowserError::Busy,
                mpsc::error::TrySendError::Closed(_) => BrowserError::NotRunning,
            })
    }

    fn ended(&self) -> bool {
        self.shared.lock().view.phase == BrowserPhase::Ended
    }

    fn view(&self) -> BrowserSessionView {
        expire_person_input(&self.shared);
        self.shared.view()
    }

    fn subscribe(&self, client: &str) -> Subscription {
        expire_person_input(&self.shared);
        let mut guard = self.shared.lock();
        let state: &mut State = &mut guard;
        let events = self.shared.events.subscribe();
        let viewer = state.next_id;
        state.next_id += 1;
        state.viewers.insert(viewer, client.to_owned());
        let mut initial = VecDeque::from([BrowserStreamEvent::Status {
            view: state.view.clone(),
        }]);
        if state.view.phase == BrowserPhase::Ended {
            initial.push_back(BrowserStreamEvent::Ended {
                detail: state
                    .view
                    .detail
                    .clone()
                    .unwrap_or_else(|| "The browser ended.".into()),
            });
        } else if let Some(frame) = &state.latest_frame {
            initial.push_back(frame.clone());
        }
        Subscription {
            initial,
            events,
            done: false,
            shared: self.shared.clone(),
            viewer,
        }
    }
}

impl Shared {
    fn new(view: BrowserSessionView) -> Self {
        let (events, _) = broadcast::channel(EVENT_QUEUE);
        Self {
            state: Mutex::new(State {
                starting: true,
                view,
                sequence: 0,
                latest_frame: None,
                person: None,
                viewers: HashMap::new(),
                next_id: 1,
                live: None,
                watchers: 0,
                key_wanted: false,
                helper: None,
            }),
            events,
            screen: Notify::new(),
            shown: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Keep session state observable after a task panics.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn view(&self) -> BrowserSessionView {
        self.lock().view.clone()
    }

    /// Publishes a new revision of the view. Callers hold the lock.
    fn publish(&self, state: &mut State) {
        state.view.revision += 1;
        let _ = self.events.send(BrowserStreamEvent::Status {
            view: state.view.clone(),
        });
    }

    /// Publish changes to human control.
    fn sync_input(&self, state: &mut State) {
        let owner = if state.person.is_some() {
            BrowserInputOwner::Person
        } else {
            BrowserInputOwner::Agent
        };
        let lease = state.person.as_ref().map(|held| held.lease);
        if state.view.input_owner != owner || state.view.input_lease != lease {
            state.view.input_owner = owner;
            state.view.input_lease = lease;
            self.publish(state);
        }
    }

    fn set_grant(&self, grant: BrowserGrant) {
        let mut guard = self.lock();
        let state: &mut State = &mut guard;
        if state.view.agent_grant != grant {
            state.view.agent_grant = grant;
            self.publish(state);
        }
    }

    /// A take needs its original viewer; a release must name the current control token.
    fn take_control(
        &self,
        client: &str,
        viewer: Option<u64>,
        control: BrowserControl,
    ) -> BrowserResult<BrowserSessionView> {
        let mut guard = self.lock();
        let state: &mut State = &mut guard;
        match control {
            BrowserControl::Take => {
                let viewed = viewer.is_some_and(|viewer| {
                    state
                        .viewers
                        .get(&viewer)
                        .is_some_and(|owner| owner == client)
                });
                if !viewed {
                    return Err(BrowserError::ViewRequired);
                }
                // Every take replaces input from the previous tab, even when both
                // tabs share a sign-in. A delayed release cannot undo this take.
                let lease = BrowserInputLease(rand::random());
                state.person = Some(PersonControl {
                    client: client.to_owned(),
                    lease,
                    last: Instant::now(),
                });
                self.sync_input(state);
            }
            BrowserControl::Release { lease } => {
                let current = state
                    .person
                    .as_ref()
                    .is_some_and(|held| held.lease == lease);
                if current {
                    state.person = None;
                    self.sync_input(state);
                }
            }
        }
        Ok(state.view.clone())
    }

    /// The newest open viewer of `client`: the one a request made now answers to.
    fn viewer_of(&self, client: &str) -> Option<u64> {
        self.lock()
            .viewers
            .iter()
            .filter(|(_, owner)| owner.as_str() == client)
            .map(|(viewer, _)| *viewer)
            .max()
    }

    /// Checks exclusive human input immediately before an effect.
    fn check_input(
        &self,
        actor: &Actor,
        command: &BrowserCommand,
        now: Instant,
    ) -> BrowserResult<()> {
        let mut guard = self.lock();
        let state: &mut State = &mut guard;
        match actor {
            Actor::Agent { .. } => {
                if command.is_input() && state.person.is_some() {
                    return Err(BrowserError::PersonHoldsInput);
                }
            }
            Actor::Person(person) => {
                // Fitting the watched page does not take keyboard/pointer control.
                // The caller's live authority is still checked before dispatch.
                if command.is_input()
                    && !matches!(command, BrowserCommand::Resize { .. })
                    && !person_holds_input(state, &person.client, person.lease, now)
                {
                    return Err(BrowserError::ControlRequired);
                }
            }
        }
        Ok(())
    }

    /// Disconnecting the controlling client's last viewer returns input to the agent.
    fn end_stream(&self, viewer: u64) {
        let mut guard = self.lock();
        let state: &mut State = &mut guard;
        let Some(client) = state.viewers.remove(&viewer) else {
            return;
        };
        let still_viewed = state.viewers.values().any(|owner| *owner == client);
        let holds_input = state
            .person
            .as_ref()
            .is_some_and(|held| held.client == client);
        if holds_input && !still_viewed {
            state.person = None;
            self.sync_input(state);
        }
    }

    /// Asks the session task for a new key picture, for a viewer that joined or fell behind.
    fn want_key(&self) {
        self.lock().key_wanted = true;
        self.screen.notify_one();
    }

    /// Hides live pictures until the session task has checked that the page is ready.
    fn hide_until_ready(&self) {
        self.shown.store(false, Ordering::SeqCst);
        self.screen.notify_one();
    }
}

/// Counts one connected viewer for as long as its input peer lives.
struct Watching(Arc<Shared>);

impl Watching {
    fn start(shared: Arc<Shared>) -> Self {
        shared.lock().watchers += 1;
        shared.want_key();
        Self(shared)
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        self.0.lock().watchers -= 1;
        self.0.screen.notify_one();
    }
}

/// Sends recorded pictures and sound to every stream subscriber.
fn media_sink(shared: Arc<Shared>, width: u32, height: u32) -> screen::Sink {
    use base64::engine::general_purpose::STANDARD;
    Arc::new(move |packet| {
        let event = match packet {
            Packet::Config(data) => BrowserStreamEvent::Video {
                width,
                height,
                part: BrowserVideoPart::Config,
                hidden: false,
                data: STANDARD.encode(data),
            },
            Packet::Picture { key, hidden, data } => BrowserStreamEvent::Video {
                width,
                height,
                part: if key {
                    BrowserVideoPart::Key
                } else {
                    BrowserVideoPart::Delta
                },
                hidden,
                data: STANDARD.encode(data),
            },
            Packet::Sound(data) => BrowserStreamEvent::Sound {
                data: STANDARD.encode(data),
            },
        };
        let fits = match &event {
            BrowserStreamEvent::Video { data, .. } => data.len() <= MAX_VIDEO_DATA,
            BrowserStreamEvent::Sound { data } => data.len() <= MAX_SOUND_DATA,
            _ => true,
        };
        if fits {
            let _ = shared.events.send(event);
        } else {
            // Viewers cannot decode past a missing picture, so they wait for a new key one.
            let _ = shared.events.send(BrowserStreamEvent::Gap { missed: 1 });
            shared.want_key();
        }
    })
}

/// Whether `client` holds the current input lease `lease`. A match counts as activity,
/// so the lease does not expire while the person is using it.
fn person_holds_input(
    state: &mut State,
    client: &str,
    lease: Option<BrowserInputLease>,
    now: Instant,
) -> bool {
    match state
        .person
        .as_mut()
        .filter(|held| held.client == client && Some(held.lease) == lease)
    {
        Some(held) => {
            held.last = now;
            true
        }
        None => false,
    }
}

struct Task {
    runtime: BrowserRuntime,
    database: Database,
    owner: String,
    profile: String,
    data_dir: PathBuf,
    dirs: profiles::Dirs,
    shared: Arc<Shared>,
    commands: mpsc::Receiver<Envelope>,
}

/// The processes and paths one running session owns.
struct Physical {
    helper: Helper,
    audio: audio::Server,
    /// Owns the daemon's input peers.
    live: JoinHandle<()>,
    screen: Screen,
    /// When to check again whether a page that was not ready can be shown.
    show_retry: Option<tokio::time::Instant>,
    run_dir: PathBuf,
    display_dir: PathBuf,
    /// Helper download keys mapped to the download records they belong to.
    downloads: HashMap<String, String>,
    /// Download events waiting for the session task, which writes their records in order.
    pending: VecDeque<Value>,
    /// Download copies are joined before session shutdown completes.
    finishing: JoinSet<()>,
}

fn initial_view(profile: &str, agent_grant: BrowserGrant) -> BrowserSessionView {
    BrowserSessionView {
        profile: profile.to_owned(),
        session: rand::random(),
        revision: 1,
        phase: BrowserPhase::Running,
        detail: None,
        agent_grant,
        input_owner: BrowserInputOwner::Agent,
        input_lease: None,
        file_chooser: None,
        url: "about:blank".into(),
        title: String::new(),
        tabs: Vec::new(),
        created_tab: None,
        viewport_width: VIEWPORT_WIDTH,
        viewport_height: VIEWPORT_HEIGHT,
    }
}

/// The owned session task: start, serve until something ends the session, then shut
/// the helper and audio down before reporting the final state.
async fn run(
    lifecycle: Arc<RuntimeLifecycle>,
    mut task: Task,
    ready: oneshot::Sender<BrowserResult<()>>,
) {
    // Clean up interrupted downloads before opening the profile.
    if downloads::recover(&task.database, &task.owner, &task.profile, &task.dirs)
        .await
        .is_err()
    {
        end_session(
            &task.shared,
            "Browser downloads could not be prepared.".into(),
        );
        let _ = ready.send(Err(BrowserError::Unavailable {
            detail: "Browser downloads could not be prepared.".into(),
        }));
        return;
    }
    let mut physical = match start_physical(&task).await {
        Ok(physical) => physical,
        Err(error) => {
            end_session(&task.shared, error.to_string());
            let _ = ready.send(Err(error));
            return;
        }
    };
    task.shared.lock().starting = false;
    let (detail, closed) = if ready.send(Ok(())).is_err() {
        ("The browser start was cancelled or timed out.".into(), None)
    } else {
        serve(&lifecycle, &mut physical, &mut task).await
    };
    physical.screen.stop();
    physical.helper.shutdown(STOP_GRACE).await;
    physical.audio.shutdown().await;
    physical.live.abort();
    task.shared.lock().live = None;
    task.shared.lock().helper = None;
    let _ = std::fs::remove_dir_all(&physical.run_dir);
    let _ = std::fs::remove_dir_all(&physical.display_dir);
    downloads::stop(&task.database, &task.owner, &task.profile, &task.dirs).await;
    // Blocking file copies cannot be aborted; wait for them to clean up failed downloads.
    while physical.finishing.join_next().await.is_some() {}
    end_session(&task.shared, detail);
    if let Some(reply) = closed {
        let _ = reply.send(Ok(task.shared.view()));
    }
}

/// Serves commands and events until the session ends. Returns why it ended and, when
/// its owner closed it, the reply to send after shutdown.
async fn serve(
    lifecycle: &RuntimeLifecycle,
    physical: &mut Physical,
    task: &mut Task,
) -> (
    String,
    Option<oneshot::Sender<BrowserResult<BrowserSessionView>>>,
) {
    enum Next {
        Stop,
        Envelope(Option<Envelope>),
        Event(Option<Result<Value>>),
        Screen,
    }
    loop {
        let retry = physical.show_retry;
        let next = tokio::select! {
            biased;
            () = lifecycle.wait_for_stop() => Next::Stop,
            () = physical.audio.stopped() => return ("The private browser audio server stopped.".into(), None),
            envelope = task.commands.recv() => Next::Envelope(envelope),
            event = physical.helper.next_event() => Next::Event(event),
            () = task.shared.screen.notified() => Next::Screen,
            () = tokio::time::sleep_until(retry.unwrap_or_else(tokio::time::Instant::now)), if retry.is_some() => Next::Screen,
            _ = physical.finishing.join_next(), if !physical.finishing.is_empty() => continue,
        };
        match next {
            Next::Stop => return ("Kanto stopped.".into(), None),
            // Every sender is gone: the session was forgotten after a failed start.
            Next::Envelope(None) => return ("The browser was closed.".into(), None),
            Next::Envelope(Some(Envelope::Close { authority, reply })) => {
                if authority().await.is_err() {
                    let _ = reply.send(Err(BrowserError::Unauthorized));
                    continue;
                }
                return ("Closed by its owner.".into(), Some(reply));
            }
            Next::Envelope(Some(Envelope::Control {
                person,
                viewer,
                control,
                reply,
            })) => {
                let outcome = handoff(&task.shared, &person, viewer, control).await;
                let _ = reply.send(outcome);
            }
            Next::Envelope(Some(Envelope::Command {
                actor,
                command,
                sources,
                reply,
            })) => {
                let closing_tab = matches!(command, BrowserCommand::CloseTab { .. });
                match perform(actor, command, sources, physical, task, lifecycle).await {
                    Ok(outcome) => {
                        let last_tab = closing_tab && outcome.view.tabs.is_empty();
                        let _ = reply.send(Ok(outcome));
                        if last_tab {
                            return ("The last browser tab was closed.".into(), None);
                        }
                    }
                    Err(Halt::Refused(error)) => {
                        let _ = reply.send(Err(error));
                    }
                    // The browser may still be acting on this command, so nothing queued
                    // behind it is acknowledged. Serving stops here; `run` awaits the
                    // helper's exit, and then the queued requests are refused.
                    Err(Halt::Unknown(detail)) => {
                        let _ = reply.send(Err(BrowserError::UnknownOutcome {
                            detail: detail.clone(),
                        }));
                        return (detail, None);
                    }
                }
            }
            Next::Event(Some(Ok(event))) => {
                if route_event(&task.shared, &mut physical.pending, event).is_err() {
                    return ("The browser sent an invalid event.".into(), None);
                }
            }
            Next::Event(_) => return ("The browser stopped unexpectedly.".into(), None),
            Next::Screen => refresh_screen(physical, task, lifecycle).await,
        }
        drain_downloads(physical, task).await;
    }
}

/// Starts, stops or re-shows the live picture after viewers, the display size or the tab
/// changed. Pictures stay hidden until the helper reports the page fills the display.
async fn refresh_screen(physical: &mut Physical, task: &Task, lifecycle: &RuntimeLifecycle) {
    let shared: &Shared = &task.shared;
    physical.show_retry = None;
    let (watched, key) = {
        let mut state = shared.lock();
        (state.watchers > 0, std::mem::take(&mut state.key_wanted))
    };
    let live = json!({ "active": watched });
    if !watched {
        if physical.screen.active() {
            physical.screen.stop();
            let _ = call_helper(physical, shared, lifecycle, "live", live, false).await;
        }
        return;
    }
    physical.screen.hide();
    if key || !physical.screen.recording() {
        let (width, height, _) =
            physical
                .screen
                .size()
                .unwrap_or((VIEWPORT_WIDTH, VIEWPORT_HEIGHT, 1));
        let sink = media_sink(task.shared.clone(), width, height);
        if let Err(error) = physical.screen.record(sink).await {
            tracing::warn!("the browser display could not be recorded: {error:#}");
            return;
        }
    }
    match call_helper(physical, shared, lifecycle, "live", live, false).await {
        Ok(value) if value.get("ready").and_then(Value::as_bool) == Some(true) => {
            apply_state(shared, &value);
            physical.screen.show();
        }
        _ => physical.show_retry = Some(tokio::time::Instant::now() + SHOW_RETRY),
    }
}

/// The display size in device pixels and its whole-number scale for a viewer of `width` x
/// `height` CSS pixels at `device_scale_factor`. Pages then lay out in whole CSS pixels,
/// one picture pixel is one screen pixel, and both sides stay even for H.264.
fn display_size(width: u32, height: u32, device_scale_factor: f64) -> (u32, u32, u32) {
    let scale = (device_scale_factor.floor() as u32).clamp(1, 4);
    let step = 2 * scale;
    let (css_width, css_height) = (f64::from(width), f64::from(height));
    // One factor for both sides keeps the shape when the display or page size is capped, or
    // grown to Chromium's narrowest window; the viewer scales that picture down to fit.
    let grow = (f64::from(CHROMIUM_MIN_WIDTH) / css_width).max(1.0);
    let fit = [
        DIMENSION_LIMIT as f64 / (css_width.max(css_height) * device_scale_factor),
        f64::from(MAX_VIEWPORT_WIDTH * scale) / (css_width * device_scale_factor),
        f64::from(MAX_VIEWPORT_HEIGHT * scale) / (css_height * device_scale_factor),
    ]
    .into_iter()
    .fold(grow, f64::min);
    let side = |css: f64, min: u32| {
        let device = (css * device_scale_factor * fit).round() as u32;
        (device / step * step).max(min * scale)
    };
    (
        side(css_width, CHROMIUM_MIN_WIDTH),
        side(css_height, MIN_VIEWPORT_HEIGHT),
        scale,
    )
}

/// A lost helper reply requires stopping the browser; an answered error does not.
enum Halt {
    Refused(BrowserError),
    Unknown(String),
}

impl From<BrowserError> for Halt {
    fn from(error: BrowserError) -> Self {
        Halt::Refused(error)
    }
}

/// Input may have taken effect even when the helper replies with an error.
fn halt_for(error: anyhow::Error, input: bool) -> Halt {
    match error.downcast_ref::<Refused>() {
        Some(refused) if input => Halt::Refused(BrowserError::UnknownOutcome {
            detail: format!(
                "{refused} This action may have taken effect; inspect the page before retrying."
            ),
        }),
        Some(refused) => Halt::Refused(BrowserError::Failed {
            detail: refused.to_string(),
        }),
        None => Halt::Unknown(format!(
            "{error} The browser was stopped, so this action may or may not have finished."
        )),
    }
}

/// Recheck permission before granting human input.
async fn handoff(
    shared: &Shared,
    person: &Person,
    viewer: Option<u64>,
    control: BrowserControl,
) -> BrowserResult<BrowserSessionView> {
    if matches!(control, BrowserControl::Take) {
        authorize(person).await?;
    }
    shared.take_control(&person.client, viewer, control)
}

/// Refuse revoked sessions and devices without exposing their credentials.
async fn authorize(person: &Person) -> BrowserResult<()> {
    (person.authority)()
        .await
        .map_err(|_| BrowserError::Unauthorized)
}

/// Checks permissions before dispatch, including after staging an upload.
async fn ensure_effect_allowed(
    task: &Task,
    lifecycle: &RuntimeLifecycle,
    actor: &Actor,
    command: &BrowserCommand,
) -> Result<(), Halt> {
    super::service::require_profile(&task.database, &task.owner, &task.profile).await?;
    match actor {
        Actor::Person(person) => authorize(person).await?,
        Actor::Agent { run, authority } => {
            agent_may_act(task, lifecycle, run, command).await?;
            if let Some(authority) = authority {
                authority().await.map_err(|_| BrowserError::Unauthorized)?;
            }
        }
    }
    // Shutdown may have started while permissions were being checked.
    if lifecycle.is_stopping() {
        return Err(BrowserError::Unavailable {
            detail: "The browser runtime is stopping.".into(),
        }
        .into());
    }
    task.shared.check_input(actor, command, Instant::now())?;
    Ok(())
}

/// Requires a running, authorized run and the owner's current profile grant.
async fn agent_may_act(
    task: &Task,
    lifecycle: &RuntimeLifecycle,
    run: &str,
    command: &BrowserCommand,
) -> Result<(), Halt> {
    crate::runs::cancellation::ensure_not_cancelled(&task.database, run, lifecycle)
        .await
        .map_err(|_| BrowserError::Unauthorized)?;
    crate::runs::service::require_current_authority(&task.database, run)
        .await
        .map_err(|_| BrowserError::Unauthorized)?;
    if crate::runs::lifecycle::status(&task.database, run)
        .await
        .map_err(|_| BrowserError::Unauthorized)?
        != Some(kanto_contracts::runs::RunLifecycleState::Running)
    {
        return Err(BrowserError::Unauthorized.into());
    }
    let grant = grants::profile_grant(&task.database, &task.owner, &task.profile)
        .await
        .map_err(|_| BrowserError::Failed {
            detail: "The browser grant could not be read.".into(),
        })?;
    if !permits(grant, command) {
        return Err(BrowserError::NoGrant.into());
    }
    Ok(())
}

/// Check and dispatch one queued command.
async fn perform(
    actor: Actor,
    command: BrowserCommand,
    sources: Vec<UploadSource>,
    physical: &mut Physical,
    task: &Task,
    lifecycle: &RuntimeLifecycle,
) -> Result<Outcome, Halt> {
    let shared: &Shared = &task.shared;
    expire_person_input(shared);
    ensure_effect_allowed(task, lifecycle, &actor, &command).await?;
    if let BrowserCommand::ChooseFiles { chooser, .. } = &command {
        return choose_files(
            physical, task, lifecycle, &actor, &command, chooser, sources,
        )
        .await;
    }
    if let BrowserCommand::TraverseHistory { session, tab, .. }
    | BrowserCommand::ReadSelection { session, tab } = &command
    {
        let state = shared.lock();
        if state.view.session != *session
            || !state
                .view
                .tabs
                .iter()
                .any(|entry| entry.id == *tab && entry.active)
        {
            return Err(BrowserError::InvalidRequest.into());
        }
    }
    let snapshot = matches!(command, BrowserCommand::Snapshot);
    // The path is unique and lives in this session's run directory, so no earlier file is
    // ever overwritten. The caller publishes it and then removes it.
    let screenshot = matches!(command, BrowserCommand::Screenshot).then(|| {
        TemporaryScreenshot(
            physical
                .run_dir
                .join("screenshots")
                .join(format!("{:032x}.png", rand::random::<u128>())),
        )
    });
    let (operation, mut arguments) = request_for(&command, screenshot.as_deref())?;
    // A person watches the page draw, so their navigation returns once it starts arriving
    // and the session can show it; an agent waits for the document before acting on it.
    if matches!(actor, Actor::Person(_)) && operation == "navigate" {
        arguments["wait"] = json!("commit");
    }
    // A viewer repeats its size after each reply; only a real change hides the picture.
    let resized = match command {
        BrowserCommand::Resize {
            width,
            height,
            device_scale_factor,
        } => Some(display_size(width, height, device_scale_factor))
            .filter(|size| physical.screen.size() != Some(*size)),
        _ => None,
    };
    let changes_picture = resized.is_some()
        || matches!(
            command,
            BrowserCommand::SelectTab { .. }
                | BrowserCommand::NewTab { .. }
                | BrowserCommand::CloseTab { .. }
        );
    if changes_picture {
        shared.hide_until_ready();
    }
    if let Some((width, height, scale)) = resized {
        physical
            .screen
            .set_size(width, height, scale)
            .await
            .map_err(|error| BrowserError::Failed {
                detail: error.to_string(),
            })?;
        shared.want_key();
    }
    let value = call_helper(
        physical,
        shared,
        lifecycle,
        operation,
        arguments,
        command.is_input(),
    )
    .await?;
    apply_state(shared, &value);
    let text = if snapshot {
        let text = value
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        Some(text.chars().take(MAX_SNAPSHOT_TEXT).collect())
    } else if matches!(command, BrowserCommand::ReadSelection { .. }) {
        value
            .get("selection")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty() && text.len() <= MAX_BROWSER_SELECTION)
            .map(str::to_owned)
    } else {
        None
    };
    let mut view = shared.view();
    view.created_tab = value
        .get("created_tab")
        .and_then(Value::as_u64)
        .and_then(|id| u32::try_from(id).ok());
    Ok(Outcome {
        view,
        text,
        screenshot,
    })
}

/// Observation needs any grant; input needs a full grant.
pub(crate) fn permits(grant: BrowserGrant, command: &BrowserCommand) -> bool {
    if command.is_input() {
        grant.allows_input()
    } else {
        grant.allows_observation()
    }
}

/// The helper operation and arguments for one command. `screenshot` is the path the helper
/// writes a screenshot to. The session chooses it, never the caller.
fn request_for(
    command: &BrowserCommand,
    screenshot: Option<&Path>,
) -> BrowserResult<(&'static str, Value)> {
    let checked_url = |url: &str| {
        if navigation::allowed(url) {
            Ok(())
        } else {
            Err(BrowserError::InvalidRequest)
        }
    };
    Ok(match command {
        BrowserCommand::Navigate { url } => {
            checked_url(url.as_str())?;
            ("navigate", json!({ "url": url }))
        }
        BrowserCommand::TraverseHistory { tab, forward, .. } => (
            "traverse_history",
            json!({ "tab": tab, "forward": forward }),
        ),
        BrowserCommand::ReadSelection { tab, .. } => ("read_selection", json!({ "tab": tab })),
        BrowserCommand::Snapshot => ("snapshot", json!({})),
        BrowserCommand::Tabs => ("tabs", json!({})),
        BrowserCommand::Screenshot => {
            let path = screenshot.ok_or(BrowserError::InvalidRequest)?;
            ("screenshot", json!({ "path": path_text(path) }))
        }
        BrowserCommand::ClickAt { x, y } => ("click_at", json!({ "x": x, "y": y })),
        BrowserCommand::Click { selector } => ("click", json!({ "selector": selector })),
        BrowserCommand::Fill { selector, text } => {
            ("fill", json!({ "selector": selector, "text": text }))
        }
        BrowserCommand::Type { text } => ("type", json!({ "text": text })),
        BrowserCommand::Press { key } => ("press", json!({ "key": key })),
        BrowserCommand::Wheel { dx, dy } => ("wheel", json!({ "dx": dx, "dy": dy })),
        BrowserCommand::SelectTab { tab } => ("select_tab", json!({ "tab": tab })),
        BrowserCommand::NewTab { url } => {
            if let Some(url) = url {
                checked_url(url.as_str())?;
            }
            ("new_tab", json!({ "url": url }))
        }
        BrowserCommand::CloseTab { tab } => ("close_tab", json!({ "tab": tab })),
        BrowserCommand::MuteTab { tab, muted } => {
            ("mute_tab", json!({ "tab": tab, "muted": muted }))
        }
        BrowserCommand::Focus { focused } => ("focus", json!({ "focused": focused })),
        BrowserCommand::Resize {
            width,
            height,
            device_scale_factor,
        } => {
            let (width, height, scale) = display_size(*width, *height, *device_scale_factor);
            (
                "resize",
                json!({ "width": width / scale, "height": height / scale, "scale": scale }),
            )
        }
        // A file chooser is answered by `choose_files`, which stages the files first.
        BrowserCommand::ChooseFiles { .. } => return Err(BrowserError::InvalidRequest),
    })
}

/// Returns a person's exclusive input to the agent after the idle period.
fn expire_person_input(shared: &Shared) {
    let mut guard = shared.lock();
    let state: &mut State = &mut guard;
    let idle = state
        .person
        .as_ref()
        .is_some_and(|lease| lease.last.elapsed() > PERSON_IDLE);
    if idle {
        state.person = None;
        shared.sync_input(state);
    }
}

async fn start_physical(task: &Task) -> BrowserResult<Physical> {
    let run_dir = profiles::session_directory(&task.data_dir);
    let display_dir = profiles::display_directory().map_err(|error| BrowserError::Unavailable {
        detail: error.to_string(),
    })?;
    match start_in(task, &run_dir, &display_dir).await {
        Ok(physical) => Ok(physical),
        Err(error) => {
            let _ = std::fs::remove_dir_all(&run_dir);
            let _ = std::fs::remove_dir_all(&display_dir);
            Err(error)
        }
    }
}

async fn start_in(task: &Task, run_dir: &Path, display_dir: &Path) -> BrowserResult<Physical> {
    let unavailable = |error: anyhow::Error| BrowserError::Unavailable {
        detail: error.to_string(),
    };
    let display_tools = DisplayTools::find().map_err(unavailable)?;
    for directory in [&task.dirs.profile, &task.dirs.home] {
        profiles::ensure_private(directory).map_err(unavailable)?;
    }
    profiles::ensure_private(&downloads::incoming_dir(&task.dirs)).map_err(unavailable)?;
    profiles::ensure_private(run_dir).map_err(unavailable)?;
    profiles::ensure_private(&run_dir.join("screenshots")).map_err(unavailable)?;
    profiles::ensure_private(display_dir).map_err(unavailable)?;
    let audio = audio::Server::start(display_dir)
        .await
        .map_err(unavailable)?;
    let home = path_text(&task.dirs.home);
    let mut environment = vec![
        ("HOME", home.clone()),
        ("XDG_CONFIG_HOME", format!("{home}/.config")),
        ("XDG_CACHE_HOME", format!("{home}/.cache")),
        ("XDG_DATA_HOME", format!("{home}/.local/share")),
        ("PULSE_SINK", "browser".to_owned()),
        (
            "ALSA_CONFIG_PATH",
            path_text(&display_dir.join("alsa.conf")),
        ),
        (
            "PULSE_CLIENTCONFIG",
            path_text(&display_dir.join("client.conf")),
        ),
        ("JACK_NO_START_SERVER", "1".to_owned()),
        ("JACK_DEFAULT_SERVER", "kanto-no-host-audio".to_owned()),
        ("PIPEWIRE_REMOTE", "kanto-no-host-audio".to_owned()),
        ("PATH", std::env::var("PATH").unwrap_or_default()),
        ("LANG", "C.UTF-8".to_owned()),
        (
            "PULSE_SERVER",
            format!("unix:{}", path_text(&display_dir.join("native"))),
        ),
        ("PYTHONNOUSERSITE", "1".to_owned()),
        ("PYTHONDONTWRITEBYTECODE", "1".to_owned()),
        ("PYTHONUNBUFFERED", "1".to_owned()),
    ];
    environment.extend(display::environment(display_dir));
    let (helper, started) = loop {
        let mut helper = Helper::start(
            &display_tools.cage,
            &task.runtime.python,
            &task.runtime.helper,
            &task.dirs.home,
            &environment,
        )
        .map_err(unavailable)?;
        let started = helper
            .call(
                "start",
                json!({
                    "profile_dir": path_text(&task.dirs.profile),
                    "downloads_dir": path_text(&downloads::incoming_dir(&task.dirs)),
                    "screenshots_dir": path_text(&run_dir.join("screenshots")),
                    "executable_path": path_text(&task.runtime.chromium),
                    "extension_dir": path_text(&task.runtime.helper.parent().unwrap_or(Path::new(".")).join("extension")),
                }),
                START_DEADLINE,
                &mut |event: Value| apply_event(&task.shared, event),
            )
            .await;
        match started {
            Ok(started) => break (helper, started),
            Err(_)
                if helper.stopped()
                    && environment
                        .iter()
                        .any(|(name, value)| *name == "WLR_RENDERER" && value == "gles2") =>
            {
                helper.shutdown(STOP_GRACE).await;
                for (name, value) in &mut environment {
                    if *name == "WLR_RENDERER" {
                        *value = "pixman".to_owned();
                    }
                }
            }
            Err(error) => return Err(unavailable(error)),
        }
    };
    let mut screen = Screen::new(display_dir, task.shared.shown.clone()).map_err(unavailable)?;
    screen
        .set_size(VIEWPORT_WIDTH, VIEWPORT_HEIGHT, 1)
        .await
        .map_err(unavailable)?;
    task.shared.lock().helper = Some(helper.caller());
    apply_state(&task.shared, &started);
    let (live, viewers) = Live::start();
    task.shared.lock().live = Some(live);
    Ok(Physical {
        helper,
        audio,
        live: viewers,
        screen,
        show_retry: None,
        run_dir: run_dir.to_owned(),
        display_dir: display_dir.to_owned(),
        downloads: HashMap::new(),
        pending: VecDeque::new(),
        finishing: JoinSet::new(),
    })
}

fn end_session(shared: &Shared, detail: String) {
    let mut state = shared.lock();
    state.latest_frame = None;
    state.view.phase = BrowserPhase::Ended;
    state.view.detail = Some(detail.clone());
    shared.publish(&mut state);
    let _ = shared.events.send(BrowserStreamEvent::Ended { detail });
}

/// Waits for a helper reply while applying state and download events.
async fn call_helper(
    physical: &mut Physical,
    shared: &Shared,
    lifecycle: &RuntimeLifecycle,
    operation: &str,
    arguments: Value,
    input: bool,
) -> Result<Value, Halt> {
    let Physical {
        helper, pending, ..
    } = physical;
    let mut on_event = |event| route_event(shared, pending, event);
    tokio::select! {
        () = lifecycle.wait_for_stop() => Err(Halt::Unknown("The runtime stopped during the browser action.".into())),
        reply = helper.call(operation, arguments, COMMAND_DEADLINE, &mut on_event) => reply.map_err(|error| halt_for(error, input)),
    }
}

/// Applies one helper event. A malformed frame or state ends the session instead of
/// being shown; unknown events carry no authority and are ignored.
fn apply_event(shared: &Shared, event: Value) -> Result<()> {
    match event.get("event").and_then(Value::as_str) {
        Some("frame") => apply_frame(shared, &event),
        Some("state") => {
            apply_state(shared, &event);
            Ok(())
        }
        Some("file_chooser") => apply_chooser(shared, &event),
        Some("file_chooser_closed") => {
            clear_chooser(shared, &event);
            Ok(())
        }
        // A new page may open its own window before it joins the fullscreen one.
        Some("page_opened") => {
            shared.hide_until_ready();
            Ok(())
        }
        _ => Ok(()),
    }
}

fn apply_frame(shared: &Shared, event: &Value) -> Result<()> {
    let data = event
        .get("data")
        .and_then(Value::as_str)
        .context("A browser frame had no image.")?;
    ensure!(
        data.len() <= MAX_FRAME_DATA,
        "A browser frame exceeded its bound."
    );
    let tab = bounded_number(event, "tab", u64::from(u32::MAX))?;
    let width = bounded_number(event, "width", DIMENSION_LIMIT)?;
    let height = bounded_number(event, "height", DIMENSION_LIMIT)?;
    let mut state = shared.lock();
    if let Some(missed) = event
        .get("dropped")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
    {
        let _ = shared.events.send(BrowserStreamEvent::Gap { missed });
    }
    state.sequence += 1;
    let frame = BrowserStreamEvent::Frame {
        sequence: state.sequence,
        tab: tab as u32,
        width: width as u32,
        height: height as u32,
        data: data.to_owned(),
    };
    state.latest_frame = Some(frame.clone());
    let _ = shared.events.send(frame);
    Ok(())
}

fn bounded_number(event: &Value, key: &str, limit: u64) -> Result<u64> {
    let value = event
        .get(key)
        .and_then(Value::as_u64)
        .with_context(|| format!("A browser frame had no valid {key}."))?;
    ensure!(value <= limit, "A browser frame had an out-of-range {key}.");
    Ok(value)
}

/// Copies the page URL, title and tabs from a helper result or state event.
fn apply_state(shared: &Shared, value: &Value) {
    let mut state = shared.lock();
    let active =
        |view: &BrowserSessionView| view.tabs.iter().find(|tab| tab.active).map(|tab| tab.id);
    let before = active(&state.view);
    if apply_state_fields(&mut state.view, value) {
        // A page that opened or closed a tab changes the picture; it is shown once ready.
        if active(&state.view) != before {
            shared.screen.notify_one();
        }
        shared.publish(&mut state);
    }
}

fn apply_state_fields(view: &mut BrowserSessionView, value: &Value) -> bool {
    let (Some(url), Some(title), Some(tabs)) = (
        value.get("url").and_then(Value::as_str),
        value.get("title").and_then(Value::as_str),
        value.get("tabs").and_then(Value::as_array),
    ) else {
        return false;
    };
    if let (Some(width), Some(height)) = (
        value.get("viewport_width").and_then(Value::as_u64),
        value.get("viewport_height").and_then(Value::as_u64),
    ) {
        use kanto_contracts::browser::{
            MAX_VIEWPORT_HEIGHT, MAX_VIEWPORT_WIDTH, MIN_VIEWPORT_HEIGHT, MIN_VIEWPORT_WIDTH,
        };
        if (u64::from(MIN_VIEWPORT_WIDTH)..=u64::from(MAX_VIEWPORT_WIDTH)).contains(&width)
            && (u64::from(MIN_VIEWPORT_HEIGHT)..=u64::from(MAX_VIEWPORT_HEIGHT)).contains(&height)
        {
            view.viewport_width = width as u32;
            view.viewport_height = height as u32;
        }
    }
    view.url = url.chars().take(MAX_URL).collect();
    view.title = title.chars().take(TITLE_LIMIT).collect();
    view.tabs = tabs.iter().take(MAX_TABS).filter_map(parse_tab).collect();
    true
}

fn parse_tab(value: &Value) -> Option<BrowserTab> {
    Some(BrowserTab {
        id: u32::try_from(value.get("id")?.as_u64()?).ok()?,
        url: value.get("url")?.as_str()?.chars().take(MAX_URL).collect(),
        title: value
            .get("title")?
            .as_str()?
            .chars()
            .take(TITLE_LIMIT)
            .collect(),
        active: value.get("active")?.as_bool()?,
        can_go_back: value.get("can_go_back").and_then(Value::as_bool),
        can_go_forward: value.get("can_go_forward").and_then(Value::as_bool),
        audible: value
            .get("audible")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        muted: value.get("muted").and_then(Value::as_bool).unwrap_or(false),
        opener: value
            .get("opener")
            .and_then(Value::as_u64)
            .and_then(|id| u32::try_from(id).ok()),
        icon: value
            .get("icon")
            .and_then(Value::as_str)
            .filter(|icon| icon.starts_with("data:image/") && icon.len() <= ICON_LIMIT)
            .map(str::to_owned),
        loading: value
            .get("loading")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Routes one helper event. Download events write records, so they wait in `pending` for
/// the session task, which handles them in order. Other events change only shared state.
fn route_event(shared: &Shared, pending: &mut VecDeque<Value>, event: Value) -> Result<()> {
    match event.get("event").and_then(Value::as_str) {
        Some("download_started" | "download_finished") => {
            pending.push_back(event);
            Ok(())
        }
        _ => apply_event(shared, event),
    }
}

/// Handles the download events queued while the session was busy, one at a time, so each
/// record is written before the next event for it.
async fn drain_downloads(physical: &mut Physical, task: &Task) {
    while let Some(event) = physical.pending.pop_front() {
        match event.get("event").and_then(Value::as_str) {
            Some("download_started") => download_started(physical, task, &event).await,
            Some("download_finished") => download_finished(physical, task, &event).await,
            _ => {}
        }
    }
}

/// The browser began a download. Its record takes one of the owner's unsaved slots. When
/// none is free, the browser's download is cancelled and nothing is recorded for it.
async fn download_started(physical: &mut Physical, task: &Task, event: &Value) {
    let Some(key) = helper_key(event) else {
        return;
    };
    let name = event
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match downloads::start(&task.database, &task.owner, &task.profile, None, name).await {
        Ok(Some(id)) => {
            physical.downloads.insert(key, id);
        }
        Ok(None) | Err(_) => cancel_download(physical, &task.shared, &key).await,
    }
}

/// The browser finished a download. The copy into the profile runs in its own task, so
/// the session keeps serving frames and commands while a large file is copied.
async fn download_finished(physical: &mut Physical, task: &Task, event: &Value) {
    let Some(key) = helper_key(event) else {
        return;
    };
    // A key with no record was refused or already settled, so nothing here is kept.
    let Some(id) = physical.downloads.remove(&key) else {
        if let Some(basename) = event.get("basename").and_then(Value::as_str) {
            if let Err(error) = downloads::remove_incoming(&task.dirs, basename) {
                tracing::warn!(%error, "Could not remove refused browser download");
            }
        }
        return;
    };
    match event.get("basename").and_then(Value::as_str) {
        Some(basename) => {
            physical.finishing.spawn(downloads::finish(
                task.database.clone(),
                task.dirs.clone(),
                task.owner.clone(),
                task.profile.clone(),
                id,
                basename.to_owned(),
            ));
        }
        None => {
            let detail = event
                .get("failure")
                .and_then(Value::as_str)
                .unwrap_or("The download failed.");
            downloads::fail(&task.database, &task.owner, &task.profile, &id, detail).await;
        }
    }
}

/// Cancels one download in the browser. A refusal means the download had already ended.
async fn cancel_download(physical: &mut Physical, shared: &Shared, key: &str) {
    let Physical {
        helper, pending, ..
    } = physical;
    let mut on_event = |event: Value| route_event(shared, pending, event);
    let _ = helper
        .call(
            "download_cancel",
            json!({ "key": key }),
            COMMAND_DEADLINE,
            &mut on_event,
        )
        .await;
}

/// The page opened a file chooser. Its id is a random key the helper chose for it.
fn apply_chooser(shared: &Shared, event: &Value) -> Result<()> {
    let id = helper_key(event).context("A file chooser had no id.")?;
    let tab = bounded_number(event, "tab", u64::from(u32::MAX))?;
    let multiple = event
        .get("multiple")
        .and_then(Value::as_bool)
        .context("A file chooser had no mode.")?;
    let mut state = shared.lock();
    state.view.file_chooser = Some(BrowserFileChooser {
        id,
        tab: tab as u32,
        multiple,
    });
    shared.publish(&mut state);
    Ok(())
}

/// The chooser was answered, or its page went away. Only the chooser named here ends.
fn clear_chooser(shared: &Shared, event: &Value) {
    let Some(id) = helper_key(event) else {
        return;
    };
    let mut state = shared.lock();
    if state
        .view
        .file_chooser
        .as_ref()
        .is_some_and(|open| open.id == id)
    {
        state.view.file_chooser = None;
        shared.publish(&mut state);
    }
}

/// Keys and chooser ids are short tokens chosen by the helper. Anything else is ignored.
fn helper_key(event: &Value) -> Option<String> {
    event
        .get("key")
        .and_then(Value::as_str)
        .filter(|key| (1..=64).contains(&key.len()))
        .map(str::to_owned)
}

/// The chooser the caller named, if it is still the open one.
fn open_chooser(shared: &Shared, chooser: &str) -> BrowserResult<BrowserFileChooser> {
    shared
        .lock()
        .view
        .file_chooser
        .clone()
        .filter(|open| open.id == chooser)
        .ok_or_else(|| BrowserError::Failed {
            detail: "That file chooser is no longer open. Open it again.".into(),
        })
}

/// Answers the open file chooser with the attachments, staged as private copies. The caller
/// must name the chooser open now, so a newer chooser is never answered by mistake. Only
/// staged paths reach the helper, and the copies are removed whatever the outcome.
async fn choose_files(
    physical: &mut Physical,
    task: &Task,
    lifecycle: &RuntimeLifecycle,
    actor: &Actor,
    command: &BrowserCommand,
    chooser: &str,
    sources: Vec<UploadSource>,
) -> Result<Outcome, Halt> {
    let shared: &Shared = &task.shared;
    let open = open_chooser(shared, chooser)?;
    if !open.multiple && sources.len() != 1 {
        return Err(BrowserError::InvalidRequest.into());
    }
    // Each answer copies into its own folder. The helper accepts only files one level below the
    // root it is given, so that folder is the root.
    let choose_root = physical.run_dir.join("choose");
    let staging = choose_root.join(format!("{:032x}", rand::random::<u128>()));
    let staged = {
        let staging = staging.clone();
        tokio::task::spawn_blocking(move || stage_uploads(&staging, &sources)).await
    };
    let paths: Vec<String> = match staged {
        Ok(Ok(paths)) => paths.iter().map(|path| path_text(path)).collect(),
        _ => {
            return Err(Halt::Refused(BrowserError::Failed {
                detail: "The attachments could not be prepared for the file chooser.".into(),
            }))
        }
    };
    // Copying can take long, so every check runs again here, right before the helper is called.
    // A refused answer removes its copies and never reaches the helper.
    let still_allowed = async {
        ensure_effect_allowed(task, lifecycle, actor, command).await?;
        open_chooser(shared, chooser)?;
        Ok::<(), Halt>(())
    };
    if let Err(halt) = still_allowed.await {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(halt);
    }
    let count = paths.len();
    let answered = call_helper(
        physical,
        shared,
        lifecycle,
        "choose_files",
        json!({ "key": chooser, "root": path_text(&staging), "paths": paths }),
        true,
    )
    .await;
    let _ = std::fs::remove_dir_all(&staging);
    let value = answered?;
    apply_state(shared, &value);
    Ok(Outcome {
        view: shared.view(),
        text: Some(format!("Chose {count} file(s) for the file chooser.")),
        screenshot: None,
    })
}

/// Copies each attachment into a private file of its own under `staging`. The copy streams,
/// so no size limit applies, and every file is created exclusively without following links.
/// A failure removes the whole staging folder, so no partial copy is left behind.
fn stage_uploads(staging: &Path, sources: &[UploadSource]) -> Result<Vec<PathBuf>> {
    let staged = copy_uploads(staging, sources);
    if staged.is_err() {
        let _ = std::fs::remove_dir_all(staging);
    }
    staged
}

fn copy_uploads(staging: &Path, sources: &[UploadSource]) -> Result<Vec<PathBuf>> {
    profiles::ensure_private(staging)?;
    let mut paths = Vec::with_capacity(sources.len());
    for (index, source) in sources.iter().enumerate() {
        let directory = staging.join(index.to_string());
        profiles::ensure_private(&directory)?;
        let name = staged_name(&source.name);
        let mut target = downloads::create_file_in(&directory, &name)?;
        let copied = copy_at_offsets(&source.file, &mut target)?;
        ensure!(
            copied == source.size,
            "An attachment changed while it was prepared."
        );
        target.sync_all()?;
        paths.push(directory.join(name));
    }
    Ok(paths)
}

/// Copies the whole attachment by absolute offset. The file is shared with the blob cache and
/// with other copies, so reading it through its shared position would let copies interleave or
/// start at the end. Returns the number of bytes copied.
fn copy_at_offsets(source: &File, target: &mut File) -> Result<u64> {
    let mut block = vec![0u8; downloads::COPY_BLOCK];
    let mut offset = 0u64;
    loop {
        let read = match source.read_at(&mut block, offset) {
            Ok(0) => return Ok(offset),
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        target.write_all(&block[..read])?;
        offset += read as u64;
    }
}

/// The file name the page sees, cleaned so that it is one plain path component.
fn staged_name(name: &str) -> String {
    let mut name = downloads::display_name(name);
    if !downloads::plain_name(&name) {
        return "file".into();
    }
    if name.len() > 255 {
        // Keep a short extension while truncating only at UTF-8 boundaries.
        let extension = name
            .rfind('.')
            .map(|at| &name[at..])
            .filter(|extension| extension.len() <= 32)
            .unwrap_or("")
            .to_owned();
        let mut end = 255 - extension.len();
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        name.truncate(end);
        name.push_str(&extension);
    }
    name
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_history_does_not_invent_a_negative_when_unknown() {
        let mut tab = json!({ "id": 1, "url": "about:blank", "title": "", "active": true });
        assert_eq!(parse_tab(&tab).unwrap().can_go_back, None);
        tab["can_go_back"] = json!(false);
        tab["can_go_forward"] = json!(true);
        let tab = parse_tab(&tab).unwrap();
        assert_eq!(
            (tab.can_go_back, tab.can_go_forward),
            (Some(false), Some(true))
        );
    }

    #[test]
    fn browser_resize_uses_the_helper_and_updates_the_visible_viewport() {
        let command = BrowserCommand::Resize {
            width: 812,
            height: 600,
            device_scale_factor: 1.0,
        };
        assert_eq!(
            request_for(&command, None).unwrap(),
            ("resize", json!({"width": 812, "height": 600, "scale": 1}))
        );
        assert!(!permits(BrowserGrant::ReadOnly, &command));
        assert!(permits(BrowserGrant::Full, &command));
        let mut view = initial_view("sandbox", BrowserGrant::ReadOnly);
        assert!(apply_state_fields(
            &mut view,
            &json!({"url": "about:blank", "title": "", "tabs": [], "viewport_width": 812, "viewport_height": 600})
        ));
        assert_eq!((view.viewport_width, view.viewport_height), (812, 600));
    }

    #[test]
    fn the_display_uses_whole_scales_and_even_device_pixels() {
        assert_eq!(display_size(812, 600, 1.0), (812, 600, 1));
        // A fractional scale keeps one picture pixel per screen pixel at scale 1.
        assert_eq!(display_size(1001, 701, 1.25), (1250, 876, 1));
        assert_eq!(display_size(1000, 700, 2.0), (2000, 1400, 2));
        // Chromium's window is never narrower than 500 pixels, so a narrow viewer gets a
        // larger picture of the same shape.
        assert_eq!(display_size(492, 571, 1.0), (500, 580, 1));
        assert_eq!(display_size(320, 240, 1.0), (500, 374, 1));
        assert_eq!(display_size(400, 300, 2.0), (1000, 748, 2));
        // The page never lays out above the largest viewport.
        assert_eq!(display_size(2560, 1600, 3.0), (4092, 2556, 3));
        assert_eq!(display_size(2560, 1600, 1.9), (2560, 1600, 1));
        assert_eq!(display_size(2560, 1600, 1.0), (2560, 1600, 1));
    }

    #[test]
    fn wayland_socket_path_fits_unix_socket_limit() {
        let directory = profiles::display_directory().unwrap();
        assert!(directory.join("wayland-0").as_os_str().len() <= 107);
        std::fs::remove_dir(directory).unwrap();
    }

    fn fresh_state() -> Shared {
        Shared::new(initial_view(DEFAULT_PROFILE, BrowserGrant::Full))
    }

    fn typing() -> BrowserCommand {
        BrowserCommand::Type { text: "x".into() }
    }

    /// A session authority that holds, as a live HTTP session or paired device does.
    fn live_authority() -> LiveAuthority {
        Arc::new(|| Box::pin(async { Ok::<(), anyhow::Error>(()) }))
    }

    /// A session authority revoked after its request was accepted.
    fn revoked_authority() -> LiveAuthority {
        Arc::new(|| Box::pin(async { Err::<(), anyhow::Error>(anyhow::anyhow!("revoked")) }))
    }

    fn session_of(shared: Arc<Shared>) -> Session {
        let (commands, _receiver) = mpsc::channel(1);
        Session { shared, commands }
    }

    #[test]
    fn naturally_ended_sessions_release_cached_frames() {
        let shared = fresh_state();
        shared.lock().latest_frame = Some(BrowserStreamEvent::Ended {
            detail: "cached".into(),
        });
        end_session(&shared, "helper ended".into());
        assert!(shared.lock().latest_frame.is_none());
    }

    #[tokio::test]
    async fn subscription_created_after_end_also_terminates() {
        let shared = Arc::new(fresh_state());
        end_session(&shared, "Startup failed.".into());
        let session = session_of(shared);
        let mut subscription = session.subscribe("viewer");
        assert!(
            matches!(subscription.next().await, Some(BrowserStreamEvent::Status { view }) if view.phase == BrowserPhase::Ended)
        );
        assert!(matches!(
            subscription.next().await,
            Some(BrowserStreamEvent::Ended { .. })
        ));
        assert!(subscription.next().await.is_none());
    }

    #[tokio::test]
    async fn a_starting_browser_is_not_shown_as_running() {
        let fixture = crate::storage::db::test_support::Fixture::canonical().await;
        crate::storage::db::migrations::canonical::migrate(&fixture.database)
            .await
            .unwrap();
        crate::storage::db::test_support::seed_user(&fixture.database, "owner").await;
        let sessions = Sessions::new(None);
        let shared = Arc::new(fresh_state());
        sessions.registry().unwrap().insert(
            ("owner".into(), DEFAULT_PROFILE.into()),
            Arc::new(session_of(shared.clone())),
        );
        let starting = sessions
            .profile_view(&fixture.database, "owner", DEFAULT_PROFILE)
            .await
            .unwrap();
        assert_eq!(starting.phase, BrowserPhase::Ended);
        shared.lock().starting = false;
        let started = sessions
            .profile_view(&fixture.database, "owner", DEFAULT_PROFILE)
            .await
            .unwrap();
        assert_eq!(started.phase, BrowserPhase::Running);
    }

    #[tokio::test]
    async fn concurrent_grant_saves_agree_with_database_views_and_streams() {
        let fixture = crate::storage::db::test_support::Fixture::canonical().await;
        crate::storage::db::migrations::canonical::migrate(&fixture.database)
            .await
            .unwrap();
        crate::storage::db::test_support::seed_user(&fixture.database, "owner").await;
        let sessions = Sessions::new(None);
        let shared = Arc::new(fresh_state());
        shared.lock().starting = false;
        let session = Arc::new(session_of(shared.clone()));
        let mut subscription = session.subscribe("viewer");
        sessions
            .registry()
            .unwrap()
            .insert(("owner".into(), DEFAULT_PROFILE.into()), session);
        let (first, second) = tokio::join!(
            sessions.set_agent_grant(
                &fixture.database,
                "owner",
                DEFAULT_PROFILE,
                BrowserGrant::None
            ),
            sessions.set_agent_grant(
                &fixture.database,
                "owner",
                DEFAULT_PROFILE,
                BrowserGrant::Full
            ),
        );
        first.unwrap();
        second.unwrap();
        let stored = grants::profile_grant(&fixture.database, "owner", DEFAULT_PROFILE)
            .await
            .unwrap();
        assert_eq!(shared.view().agent_grant, stored);
        assert_eq!(
            sessions
                .profile_view(&fixture.database, "owner", DEFAULT_PROFILE)
                .await
                .unwrap()
                .agent_grant,
            stored
        );
        // Initial Full, then Off, then Full, in the same order as the saves.
        for expected in [BrowserGrant::Full, BrowserGrant::None, BrowserGrant::Full] {
            assert!(
                matches!(subscription.next().await, Some(BrowserStreamEvent::Status { view }) if view.agent_grant == expected)
            );
        }
        end_session(&shared, "Stopped".into());
        assert_eq!(
            sessions
                .profile_view(&fixture.database, "owner", DEFAULT_PROFILE)
                .await
                .unwrap()
                .agent_grant,
            stored
        );
        sessions
            .set_agent_grant(
                &fixture.database,
                "owner",
                DEFAULT_PROFILE,
                BrowserGrant::None,
            )
            .await
            .unwrap();
        assert_eq!(
            sessions
                .profile_view(&fixture.database, "owner", DEFAULT_PROFILE)
                .await
                .unwrap()
                .agent_grant,
            BrowserGrant::None
        );
        // A daemon restart has no session cache, but still shows the saved access.
        let restarted = Sessions::new(None);
        restarted
            .set_agent_grant(
                &fixture.database,
                "owner",
                DEFAULT_PROFILE,
                BrowserGrant::Full,
            )
            .await
            .unwrap();
        let view = restarted
            .profile_view(&fixture.database, "owner", DEFAULT_PROFILE)
            .await
            .unwrap();
        assert_eq!(view.phase, BrowserPhase::Ended);
        assert_eq!(view.agent_grant, BrowserGrant::Full);
    }

    #[test]
    fn abandoned_screenshot_is_removed() {
        let path =
            std::env::temp_dir().join(format!("kanto-abandoned-{}.png", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"png").unwrap();
        drop(TemporaryScreenshot(path.clone()));
        assert!(!path.exists());
    }

    #[test]
    fn resize_does_not_need_or_replace_an_input_lease() {
        let shared = Arc::new(fresh_state());
        let session = session_of(shared.clone());
        let phone_viewer = session.subscribe("phone");
        let laptop = Actor::Person(Person::new("laptop".into(), live_authority()));
        let resize = BrowserCommand::Resize {
            width: 812,
            height: 600,
            device_scale_factor: 1.0,
        };
        assert_eq!(shared.check_input(&laptop, &resize, Instant::now()), Ok(()));
        let taken = shared
            .take_control("phone", Some(phone_viewer.viewer), BrowserControl::Take)
            .unwrap();
        assert_eq!(shared.check_input(&laptop, &resize, Instant::now()), Ok(()));
        assert_eq!(shared.view().input_lease, taken.input_lease);
        assert_eq!(
            shared.check_input(&laptop, &typing(), Instant::now()),
            Err(BrowserError::ControlRequired)
        );
    }

    #[test]
    fn only_the_client_that_took_control_sends_input() {
        let shared = Arc::new(fresh_state());
        let session = session_of(shared.clone());
        let phone_viewer = session.subscribe("phone");
        let now = Instant::now();
        let phone = Actor::Person(Person::new("phone".into(), live_authority()));
        let agent = Actor::Agent {
            run: "run-a".into(),
            authority: None,
        };
        assert_eq!(
            shared.check_input(&phone, &typing(), now),
            Err(BrowserError::ControlRequired)
        );
        let taken = shared
            .take_control("phone", Some(phone_viewer.viewer), BrowserControl::Take)
            .unwrap();
        let proof = taken.input_lease.unwrap();
        let phone = Actor::Person(Person::input("phone".into(), live_authority(), proof));
        let laptop = Actor::Person(Person::input("laptop".into(), live_authority(), proof));
        assert_eq!(shared.check_input(&phone, &typing(), now), Ok(()));
        assert_eq!(
            shared.check_input(&laptop, &typing(), now),
            Err(BrowserError::ControlRequired)
        );
        assert_eq!(
            shared.check_input(&agent, &typing(), now),
            Err(BrowserError::PersonHoldsInput)
        );
        let lease = taken.input_lease.expect("a person's take names its lease");
        shared
            .take_control("phone", None, BrowserControl::Release { lease })
            .unwrap();
        assert_eq!(shared.check_input(&agent, &typing(), now), Ok(()));
        let other_run = Actor::Agent {
            run: "run-b".into(),
            authority: None,
        };
        assert_eq!(shared.check_input(&other_run, &typing(), now), Ok(()));
    }

    #[test]
    fn a_closed_stream_ends_only_its_clients_input_lease() {
        let shared = Arc::new(fresh_state());
        let session = session_of(shared.clone());
        let phone = session.subscribe("phone");
        let laptop = session.subscribe("laptop");
        shared
            .take_control("phone", Some(phone.viewer), BrowserControl::Take)
            .unwrap();
        drop(laptop);
        assert_eq!(shared.view().input_owner, BrowserInputOwner::Person);
        // The lease ends with the client's last viewer, not its first.
        let phone_again = session.subscribe("phone");
        drop(phone);
        assert_eq!(shared.view().input_owner, BrowserInputOwner::Person);
        drop(phone_again);
        assert_eq!(shared.view().input_owner, BrowserInputOwner::Agent);
    }

    #[test]
    fn a_take_is_refused_once_the_viewer_that_asked_has_closed() {
        let shared = Arc::new(fresh_state());
        let session = session_of(shared.clone());
        let asked = session.subscribe("phone");
        let viewer = shared.viewer_of("phone");
        drop(asked);
        // The client reconnects before the queued take runs. The take still answers to
        // the viewer that closed, so it is refused.
        let _reconnected = session.subscribe("phone");
        assert_eq!(
            shared.take_control("phone", viewer, BrowserControl::Take),
            Err(BrowserError::ViewRequired)
        );
        assert_eq!(shared.view().input_owner, BrowserInputOwner::Agent);
        let current = shared.viewer_of("phone");
        assert!(shared
            .take_control("phone", current, BrowserControl::Take)
            .is_ok());
    }

    #[test]
    fn a_stale_release_cannot_end_a_newer_lease() {
        let shared = Arc::new(fresh_state());
        let session = session_of(shared.clone());
        let phone = session.subscribe("phone");
        let laptop = session.subscribe("laptop");
        let first = shared
            .take_control("phone", Some(phone.viewer), BrowserControl::Take)
            .unwrap()
            .input_lease
            .unwrap();
        let second = shared
            .take_control("laptop", Some(laptop.viewer), BrowserControl::Take)
            .unwrap()
            .input_lease
            .unwrap();
        // The earlier holder's release arrives late and must not end the newer lease.
        shared
            .take_control("phone", None, BrowserControl::Release { lease: first })
            .unwrap();
        assert_eq!(shared.view().input_lease, Some(second));
        assert_eq!(shared.view().input_owner, BrowserInputOwner::Person);
        shared
            .take_control("laptop", None, BrowserControl::Release { lease: second })
            .unwrap();
        assert_eq!(shared.view().input_owner, BrowserInputOwner::Agent);
    }

    #[test]
    fn two_tabs_with_one_sign_in_can_take_over_and_either_can_release() {
        let shared = Arc::new(fresh_state());
        let session = session_of(shared.clone());
        let first_tab = session.subscribe("browser");
        let second_tab = session.subscribe("browser");
        let first = shared
            .take_control("browser", Some(first_tab.viewer), BrowserControl::Take)
            .unwrap();
        let second = shared
            .take_control("browser", Some(second_tab.viewer), BrowserControl::Take)
            .unwrap();
        assert_ne!(first.input_lease, second.input_lease);
        assert!(second.revision > first.revision);
        let stale = Actor::Person(Person::input(
            "browser".into(),
            live_authority(),
            first.input_lease.unwrap(),
        ));
        assert_eq!(
            shared.check_input(&stale, &typing(), Instant::now()),
            Err(BrowserError::ControlRequired)
        );
        shared
            .take_control(
                "browser",
                None,
                BrowserControl::Release {
                    lease: first.input_lease.unwrap(),
                },
            )
            .unwrap();
        assert_eq!(shared.view().input_lease, second.input_lease);
        let agent = Actor::Agent {
            run: "run".into(),
            authority: None,
        };
        assert_eq!(
            shared.check_input(&agent, &typing(), Instant::now()),
            Err(BrowserError::PersonHoldsInput)
        );
        // The other tab can release the current token shown by its stream.
        shared
            .take_control(
                "browser",
                Some(first_tab.viewer),
                BrowserControl::Release {
                    lease: second.input_lease.unwrap(),
                },
            )
            .unwrap();
        assert_eq!(
            shared.check_input(&agent, &typing(), Instant::now()),
            Ok(())
        );
        let third = shared
            .take_control("browser", Some(second_tab.viewer), BrowserControl::Take)
            .unwrap();
        // A different authenticated device of this owner can release it too.
        shared
            .take_control(
                "phone",
                None,
                BrowserControl::Release {
                    lease: third.input_lease.unwrap(),
                },
            )
            .unwrap();
        assert_eq!(shared.view().input_owner, BrowserInputOwner::Agent);
    }

    #[test]
    fn reopening_a_profile_cannot_reuse_the_old_input_proof() {
        let old = Arc::new(fresh_state());
        let first_session = session_of(old.clone());
        let first_viewer = first_session.subscribe("phone");
        let proof = old
            .take_control("phone", Some(first_viewer.viewer), BrowserControl::Take)
            .unwrap()
            .input_lease
            .unwrap();
        let current = Arc::new(fresh_state());
        let next_session = session_of(current.clone());
        let viewer = next_session.subscribe("phone");
        let lease = current
            .take_control("phone", Some(viewer.viewer), BrowserControl::Take)
            .unwrap()
            .input_lease
            .unwrap();
        current
            .take_control("phone", None, BrowserControl::Release { lease: proof })
            .unwrap();
        assert_eq!(current.view().input_lease, Some(lease));
        let delayed = Actor::Person(Person::input("phone".into(), live_authority(), proof));
        assert_eq!(
            current.check_input(&delayed, &typing(), Instant::now()),
            Err(BrowserError::ControlRequired)
        );
    }

    #[tokio::test]
    async fn a_revoked_session_cannot_take_or_act_on_input() {
        let shared = Arc::new(fresh_state());
        let session = session_of(shared.clone());
        let phone = session.subscribe("phone");
        let revoked = Person::new("phone".into(), revoked_authority());
        assert_eq!(authorize(&revoked).await, Err(BrowserError::Unauthorized));
        let refused = handoff(&shared, &revoked, Some(phone.viewer), BrowserControl::Take).await;
        assert_eq!(refused, Err(BrowserError::Unauthorized));
        assert_eq!(shared.view().input_owner, BrowserInputOwner::Agent);
        let live = Person::new("phone".into(), live_authority());
        assert!(authorize(&live).await.is_ok());
    }

    /// The final check a staged chooser passes before dispatch: a revoked authority, or a lease
    /// released while the files were copied, or a stopping runtime, stops the command.
    #[tokio::test]
    async fn the_final_check_refuses_a_revoked_or_released_person_before_dispatch() {
        let shared = Arc::new(fresh_state());
        let session = session_of(shared.clone());
        let phone = session.subscribe("phone");
        let taken = shared
            .take_control("phone", Some(phone.viewer), BrowserControl::Take)
            .unwrap();
        let lease = taken.input_lease.expect("a person's take names its lease");
        let task = test_task(shared.clone()).await;
        let lifecycle = RuntimeLifecycle::new_shared();
        let live = Actor::Person(Person::input("phone".into(), live_authority(), lease));
        assert!(ensure_effect_allowed(&task, &lifecycle, &live, &typing())
            .await
            .is_ok());
        let revoked = Actor::Person(Person::input("phone".into(), revoked_authority(), lease));
        assert!(matches!(
            ensure_effect_allowed(&task, &lifecycle, &revoked, &typing()).await,
            Err(Halt::Refused(BrowserError::Unauthorized))
        ));
        let stopping = RuntimeLifecycle::new_shared();
        stopping.request_stop();
        assert!(matches!(
            ensure_effect_allowed(&task, &stopping, &live, &typing()).await,
            Err(Halt::Refused(BrowserError::Unavailable { .. }))
        ));
        shared
            .take_control("phone", None, BrowserControl::Release { lease })
            .unwrap();
        assert!(matches!(
            ensure_effect_allowed(&task, &lifecycle, &live, &typing()).await,
            Err(Halt::Refused(BrowserError::ControlRequired))
        ));
    }

    #[tokio::test]
    async fn a_runtime_without_the_browser_says_how_to_get_it() {
        let database = Database::connect("sqlite::memory:").await.unwrap();
        let lifecycle = RuntimeLifecycle::new_shared();
        let opened = Sessions::new(None)
            .open(
                &database,
                &lifecycle,
                Path::new(""),
                "owner-a",
                DEFAULT_PROFILE,
            )
            .await;
        assert_eq!(
            opened,
            Err(BrowserError::Unavailable {
                detail: NOT_INSTALLED.into()
            })
        );
        assert!(NOT_INSTALLED.contains("Reinstall Kanto"));
    }

    async fn test_task(shared: Arc<Shared>) -> Task {
        let (_sender, commands) = mpsc::channel(1);
        Task {
            runtime: BrowserRuntime {
                python: PathBuf::new(),
                helper: PathBuf::new(),
                chromium: PathBuf::new(),
            },
            database: Database::connect("sqlite::memory:").await.unwrap(),
            owner: "owner-a".into(),
            profile: DEFAULT_PROFILE.into(),
            data_dir: PathBuf::new(),
            dirs: profiles::dirs(Path::new(""), "owner-a", DEFAULT_PROFILE),
            shared,
            commands,
        }
    }

    #[test]
    fn input_errors_preserve_possible_effects_and_lost_replies_require_cleanup() {
        let refused = halt_for(
            anyhow::Error::new(Refused("No such element.".into())),
            false,
        );
        assert!(matches!(
            refused,
            Halt::Refused(BrowserError::Failed { ref detail }) if detail == "No such element."
        ));
        let after_click = halt_for(
            anyhow::Error::new(Refused("Navigation timed out.".into())),
            true,
        );
        assert!(matches!(
            after_click,
            Halt::Refused(BrowserError::UnknownOutcome { .. })
        ));
        let lost = halt_for(anyhow::anyhow!("The browser did not answer in time."), true);
        assert!(matches!(
            lost,
            Halt::Unknown(ref detail) if detail.starts_with("The browser did not answer in time.")
        ));
    }
}

#[cfg(test)]
mod downloads_and_choosers {
    use super::*;

    fn shared() -> Shared {
        Shared::new(initial_view(DEFAULT_PROFILE, BrowserGrant::Full))
    }

    #[test]
    fn a_file_chooser_is_offered_and_revoked_only_by_its_own_id() {
        let shared = shared();
        apply_event(
            &shared,
            json!({"event": "file_chooser", "key": "c1", "tab": 2, "multiple": false}),
        )
        .unwrap();
        assert_eq!(
            shared.view().file_chooser,
            Some(BrowserFileChooser {
                id: "c1".into(),
                tab: 2,
                multiple: false,
            })
        );
        clear_chooser(
            &shared,
            &json!({"event": "file_chooser_closed", "key": "other"}),
        );
        assert!(shared.view().file_chooser.is_some());
        clear_chooser(
            &shared,
            &json!({"event": "file_chooser_closed", "key": "c1"}),
        );
        assert_eq!(shared.view().file_chooser, None);
    }

    #[test]
    fn download_events_wait_for_the_session_task_while_page_state_applies_now() {
        let shared = shared();
        let mut pending = VecDeque::new();
        route_event(
            &shared,
            &mut pending,
            json!({"event": "download_started", "key": "k1", "name": "a.bin"}),
        )
        .unwrap();
        route_event(
            &shared,
            &mut pending,
            json!({"event": "download_finished", "key": "k1", "basename": "b"}),
        )
        .unwrap();
        route_event(
            &shared,
            &mut pending,
            json!({"event": "state", "url": "https://example.com/", "title": "t", "tabs": []}),
        )
        .unwrap();
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[0]["event"], "download_started");
        assert_eq!(pending[1]["event"], "download_finished");
        assert_eq!(shared.view().url, "https://example.com/");
    }

    #[test]
    fn a_chooser_answer_is_staged_as_private_copies_and_never_overwrites() {
        let root =
            std::env::temp_dir().join(format!("kanto-choose-{:032x}", rand::random::<u128>()));
        let staging = root.join("choose").join("one");
        let source = root.join("payload");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&source, b"attached bytes").unwrap();
        let file = Arc::new(File::open(&source).unwrap());
        let sources = vec![UploadSource {
            name: "../notes.txt".into(),
            size: 14,
            file: file.clone(),
        }];
        let paths = stage_uploads(&staging, &sources).unwrap();
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].file_name().unwrap(), "notes.txt");
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"attached bytes");
        // A staging name is never reused, and a failed copy leaves nothing behind.
        assert!(stage_uploads(&staging, &sources).is_err());
        assert!(!staging.exists());
        // A source that does not match its recorded size is refused the same way.
        let wrong = vec![UploadSource {
            name: "x".into(),
            size: 99,
            file,
        }];
        let mismatched = root.join("choose").join("two");
        assert!(stage_uploads(&mismatched, &wrong).is_err());
        assert!(!mismatched.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn multilingual_upload_names_fit_filesystem_components_and_keep_the_extension() {
        let root = std::env::temp_dir().join(format!("kanto-upload-name-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("source");
        std::fs::write(&source, b"source bytes").unwrap();
        let paths = stage_uploads(
            &root.join("staging"),
            &[UploadSource {
                name: format!("{}.txt", "語".repeat(100)),
                size: 12,
                file: Arc::new(File::open(source).unwrap()),
            }],
        )
        .unwrap();
        let name = paths[0].file_name().unwrap().to_str().unwrap();
        assert!(name.len() <= 255);
        assert!(name.ends_with(".txt"));
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"source bytes");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn copies_of_one_attachment_each_receive_its_own_bytes() {
        let root = std::env::temp_dir().join(format!("kanto-copy-{:032x}", rand::random::<u128>()));
        std::fs::create_dir_all(&root).unwrap();
        let bytes: Vec<u8> = (0..3 * downloads::COPY_BLOCK + 17)
            .map(|index| (index % 251) as u8)
            .collect();
        let source = root.join("payload");
        std::fs::write(&source, &bytes).unwrap();
        // One open file serves every copy, as the blob cache shares it.
        let file = Arc::new(File::open(&source).unwrap());
        let attachment = || UploadSource {
            name: "report.bin".into(),
            size: bytes.len() as u64,
            file: file.clone(),
        };
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(|| stage_uploads(&root.join("one"), &[attachment()]));
            let second = scope.spawn(|| stage_uploads(&root.join("two"), &[attachment()]));
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_eq!(std::fs::read(&first.unwrap()[0]).unwrap(), bytes);
        assert_eq!(std::fs::read(&second.unwrap()[0]).unwrap(), bytes);
        // A later copy starts at the beginning again, not where an earlier copy stopped.
        let third = stage_uploads(&root.join("three"), &[attachment()]).unwrap();
        assert_eq!(std::fs::read(&third[0]).unwrap(), bytes);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
