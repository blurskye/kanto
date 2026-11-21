//! First-run onboarding: the setup wizard and its capability rows.
use crate::components::shared::icons::KantoMark;
use crate::models::AppPlatform;
use crate::models::AppState;
use crate::primitives::controls::{Button, Div, Header, Input, Main, Section, Textarea};
use dioxus::prelude::*;
use kanto_client::connection::ClientError;
use kanto_contracts::identity::InitializeRuntimeRequest;

#[component]
pub(crate) fn FirstRunOnboarding(
    app: Signal<AppState>,
    platform: AppPlatform,
    #[props(default)] on_complete: EventHandler<()>,
) -> Element {
    let mut step = use_signal(move || match platform {
        AppPlatform::Web => SetupStep::Initialization,
        AppPlatform::Desktop => SetupStep::Location,
        AppPlatform::Mobile => SetupStep::ConnectionTicket,
    });
    let mut initialization_token = use_signal(String::new);
    let mut connection_ticket = use_signal(String::new);
    // The exact ticket text that the administrator inspection verified. The claim
    // sends this value, never whatever the ticket field holds later.
    let mut verified_ticket = use_signal(String::new);
    let mut ticket_inspection =
        use_signal(|| Option::<kanto_contracts::machines::IrohTicketInspection>::None);
    let mut remote_profile =
        use_signal(|| Option::<kanto_contracts::machines::RemoteServerProfile>::None);
    let mut device_name = use_signal(move || match platform {
        AppPlatform::Mobile => "Mobile device".to_owned(),
        AppPlatform::Desktop => "Desktop device".to_owned(),
        AppPlatform::Web => "Web server".to_owned(),
    });
    let mut username = use_signal(String::new);
    let mut password = use_signal(String::new);
    let mut repeated_password = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| Option::<String>::None);
    let model_step = use_memo(move || step() == SetupStep::Model);

    let (step_number, step_total) = match (platform, step()) {
        (AppPlatform::Web, SetupStep::Initialization) => (1, 4),
        (AppPlatform::Web, SetupStep::Administrator) => (2, 4),
        (AppPlatform::Web, SetupStep::Model) => (3, 4),
        (AppPlatform::Web, SetupStep::Capabilities | SetupStep::Complete) => (4, 4),
        (AppPlatform::Desktop, SetupStep::Location) => (1, 5),
        (AppPlatform::Desktop, SetupStep::Initialization | SetupStep::ConnectionTicket) => (2, 5),
        (AppPlatform::Desktop, SetupStep::Administrator | SetupStep::RemoteAdministrator) => (3, 5),
        (AppPlatform::Desktop, SetupStep::Model) => (4, 5),
        (AppPlatform::Desktop, SetupStep::Capabilities | SetupStep::Complete) => (5, 5),
        (AppPlatform::Mobile, SetupStep::ConnectionTicket) => (1, 3),
        (AppPlatform::Mobile, SetupStep::RemoteAdministrator) => (2, 3),
        (_, SetupStep::RemoteComplete) => (3, 3),
        _ => (1, 4),
    };
    let progress_percent = step_number * 100 / step_total;
    let password_matches = !password().is_empty() && password() == repeated_password();
    let can_create_admin =
        username().trim().len() >= 2 && password().len() >= 10 && password_matches;
    rsx! {
        Div { class: "fixed inset-0 z-[100] grid place-items-center overflow-y-auto bg-kanto-canvas p-7 font-sans text-kanto-primary max-[620px]:items-start max-[620px]:px-5 max-[620px]:py-[22px]",
            Main { class: "flex min-h-[540px] w-[min(560px,100%)] flex-col",
                Header { class: "mb-[54px] flex min-h-11 items-center justify-between max-[620px]:mb-[38px]",
                    Div { class: "flex items-center gap-2 text-[15px] font-semibold tracking-[-0.01em]",
                        span { class: "grid size-6 place-items-center [&_svg]:size-6", KantoMark {} }
                        span { "Kanto Bot" }
                    }
                    if !matches!(step(), SetupStep::Complete | SetupStep::RemoteComplete) {
                        Div { class: "grid w-[116px] gap-[7px] text-right text-[11px] text-kanto-muted", aria_label: "Setup step {step_number} of {step_total}",
                            span { "{step_number} of {step_total}" }
                            Div { class: "h-0.5 overflow-hidden rounded-full bg-kanto-raised [&_i]:block [&_i]:h-full [&_i]:rounded-[inherit] [&_i]:bg-kanto-accent [&_i]:transition-[width] [&_i]:duration-200 [&_i]:ease-out",
                                i { style: "width: {progress_percent}%" }
                            }
                        }
                    }
                }

                Section { class: SETUP_CONTENT,
                    match step() {
                        SetupStep::Location => rsx! {
                            p { class: SETUP_KICKER, "Choose a server" }
                            h1 { "Where should Kanto Bot run?" }
                            p { class: SETUP_COPY, "Run everything on this computer, or connect to your Kanto Bot server." }
                            Div { class: "border-t border-kanto-border",
                                Button {
                                    class: "flex min-h-[74px] w-full cursor-pointer items-center justify-between gap-5 border-0 border-b border-kanto-border bg-transparent px-0 text-left text-inherit hover:bg-kanto-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-kanto-accent",
                                    onclick: move |_| { error.set(None); step.set(SetupStep::Initialization); },
                                    span { class: "grid gap-1",
                                        strong { class: "text-sm font-medium", "Use this device" }
                                        small { class: "text-xs text-kanto-muted", "Chats, projects and providers stay on this computer." }
                                    }
                                    span { class: "text-lg text-kanto-muted", aria_hidden: "true", "›" }
                                }
                                Button {
                                    class: "flex min-h-[74px] w-full cursor-pointer items-center justify-between gap-5 border-0 border-b border-kanto-border bg-transparent px-0 text-left text-inherit hover:bg-kanto-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-kanto-accent",
                                    onclick: move |_| { error.set(None); step.set(SetupStep::ConnectionTicket); },
                                    span { class: "grid gap-1",
                                        strong { class: "text-sm font-medium", "Connect to a server" }
                                        small { class: "text-xs text-kanto-muted", "Pair this device using a one-time connection ticket." }
                                    }
                                    span { class: "text-lg text-kanto-muted", aria_hidden: "true", "›" }
                                }
                            }
                        },
                        SetupStep::ConnectionTicket => rsx! {
                            p { class: SETUP_KICKER, "Secure connection" }
                            h1 { "Paste a connection ticket" }
                            p { class: SETUP_COPY, "Create a one-time ticket on the Kanto Bot server in Settings → Access & devices." }
                            label { class: SETUP_FIELD,
                                span { "Connection ticket" }
                                Textarea {
                                    autofocus: true,
                                    autocomplete: "off",
                                    spellcheck: "false",
                                    value: "{connection_ticket}",
                                    onmounted: move |event: MountedEvent| crate::platform::input::restore_value(event, connection_ticket),
                                    placeholder: "kanto…",
                                    oninput: move |event: FormEvent| {
                                        error.set(None);
                                        connection_ticket.set(event.value());
                                        // Editing the ticket invalidates any earlier verification.
                                        ticket_inspection.set(None);
                                    },
                                }
                                small { "Keep this ticket private. It works once." }
                            }
                            if let Some(message) = error() {
                                SetupFeedback { message }
                            }
                            Div { class: SETUP_ACTIONS_SPLIT,
                                if platform == AppPlatform::Desktop {
                                    Button { class: SETUP_SECONDARY, disabled: busy(), onclick: move |_| { error.set(None); step.set(SetupStep::Location); }, "Back" }
                                } else {
                                    span {}
                                }
                                Button {
                                    class: SETUP_PRIMARY,
                                    disabled: busy() || connection_ticket().trim().is_empty(),
                                    onclick: move |_| {
                                        busy.set(true);
                                        error.set(None);
                                        let ticket = connection_ticket();
                                        spawn(async move {
                                            match inspect_ticket(ticket.clone()).await {
                                                Ok(inspection) if inspection.purpose == "bootstrap_owner" && !inspection.owner_configured => {
                                                    if connection_ticket.peek().as_str() == ticket {
                                                        verified_ticket.set(ticket);
                                                        ticket_inspection.set(Some(inspection));
                                                        step.set(SetupStep::RemoteAdministrator);
                                                    } else {
                                                        error.set(Some("The ticket changed while checking. Check it again.".to_owned()));
                                                    }
                                                }
                                                // An ordinary invitation pairs this device with an existing server.
                                                Ok(inspection) if inspection.purpose == "pair_device" => {
                                                    let name = device_name.peek().as_str().to_owned();
                                                    match pair_device(ticket, name).await {
                                                        Ok(profile) => {
                                                            connection_ticket.set(String::new());
                                                            remote_profile.set(Some(profile));
                                                            step.set(SetupStep::RemoteComplete);
                                                        }
                                                        Err(error_value) => error.set(Some(setup_error(error_value))),
                                                    }
                                                }
                                                Ok(_) => error.set(Some("This ticket can't create an admin account.".to_owned())),
                                                Err(error_value) => error.set(Some(setup_error(error_value))),
                                            }
                                            busy.set(false);
                                        });
                                    },
                                    if busy() { "Verifying…" } else { "Verify and connect" }
                                }
                            }
                        },
                        SetupStep::RemoteAdministrator => rsx! {
                            p { class: SETUP_KICKER, "Administrator" }
                            h1 { "Create the server administrator" }
                            if let Some(inspection) = ticket_inspection() {
                                Div { class: "mb-6 flex items-center justify-between gap-5 border-y border-kanto-border py-3",
                                    span { class: "grid gap-0.5",
                                        strong { class: "text-[13px] font-medium", "{inspection.server_name}" }
                                        small { class: "text-[11px] text-kanto-muted", "Verified server {inspection.endpoint_fingerprint}" }
                                    }
                                    span { class: "text-[11px] font-medium text-kanto-success", "Identity verified" }
                                }
                            }
                            Div { class: "grid gap-[18px]",
                                label { class: SETUP_FIELD,
                                    span { "Username" }
                                    Input { autocomplete: "username", value: "{username}", onmounted: move |event: MountedEvent| crate::platform::input::restore_value(event, username), oninput: move |event: FormEvent| username.set(event.value()) }
                                }
                                label { class: SETUP_FIELD,
                                    span { "Password" }
                                    Input { r#type: "password", autocomplete: "new-password", value: "{password}", onmounted: move |event: MountedEvent| crate::platform::input::restore_value(event, password), oninput: move |event: FormEvent| password.set(event.value()) }
                                    small { "At least 10 characters" }
                                }
                                label { class: SETUP_FIELD,
                                    span { "Repeat password" }
                                    Input { r#type: "password", autocomplete: "new-password", value: "{repeated_password}", onmounted: move |event: MountedEvent| crate::platform::input::restore_value(event, repeated_password), oninput: move |event: FormEvent| repeated_password.set(event.value()) }
                                }
                                label { class: SETUP_FIELD,
                                    span { "Device name" }
                                    Input { autocomplete: "off", value: "{device_name}", onmounted: move |event: MountedEvent| crate::platform::input::restore_value(event, device_name), oninput: move |event: FormEvent| device_name.set(event.value()) }
                                }
                            }
                            if !repeated_password().is_empty() && !password_matches {
                                p { class: "mt-3 text-xs text-kanto-danger", "Passwords do not match" }
                            }
                            if let Some(message) = error() {
                                SetupFeedback { message }
                            }
                            Div { class: SETUP_ACTIONS_SPLIT,
                                Button { class: SETUP_SECONDARY, disabled: busy(), onclick: move |_| { error.set(None); step.set(SetupStep::ConnectionTicket); }, "Back" }
                                Button {
                                    class: SETUP_PRIMARY,
                                    disabled: busy() || !can_create_admin || device_name().trim().is_empty(),
                                    onclick: move |_| {
                                        busy.set(true);
                                        error.set(None);
                                        let request = kanto_contracts::machines::ClaimRemoteOwnerRequest {
                                            ticket: verified_ticket(),
                                            username: username(),
                                            password: password(),
                                            device_name: device_name(),
                                        };
                                        spawn(async move {
                                            match claim_owner(request).await {
                                                Ok(profile) => {
                                                    connection_ticket.set(String::new());
                                                    verified_ticket.set(String::new());
                                                    password.set(String::new());
                                                    repeated_password.set(String::new());
                                                    remote_profile.set(Some(profile));
                                                    step.set(SetupStep::RemoteComplete);
                                                }
                                                Err(error_value) => error.set(Some(setup_error(error_value))),
                                            }
                                            busy.set(false);
                                        });
                                    },
                                    if busy() { "Securing device…" } else { "Create administrator and pair" }
                                }
                            }
                        },
                        SetupStep::RemoteComplete => rsx! {
                            Div { class: "mb-[22px] grid size-11 place-items-center rounded-full bg-kanto-raised text-xl text-kanto-success", "✓" }
                            h1 { "This device is paired" }
                            if let Some(profile) = remote_profile() {
                                p { class: SETUP_COPY, "{profile.label} verified this device as {profile.role}. Its node identity and protected device access were saved locally." }
                            }
                            Div { class: "border-y border-kanto-border",
                                Div { class: "flex min-h-[58px] items-center justify-between gap-5 border-b border-kanto-border",
                                    span { class: "grid gap-1",
                                        strong { class: "text-[13px] font-medium", "Authenticated control channel" }
                                        small { class: "text-[11px] text-kanto-muted", "This device is paired." }
                                    }
                                    span { class: "text-[11px] font-medium text-kanto-success", "Ready" }
                                }
                            }
                            Div { class: SETUP_ACTIONS,
                                Button {
                                    class: SETUP_SECONDARY,
                                    onclick: move |_| {
                                        ticket_inspection.set(None);
                                        remote_profile.set(None);
                                        step.set(SetupStep::ConnectionTicket);
                                    },
                                    "Use another ticket"
                                }
                            }
                        },
                        SetupStep::Initialization => rsx! {
                            p { class: SETUP_KICKER, "Setup" }
                            h1 { "Enter your setup code" }
                            p { class: SETUP_COPY, "Find it in the file " code { "initialization-token" } " in the Kanto Bot data folder. The startup log shows the full path." }
                            label { class: SETUP_FIELD,
                                span { "Setup code" }
                                Input {
                                    autofocus: true,
                                    autocomplete: "off",
                                    r#type: "password",
                                    value: "{initialization_token}",
                                    onmounted: move |event: MountedEvent| crate::platform::input::restore_value(event, initialization_token),
                                    placeholder: "kanto…",
                                    oninput: move |event: FormEvent| { error.set(None); initialization_token.set(event.value()); },
                                }
                            }
                            if let Some(message) = error() { SetupFeedback { message } }
                            Div { class: if platform == AppPlatform::Desktop { SETUP_ACTIONS_SPLIT } else { SETUP_ACTIONS },
                                if platform == AppPlatform::Desktop {
                                    Button { class: SETUP_SECONDARY, onclick: move |_| step.set(SetupStep::Location), "Back" }
                                }
                                Button {
                                    class: SETUP_PRIMARY,
                                    disabled: initialization_token().trim().is_empty(),
                                    onclick: move |_| { error.set(None); step.set(SetupStep::Administrator); },
                                    "Continue"
                                }
                            }
                        },
                        SetupStep::Administrator => rsx! {
                            p { class: SETUP_KICKER, "Administrator" }
                            h1 { "Create your account" }
                            p { class: SETUP_COPY, "This first account is the admin." }
                            Div { class: "grid gap-[18px]",
                                label { class: SETUP_FIELD,
                                    span { "Username" }
                                    Input { autocomplete: "username", value: "{username}", onmounted: move |event: MountedEvent| crate::platform::input::restore_value(event, username), oninput: move |event: FormEvent| username.set(event.value()) }
                                }
                                label { class: SETUP_FIELD,
                                    span { "Password" }
                                    Input { r#type: "password", autocomplete: "new-password", value: "{password}", onmounted: move |event: MountedEvent| crate::platform::input::restore_value(event, password), oninput: move |event: FormEvent| password.set(event.value()) }
                                    small { "At least 10 characters" }
                                }
                                label { class: SETUP_FIELD,
                                    span { "Repeat password" }
                                    Input { r#type: "password", autocomplete: "new-password", value: "{repeated_password}", onmounted: move |event: MountedEvent| crate::platform::input::restore_value(event, repeated_password), oninput: move |event: FormEvent| repeated_password.set(event.value()) }
                                    if !repeated_password().is_empty() && !password_matches {
                                        small { class: "text-kanto-danger!", "Passwords do not match" }
                                    }
                                }
                            }
                            if let Some(message) = error() { SetupFeedback { message } }
                            Div { class: SETUP_ACTIONS_SPLIT,
                                Button { class: SETUP_SECONDARY, disabled: busy(), onclick: move |_| { error.set(None); step.set(SetupStep::Initialization); }, "Back" }
                                Button {
                                    class: SETUP_PRIMARY,
                                    disabled: busy() || !can_create_admin,
                                    onclick: move |_| {
                                        busy.set(true);
                                        error.set(None);
                                        let request = InitializeRuntimeRequest {
                                            initialization_token: initialization_token(), username: username(), password: password(),
                                        };
                                        #[cfg(all(target_os = "linux", feature = "desktop-client", not(feature = "server")))]
                                        let operation = crate::native::initialize(request);
                                        #[cfg(target_arch = "wasm32")]
                                        let operation = crate::features::browser_identity::initialize(request);
                                        #[cfg(all(target_os = "android", feature = "remote-client", not(feature = "server")))]
                                        let operation = {
                                            // The mobile shell creates the owner through the
                                            // connection-ticket pairing step; a paired device has
                                            // no local runtime initialization. Refuse instead of
                                            // adopting a binding the Iroh transport cannot install.
                                            let _ = request;
                                            async move {
                                                Err(ClientError::Incompatible)
                                            }
                                        };
                                        #[cfg(all(not(target_arch = "wasm32"), not(all(target_os = "linux", feature = "desktop-client", not(feature = "server"))), not(all(target_os = "android", feature = "remote-client", not(feature = "server")))))]
                                        let operation = async move {
                                            let connection = crate::features::session::current_endpoint()?;
                                            use kanto_client::identity::CookieIdentityConnection;
                                            connection.initialize(request).await.map(|_| ())
                                        };
                                        spawn(async move {
                                            finish_setup(operation.await, error, [password, repeated_password, initialization_token], step);
                                            busy.set(false);
                                        });
                                    },
                                    if busy() { "Creating…" } else { "Create administrator" }
                                }
                            }
                        },
                        // The protected provider editors below stay mounted on
                        // Back/Skip, rather than living in this branch.
                        SetupStep::Model => rsx! {},
                        SetupStep::Capabilities => rsx! {
                            p { class: SETUP_KICKER, "Optional capabilities" }
                            h1 { "Add more ways to work" }
                            p { class: SETUP_COPY, "These stay off until you choose a service in Settings → Media & voice." }
                            Div { class: "border-t border-kanto-border",
                                SetupCapabilityRow { title: "Text to speech", description: "Hear assistant responses and generated narration." }
                                SetupCapabilityRow { title: "Speech recognition", description: "Dictate prompts and transcribe audio." }
                                SetupCapabilityRow { title: "Image generation", description: "Create and edit images from conversations." }
                                SetupCapabilityRow { title: "Video generation", description: "Generate video through a supported provider." }
                            }
                            Div { class: SETUP_ACTIONS_SPLIT,
                                Button { class: SETUP_TEXT, onclick: move |_| step.set(SetupStep::Model), "Back" }
                                Button { class: SETUP_PRIMARY, onclick: move |_| step.set(SetupStep::Complete), "Continue" }
                            }
                        },
                        SetupStep::Complete => rsx! {
                            Div { class: "mb-[22px] grid size-11 place-items-center rounded-full bg-kanto-raised text-xl text-kanto-success", "✓" }
                            h1 { "Setup is complete" }
                            p { class: SETUP_COPY, "You can finish connecting providers later in Settings." }
                            Div { class: SETUP_ACTIONS,
                                Button {
                                    class: SETUP_PRIMARY,
                                    // The existing authenticated identity owner
                                    // completes setup even when providers were skipped
                                    // or an original account outcome is still unknown.
                                    onclick: move |_| on_complete.call(()),
                                    "Start using Kanto Bot"
                                }
                            }
                        },
                    }
                    crate::features::provider_catalog::setup::ProviderSetup {
                        app,
                        active: model_step,
                        on_continue: move |_| { error.set(None); step.set(SetupStep::Capabilities); },
                    }
                }
            }
        }
    }
}
#[component]
pub(crate) fn SetupCapabilityRow(title: &'static str, description: &'static str) -> Element {
    rsx! {
        Div { class: "flex min-h-[62px] items-center justify-between gap-5 border-b border-kanto-border [&>div]:grid [&>div]:gap-0.5 [&_strong]:text-[13px] [&_strong]:font-medium [&_strong]:text-kanto-primary [&_span]:text-[11px] [&_span]:leading-[1.4] [&_span]:text-kanto-muted [&_small]:shrink-0 [&_small]:text-[11px] [&_small]:leading-[1.4] [&_small]:text-kanto-muted",
            Div {
                strong { "{title}" }
                span { "{description}" }
            }
            small { "Configure later" }
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SetupStep {
    Location,
    ConnectionTicket,
    RemoteAdministrator,
    RemoteComplete,
    Initialization,
    Administrator,
    Model,
    Capabilities,
    Complete,
}

/// Pairing runs on the device that owns the Iroh endpoint, not through the
/// selected runtime. Web is not a pairing surface and reports honestly.
async fn inspect_ticket(
    ticket: String,
) -> Result<kanto_contracts::machines::IrohTicketInspection, String> {
    #[cfg(any(feature = "remote-client", feature = "desktop-client"))]
    {
        kanto_client::machines_client::inspect_ticket(&ticket)
            .await
            .map_err(setup_error)
    }
    #[cfg(not(any(feature = "remote-client", feature = "desktop-client")))]
    {
        let _ = ticket;
        Err("Pairing is available in the desktop and mobile clients.".to_owned())
    }
}

async fn pair_device(
    ticket: String,
    device_name: String,
) -> Result<kanto_contracts::machines::RemoteServerProfile, String> {
    #[cfg(any(feature = "remote-client", feature = "desktop-client"))]
    {
        kanto_client::machines_client::pair_device(&ticket, device_name)
            .await
            .map_err(setup_error)
    }
    #[cfg(not(any(feature = "remote-client", feature = "desktop-client")))]
    {
        let _ = (ticket, device_name);
        Err("Pairing is available in the desktop and mobile clients.".to_owned())
    }
}

async fn claim_owner(
    request: kanto_contracts::machines::ClaimRemoteOwnerRequest,
) -> Result<kanto_contracts::machines::RemoteServerProfile, String> {
    #[cfg(any(feature = "remote-client", feature = "desktop-client"))]
    {
        kanto_client::machines_client::claim_owner(request)
            .await
            .map_err(setup_error)
    }
    #[cfg(not(any(feature = "remote-client", feature = "desktop-client")))]
    {
        let _ = request;
        Err("Pairing is available in the desktop and mobile clients.".to_owned())
    }
}
pub(crate) const SETUP_CONTENT: &str = "flex-1 [&_h1]:m-0 [&_h1]:text-2xl [&_h1]:font-medium [&_h1]:tracking-[-0.02em] [&_h1]:text-kanto-primary";
pub(crate) const SETUP_KICKER: &str = "mb-2.5 mt-0 text-xs font-semibold text-kanto-accent";
pub(crate) const SETUP_COPY: &str =
    "mb-4 mt-2 max-w-[54ch] text-[13px] leading-[1.5] text-kanto-secondary";
pub(crate) const SETUP_FIELD: &str = "setup-field grid gap-1.5 text-[13px] font-medium text-kanto-primary [&_small]:text-xs [&_small]:font-normal [&_small]:text-kanto-muted";
pub(crate) const SETUP_ACTIONS: &str = "mt-4 flex flex-wrap justify-end gap-2";
pub(crate) const SETUP_ACTIONS_SPLIT: &str = "mt-4 flex justify-between";
pub(crate) const SETUP_PRIMARY: &str =
    "kanto-button bg-kanto-primary font-medium text-kanto-inverse hover:enabled:opacity-90";
pub(crate) const SETUP_SECONDARY: &str =
    "kanto-button bg-kanto-selected text-kanto-primary hover:enabled:bg-kanto-hover";
pub(crate) const SETUP_TEXT: &str =
    "kanto-button bg-transparent text-kanto-secondary hover:enabled:bg-kanto-hover";

pub(crate) fn setup_error(_: impl std::fmt::Display) -> String {
    "Couldn't set up. Check your details and try again.".into()
}

fn finish_setup(
    result: Result<(), ClientError>,
    mut error: Signal<Option<String>>,
    secrets: [Signal<String>; 3],
    mut step: Signal<SetupStep>,
) {
    match result {
        Ok(()) => {
            for mut secret in secrets {
                secret.set(String::new());
            }
            error.set(None);
            step.set(SetupStep::Model);
        }
        Err(ClientError::Unauthorized | ClientError::Rejected(401)) => {
            step.set(SetupStep::Initialization);
            error.set(Some("That setup code didn't work. Try again.".into()));
        }
        Err(failure) => error.set(Some(setup_error(failure))),
    }
}

#[component]
fn SetupFeedback(message: String) -> Element {
    rsx! { p { class: "mt-4 text-xs text-kanto-danger", role: "alert", "{message}" } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_failure_renders_safely_without_clearing_entered_fields() {
        fn form() -> Element {
            let username = use_signal(|| "alice".to_owned());
            let password = use_signal(|| "keep this password".to_owned());
            let repeat = use_signal(|| "keep this password".to_owned());
            let token = use_signal(|| "keep this code".to_owned());
            let step = use_signal(|| SetupStep::Administrator);
            let error = use_signal(|| None::<String>);
            use_hook(move || {
                finish_setup(
                    Err(ClientError::Refused {
                        status: 422,
                        message: "private server sentinel".into(),
                    }),
                    error,
                    [password, repeat, token],
                    step,
                )
            });
            assert_eq!(repeat(), password());
            assert_eq!(token(), "keep this code");
            assert!(step() == SetupStep::Administrator);
            assert_eq!(
                error().as_deref(),
                Some("Couldn't set up. Check your details and try again.")
            );
            rsx! {
                Input { value: username() }
                Input { r#type: "password", value: password() }
                SetupFeedback { message: error().unwrap() }
            }
        }
        let mut dom = VirtualDom::new(form);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(
            html.contains("set up. Check your details and try again."),
            "{html}"
        );
        assert!(!html.contains("private server sentinel"));
        assert!(html.contains("alice") && html.contains("keep this password"));
        assert_eq!(html.matches("role=\"alert\"").count(), 1);
    }
}
