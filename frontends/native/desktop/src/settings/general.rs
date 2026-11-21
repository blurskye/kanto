//! General: your name, this device's profile, how the app starts and a few behaviours. The
//! profile dialog holds the device name, who is signed in and the owner password that a browser
//! elsewhere signs in with; it uses the identity and device profile calls the web makes.

use super::layout::{
    alert, card, chevron, footer, group, input_box, note, outline_button, page, primary_button,
    row, row_text, run, seg, select_with_hint, switch, CONTROL,
};
use super::{modal, prefs};
use crate::composer::input::{InputEvent, TextInput};
use crate::session::Session;
use crate::theme::{px, Theme, TEXT_SMALL};
use gpui::{
    div, prelude::*, ClickEvent, Context, Div, Entity, FontWeight, Render, SharedString,
    Subscription, Task, Window,
};
use kanto_client::configuration::ConfigurationConnection;
use kanto_client::connection::ClientError;
use kanto_client::identity::IdentityConnection;
use kanto_client::machines_client::profile;
use kanto_contracts::{device_preferences::StartupMachine, runs::access::AccessScope};
use kanto_frontend_shared::presentation::owner_password::{
    check_new_password, save_failure_message, SaveFailure, UNREADABLE,
};
use std::time::Duration;

const SAVE_ERROR: &str = "Couldn't save the general settings. Try again.";

/// Why the daemon refused a new password, from the error it returned.
fn save_failure(error: ClientError) -> SaveFailure {
    match error {
        ClientError::Unauthorized => SaveFailure::WrongCurrent,
        ClientError::Rejected(429) => SaveFailure::TooManyAttempts,
        ClientError::Forbidden => SaveFailure::NotOwner,
        _ => SaveFailure::Other,
    }
}

/// How long "Your name" waits after the last keystroke before it saves.
const NAME_PAUSE: Duration = Duration::from_millis(800);

async fn write_display_name(
    connection: &impl ConfigurationConnection,
    name: &str,
    saved: &str,
) -> Result<(), ClientError> {
    let mut previous = saved.to_owned();
    for retry in [false, true] {
        let result = async {
            let mut configuration = connection.load_configuration().await?;
            let current = &mut configuration.preferences.display_name;
            if current == name {
                return Ok(());
            }
            // Read back after an uncertain write. Don't repeat a write that already landed,
            // or replace a different name that was saved in the meantime.
            if retry && *current != previous {
                return Err(ClientError::Conflict);
            }
            previous.clone_from(current);
            *current = name.to_owned();
            connection
                .save_configuration(configuration)
                .await
                .map(|_| ())
        }
        .await;
        if retry
            || !matches!(
                result,
                Err(ClientError::Offline
                    | ClientError::Conflict
                    | ClientError::InvalidResponse
                    | ClientError::Rejected(408 | 429 | 500..=599))
            )
        {
            return result;
        }
        tokio::time::sleep(NAME_PAUSE).await;
    }
    unreachable!()
}

fn finish_device_name<T, E>(
    saved: &mut Option<String>,
    name: String,
    result: Result<Result<T, E>, tokio::task::JoinError>,
) -> Result<(), String> {
    if matches!(result, Ok(Ok(_))) {
        *saved = Some(name);
        Ok(())
    } else {
        Err("Couldn't save the device name. Try again.".to_owned())
    }
}

/// The General page. It reads the sign-in state, your name and the device name when it opens.
pub struct GeneralPage {
    session: Session,
    username: Option<String>,
    /// Whether the owner has a password; `None` until it is read.
    has_password: Option<bool>,
    password_unreadable: bool,
    device_name: Entity<TextInput>,
    /// The device name as last read or saved, to tell a name being typed from one that can be shown.
    saved_device_name: Option<String>,
    device_avatar: Option<String>,
    name_message: Option<(bool, String)>,
    editing_profile: bool,
    profile_visit: u64,
    /// "Your name": the name the machine calls you, saved a moment after typing stops.
    display_name: Entity<TextInput>,
    saved_display_name: Option<String>,
    display_name_busy: bool,
    preference_feedback: prefs::Feedback,
    startup_picker: bool,
    startup_machine: StartupMachine,
    startup_machines: Vec<(String, String)>,
    _display_name_pause: Option<Task<()>>,
    _display_name_changes: Subscription,
    editing_password: bool,
    current: Entity<TextInput>,
    next: Entity<TextInput>,
    repeat: Entity<TextInput>,
    password_busy: bool,
    password_message: Option<(bool, String)>,
    _device_name_changes: Subscription,
}

impl GeneralPage {
    /// Reads the page's daemon data again. The settings window calls this each time the page opens.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        self.preference_feedback = prefs::Feedback::default();
        self.startup_picker = false;
        self.startup_machine = prefs::startup_machine();
        self.startup_machines = kanto_client::machines_client::list_machines()
            .unwrap_or_default()
            .into_iter()
            .map(|entry| (entry.profile.id, entry.profile.label))
            .collect();
        self.reload(cx);
    }

    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let device_name = cx.new(|cx| TextInput::new(cx, "Device name", false, false));
        let device_name_changes = cx.subscribe(
            &device_name,
            |_this: &mut Self, _input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Changed) {
                    cx.notify();
                }
            },
        );
        let display_name = cx.new(|cx| TextInput::new(cx, "", false, false));
        let display_name_changes = cx.subscribe(
            &display_name,
            |this: &mut Self, _input, event: &InputEvent, cx| match event {
                InputEvent::Changed => this.pause_display_name(cx),
                InputEvent::Submit => this.save_display_name(cx),
                _ => {}
            },
        );
        let current = cx.new(|cx| TextInput::new(cx, "Current password", false, true));
        let next = cx.new(|cx| TextInput::new(cx, "New password", false, true));
        let repeat = cx.new(|cx| TextInput::new(cx, "Repeat new password", false, true));
        Self {
            session,
            username: None,
            has_password: None,
            password_unreadable: false,
            device_name,
            saved_device_name: None,
            device_avatar: None,
            name_message: None,
            editing_profile: false,
            profile_visit: 0,
            display_name,
            saved_display_name: None,
            display_name_busy: false,
            preference_feedback: prefs::Feedback::default(),
            startup_picker: false,
            startup_machine: StartupMachine::default(),
            startup_machines: Vec::new(),
            _display_name_pause: None,
            _display_name_changes: display_name_changes,
            editing_password: false,
            current,
            next,
            repeat,
            password_busy: false,
            password_message: None,
            _device_name_changes: device_name_changes,
        }
    }

    /// Reads who is signed in and whether a password is set, then the saved device name.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let machine = self.session.connection.clone();
        run(
            cx,
            async move {
                machine
                    .load_configuration()
                    .await
                    .map_err(|e| e.to_string())
            },
            |page, result, cx| {
                if let Ok(configuration) = result {
                    let name = configuration.preferences.display_name;
                    // A name being typed stays until it is saved.
                    let typing = page.saved_display_name.as_ref().is_some_and(|saved| {
                        page.display_name.read(cx).text().trim() != saved.as_str()
                    });
                    if !typing {
                        page.display_name
                            .update(cx, |input, cx| input.set_text(&name, cx));
                        page._display_name_pause = None;
                    }
                    page.saved_display_name = Some(name);
                    cx.notify();
                }
            },
        );
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .auth_status()
                    .await
                    .map(|status| (status.username, status.has_password))
                    .map_err(|error| error.to_string())
            },
            |page, result, cx| {
                match result {
                    Ok((username, has_password)) => {
                        if let Some(name) = &username {
                            let name = name.clone();
                            page.display_name
                                .update(cx, |input, cx| input.set_placeholder(name, cx));
                        }
                        page.username = username;
                        page.has_password = Some(has_password);
                        page.password_unreadable = false;
                    }
                    Err(_) => page.password_unreadable = true,
                }
                cx.notify();
            },
        );
        run(
            cx,
            async move {
                let saved = tokio::task::spawn_blocking(profile::load_for_edit)
                    .await
                    .map_err(|error| error.to_string())?
                    .map_err(|error| error.to_string())?;
                Ok::<_, String>(saved)
            },
            |page, result, cx| {
                if let Ok(Some(profile)) = result {
                    page.device_avatar = profile.display_avatar().map(str::to_owned);
                    let name = profile.name;
                    // A name being typed stays until it is saved.
                    let typing = page
                        .saved_device_name
                        .as_ref()
                        .is_some_and(|saved| page.device_name.read(cx).text() != saved.as_str());
                    if !typing {
                        page.device_name
                            .update(cx, |input, cx| input.set_text(&name, cx));
                    }
                    page.saved_device_name = Some(name);
                }
                cx.notify();
            },
        );
    }

    fn pause_display_name(&mut self, cx: &mut Context<Self>) {
        self._display_name_pause = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NAME_PAUSE).await;
            this.update(cx, |page, cx| page.save_display_name(cx)).ok();
        }));
    }

    fn save_display_name(&mut self, cx: &mut Context<Self>) {
        self._display_name_pause = None;
        if self.display_name_busy {
            return;
        }
        let Some(saved) = self.saved_display_name.clone() else {
            return;
        };
        let name = self.display_name.read(cx).text().trim().to_owned();
        if name == saved {
            return;
        }
        self.display_name_busy = true;
        let connection = self.session.connection.clone();
        let saving = name.clone();
        run(
            cx,
            async move {
                write_display_name(&connection, &saving, &saved)
                    .await
                    .map_err(|_| String::new())
            },
            move |page, result, cx| {
                page.display_name_busy = false;
                if page.display_name.read(cx).text().trim() != name
                    && page._display_name_pause.is_none()
                {
                    page.pause_display_name(cx);
                }
                if result.is_ok() {
                    page.saved_display_name = Some(name);
                }
            },
        );
    }

    /// Saves the device name on this device. Paired machines pick it up from there.
    fn save_device_name(&mut self, cx: &mut Context<Self>) {
        let name = self.device_name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            self.name_message = Some((false, "Enter a device name.".to_owned()));
            cx.notify();
            return;
        }
        self.name_message = None;
        cx.notify();
        let saved_name = name.clone();
        let visit = self.profile_visit;
        let pending = crate::net::spawn(cx, async move {
            tokio::task::spawn_blocking(move || profile::save(name)).await
        });
        cx.spawn(async move |this, cx| {
            let result = pending.await;
            this.update(cx, |page, cx| {
                let result = finish_device_name(&mut page.saved_device_name, saved_name, result);
                if page.editing_profile && page.profile_visit == visit {
                    match result {
                        Ok(()) => page.close_profile(cx),
                        Err(error) => page.name_message = Some((false, error)),
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_password(&mut self, cx: &mut Context<Self>) {
        self.password_message = None;
        self.editing_password = true;
        cx.notify();
    }

    /// Sets the owner's password, or replaces it when one is set, the same way the web's form does.
    fn save_password(&mut self, cx: &mut Context<Self>) {
        let replacing = self.has_password == Some(true);
        let current = self.current.read(cx).text().to_owned();
        let next = self.next.read(cx).text().to_owned();
        let repeat = self.repeat.read(cx).text().to_owned();
        if let Err(message) = check_new_password(&next, &repeat) {
            self.password_message = Some((false, message.to_owned()));
            cx.notify();
            return;
        }
        self.password_busy = true;
        self.password_message = None;
        let connection = self.session.connection.clone();
        let current_password = replacing.then_some(current);
        run(
            cx,
            async move {
                connection
                    .set_password(next, current_password)
                    .await
                    .map_err(|error| save_failure_message(save_failure(error)).to_owned())
            },
            |page, result, cx| {
                page.password_busy = false;
                match result {
                    Ok(()) => {
                        page.has_password = Some(true);
                        page.editing_password = false;
                        for input in [page.current.clone(), page.next.clone(), page.repeat.clone()]
                        {
                            input.update(cx, |input, cx| input.set_text("", cx));
                        }
                        page.password_message = Some((true, "Password saved.".to_owned()));
                    }
                    Err(error) => {
                        page.password_message = Some((false, error));
                        // Another client may have changed the password, so read the state again.
                        page.reload(cx);
                    }
                }
                cx.notify();
            },
        );
    }

    fn device_section(&self, theme: Theme) -> impl IntoElement {
        let mut block = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .pb(px(16.))
            .child(field_label("Device name", theme))
            .child(input_box(self.device_name.clone(), theme))
            .child(note(
                "Saved on this device and shared with paired machines.",
                theme,
            ));
        if let Some((ok, text)) = self.name_message.clone() {
            block = block.child(message(ok, text, theme));
        }
        block
    }

    fn password_section(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let label = match self.has_password {
            Some(true) => "Change password",
            Some(false) => "Set password",
            None => "Checking password…",
        };
        let mut body = div().flex().flex_col().gap(px(12.));
        let mut toolbar = div().flex().flex_row();
        if self.password_unreadable {
            toolbar = toolbar.child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.danger)
                    .child(UNREADABLE),
            );
        } else {
            let open = outline_button("password-open", label, theme).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    if this.has_password.is_some() && !this.password_busy {
                        this.start_password(cx);
                    }
                },
            ));
            toolbar = toolbar.child(open);
        }
        body = body.child(toolbar);
        if self.editing_password {
            // The current password is asked for only when one is set, as the web's form does.
            if self.has_password == Some(true) {
                body = body.child(self.password_field("Current password", &self.current, theme));
            }
            body = body
                .child(self.password_field("New password", &self.next, theme))
                .child(self.password_field("Repeat new password", &self.repeat, theme));
            let save = outline_button(
                "password-save",
                if self.password_busy {
                    "Saving…"
                } else {
                    "Save password"
                },
                theme,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if !this.password_busy {
                    this.save_password(cx);
                }
            }));
            body = body.child(div().flex().flex_row().child(save));
        }
        if let Some((ok, text)) = self.password_message.clone() {
            body = body.child(message(ok, text, theme));
        }
        group("Password", body)
    }

    fn password_field(
        &self,
        label: &'static str,
        input: &Entity<TextInput>,
        theme: Theme,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(field_label(label, theme))
            .child(input_box(input.clone(), theme))
    }

    fn startup_machine_row(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut machines = vec![StartupMachine::PlatformDefault];
        let mut labels: Vec<SharedString> = vec!["This computer".into()];
        for (id, label) in &self.startup_machines {
            machines.push(StartupMachine::Pinned(id.clone()));
            labels.push(label.clone().into());
        }
        let mut unavailable = None;
        let selected = machines
            .iter()
            .position(|machine| machine == &self.startup_machine)
            .unwrap_or_else(|| {
                let index = machines.len();
                unavailable = Some(index);
                labels.push("Machine unavailable".into());
                index
            });
        let picker = select_with_hint(
            "startup-machine",
            CONTROL,
            &labels,
            Some(selected),
            self.startup_picker,
            false,
            "",
            unavailable,
            theme,
            cx,
            |page, open, cx| {
                page.startup_picker = open;
                cx.notify();
            },
            move |page, index, cx| {
                if let Some(machine) = machines.get(index) {
                    let saved = prefs::set_startup_machine(machine)
                        .map_err(|_| "Couldn't save the startup machine. Try again.");
                    if saved.is_ok() {
                        page.startup_machine = machine.clone();
                    }
                    page.preference_feedback.record("startup-machine", saved);
                    cx.notify();
                }
            },
        );
        with_feedback(
            false,
            row(theme, false)
                .child(row_text("Startup machine", "", theme))
                .child(picker),
            &self.preference_feedback,
            "startup-machine",
            theme,
        )
    }

    fn value_row(&self, title: &'static str, value: String, theme: Theme) -> Div {
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .min_h(px(44.))
            .border_t_1()
            .border_b_1()
            .border_color(theme.line)
            .mb(px(16.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(theme.secondary)
                    .child(value),
            )
    }

    pub(super) fn dismiss_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.editing_profile {
            return false;
        }
        self.close_profile(cx);
        true
    }

    fn close_profile(&mut self, cx: &mut Context<Self>) {
        self.editing_profile = false;
        self.profile_visit += 1;
        self.name_message = None;
        // Cancel drops an unsaved device name.
        if let Some(saved) = self.saved_device_name.clone() {
            self.device_name
                .update(cx, |input, cx| input.set_text(&saved, cx));
        }
        cx.notify();
    }
}

impl Render for GeneralPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let current = prefs::current();
        let device = self.saved_device_name.clone().unwrap_or_default();
        let you = card(theme)
            .child(
                row(theme, false)
                    .child(row_text("Your name", "", theme))
                    .child(input_box(self.display_name.clone(), theme).w(px(CONTROL))),
            )
            .child(
                row(theme, true)
                    .id("general-this-device")
                    .min_h(px(56.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.hover))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.editing_profile = true;
                        cx.notify();
                    }))
                    .child(match self.device_avatar.as_deref() {
                        Some(icon) => crate::avatar::editor::portrait(icon, &device, false, theme),
                        None => avatar(&device, theme),
                    })
                    .child(row_text("This device", device.clone(), theme))
                    .child(chevron(theme)),
            );
        let open_with = [
            prefs::OpenWith::LastChat,
            prefs::OpenWith::NewChat,
            prefs::OpenWith::Dashboard,
        ];
        let access = [
            AccessScope::ReadOnly,
            AccessScope::WorkspaceWrite,
            AccessScope::AutoReview,
            AccessScope::FullAccess,
        ];
        let startup = card(theme)
            .child(with_feedback(
                false,
                row(theme, false)
                    .child(row_text("Open with", "", theme))
                    .child(seg(
                        "open-with",
                        &["Last chat", "New chat", "Dashboard"],
                        open_with.iter().position(|c| *c == current.open_with),
                        theme,
                        cx,
                        move |this: &mut Self, index, cx| {
                            save(
                                &mut this.preference_feedback,
                                "open-with",
                                SAVE_ERROR,
                                prefs::Prefs {
                                    open_with: open_with[index],
                                    ..prefs::current()
                                },
                                cx,
                            )
                        },
                    )),
                &self.preference_feedback,
                "open-with",
                theme,
            ))
            .child(self.startup_machine_row(theme, cx))
            .child(with_feedback(
                true,
                row(theme, true)
                    .child(row_text("New chats start with", "", theme))
                    .child(seg(
                        "new-chat-access",
                        &["Read only", "Workspace write", "Auto-review", "Full access"],
                        access.iter().position(|scope| *scope == current.access),
                        theme,
                        cx,
                        move |this: &mut Self, index, cx| {
                            save(
                                &mut this.preference_feedback,
                                "new-chat-access",
                                "Couldn't change the access level. Try again.",
                                prefs::Prefs {
                                    access: access[index],
                                    ..prefs::current()
                                },
                                cx,
                            )
                        },
                    )),
                &self.preference_feedback,
                "new-chat-access",
                theme,
            ));
        let behaviour = card(theme)
            .child(preference_row(
                "Confirm before delete",
                false,
                current.confirm_delete,
                theme,
                &self.preference_feedback,
                cx,
                |p| p.confirm_delete = !p.confirm_delete,
            ))
            .child(preference_row(
                "Response stats",
                false,
                current.response_stats,
                theme,
                &self.preference_feedback,
                cx,
                |p| p.response_stats = !p.response_stats,
            ))
            .child(preference_row(
                "Show context sent to the model",
                true,
                current.show_context,
                theme,
                &self.preference_feedback,
                cx,
                |p| p.show_context = !p.show_context,
            ));
        let mut page = page()
            .child(group("You", you))
            .child(group("Startup", startup))
            .child(group("Behaviour", behaviour));
        if self.editing_profile {
            let signed_in = self
                .username
                .clone()
                .unwrap_or_else(|| "Not available".to_owned());
            let body = div()
                .flex()
                .flex_col()
                .child(self.device_section(theme))
                .child(self.value_row("Signed in as", signed_in, theme))
                .child(self.password_section(theme, cx));
            let footer =
                footer()
                    .child(outline_button("profile-cancel", "Cancel", theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.close_profile(cx)),
                    ))
                    .child(primary_button("profile-save", "Save", theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.save_device_name(cx)),
                    ));
            page = page.child(modal::render(
                "Edit device profile",
                body,
                footer,
                theme,
                window,
                cx,
                Self::close_profile,
            ));
        }
        page
    }
}

/// The device's initials in a small round badge.
fn avatar(name: &str, theme: Theme) -> Div {
    let initials: String = name
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    div()
        .size(px(32.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(theme.raised)
        .text_size(px(TEXT_SMALL))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text)
        .child(if initials.is_empty() {
            crate::icons::icon(crate::icons::KIT_MONITOR, px(16.), theme.secondary)
                .into_any_element()
        } else {
            initials.into_any_element()
        })
}

pub(super) fn save<T: 'static>(
    feedback: &mut prefs::Feedback,
    action: &'static str,
    error: &'static str,
    next: prefs::Prefs,
    cx: &mut Context<T>,
) {
    let result = prefs::set(next).map_err(|_| error);
    if result.is_ok() {
        cx.refresh_windows();
    }
    feedback.record(action, result);
    cx.notify();
}

pub(super) fn with_feedback(
    last: bool,
    row: Div,
    feedback: &prefs::Feedback,
    action: &str,
    theme: Theme,
) -> Div {
    if let Some(message) = feedback.message(action) {
        div()
            .when(!last, |s| s.border_b_1().border_color(theme.line))
            .child(row.border_b(px(0.)))
            .child(alert(message.into(), theme).px(px(12.)).pb(px(8.)))
    } else {
        row
    }
}

fn preference_row(
    title: &'static str,
    last: bool,
    on: bool,
    theme: Theme,
    feedback: &prefs::Feedback,
    cx: &mut Context<GeneralPage>,
    change: fn(&mut prefs::Prefs),
) -> Div {
    with_feedback(
        last,
        row(theme, last).child(row_text(title, "", theme)).child(
            switch(title, on, theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let mut next = prefs::current();
                change(&mut next);
                save(&mut this.preference_feedback, title, SAVE_ERROR, next, cx);
            })),
        ),
        feedback,
        title,
        theme,
    )
}

/// The label above a dialog field.
fn field_label(label: &'static str, theme: Theme) -> Div {
    div()
        .text_size(px(TEXT_SMALL))
        .text_color(theme.secondary)
        .child(label)
}

/// A line of feedback under a control: green-grey when it worked, red when it did not.
fn message(ok: bool, text: String, theme: Theme) -> impl IntoElement {
    div()
        .text_size(px(12.))
        .text_color(if ok { theme.muted } else { theme.danger })
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::configuration::Configuration;
    use std::cell::{Cell, RefCell};

    #[tokio::test]
    async fn device_name_worker_failure_keeps_saved_name_and_hides_panic_text() {
        let mut saved = Some("Desk".to_owned());
        let draft = "Studio".to_owned();
        let worker = tokio::task::spawn_blocking(|| -> Result<(), ()> {
            panic!("private filesystem detail");
        });
        let result = finish_device_name(&mut saved, draft.clone(), worker.await);
        assert_eq!(saved.as_deref(), Some("Desk"));
        assert_eq!(draft, "Studio");
        assert_eq!(
            result.unwrap_err(),
            "Couldn't save the device name. Try again."
        );
    }

    #[tokio::test]
    async fn temporary_display_name_failure_reloads_and_saves_the_same_edit() {
        #[derive(Default)]
        struct Machine {
            state: RefCell<Configuration>,
            writes: Cell<u8>,
        }
        impl ConfigurationConnection for Machine {
            async fn load_configuration(&self) -> Result<Configuration, ClientError> {
                Ok(self.state.borrow().clone())
            }

            async fn save_configuration(
                &self,
                configuration: Configuration,
            ) -> Result<Configuration, ClientError> {
                self.writes.set(self.writes.get() + 1);
                if self.writes.get() == 1 {
                    self.state.borrow_mut().revision += 1;
                    return Err(ClientError::Offline);
                }
                assert_eq!(configuration.revision, self.state.borrow().revision);
                self.state.replace(configuration.clone());
                Ok(configuration)
            }
        }

        let machine = Machine::default();
        assert_eq!(write_display_name(&machine, "Sam", "").await, Ok(()));
        assert_eq!(machine.state.borrow().preferences.display_name, "Sam");
        assert_eq!(machine.writes.get(), 2);
    }
}
