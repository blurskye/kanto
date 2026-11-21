//! Browser session vocabulary shared by the runtime, API and clients. A session is
//! one managed browser per owner and profile. Views and stream events carry only
//! bounded data: no process handles, profile paths or protocol objects.
use serde::{Deserialize, Serialize};
use std::fmt;

/// The login-free profile an agent starts with. Other profiles are explicit.
pub const DEFAULT_PROFILE: &str = "sandbox";
pub const MAX_PROFILE_NAME: usize = 32;
pub const MAX_URL: usize = 2048;
pub const MAX_SELECTOR: usize = 512;
pub const MAX_TEXT: usize = 4096;
pub const MAX_KEY: usize = 64;
/// Tabs one session may hold, including tabs opened by the page itself.
pub const MAX_TABS: usize = 8;
/// Largest accepted pointer or scroll offset, in viewport pixels.
pub const MAX_COORDINATE: f64 = 10_000.0;
pub const MAX_SCROLL: i64 = 10_000;
pub const MIN_VIEWPORT_WIDTH: u32 = 320;
pub const MIN_VIEWPORT_HEIGHT: u32 = 240;
pub const MAX_VIEWPORT_WIDTH: u32 = 2560;
pub const MAX_VIEWPORT_HEIGHT: u32 = 1600;
/// Base64 bytes of one JPEG frame on the wire. Larger frames are reported as a gap.
pub const MAX_FRAME_DATA: usize = 2 * 1024 * 1024;
/// Largest base64 part of the live picture; a sharp 4K key picture fits.
pub const MAX_VIDEO_DATA: usize = 3 * 1024 * 1024;
/// Largest base64 piece of live sound.
pub const MAX_SOUND_DATA: usize = 64 * 1024;
/// Text returned from a snapshot to a caller, after truncation.
pub const MAX_SNAPSHOT_TEXT: usize = 32 * 1024;
/// Attachments one `choose_files` command may send to a file chooser.
pub const MAX_CHOSEN_FILES: usize = 16;
/// Longest attachment or chooser identifier in a browser command.
pub const MAX_REFERENCE: usize = 80;
/// Downloads an owner may hold unsaved (downloading or ready) for one profile.
pub const MAX_UNSAVED_DOWNLOADS: usize = 8;

/// Profile names are short lowercase words, so they are safe in paths and logs.
pub fn valid_profile(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_PROFILE_NAME
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedBrowserProfile {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserProfiles {
    pub revision: u64,
    pub profiles: Vec<SavedBrowserProfile>,
    pub default_profile: String,
    pub agent_profile: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeBrowserProfiles {
    pub expected_revision: u64,
    pub change: BrowserProfileChange,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum BrowserProfileChange {
    Create { name: String },
    Rename { id: String, name: String },
    Delete { id: String },
    SetDefault { id: String },
    SetAgent { id: Option<String> },
}

/// Download ids are `dl_` and 32 lowercase hex digits, chosen by the runtime.
pub fn valid_download_id(id: &str) -> bool {
    id.len() == 35
        && id.starts_with("dl_")
        && id[3..]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// How far an agent may use one profile. Observation and input are separate
/// grants, so reading a page never implies the agent may act on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserGrant {
    None,
    ReadOnly,
    Full,
}

impl BrowserGrant {
    pub fn allows_observation(self) -> bool {
        self != BrowserGrant::None
    }
    pub fn allows_input(self) -> bool {
        self == BrowserGrant::Full
    }
    pub fn as_str(self) -> &'static str {
        match self {
            BrowserGrant::None => "none",
            BrowserGrant::ReadOnly => "read_only",
            BrowserGrant::Full => "full",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(BrowserGrant::None),
            "read_only" => Some(BrowserGrant::ReadOnly),
            "full" => Some(BrowserGrant::Full),
            _ => None,
        }
    }
}

/// Who may send input right now. `Agent` is the default: the agent may act within
/// its grant. `Person` holds input exclusively until release or idle expiry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserInputOwner {
    Agent,
    Person,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserPhase {
    Running,
    Ended,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserTab {
    pub id: u32,
    pub url: String,
    pub title: String,
    pub active: bool,
    /// Session history for the active tab, when reported by the browser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_go_back: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_go_forward: Option<bool>,
    /// The tab that opened this popup, if any.
    #[serde(default)]
    pub opener: Option<u32>,
    /// The site icon as a small `data:image/` URL, once the helper has fetched it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// True while the tab's main frame is loading.
    #[serde(default)]
    pub loading: bool,
    #[serde(default)]
    pub audible: bool,
    #[serde(default)]
    pub muted: bool,
}

/// A file chooser the page opened and no one has answered yet. `id` identifies it:
/// a choice names the id it was made for, so a newer chooser is never answered by mistake.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserFileChooser {
    pub id: String,
    pub tab: u32,
    pub multiple: bool,
}

/// Where a download stands. Saved downloads keep their attachment; the rest are unsaved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserDownloadState {
    Downloading,
    Ready,
    Failed,
    Saved,
}

impl BrowserDownloadState {
    pub fn as_str(self) -> &'static str {
        match self {
            BrowserDownloadState::Downloading => "downloading",
            BrowserDownloadState::Ready => "ready",
            BrowserDownloadState::Failed => "failed",
            BrowserDownloadState::Saved => "saved",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "downloading" => Some(BrowserDownloadState::Downloading),
            "ready" => Some(BrowserDownloadState::Ready),
            "failed" => Some(BrowserDownloadState::Failed),
            "saved" => Some(BrowserDownloadState::Saved),
            _ => None,
        }
    }
}

/// One file the browser downloaded for an owner's profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserDownload {
    pub id: String,
    pub name: String,
    pub state: BrowserDownloadState,
    pub size: Option<u64>,
    /// Why a download failed. Never includes host paths.
    pub detail: Option<String>,
    /// Present exactly when the download is saved.
    pub attachment_id: Option<String>,
}

/// Server-issued identity of one person's input lease. Clients only echo it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserInputLease(pub [u8; 16]);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserSessionView {
    pub profile: String,
    /// Random per browser start. Tab ids restart with each start, so a client that kept
    /// tab ids from an older start knows they no longer name the same tabs.
    #[serde(default)]
    pub session: u64,
    /// Increases on every visible change, so a reply older than a stream event
    /// cannot overwrite a newer state.
    pub revision: u64,
    pub phase: BrowserPhase,
    /// Why an ended session stopped. Never includes profile paths or secrets.
    pub detail: Option<String>,
    pub agent_grant: BrowserGrant,
    pub input_owner: BrowserInputOwner,
    /// Present exactly while a person owns input. Release names this lease, so a late
    /// release cannot end a newer one.
    pub input_lease: Option<BrowserInputLease>,
    /// The file chooser waiting for files, if the page opened one.
    pub file_chooser: Option<BrowserFileChooser>,
    pub url: String,
    pub title: String,
    pub tabs: Vec<BrowserTab>,
    /// Present only in the reply to NewTab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_tab: Option<u32>,
    pub viewport_width: u32,
    pub viewport_height: u32,
}

/// One user or agent action. Pointer coordinates and scroll offsets use the
/// viewport pixels of the live frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum BrowserCommand {
    Navigate {
        url: String,
    },
    ReadSelection {
        session: u64,
        tab: u32,
    },
    TraverseHistory {
        session: u64,
        tab: u32,
        forward: bool,
    },
    Snapshot,
    Tabs,
    Screenshot,
    ClickAt {
        x: f64,
        y: f64,
    },
    Click {
        selector: String,
    },
    Fill {
        selector: String,
        text: String,
    },
    Type {
        text: String,
    },
    Press {
        key: String,
    },
    Wheel {
        dx: i64,
        dy: i64,
    },
    SelectTab {
        tab: u32,
    },
    NewTab {
        url: Option<String>,
    },
    CloseTab {
        tab: u32,
    },
    MuteTab {
        tab: u32,
        muted: bool,
    },
    /// Whether the person's view of the page has the keyboard. Without it the page
    /// shows no caret, as a browser page does when its window loses focus.
    Focus {
        focused: bool,
    },
    /// Sizes the page to the viewer's picture area, so the page fills it.
    Resize {
        width: u32,
        height: u32,
        device_scale_factor: f64,
    },
    /// Answers the open file chooser `chooser` with these attachments from
    /// `project_directory_id`. Each file is copied in; no host path is ever sent.
    ChooseFiles {
        project_directory_id: String,
        attachment_ids: Vec<String>,
        chooser: String,
    },
}

impl BrowserCommand {
    /// Input changes the page, its focus or the shared active tab. Observation never does.
    pub fn is_input(&self) -> bool {
        !matches!(
            self,
            BrowserCommand::Snapshot | BrowserCommand::Tabs | BrowserCommand::Screenshot
        )
    }

    /// Bounds every field before any browser effect is attempted.
    pub fn validate(&self) -> BrowserResult<()> {
        let text_ok = |value: &str, max: usize| !value.is_empty() && value.len() <= max;
        let valid = match self {
            BrowserCommand::Navigate { url } => text_ok(url, MAX_URL),
            BrowserCommand::TraverseHistory { tab, .. }
            | BrowserCommand::ReadSelection { tab, .. } => *tab >= 1,
            BrowserCommand::Snapshot
            | BrowserCommand::Tabs
            | BrowserCommand::Screenshot
            | BrowserCommand::Focus { .. } => true,
            BrowserCommand::ClickAt { x, y } => {
                (0.0..=MAX_COORDINATE).contains(x) && (0.0..=MAX_COORDINATE).contains(y)
            }
            BrowserCommand::Click { selector } => text_ok(selector, MAX_SELECTOR),
            BrowserCommand::Fill { selector, text } => {
                text_ok(selector, MAX_SELECTOR) && text.len() <= MAX_TEXT
            }
            BrowserCommand::Type { text } => text_ok(text, MAX_TEXT),
            BrowserCommand::Press { key } => {
                text_ok(key, MAX_KEY)
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'_' | b'-'))
            }
            BrowserCommand::Wheel { dx, dy } => {
                (-MAX_SCROLL..=MAX_SCROLL).contains(dx) && (-MAX_SCROLL..=MAX_SCROLL).contains(dy)
            }
            BrowserCommand::SelectTab { tab }
            | BrowserCommand::CloseTab { tab }
            | BrowserCommand::MuteTab { tab, .. } => *tab >= 1,
            BrowserCommand::Resize {
                width,
                height,
                device_scale_factor,
            } => {
                (MIN_VIEWPORT_WIDTH..=MAX_VIEWPORT_WIDTH).contains(width)
                    && (MIN_VIEWPORT_HEIGHT..=MAX_VIEWPORT_HEIGHT).contains(height)
                    && (1.0..=4.0).contains(device_scale_factor)
            }
            BrowserCommand::NewTab { url } => url.as_ref().is_none_or(|url| text_ok(url, MAX_URL)),
            BrowserCommand::ChooseFiles {
                project_directory_id,
                attachment_ids,
                chooser,
            } => {
                text_ok(project_directory_id, 256)
                    && (1..=MAX_CHOSEN_FILES).contains(&attachment_ids.len())
                    && attachment_ids.iter().all(|id| text_ok(id, MAX_REFERENCE))
                    && text_ok(chooser, MAX_REFERENCE)
            }
        };
        if valid {
            Ok(())
        } else {
            Err(BrowserError::InvalidRequest)
        }
    }
}

/// Session status, the live picture and sound, and silent JPEG pictures for clients
/// that cannot decode the live picture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum BrowserStreamEvent {
    Status {
        view: BrowserSessionView,
    },
    Frame {
        sequence: u64,
        tab: u32,
        width: u32,
        height: u32,
        data: String,
    },
    /// One base64 H.264 part of the live picture, `width` x `height` device pixels.
    /// Hidden pictures are decoded but not shown: the page is still laying out.
    Video {
        width: u32,
        height: u32,
        part: BrowserVideoPart,
        hidden: bool,
        data: String,
    },
    /// 20 ms of page sound: base64 48 kHz stereo signed 16-bit little-endian samples.
    Sound {
        data: String,
    },
    Gap {
        missed: u64,
    },
    Ended {
        detail: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BrowserError {
    Unauthorized,
    InvalidRequest,
    /// The owner has not granted the agent this level of use for the profile.
    NoGrant,
    /// A person holds exclusive input; the agent may still observe.
    PersonHoldsInput,
    /// Input from a person requires taking control first.
    ControlRequired,
    /// Taking control needs the client to be viewing the browser right now.
    ViewRequired,
    NotRunning,
    Busy,
    Unavailable {
        detail: String,
    },
    Failed {
        detail: String,
    },
    /// No usable reply was received after dispatch. The browser is stopped;
    /// the action may have acted and must not be blindly replayed.
    UnknownOutcome {
        detail: String,
    },
}

impl fmt::Display for BrowserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BrowserError::Unauthorized => write!(f, "Sign in to Kanto to use the browser."),
            BrowserError::InvalidRequest => write!(f, "Check what you entered, then try again."),
            BrowserError::NoGrant => write!(
                f,
                "The agent doesn't have permission to use this browser profile."
            ),
            BrowserError::PersonHoldsInput => write!(
                f,
                "Someone is controlling this browser, so the agent can only watch."
            ),
            BrowserError::ControlRequired => {
                write!(f, "Take control of this browser before sending input.")
            }
            BrowserError::ViewRequired => {
                write!(f, "Open the browser view before taking control.")
            }
            BrowserError::NotRunning => {
                write!(f, "Start the browser to continue.")
            }
            BrowserError::Busy => write!(f, "The browser is busy; try again shortly."),
            BrowserError::Unavailable { .. } => write!(f, "The browser couldn't start."),
            BrowserError::Failed { .. } => write!(f, "The browser couldn't do that."),
            BrowserError::UnknownOutcome { .. } => {
                write!(
                    f,
                    "Check the page before trying again because your last action may have worked."
                )
            }
        }
    }
}

impl BrowserError {
    pub fn details(&self) -> Option<&str> {
        match self {
            Self::Unavailable { detail }
            | Self::Failed { detail }
            | Self::UnknownOutcome { detail } => Some(detail),
            _ => None,
        }
    }
}

pub type BrowserResult<T> = Result<T, BrowserError>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserProfileRef {
    pub profile: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrowserSessionRequest {
    /// Omitted only when opening the saved human default.
    #[serde(default)]
    pub profile: String,
    pub action: BrowserSessionAction,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum BrowserSessionAction {
    Open,
    View,
    Close,
    Input {
        /// Captured when the input was issued, never borrowed from a later takeover.
        lease: BrowserInputLease,
        command: BrowserCommand,
    },
    Control {
        control: BrowserControl,
    },
    /// Fit the watched page without taking keyboard or pointer control.
    Resize {
        width: u32,
        height: u32,
        device_scale_factor: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserControl {
    /// Takes input for the requesting client, which must be viewing the browser.
    Take,
    /// Returns input to the agent, but only while `lease` is the current lease.
    Release { lease: BrowserInputLease },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserGrantRequest {
    pub profile: String,
    pub grant: BrowserGrant,
}

pub const MAX_BROWSER_SELECTION: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserSelectionRequest {
    pub profile: String,
    pub session: u64,
    pub tab: u32,
    pub lease: BrowserInputLease,
}

/// One download in the owner's profile, named by its id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserDownloadRef {
    pub profile: String,
    pub id: String,
}

/// Saves a ready download as an attachment in one project, and in one chat when given.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserDownloadSaveRequest {
    pub profile: String,
    pub id: String,
    pub project_directory_id: String,
    pub chat_id: Option<i64>,
}

/// Largest SDP offer or answer for a live video connection.
pub const MAX_SDP: usize = 16 * 1024;
/// Largest input message on the live video's data channel.
pub const MAX_INPUT_MESSAGE: usize = 512;

/// The decoder configuration (avcC) comes first; every later part needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserVideoPart {
    Config,
    Key,
    Delta,
}

/// A complete offer for the daemon's input-only peer. While it is connected the
/// session stream carries the live picture and sound.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserVideoRequest {
    pub profile: String,
    pub input_offer: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserVideoAnswer {
    pub input_answer: String,
}

/// One input event sent on the live video's data channel, under the lease the
/// sender holds. The runtime drops events whose lease is not the current one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrowserInput {
    pub lease: BrowserInputLease,
    pub event: BrowserInputEvent,
}

/// Pointer positions are fractions of the picture (0 to 1), so a click stays on
/// target while the page is being resized.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BrowserInputEvent {
    Move {
        x: f64,
        y: f64,
    },
    /// `button` is the DOM button: 0 main, 1 middle, 2 secondary, 3 back, 4 forward.
    Button {
        x: f64,
        y: f64,
        button: u8,
        down: bool,
    },
    /// Scroll in CSS pixels, as the DOM reports it.
    Wheel {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    },
    /// `code` is the DOM physical key and `key` the DOM key value it produced.
    Key {
        code: String,
        key: String,
        down: bool,
    },
}

impl BrowserInputEvent {
    pub fn validate(&self) -> BrowserResult<()> {
        let fraction = |value: f64| (0.0..=1.0).contains(&value);
        let scroll = |value: f64| value.is_finite() && value.abs() <= MAX_SCROLL as f64;
        let valid = match self {
            BrowserInputEvent::Move { x, y } => fraction(*x) && fraction(*y),
            BrowserInputEvent::Button { x, y, button, .. } => {
                fraction(*x) && fraction(*y) && *button <= 4
            }
            BrowserInputEvent::Wheel { x, y, dx, dy } => {
                fraction(*x) && fraction(*y) && scroll(*dx) && scroll(*dy)
            }
            BrowserInputEvent::Key { code, key, .. } => {
                code.len() <= MAX_KEY && !key.is_empty() && key.len() <= MAX_KEY
            }
        };
        if valid {
            Ok(())
        } else {
            Err(BrowserError::InvalidRequest)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_resize_is_bounded_input() {
        for (width, height) in [(320, 240), (812, 600), (2560, 1600)] {
            let command = BrowserCommand::Resize {
                width,
                height,
                device_scale_factor: 1.0,
            };
            assert!(command.is_input());
            assert!(command.validate().is_ok());
            assert_eq!(
                serde_json::from_value::<BrowserCommand>(serde_json::to_value(&command).unwrap())
                    .unwrap(),
                command
            );
        }
        for (width, height) in [(0, 600), (319, 600), (800, 239), (2561, 600), (800, 1601)] {
            assert_eq!(
                BrowserCommand::Resize {
                    width,
                    height,
                    device_scale_factor: 1.0
                }
                .validate(),
                Err(BrowserError::InvalidRequest)
            );
        }
    }

    #[test]
    fn technical_browser_failures_are_details_not_messages() {
        for error in [
            BrowserError::Unavailable {
                detail: "Playwright: no XServer".into(),
            },
            BrowserError::Failed {
                detail: "helper traceback".into(),
            },
            BrowserError::UnknownOutcome {
                detail: "helper timeout".into(),
            },
        ] {
            assert!(!error.to_string().contains(error.details().unwrap()));
            assert!(error.details().is_some());
        }
        assert_eq!(
            BrowserError::Unavailable {
                detail: "raw".into()
            }
            .to_string(),
            "The browser couldn't start."
        );
    }

    #[test]
    fn video_input_is_bounded_to_the_picture() {
        let inside = BrowserInputEvent::Button {
            x: 0.5,
            y: 1.0,
            button: 2,
            down: true,
        };
        assert!(inside.validate().is_ok());
        for outside in [
            BrowserInputEvent::Move { x: 1.5, y: 0.2 },
            BrowserInputEvent::Move {
                x: f64::NAN,
                y: 0.2,
            },
            BrowserInputEvent::Button {
                x: 0.1,
                y: 0.1,
                button: 9,
                down: true,
            },
            BrowserInputEvent::Wheel {
                x: 0.1,
                y: 0.1,
                dx: 0.0,
                dy: f64::INFINITY,
            },
            BrowserInputEvent::Key {
                code: "KeyA".into(),
                key: String::new(),
                down: true,
            },
        ] {
            assert_eq!(outside.validate(), Err(BrowserError::InvalidRequest));
        }
        let message = BrowserInput {
            lease: BrowserInputLease([1; 16]),
            event: BrowserInputEvent::Key {
                code: "KeyA".into(),
                key: "a".into(),
                down: false,
            },
        };
        let text = serde_json::to_string(&message).unwrap();
        assert!(text.len() < MAX_INPUT_MESSAGE);
        assert_eq!(
            serde_json::from_str::<BrowserInput>(&text).unwrap(),
            message
        );
    }

    #[test]
    fn session_actions_round_trip_with_their_input_control() {
        let lease = BrowserInputLease([7; 16]);
        for action in [
            BrowserSessionAction::Open,
            BrowserSessionAction::View,
            BrowserSessionAction::Close,
            BrowserSessionAction::Input {
                lease,
                command: BrowserCommand::Type {
                    text: "hello".into(),
                },
            },
            BrowserSessionAction::Control {
                control: BrowserControl::Take,
            },
            BrowserSessionAction::Control {
                control: BrowserControl::Release { lease },
            },
        ] {
            let request = BrowserSessionRequest {
                profile: DEFAULT_PROFILE.into(),
                action,
            };
            let json = serde_json::to_value(&request).unwrap();
            assert_eq!(
                serde_json::from_value::<BrowserSessionRequest>(json).unwrap(),
                request
            );
        }
    }

    #[test]
    fn download_ids_are_runtime_chosen_identifiers() {
        assert!(valid_download_id("dl_0123456789abcdef0123456789abcdef"));
        assert!(!valid_download_id("dl_0123456789ABCDEF0123456789ABCDEF"));
        assert!(!valid_download_id("dl_../../etc/passwd"));
        assert!(!valid_download_id("0123456789abcdef0123456789abcdef"));
    }

    #[test]
    fn choose_files_takes_one_to_sixteen_references() {
        let choose = |ids: Vec<String>| BrowserCommand::ChooseFiles {
            project_directory_id: "dir-a".into(),
            attachment_ids: ids,
            chooser: "c".repeat(32),
        };
        assert!(choose(vec!["att_1".into()]).validate().is_ok());
        assert!(choose(Vec::new()).validate().is_err());
        assert!(choose(vec!["x".repeat(MAX_REFERENCE + 1)])
            .validate()
            .is_err());
        assert!(choose(vec!["att_1".into(); MAX_CHOSEN_FILES + 1])
            .validate()
            .is_err());
        assert!(choose(vec!["att_1".into()]).is_input());
    }

    #[test]
    fn profile_names_are_short_lowercase_words() {
        assert!(valid_profile(DEFAULT_PROFILE));
        assert!(valid_profile("work-2"));
        assert!(!valid_profile(""));
        assert!(!valid_profile("-lead"));
        assert!(!valid_profile("Work"));
        assert!(!valid_profile("../etc"));
        assert!(!valid_profile(&"a".repeat(MAX_PROFILE_NAME + 1)));
    }

    #[test]
    fn grants_separate_observation_from_input() {
        assert!(!BrowserGrant::None.allows_observation());
        assert!(BrowserGrant::ReadOnly.allows_observation());
        assert!(!BrowserGrant::ReadOnly.allows_input());
        assert!(BrowserGrant::Full.allows_input());
        for grant in [
            BrowserGrant::None,
            BrowserGrant::ReadOnly,
            BrowserGrant::Full,
        ] {
            assert_eq!(BrowserGrant::parse(grant.as_str()), Some(grant));
        }
        assert_eq!(BrowserGrant::parse("admin"), None);
    }

    #[test]
    fn commands_are_bounded_before_any_effect() {
        assert!(BrowserCommand::Navigate {
            url: "https://example.com".into()
        }
        .validate()
        .is_ok());
        assert_eq!(
            BrowserCommand::Navigate { url: String::new() }.validate(),
            Err(BrowserError::InvalidRequest)
        );
        assert_eq!(
            BrowserCommand::ClickAt {
                x: f64::NAN,
                y: 1.0
            }
            .validate(),
            Err(BrowserError::InvalidRequest)
        );
        assert_eq!(
            BrowserCommand::Wheel {
                dx: 0,
                dy: MAX_SCROLL + 1
            }
            .validate(),
            Err(BrowserError::InvalidRequest)
        );
        assert_eq!(
            BrowserCommand::Wheel {
                dx: i64::MIN,
                dy: 0
            }
            .validate(),
            Err(BrowserError::InvalidRequest)
        );
        assert_eq!(
            BrowserCommand::Press {
                key: "Control+Shift+KeyA".into()
            }
            .validate(),
            Ok(())
        );
        assert_eq!(
            BrowserCommand::Press { key: "a;rm".into() }.validate(),
            Err(BrowserError::InvalidRequest)
        );
        assert!(!BrowserCommand::Snapshot.is_input());
        assert!(!BrowserCommand::Screenshot.is_input());
        assert!(BrowserCommand::SelectTab { tab: 2 }.is_input());
        assert!(BrowserCommand::Type { text: "x".into() }.is_input());
        assert!(BrowserCommand::Resize {
            width: 900,
            height: 700,
            device_scale_factor: 2.0
        }
        .validate()
        .is_ok());
        assert!(BrowserCommand::Resize {
            width: 10,
            height: 700,
            device_scale_factor: 1.0
        }
        .validate()
        .is_err());
    }
}
