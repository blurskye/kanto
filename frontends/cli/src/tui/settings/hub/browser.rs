//! Saved browser profile settings for the selected machine, not browser access grants.
use super::{
    rows::{Control, Row},
    *,
};
use crate::tui::{Completion, RequestKind, TuiApp};
use kanto_client::browser_sessions::BrowserSessionConnection;
use kanto_contracts::browser::{BrowserProfileChange, BrowserProfiles, ChangeBrowserProfiles};

const SANDBOX: &str = "Sandbox (signed out)";
const ADD_ERROR: &str = "Couldn't add the profile. Try again.";
const DEFAULT_ERROR: &str = "Couldn't change the default profile. Try again.";
const AGENT_ERROR: &str = "Couldn't change the Agent profile. Try again.";

#[derive(Default)]
pub(super) struct State {
    roster: Option<BrowserProfiles>,
    reading: bool,
    writing: Option<Id>,
}

impl State {
    pub(super) fn saving(&self) -> bool {
        self.writing.is_some()
    }

    pub(super) fn rows(&self) -> Vec<Row> {
        let control = |row: Row| {
            if self.writing.as_ref() == Some(&row.id) || self.reading || self.roster.is_none() {
                row.locked()
            } else {
                row
            }
        };
        let mut rows = vec![
            Row::read("Profiles", ""),
            Row::note("Each keeps its own cookies and sign-ins", ""),
            control(Row::new(Id::BrowserAdd, "Add profile", "", Control::Action)),
        ];
        if let Some(roster) = &self.roster {
            rows.extend(roster.profiles.iter().map(|profile| {
                let detail = if profile.id == roster.default_profile {
                    "Default"
                } else {
                    " "
                };
                Row::read(&profile.name, detail)
            }));
            let label = |id: &str| {
                roster
                    .profiles
                    .iter()
                    .find(|profile| profile.id == id)
                    .map(|profile| profile.name.as_str())
            };
            rows.push(control(Row::new(
                Id::BrowserDefault,
                "Default profile",
                label(&roster.default_profile).unwrap_or_default(),
                Control::Choice,
            )));
            rows.push(Row::read("Agents", ""));
            rows.push(control(
                Row::new(
                    Id::BrowserAgent,
                    "Agent profile",
                    roster
                        .agent_profile
                        .as_deref()
                        .and_then(label)
                        .unwrap_or(SANDBOX),
                    Control::Choice,
                )
                .hint("Where agents browse unless a bot or project picks another"),
            ));
        }
        rows
    }

    pub(super) fn options(&self, id: &Id) -> Vec<Opt> {
        let mut options = Vec::new();
        if let Some(roster) = &self.roster {
            if *id == Id::BrowserAgent {
                options.push(Opt {
                    value: String::new(),
                    label: SANDBOX.into(),
                    hint: None,
                });
            }
            options.extend(roster.profiles.iter().map(|profile| Opt {
                value: profile.id.clone(),
                label: profile.name.clone(),
                hint: None,
            }));
        }
        options
    }

    fn request(&self, change: BrowserProfileChange) -> Option<ChangeBrowserProfiles> {
        if self.saving() || self.reading {
            return None;
        }
        let roster = self.roster.as_ref()?;
        let exists = |id: &str| roster.profiles.iter().any(|profile| profile.id == id);
        let allowed = match &change {
            BrowserProfileChange::Create { name } => {
                !name.is_empty() && name.len() <= 64 && !name.chars().any(char::is_control)
            }
            BrowserProfileChange::SetDefault { id } => id != &roster.default_profile && exists(id),
            BrowserProfileChange::SetAgent { id } => {
                id != &roster.agent_profile && id.as_deref().is_none_or(exists)
            }
            _ => false,
        };
        allowed.then(|| ChangeBrowserProfiles {
            expected_revision: roster.revision,
            change,
        })
    }
}

pub(in crate::tui) enum Reply {
    Load(Option<BrowserProfiles>),
    Save(Id, Option<BrowserProfiles>),
}

fn clear_errors(hub: &mut Owner) {
    for id in [Id::BrowserAdd, Id::BrowserDefault, Id::BrowserAgent] {
        hub.clear_error(&id);
    }
}

impl TuiApp {
    pub(super) fn load_browser_profiles(&mut self) -> anyhow::Result<()> {
        let Some(runtime) = self.state.runtime.clone() else {
            return Ok(());
        };
        let state = &mut self.selected_mut().transcript.settings.hub.browser;
        if state.reading || state.saving() {
            return Ok(());
        }
        let owner = self
            .sessions
            .capture_request(self.selected_id(), RequestKind::Mutation)?;
        self.selected_mut().transcript.settings.hub.browser.reading = true;
        let sender = self.sender.clone();
        runtime.spawn(async move {
            let view = owner
                .session
                .connection()
                .browser_profiles()
                .await
                .ok()
                .and_then(Result::ok);
            let _ = sender.send(Completion::BrowserProfiles(owner, Reply::Load(view)));
        });
        Ok(())
    }

    pub(super) fn browser_activate(&mut self, id: Id) -> anyhow::Result<()> {
        let hub = &mut self.selected_mut().transcript.settings.hub;
        if hub.browser.reading || hub.browser.saving() {
            return Ok(());
        }
        if matches!(id, Id::BrowserAdd | Id::BrowserDefault | Id::BrowserAgent) {
            clear_errors(hub);
        }
        let Some(roster) = &hub.browser.roster else {
            return Ok(());
        };
        match id {
            Id::BrowserAdd => hub.open_text(id, "Add profile", "", false),
            Id::BrowserDefault => {
                let value = roster.default_profile.clone();
                hub.open_choice(id, "Default profile", Some(&value));
            }
            Id::BrowserAgent => {
                let value = roster.agent_profile.clone().unwrap_or_default();
                hub.open_choice(id, "Agent profile", Some(&value));
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn add_browser_profile(&mut self, name: String) -> anyhow::Result<()> {
        let name = name.trim();
        if name.is_empty() || name.len() > 64 || name.chars().any(char::is_control) {
            self.selected_mut()
                .transcript
                .settings
                .hub
                .text_error(ADD_ERROR);
            return Ok(());
        }
        self.save_browser_profile(
            Id::BrowserAdd,
            BrowserProfileChange::Create { name: name.into() },
        )
    }

    pub(super) fn browser_choose(&mut self, id: Id, value: String) -> anyhow::Result<()> {
        let change = match id {
            Id::BrowserDefault => BrowserProfileChange::SetDefault { id: value },
            Id::BrowserAgent => BrowserProfileChange::SetAgent {
                id: (!value.is_empty()).then_some(value),
            },
            _ => return Ok(()),
        };
        self.save_browser_profile(id, change)
    }

    fn save_browser_profile(&mut self, id: Id, change: BrowserProfileChange) -> anyhow::Result<()> {
        let Some(request) = self
            .selected()
            .transcript
            .settings
            .hub
            .browser
            .request(change)
        else {
            return Ok(());
        };
        let owner = self
            .sessions
            .capture_request(self.selected_id(), RequestKind::Mutation)?;
        let hub = &mut self.selected_mut().transcript.settings.hub;
        hub.browser.writing = Some(id.clone());
        clear_errors(hub);
        let sender = self.sender.clone();
        if let Some(runtime) = self.state.runtime.clone() {
            runtime.spawn(async move {
                let view = owner
                    .session
                    .connection()
                    .change_browser_profiles(request)
                    .await
                    .ok()
                    .and_then(Result::ok);
                let _ = sender.send(Completion::BrowserProfiles(owner, Reply::Save(id, view)));
            });
        } else {
            self.browser_profiles_reply(owner, Reply::Save(id, None));
        }
        Ok(())
    }

    pub(in crate::tui) fn browser_profiles_reply(&mut self, owner: RequestOwner, reply: Reply) {
        let refresh = self.sessions.with_request(&owner, |chat| {
            let hub = &mut chat.transcript.settings.hub;
            match reply {
                Reply::Load(view) if hub.browser.reading => {
                    hub.browser.reading = false;
                    if let Some(view) = view {
                        hub.browser.roster = Some(view);
                    }
                    false
                }
                Reply::Save(id, result) if hub.browser.writing.as_ref() == Some(&id) => {
                    hub.browser.writing = None;
                    if let Some(view) = result {
                        clear_errors(hub);
                        hub.browser.roster = Some(view);
                        if matches!(
                            hub.modal(),
                            Some(Modal::Text {
                                id: Id::BrowserAdd,
                                ..
                            })
                        ) {
                            hub.set_modal(None);
                        }
                        return false;
                    }
                    match id {
                        Id::BrowserAdd
                            if matches!(
                                hub.modal(),
                                Some(Modal::Text {
                                    id: Id::BrowserAdd,
                                    ..
                                })
                            ) =>
                        {
                            hub.text_error(ADD_ERROR)
                        }
                        Id::BrowserDefault => hub.set_error(id, DEFAULT_ERROR.into()),
                        Id::BrowserAgent => hub.set_error(id, AGENT_ERROR.into()),
                        _ => hub.set_error(id, ADD_ERROR.into()),
                    }
                    true
                }
                _ => false,
            }
        });
        let _ = self.sessions.finish_request(&owner);
        // Refresh after an ambiguous failure or changed roster; never repeat a write.
        if refresh == Some(true) && self.selected_id() == owner.tab {
            let _ = self.load_browser_profiles();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::{
        test_support::{dump_terminal_scene, screen},
        tests::app,
    };
    use kanto_contracts::browser::SavedBrowserProfile;

    fn owner(app: &mut TuiApp) -> RequestOwner {
        app.sessions
            .capture_request(app.selected_id(), RequestKind::Mutation)
            .unwrap()
    }

    fn capture(app: &mut TuiApp, name: &str) {
        if let Some(dir) = std::env::var_os("KANTO_TUI_DUMP_DIR") {
            dump_terminal_scene(std::path::Path::new(&dir), name, app);
        }
    }

    fn state(app: &mut TuiApp) -> &mut State {
        &mut app.selected_mut().transcript.settings.hub.browser
    }

    #[test]
    fn dump_scenes_browser_profiles_add_default_and_agent_use_acknowledged_roster() {
        let mut app = app();
        app.open_settings_hub(Section::Browser).unwrap();
        state(&mut app).reading = true;
        let request = owner(&mut app);
        app.browser_profiles_reply(request, Reply::Load(None));
        assert!(!screen(&mut app, 80, 24).contains("Couldn't"));
        let mut roster = BrowserProfiles {
            revision: 1,
            profiles: vec![SavedBrowserProfile {
                id: "personal".into(),
                name: "Personal".into(),
            }],
            default_profile: "personal".into(),
            agent_profile: None,
        };
        state(&mut app).reading = true;
        let request = owner(&mut app);
        app.browser_profiles_reply(request, Reply::Load(Some(roster.clone())));
        assert!(screen(&mut app, 100, 32).contains(SANDBOX));
        capture(&mut app, "settings-browser-profiles");

        for (row, change, error, editor, pending, failed, applied) in [
            (
                Id::BrowserAdd,
                BrowserProfileChange::Create {
                    name: "Work".into(),
                },
                ADD_ERROR,
                "settings-browser-add",
                "settings-browser-adding",
                "settings-browser-add-error",
                "settings-browser-added",
            ),
            (
                Id::BrowserDefault,
                BrowserProfileChange::SetDefault { id: "work".into() },
                DEFAULT_ERROR,
                "settings-browser-default-picker",
                "settings-browser-default-saving",
                "settings-browser-default-error",
                "settings-browser-default-saved",
            ),
            (
                Id::BrowserAgent,
                BrowserProfileChange::SetAgent {
                    id: Some("work".into()),
                },
                AGENT_ERROR,
                "settings-browser-agent-picker",
                "settings-browser-agent-saving",
                "settings-browser-agent-error",
                "settings-browser-agent-saved",
            ),
        ] {
            app.browser_activate(row.clone()).unwrap();
            capture(&mut app, editor);
            if row != Id::BrowserAdd {
                app.selected_mut().transcript.settings.hub.set_modal(None);
            }
            let request = state(&mut app).request(change.clone()).unwrap();
            assert_eq!(request.expected_revision, roster.revision);
            assert_eq!(request.change, change);

            state(&mut app).writing = Some(row.clone());
            assert!(state(&mut app).request(change.clone()).is_none());
            assert_eq!(
                state(&mut app)
                    .rows()
                    .into_iter()
                    .filter(|row| row.selectable() && !row.enabled)
                    .map(|row| row.id)
                    .collect::<Vec<_>>(),
                [row.clone()]
            );
            capture(&mut app, pending);
            let request = owner(&mut app);
            app.browser_profiles_reply(request, Reply::Save(row.clone(), None));
            assert!(screen(&mut app, 100, 32).contains(error));
            capture(&mut app, failed);

            roster.revision += 1;
            match change {
                BrowserProfileChange::Create { name } => {
                    roster.profiles.push(SavedBrowserProfile {
                        id: "work".into(),
                        name,
                    })
                }
                BrowserProfileChange::SetDefault { id } => roster.default_profile = id,
                BrowserProfileChange::SetAgent { id } => roster.agent_profile = id,
                _ => unreachable!(),
            }
            state(&mut app).writing = Some(row.clone());
            let request = owner(&mut app);
            app.browser_profiles_reply(request, Reply::Save(row, Some(roster.clone())));
            assert_eq!(state(&mut app).roster.as_ref(), Some(&roster));
            assert!(!screen(&mut app, 80, 24).contains(error));
            capture(&mut app, applied);
        }
        assert_eq!(
            state(&mut app)
                .request(BrowserProfileChange::SetAgent { id: None })
                .unwrap()
                .expected_revision,
            4
        );
    }
}
