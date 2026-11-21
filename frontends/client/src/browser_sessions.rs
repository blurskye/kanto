//! Browser session calls on the selected runtime. The client sends profile, command and
//! grant requests and decodes bounded views and stream events. It never starts a browser,
//! a helper or a profile directory, and it never sees a host browser profile.
use crate::connection::{ClientError, ClientSession, Reply};
use kanto_contracts::attachments::Attachment;
use kanto_contracts::browser::*;
use serde_json::json;
use std::future::Future;

/// Stream events for one session. Dropping the stream stops reading only; the browser
/// keeps running in the runtime.
pub trait BrowserEvents {
    fn next(&mut self) -> impl Future<Output = Result<Option<BrowserStreamEvent>, ClientError>>;
}

pub trait BrowserSessionConnection {
    type Events: BrowserEvents;
    fn browser_profiles(
        &self,
    ) -> impl Future<Output = Result<BrowserResult<BrowserProfiles>, ClientError>>;
    fn change_browser_profiles(
        &self,
        request: ChangeBrowserProfiles,
    ) -> impl Future<Output = Result<BrowserResult<BrowserProfiles>, ClientError>>;
    fn browser_session(
        &self,
        request: BrowserSessionRequest,
    ) -> impl Future<Output = Result<BrowserResult<BrowserSessionView>, ClientError>>;
    fn browser_selection(
        &self,
        request: BrowserSelectionRequest,
    ) -> impl Future<Output = Result<BrowserResult<Option<String>>, ClientError>>;
    fn set_browser_grant(
        &self,
        profile: String,
        grant: BrowserGrant,
    ) -> impl Future<Output = Result<BrowserResult<BrowserGrant>, ClientError>>;
    fn list_browser_downloads(
        &self,
        profile: String,
    ) -> impl Future<Output = Result<BrowserResult<Vec<BrowserDownload>>, ClientError>>;
    fn save_browser_download(
        &self,
        request: BrowserDownloadSaveRequest,
    ) -> impl Future<Output = Result<BrowserResult<Attachment>, ClientError>>;
    fn discard_browser_download(
        &self,
        request: BrowserDownloadRef,
    ) -> impl Future<Output = Result<BrowserResult<()>, ClientError>>;
    fn browser_session_stream(
        &self,
        profile: String,
    ) -> impl Future<Output = Result<Self::Events, ClientError>>;
    /// Sends a WebRTC input offer for a session this client is watching and returns the
    /// runtime's answer. While it is connected, the session stream carries live video.
    fn browser_session_video(
        &self,
        profile: String,
        input_offer: String,
    ) -> impl Future<Output = Result<BrowserResult<BrowserVideoAnswer>, ClientError>>;
}

#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use crate::service::{Body, Deadline, FramedJson, ServiceConnection, Transport};

#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: Transport> BrowserSessionConnection for ServiceConnection<T> {
    type Events = FramedJson<T::Body, BrowserStreamEvent>;

    async fn browser_profiles(&self) -> Result<BrowserResult<BrowserProfiles>, ClientError> {
        checked_profiles(self.json("/api/browser/profiles", json!({})).await?, None)
    }

    async fn change_browser_profiles(
        &self,
        request: ChangeBrowserProfiles,
    ) -> Result<BrowserResult<BrowserProfiles>, ClientError> {
        let reply = self
            .json("/api/browser/profiles/change", json!({"request": request}))
            .await?;
        checked_profiles(reply, Some(&request))
    }

    async fn browser_session(
        &self,
        request: BrowserSessionRequest,
    ) -> Result<BrowserResult<BrowserSessionView>, ClientError> {
        let default_open =
            request.profile.is_empty() && matches!(request.action, BrowserSessionAction::Open);
        if !default_open {
            check_profile(&request.profile)?;
        }
        if let BrowserSessionAction::Input { command, .. } = &request.action {
            command
                .validate()
                .map_err(|_| ClientError::InvalidRequest)?;
        }
        let reply = self
            .json_with(
                "/api/browser/session",
                json!({"request": request}),
                Deadline::Unary(std::time::Duration::from_secs(130)),
                crate::service::MAX_RESPONSE,
            )
            .await?;
        checked_view(reply, &request.profile)
    }

    async fn browser_selection(
        &self,
        request: BrowserSelectionRequest,
    ) -> Result<BrowserResult<Option<String>>, ClientError> {
        check_profile(&request.profile)?;
        if request.tab == 0 {
            return Err(ClientError::InvalidRequest);
        }
        let reply = self
            .json(
                "/api/browser/session/selection",
                json!({"request": request}),
            )
            .await?;
        checked_selection(reply)
    }

    async fn set_browser_grant(
        &self,
        profile: String,
        grant: BrowserGrant,
    ) -> Result<BrowserResult<BrowserGrant>, ClientError> {
        check_profile(&profile)?;
        self.json(
            "/api/browser/session/grant",
            json!({"request": BrowserGrantRequest { profile, grant }}),
        )
        .await
    }

    async fn list_browser_downloads(
        &self,
        profile: String,
    ) -> Result<BrowserResult<Vec<BrowserDownload>>, ClientError> {
        check_profile(&profile)?;
        self.json(
            "/api/browser/downloads/list",
            json!({"request": BrowserProfileRef { profile }}),
        )
        .await
    }

    async fn save_browser_download(
        &self,
        request: BrowserDownloadSaveRequest,
    ) -> Result<BrowserResult<Attachment>, ClientError> {
        check_profile(&request.profile)?;
        if !valid_download_id(&request.id) {
            return Err(ClientError::InvalidRequest);
        }
        self.json("/api/browser/downloads/save", json!({"request": request}))
            .await
    }

    async fn discard_browser_download(
        &self,
        request: BrowserDownloadRef,
    ) -> Result<BrowserResult<()>, ClientError> {
        check_profile(&request.profile)?;
        if !valid_download_id(&request.id) {
            return Err(ClientError::InvalidRequest);
        }
        self.json(
            "/api/browser/downloads/discard",
            json!({"request": request}),
        )
        .await
    }

    async fn browser_session_stream(&self, profile: String) -> Result<Self::Events, ClientError> {
        check_profile(&profile)?;
        Ok(FramedJson::new(
            self.0
                .post(
                    "/api/browser/session/stream",
                    json!({"request": BrowserProfileRef { profile }}),
                    Deadline::Stream,
                )
                .await?,
        ))
    }

    async fn browser_session_video(
        &self,
        profile: String,
        input_offer: String,
    ) -> Result<BrowserResult<BrowserVideoAnswer>, ClientError> {
        check_profile(&profile)?;
        if input_offer.len() > MAX_SDP {
            return Err(ClientError::InvalidRequest);
        }
        let reply: BrowserResult<BrowserVideoAnswer> = self
            .json(
                "/api/browser/session/webrtc",
                json!({"request": BrowserVideoRequest { profile, input_offer }}),
            )
            .await?;
        match reply {
            Ok(answer) if answer.input_answer.len() > MAX_SDP => Err(ClientError::InvalidResponse),
            reply => Ok(reply),
        }
    }
}

#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<B: Body> BrowserEvents for FramedJson<B, BrowserStreamEvent> {
    async fn next(&mut self) -> Result<Option<BrowserStreamEvent>, ClientError> {
        let event = self.next_item().await?;
        match &event {
            Some(event) if !stream_event_bounded(event) => Err(ClientError::InvalidResponse),
            _ => Ok(event),
        }
    }
}

impl<C: BrowserSessionConnection> ClientSession<C> {
    pub async fn browser_session(
        &self,
        request: BrowserSessionRequest,
    ) -> Reply<BrowserResult<BrowserSessionView>> {
        self.reply(self.connection().browser_session(request).await)
    }
    pub async fn set_browser_grant(
        &self,
        profile: String,
        grant: BrowserGrant,
    ) -> Reply<BrowserResult<BrowserGrant>> {
        self.reply(self.connection().set_browser_grant(profile, grant).await)
    }
    pub async fn list_browser_downloads(
        &self,
        profile: String,
    ) -> Reply<BrowserResult<Vec<BrowserDownload>>> {
        self.reply(self.connection().list_browser_downloads(profile).await)
    }
    pub async fn save_browser_download(
        &self,
        request: BrowserDownloadSaveRequest,
    ) -> Reply<BrowserResult<Attachment>> {
        self.reply(self.connection().save_browser_download(request).await)
    }
    pub async fn discard_browser_download(
        &self,
        request: BrowserDownloadRef,
    ) -> Reply<BrowserResult<()>> {
        self.reply(self.connection().discard_browser_download(request).await)
    }
    pub async fn browser_session_stream(&self, profile: String) -> Reply<C::Events> {
        self.reply(self.connection().browser_session_stream(profile).await)
    }
    pub async fn browser_session_video(
        &self,
        profile: String,
        input_offer: String,
    ) -> Reply<BrowserResult<BrowserVideoAnswer>> {
        self.reply(
            self.connection()
                .browser_session_video(profile, input_offer)
                .await,
        )
    }
}

fn checked_selection(
    reply: BrowserResult<Option<String>>,
) -> Result<BrowserResult<Option<String>>, ClientError> {
    if matches!(&reply, Ok(Some(text)) if text.is_empty() || text.len() > MAX_BROWSER_SELECTION) {
        Err(ClientError::InvalidResponse)
    } else {
        Ok(reply)
    }
}

fn checked_profiles(
    reply: BrowserResult<BrowserProfiles>,
    request: Option<&ChangeBrowserProfiles>,
) -> Result<BrowserResult<BrowserProfiles>, ClientError> {
    let Ok(view) = &reply else {
        return Ok(reply);
    };
    let find = |id: &str| view.profiles.iter().find(|profile| profile.id == id);
    let mut ids = std::collections::HashSet::new();
    let bounded = !view.profiles.is_empty()
        && view.profiles.iter().all(|profile| {
            valid_profile(&profile.id)
                && profile.id != DEFAULT_PROFILE
                && ids.insert(profile.id.as_str())
                && !profile.name.is_empty()
                && profile.name.len() <= 64
        })
        && find(&view.default_profile).is_some()
        && view
            .agent_profile
            .as_deref()
            .is_none_or(|id| find(id).is_some());
    let matches = request.is_none_or(|request| {
        request.expected_revision.checked_add(1) == Some(view.revision)
            && match &request.change {
                BrowserProfileChange::Create { name } => view
                    .profiles
                    .iter()
                    .any(|profile| profile.name == name.trim()),
                BrowserProfileChange::Rename { id, name } => {
                    find(id).is_some_and(|profile| profile.name == name.trim())
                }
                BrowserProfileChange::Delete { id } => find(id).is_none(),
                BrowserProfileChange::SetDefault { id } => view.default_profile == *id,
                BrowserProfileChange::SetAgent { id } => &view.agent_profile == id,
            }
    });
    if bounded && matches {
        Ok(reply)
    } else {
        Err(ClientError::InvalidResponse)
    }
}

fn check_profile(profile: &str) -> Result<(), ClientError> {
    if valid_profile(profile) {
        Ok(())
    } else {
        Err(ClientError::InvalidRequest)
    }
}

/// A view must describe the profile that was asked for, within the wire bounds.
fn checked_view(
    reply: BrowserResult<BrowserSessionView>,
    profile: &str,
) -> Result<BrowserResult<BrowserSessionView>, ClientError> {
    let view = match reply {
        Ok(view) => view,
        Err(error) => return Ok(Err(error)),
    };
    let bounded = (view.profile == profile
        || (profile.is_empty() && valid_profile(&view.profile) && view.profile != DEFAULT_PROFILE))
        && view.revision >= 1
        && view.tabs.len() <= MAX_TABS
        && view.url.len() <= MAX_URL
        && view
            .tabs
            .iter()
            .all(|tab| tab.id >= 1 && tab.url.len() <= MAX_URL);
    if bounded {
        Ok(Ok(view))
    } else {
        Err(ClientError::InvalidResponse)
    }
}

fn stream_event_bounded(event: &BrowserStreamEvent) -> bool {
    match event {
        BrowserStreamEvent::Status { view } => view.profile.len() <= MAX_PROFILE_NAME,
        BrowserStreamEvent::Frame { data, .. } => data.len() <= MAX_FRAME_DATA,
        BrowserStreamEvent::Video { data, .. } => data.len() <= MAX_VIDEO_DATA,
        BrowserStreamEvent::Sound { data } => data.len() <= MAX_SOUND_DATA,
        BrowserStreamEvent::Gap { .. } | BrowserStreamEvent::Ended { .. } => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_text_reply_is_bounded_in_bytes() {
        assert!(checked_selection(Ok(None)).is_ok());
        assert!(checked_selection(Ok(Some("é".repeat(MAX_BROWSER_SELECTION / 2)))).is_ok());
        assert!(checked_selection(Ok(Some("é".repeat(MAX_BROWSER_SELECTION / 2 + 1)))).is_err());
    }

    #[test]
    fn profile_change_reply_must_match_requested_identity_and_revision() {
        let roster = BrowserProfiles {
            revision: 4,
            default_profile: "work".into(),
            agent_profile: None,
            profiles: vec![SavedBrowserProfile {
                id: "work".into(),
                name: "Work".into(),
            }],
        };
        let mut request = ChangeBrowserProfiles {
            expected_revision: 3,
            change: BrowserProfileChange::SetDefault { id: "work".into() },
        };
        assert!(checked_profiles(Ok(roster.clone()), Some(&request)).is_ok());
        request.change = BrowserProfileChange::SetDefault { id: "other".into() };
        assert!(checked_profiles(Ok(roster.clone()), Some(&request)).is_err());
        request.change = BrowserProfileChange::SetDefault { id: "work".into() };
        request.expected_revision = 4;
        assert!(checked_profiles(Ok(roster), Some(&request)).is_err());
    }

    fn view(profile: &str) -> BrowserSessionView {
        BrowserSessionView {
            profile: profile.into(),
            session: 1,
            revision: 1,
            phase: BrowserPhase::Running,
            detail: None,
            agent_grant: BrowserGrant::None,
            input_owner: BrowserInputOwner::Agent,
            input_lease: None,
            file_chooser: None,
            url: "about:blank".into(),
            title: String::new(),
            tabs: Vec::new(),
            created_tab: None,
            viewport_width: 1280,
            viewport_height: 800,
        }
    }

    #[test]
    fn replies_for_another_profile_are_refused() {
        assert!(checked_view(Ok(view("sandbox")), "sandbox").is_ok());
        assert_eq!(
            checked_view(Ok(view("work")), "sandbox"),
            Err(ClientError::InvalidResponse)
        );
        assert_eq!(
            checked_view(Err(BrowserError::NotRunning), "sandbox"),
            Ok(Err(BrowserError::NotRunning))
        );
    }

    #[test]
    fn oversized_frames_are_refused_before_decoding_reaches_a_view() {
        let frame = BrowserStreamEvent::Frame {
            sequence: 1,
            tab: 1,
            width: 1280,
            height: 800,
            data: "a".repeat(MAX_FRAME_DATA + 1),
        };
        assert!(!stream_event_bounded(&frame));
        assert!(stream_event_bounded(&BrowserStreamEvent::Gap { missed: 3 }));
    }
}
