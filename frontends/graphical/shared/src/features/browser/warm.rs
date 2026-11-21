//! Starts the default browser profile as soon as a desktop app is signed in, so the first
//! page a person opens does not wait for Chromium to start.
use super::operations::{self, Identity, Sessions, Ticket};
use crate::{features::workspace::Scope, models::AppState};
use dioxus::prelude::*;
use kanto_client::browser_sessions::BrowserSessionConnection;
use kanto_contracts::browser::{BrowserSessionAction, DEFAULT_PROFILE};
use std::rc::Rc;

#[component]
pub(crate) fn WarmBrowser(app: Signal<AppState>) -> Element {
    let endpoint = crate::features::session::current_endpoint();
    let sessions = use_hook(|| Rc::new(Sessions::default()));
    let identity = use_memo(move || Identity::capture(&app.read()));
    // Runs once per sign-in. Opening a running session only returns it, and a panel that
    // opens meanwhile waits for this start instead of starting a second browser.
    use_effect(move || {
        let identity = identity();
        let Some(scope) = Scope::capture(&app.peek()) else {
            return;
        };
        let Ok(client) = sessions.client(&endpoint, &scope, &identity) else {
            return;
        };
        spawn(async move {
            let ticket = Ticket {
                client,
                generation: 0,
            };
            let profile = ticket
                .client
                .connection()
                .browser_profiles()
                .await
                .ok()
                .and_then(Result::ok)
                .map(|roster| roster.default_profile)
                .unwrap_or_else(|| DEFAULT_PROFILE.to_owned());
            if scope.current(&app.peek()) && Identity::capture(&app.peek()) == identity {
                let _ = operations::session(&ticket, profile, BrowserSessionAction::Open).await;
            }
        });
    });
    VNode::empty()
}
