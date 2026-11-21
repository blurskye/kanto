//! Observe and control the runtime's shared sandbox browser, never a separate phone browser.
use crate::{
    api::{PhoneBrowserAction, PhoneBrowserTab, PhoneBrowserUpdate, PhoneBrowserView},
    frb_generated::StreamSink,
    machines::{self, describe},
};
use kanto_client::browser_sessions::{BrowserEvents, BrowserSessionConnection};
use kanto_contracts::browser::*;

pub(crate) async fn profiles(machine_id: String) -> Result<String, String> {
    let connection = machines::connection(&machine_id)?;
    let roster = connection
        .browser_profiles()
        .await
        .map_err(describe)?
        .map_err(|error| error.to_string())?;
    serde_json::to_string(&roster).map_err(|error| error.to_string())
}

pub(crate) async fn change_profiles(
    machine_id: String,
    request_json: String,
) -> Result<String, String> {
    let request = serde_json::from_str(&request_json).map_err(|error| error.to_string())?;
    let connection = machines::connection(&machine_id)?;
    let roster = connection
        .change_browser_profiles(request)
        .await
        .map_err(describe)?
        .map_err(|error| error.to_string())?;
    serde_json::to_string(&roster).map_err(|error| error.to_string())
}

fn view(value: BrowserSessionView) -> PhoneBrowserView {
    PhoneBrowserView {
        session: value.session,
        tabs: value
            .tabs
            .into_iter()
            .map(|tab| PhoneBrowserTab {
                id: tab.id,
                url: tab.url,
                title: tab.title,
                active: tab.active,
                can_go_back: tab.can_go_back,
                can_go_forward: tab.can_go_forward,
            })
            .collect(),
        url: value.url,
        title: value.title,
        lease: value
            .input_lease
            .map(|lease| lease.0.to_vec())
            .unwrap_or_default(),
        detail: value.detail,
        agent_grant: Some(value.agent_grant.as_str().into()),
        running: Some(value.phase == BrowserPhase::Running),
        held_elsewhere: Some(
            value.input_owner == BrowserInputOwner::Person && value.input_lease.is_none(),
        ),
    }
}
fn lease(bytes: Vec<u8>) -> Result<BrowserInputLease, String> {
    Ok(BrowserInputLease(bytes.try_into().map_err(|_| {
        "Take control of the browser before sending input.".to_owned()
    })?))
}
async fn call(
    machine_id: &str,
    profile: &str,
    action: BrowserSessionAction,
) -> Result<PhoneBrowserView, String> {
    let connection = machines::connection(machine_id)?;
    let value = connection
        .browser_session(BrowserSessionRequest {
            profile: profile.into(),
            action,
        })
        .await
        .map_err(describe)?
        .map_err(|error| error.to_string())?;
    Ok(view(value))
}
pub(crate) async fn control(
    machine_id: String,
    profile: String,
    take: bool,
    bytes: Vec<u8>,
) -> Result<PhoneBrowserView, String> {
    let control = if take {
        BrowserControl::Take
    } else {
        BrowserControl::Release {
            lease: lease(bytes)?,
        }
    };
    call(
        &machine_id,
        &profile,
        BrowserSessionAction::Control { control },
    )
    .await
}
fn history_command(target: &str, forward: bool) -> Result<BrowserCommand, String> {
    let (session, tab) = target.split_once(':').ok_or("Choose a tab.")?;
    let command = BrowserCommand::TraverseHistory {
        session: session.parse().map_err(|_| "Choose a tab.")?,
        tab: tab.parse().map_err(|_| "Choose a tab.")?,
        forward,
    };
    command.validate().map_err(|error| error.to_string())?;
    Ok(command)
}

pub(crate) async fn input(
    machine_id: String,
    profile: String,
    bytes: Vec<u8>,
    action: PhoneBrowserAction,
    text: String,
    x: f64,
    y: f64,
) -> Result<PhoneBrowserView, String> {
    let command = match action {
        PhoneBrowserAction::NewTab => BrowserCommand::NewTab { url: None },
        PhoneBrowserAction::SelectTab => BrowserCommand::SelectTab {
            tab: text
                .parse()
                .map_err(|_| "Invalid browser tab.".to_owned())?,
        },
        PhoneBrowserAction::CloseTab => BrowserCommand::CloseTab {
            tab: text
                .parse()
                .map_err(|_| "Invalid browser tab.".to_owned())?,
        },
        PhoneBrowserAction::Back => history_command(&text, false)?,
        PhoneBrowserAction::Forward => history_command(&text, true)?,
        PhoneBrowserAction::Reload => BrowserCommand::Press { key: "F5".into() },
        PhoneBrowserAction::Navigate => BrowserCommand::Navigate { url: text },
        PhoneBrowserAction::Click => BrowserCommand::ClickAt { x, y },
        PhoneBrowserAction::Type => BrowserCommand::Type { text },
        PhoneBrowserAction::ScrollUp => BrowserCommand::Wheel { dx: 0, dy: -600 },
        PhoneBrowserAction::ScrollDown => BrowserCommand::Wheel { dx: 0, dy: 600 },
        PhoneBrowserAction::Press => BrowserCommand::Press { key: text },
    };
    call(
        &machine_id,
        &profile,
        BrowserSessionAction::Input {
            lease: lease(bytes)?,
            command,
        },
    )
    .await
}
pub(crate) async fn set_grant(
    machine_id: String,
    profile: String,
    grant: String,
) -> Result<PhoneBrowserView, String> {
    let grant = BrowserGrant::parse(&grant).ok_or("Invalid browser grant.")?;
    let connection = machines::connection(&machine_id)?;
    connection
        .set_browser_grant(profile.clone(), grant)
        .await
        .map_err(describe)?
        .map_err(|error| error.to_string())?;
    call(&machine_id, &profile, BrowserSessionAction::View).await
}

pub(crate) async fn watch(
    machine_id: String,
    profile: String,
    sink: StreamSink<PhoneBrowserUpdate>,
) {
    let result = async {
        let initial = call(&machine_id, &profile, BrowserSessionAction::Open).await?;
        if sink
            .add(PhoneBrowserUpdate::View { view: initial })
            .is_err()
        {
            return Ok(());
        }
        let connection = machines::connection(&machine_id)?;
        let mut events = connection
            .browser_session_stream(profile)
            .await
            .map_err(describe)?;
        while let Some(event) = events.next().await.map_err(describe)? {
            let update = match event {
                BrowserStreamEvent::Status { view: value } => {
                    PhoneBrowserUpdate::View { view: view(value) }
                }
                BrowserStreamEvent::Frame {
                    data,
                    width,
                    height,
                    ..
                } => PhoneBrowserUpdate::Frame {
                    data,
                    width,
                    height,
                },
                BrowserStreamEvent::Ended { detail } => return Err(detail),
                BrowserStreamEvent::Sound { data } => PhoneBrowserUpdate::Audio {
                    data,
                    sample_rate: 48000,
                    channels: 2,
                },
                BrowserStreamEvent::Video { .. } => continue,
                BrowserStreamEvent::Gap { .. } => PhoneBrowserUpdate::Gap,
            };
            if sink.add(update).is_err() {
                return Ok(());
            }
        }
        Err("The browser connection closed. Reconnect to continue.".to_owned())
    }
    .await;
    if let Err(message) = result {
        let _ = sink.add(PhoneBrowserUpdate::Error { message });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_commands_require_the_observed_session_and_tab() {
        assert!(matches!(
            history_command("41:7", true),
            Ok(BrowserCommand::TraverseHistory {
                session: 41,
                tab: 7,
                forward: true
            })
        ));
        for target in ["", "7", "41:0", "41:7:8"] {
            assert!(history_command(target, false).is_err());
        }
    }
}
