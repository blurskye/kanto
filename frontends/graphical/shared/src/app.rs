use crate::primitives::controls::{Button, Div, Form, Header, Input, Main};
use dioxus::prelude::*;

#[cfg(target_arch = "wasm32")]
use crate::features::bootstrap::load_app_bootstrap;
#[cfg(not(target_arch = "wasm32"))]
use crate::features::bootstrap::load_server_bootstrap;
use crate::features::onboarding::FirstRunOnboarding;
use crate::routes::AppRoute;

#[cfg(test)]
use crate::features::bootstrap::AppBootstrap;
#[cfg(test)]
use crate::features::conversations::state::{
    chat_message_from_store, stored_tool_status, MessageRole,
};
use crate::models::AppPlatform;
use crate::models::AppState;
#[cfg(test)]
use kanto_contracts::conversations::sessions::StoredMessage;

#[component]
fn AppStylesheet() -> Element {
    #[cfg(all(target_os = "android", feature = "remote-client"))]
    {
        // The Android WebView does not resolve the `asset!` protocol, and the
        // `document::Style` path renders dynamic text empty on this renderer.
        // A plain style element in the document body always applies.
        return rsx! { style { dangerous_inner_html: crate::mobile::ANDROID_CSS } };
    }
    #[cfg(not(all(target_os = "android", feature = "remote-client")))]
    rsx! {
        document::Stylesheet { href: asset!("/assets/tailwind.css") }
        document::Stylesheet { href: asset!("/assets/settings-release.css") }
        crate::features::appearance::FontFaces {}
        // One look for every wide-layout menu, popover and picker.
        style { id: "kanto-desktop-surfaces", dangerous_inner_html: include_str!("components/desktop/surfaces.css") }
    }
}

#[component]
pub fn KantoBotApp(#[props(default = AppPlatform::Web)] platform: AppPlatform) -> Element {
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    crate::platform::android::window::provide();
    crate::features::authority_retirement::provide();
    crate::features::identity::maintain();
    let appearance = crate::features::appearance::provide();
    // Android's back gesture is answered by whatever surface is on top.
    let back = crate::features::back::provide();
    crate::features::back::listen(back);
    crate::features::shortcuts::provide();
    crate::platform::viewport::provide_viewport(appearance.scale);
    crate::platform::clipboard::provide();
    crate::features::errors::provide();
    let focus = crate::primitives::focus::provide();
    let pointer_focus = focus.clone();
    let initial_focus = focus.clone();
    // Focus rings show while moving with Tab and hide again after a click.
    let mut keyboard_nav = use_signal(|| false);
    // The phone layout keeps its own palette and type; every wide-layout rule
    // is scoped to `.kanto-app[data-phone=false]`.
    let layout = crate::routes::use_adaptive_layout();
    let phone =
        platform == AppPlatform::Mobile || layout() == crate::routes::AdaptiveLayout::Mobile;
    rsx! {
        document::Meta {
            name: "viewport",
            content: "width=device-width, initial-scale=1, viewport-fit=cover, interactive-widget=resizes-content",
        }
        // The app ships both palettes and picks one itself; declaring them keeps
        // WebView from algorithmic darkening and lets `prefers-color-scheme`
        // reach the boot script on Android.
        document::Meta { name: "color-scheme", content: "dark light" }
        AppStylesheet {}
        crate::features::appearance::AppearanceStyle {}
        Div { class: "kanto-app h-full w-full",
            id: "kanto-focus-root", tabindex: "-1", "data-phone": phone.to_string(),
            "data-focus-rings": if keyboard_nav() { "on" } else { "off" },
            onmounted: move |_| initial_focus.initial_focus(),
            onkeydown: move |event: KeyboardEvent| {
                if event.key() == Key::Tab && !keyboard_nav() {
                    keyboard_nav.set(true);
                }
                focus.dispatch(event)
            },
            onmousedown: move |_| {
                if keyboard_nav() {
                    keyboard_nav.set(false);
                }
                pointer_focus.invalidate()
            },
            AppEntry { platform }
            crate::features::errors::Host {}
        }
    }
}

#[component]
fn AppEntry(platform: AppPlatform) -> Element {
    let relay = use_context::<crate::features::authority_retirement::Relay>();
    let authority = use_hook(|| relay.capture());
    #[cfg(all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    ))]
    if platform == AppPlatform::Desktop {
        return rsx! { crate::native::NativeEntry {} };
    }
    #[cfg(all(target_os = "android", feature = "remote-client"))]
    if platform == AppPlatform::Mobile {
        return rsx! { crate::mobile::MobileEntry {} };
    }
    if platform == AppPlatform::Web {
        rsx! { WebEntry {} }
    } else {
        rsx! { AuthenticatedApp { platform, authority } }
    }
}

#[component]
fn WebEntry() -> Element {
    let relay = use_context::<crate::features::authority_retirement::Relay>();
    let authority = use_hook(|| relay.capture());
    let mounted = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(false)));
    #[cfg(not(target_arch = "wasm32"))]
    let endpoint = crate::features::session::current_endpoint();
    let mut status = use_server_future(move || {
        #[cfg(not(target_arch = "wasm32"))]
        let endpoint = endpoint.clone();
        async move {
            use kanto_client::identity::IdentityConnection;
            #[cfg(target_arch = "wasm32")]
            {
                kanto_client::browser::BrowserConnection::same_origin()?
                    .auth_status()
                    .await
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                endpoint?.auth_status().await
            }
        }
    })?;
    match status() {
        Some(Ok(status)) if mounted.get() || authority.current() => {
            mounted.set(true);
            rsx! { WebIdentity { status, authority } }
        }
        Some(Ok(_)) => {
            rsx! { Div { role: "alert", "Sign-in check was cancelled. Try again." } }
        }
        Some(Err(_)) => rsx! {
            Div { role: "alert",
                p { "Couldn't load sign-in details for this machine." }
                Button { r#type: "button", onclick: move |_| status.restart(), "Try again" }
            }
        },
        None => rsx! { p { role: "status", "Checking the machine…" } },
    }
}

#[component]
fn AuthenticatedApp(
    platform: AppPlatform,
    authority: crate::features::authority_retirement::Epoch,
    #[props(default)] binding: Option<kanto_contracts::identity::SessionBinding>,
) -> Element {
    #[cfg(not(target_arch = "wasm32"))]
    let endpoint = crate::features::session::current_endpoint();
    let bootstrap_authority = authority.clone();
    let bootstrap = use_server_future(move || {
        #[cfg(not(target_arch = "wasm32"))]
        let endpoint = endpoint.clone();
        let binding = binding.clone();
        let authority = bootstrap_authority.clone();
        async move {
            #[cfg(target_arch = "wasm32")]
            {
                load_app_bootstrap(binding, authority).await
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                load_server_bootstrap(endpoint, binding, authority).await
            }
        }
    })?;
    let (bootstrap, project_load_error) = bootstrap().unwrap_or_default();
    let mut initial_state = bootstrap.into_app_state();
    initial_state.ui.project_load_error = project_load_error;
    initial_state.chat.loading_chat = false;
    let app = use_signal(move || initial_state);
    rsx! { ApplicationRoot { app, platform, authority } }
}

#[component]
pub(crate) fn ApplicationRoot(
    app: Signal<AppState>,
    platform: AppPlatform,
    authority: crate::features::authority_retirement::Epoch,
) -> Element {
    // Refuse a late initial mount BEFORE installing feature effects. Once
    // admitted, a retired root remains mounted so its custody can be resolved.
    let admitted = use_hook(|| authority.current());
    if !admitted {
        return rsx! { Div { role: "alert", "The connection ended. Try again." } };
    }
    crate::features::authority_retirement::provide_root_authority(&authority);
    let focus = crate::primitives::focus::current();
    use_drop(move || focus.invalidate());
    use_context_provider(|| app);
    use_context_provider(|| platform);
    crate::features::session::provide();
    crate::features::browser::provide_recent();
    // One mounted original invocation owner for retained root operations.
    // Route disposal cannot replace it; root disposal invalidates its lifetime.
    let operations = crate::features::session::operations::use_owner();
    use_context_provider(|| operations);
    // Foreground media has one root owner. Features consume its context and this
    // runtime admission; nothing here starts a provider or voice loop of its own.
    let foreground_media = crate::features::media_interaction::provide();
    crate::features::voice_call::provide(foreground_media);
    let device = crate::features::device_preferences::provide(app);
    crate::features::settings::general_preferences::provide();
    crate::platform::clipboard::provide_preferences(device);
    use_context_provider(|| crate::features::device_preferences::DeviceConsumers {
        startup_machine: false,
        send_shortcut: true,
        tool_calls: true,
        thinking: true,
        codemode_calls: true,
        // SSR and hydration must render the same rows. Web owns clipboard
        // paste even though only the hydrated client handles the events.
        paste_attachments: platform == AppPlatform::Web,
        clipboard_copy: true,
    });
    let notifications = crate::features::notifications::provide();
    crate::features::update_metadata::provide_packaged(app);
    use_context_provider(crate::features::settings::release_panels);
    crate::features::developer::provide(app);
    #[cfg(target_arch = "wasm32")]
    {
        let endpoint = use_context::<crate::features::session::Connection>().endpoint;
        let origin = endpoint
            .as_ref()
            .map(|c| c.origin().to_owned())
            .unwrap_or_default();
        crate::features::goal::provide(endpoint, origin);
    }
    #[cfg(all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    ))]
    {
        let session = use_context::<crate::native::NativeSession>();
        crate::features::goal::provide_native(session.0.as_ref());
    }
    #[cfg(all(target_os = "android", feature = "remote-client"))]
    {
        let session = use_context::<crate::mobile::MobileSession>();
        crate::features::goal::provide_native(session.0.as_ref());
    }
    #[cfg(all(
        not(target_arch = "wasm32"),
        not(all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )),
        not(all(target_os = "android", feature = "remote-client"))
    ))]
    {
        let connection = consume_context::<crate::features::session::Connection>();
        crate::features::goal::provide(connection.endpoint, String::new());
    }
    crate::features::conversations::transcript::provide(app);
    crate::features::connections::provide();
    // Provided at the application root, not the chat route, so the resume path
    // also streams through the live signal.
    crate::features::live_run::provide();
    crate::components::shared::dropdown::mobile::provide();
    crate::features::identity::provide(app);
    crate::features::conversations::menu::provide(app);
    crate::features::conversations::composer::access::provide();
    crate::features::conversations::run::provide_access(app);
    crate::features::model_settings::provide();
    crate::features::workspace::provide(app);
    // Entry scopes cannot look down into these contexts. Publish the exact
    // physical owners and custody guard synchronously from their mounted root.
    let registration = crate::features::authority_retirement::register(
        &authority,
        app,
        notifications.clone(),
        device,
    );
    let baseline = use_hook(|| {
        std::rc::Rc::new(std::cell::RefCell::new(
            None::<crate::features::authority_retirement::Epoch>,
        ))
    });
    if registration.is_ok() && authority.current() && baseline.borrow().as_ref() != Some(&authority)
    {
        notifications.verified_baseline(&crate::features::run_view::capture(app));
        *baseline.borrow_mut() = Some(authority);
    }
    let registered = use_hook(|| registration.is_ok());
    if !registered {
        let reason = registration
            .as_ref()
            .err()
            .map(|refusal| refusal.message())
            .unwrap_or("The connection was refused. Reconnect to continue.");
        return rsx! { Div { role: "alert", "{reason}" } };
    }
    // The retained root owns the ONE existing reader, only after registration.
    // Settings never starts another feed; SSR never subscribes or dispatches.
    #[cfg(not(feature = "server"))]
    crate::features::notifications::follow(app, device);
    // Admission/actual-root registration precede even subscription effects.
    // SSR must not resume execution as a render effect.
    #[cfg(not(feature = "server"))]
    crate::features::run_view::provide(app);

    rsx! {
        if let Err(refusal) = registration { Div { role: "alert", "{refusal.message()}" } }
        Router::<AppRoute> {}
        crate::components::shared::dropdown::mobile::Host {}
        crate::features::identity::Host { app }
        crate::features::conversations::menu::Host {}
        crate::features::model_settings::ModelSettingsHost { app }
        crate::features::attachments::SavedFilesHost { app }
        crate::features::attachments::ImagePreviewHost { app }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_keeps_account_name_separate_from_identity_proof() {
        let state = AppBootstrap {
            principal_id: Some("opaque-user-id".into()),
            username: Some("alice".into()),
            ..Default::default()
        }
        .into_app_state();
        assert_eq!(state.auth.principal_id.as_deref(), Some("opaque-user-id"));
        assert_eq!(state.auth.username.as_deref(), Some("alice"));
        assert!(state.auth.binding.is_none());
    }

    #[test]
    fn durable_plan_requests_keep_their_ui_identity() {
        let message = chat_message_from_store(StoredMessage {
            steered: false,
            bot_id: None,
            attachments: Vec::new(),
            id: 7,
            chat_id: 3,
            role: "user".into(),
            content: "Inspect the project".into(),
            tool_name: None,
            tool_title: Some("Plan request".into()),
            tool_target: None,
            tool_success: None,
            provider_payload_json: None,
            tool_presentation_json: None,
        });
        assert_eq!(message.content, "Inspect the project");
        assert!(message.plan_request);
        assert!(message.role == MessageRole::User);
    }

    #[test]
    fn only_unauthorized_login_is_reported_as_incorrect_credentials() {
        use kanto_client::connection::ClientError;
        for error in [
            ClientError::Rejected(429),
            ClientError::Rejected(503),
            ClientError::Offline,
            ClientError::Refused {
                status: 500,
                message: "private server message".into(),
            },
        ] {
            let message = sign_in_error(error);
            assert_eq!(message, "Couldn't sign in. Try again.");
        }
        assert_eq!(
            sign_in_error(ClientError::Unauthorized),
            "Username or password is incorrect."
        );
    }

    #[test]
    fn durable_tool_failures_keep_accessible_lifecycle_truth() {
        assert_eq!(
            stored_tool_status(false, "File not found: cancel.rs."),
            crate::features::conversations::state::ToolStatus::Failed
        );
        assert_eq!(
            stored_tool_status(false, "File not found: interrupt.rs."),
            crate::features::conversations::state::ToolStatus::Failed
        );
        assert_eq!(
            stored_tool_status(false, "Command failed with exit code 2"),
            crate::features::conversations::state::ToolStatus::Failed
        );
        assert_eq!(
            stored_tool_status(true, "Completed"),
            crate::features::conversations::state::ToolStatus::Succeeded
        );
    }
}

#[component]
pub(crate) fn EnterScreen(
    on_authenticated: EventHandler<()>,
    #[props(default)] session_error: Option<String>,
) -> Element {
    let mut username = use_signal(String::new);
    let mut password = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| Option::<String>::None);
    let submit = EventHandler::new(move |()| {
        if busy() || username().trim().is_empty() || password().is_empty() {
            return;
        }
        busy.set(true);
        error.set(None);
        let username_value = username();
        let password_value = password();
        #[cfg(all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        ))]
        let operation = crate::native::authenticate(username_value, password_value);
        #[cfg(target_arch = "wasm32")]
        let operation = crate::features::browser_identity::login(username_value, password_value);
        #[cfg(all(
            target_os = "android",
            feature = "remote-client",
            not(feature = "server")
        ))]
        let operation = async move {
            // A paired Android device authenticates every request with the
            // device credential saved by `machines_client`; the shared password
            // screen is not part of that flow and must not adopt an unusable
            // cookie binding. The mobile shell verifies the device session via
            // `IrohConnection::verify_paired_device` before mounting features.
            let _ = (username_value, password_value);
            Err::<(), String>(
                "This device signs in by pairing with a machine; reopen the machine picker."
                    .to_owned(),
            )
        };
        #[cfg(all(
            not(target_arch = "wasm32"),
            not(all(
                target_os = "linux",
                feature = "desktop-client",
                not(feature = "server")
            )),
            not(all(
                target_os = "android",
                feature = "remote-client",
                not(feature = "server")
            ))
        ))]
        let operation = async move {
            let connection = crate::features::session::current_endpoint().map_err(sign_in_error)?;
            use kanto_client::identity::CookieIdentityConnection;
            connection
                .login(username_value, password_value)
                .await
                .map(|_| ())
                .map_err(sign_in_error)
        };
        spawn(async move {
            match operation.await {
                Ok(()) => {
                    password.set(String::new());
                    on_authenticated.call(());
                }
                Err(failure) => error.set(Some(failure)),
            }
            busy.set(false);
        });
    });

    rsx! {
        Div { class: "fixed inset-0 z-[100] grid min-h-[var(--kanto-viewport-height,_100dvh)] place-items-center overflow-y-auto bg-kanto-canvas p-5 font-sans text-kanto-primary",
            Div { class: "w-full max-w-[420px]",
                Main { class: "overflow-hidden rounded-xl border border-kanto-border bg-kanto-content",
                    Header { class: "space-y-1 px-5 pb-4 pt-5",
                        h1 { class: "m-0 text-2xl font-semibold tracking-[-0.025em] text-kanto-primary", "Welcome back" }
                        p { class: "m-0 text-sm leading-6 text-kanto-secondary", "Enter your credentials to sign in" }
                    }
                    Form {
                        class: "grid gap-3 px-5 pb-5",
                    onsubmit: move |event: FormEvent| {
                        event.prevent_default();
                        submit.call(());
                    },
                    if let Some(message) = session_error.as_ref() {
                        p { role: "alert", "{message}" }
                    }
                    if let Some(message) = error() {
                        Div { class: "rounded-lg border border-kanto-danger bg-kanto-raised px-3 py-2.5 text-sm text-kanto-danger", role: "alert", "{message}" }
                    }
                    label { class: "grid gap-2 text-sm font-medium text-kanto-primary",
                        span { "Username" }
                        Input {
                            class: "kanto-field",
                            autofocus: true,
                            autocomplete: "username",
                            placeholder: "username",
                            name: "username",
                            value: "{username}",
                            onmounted: move |event: MountedEvent| crate::platform::input::restore_value(event, username),
                            oninput: move |event: FormEvent| username.set(event.value()),
                            onchange: move |event: FormEvent| username.set(event.value()),
                        }
                    }
                    label { class: "grid gap-2 text-sm font-medium text-kanto-primary",
                        span { "Password" }
                        Input {
                            class: "kanto-field",
                            r#type: "password",
                            autocomplete: "current-password",
                            placeholder: "••••••••",
                            name: "password",
                            value: "{password}",
                            onmounted: move |event: MountedEvent| crate::platform::input::restore_value(event, password),
                            oninput: move |event: FormEvent| password.set(event.value()),
                            onchange: move |event: FormEvent| password.set(event.value()),
                        }
                    }
                    Button {
                        class: "kanto-button justify-self-end bg-kanto-primary text-kanto-inverse hover:enabled:opacity-90",
                        r#type: "submit",
                        onclick: move |event: MouseEvent| { event.prevent_default(); submit.call(()); },
                        disabled: busy() || username().trim().is_empty() || password().is_empty(),
                        if busy() { "Signing in…" } else { "Sign in" }
                    }
                }
            }
        }
    }
    }
}
#[component]
pub(crate) fn WebIdentity(
    status: kanto_contracts::identity::AuthStatus,
    authority: crate::features::authority_retirement::Epoch,
) -> Element {
    let setup_app = use_signal(AppState::default);
    let authenticated = use_signal(|| status.binding.clone());
    let mut setup = use_signal(|| status.setup_required);
    let identity_pending = use_signal(|| false);
    let identity_owner = dioxus::core::current_scope_id();
    let authority = use_signal(|| authority);
    use_context_provider(|| crate::features::browser_identity::Identity {
        runtime_id: status.runtime_id.clone(),
        binding: authenticated,
        pending: identity_pending,
        owner: identity_owner,
        authority,
    });

    if setup() {
        return rsx! {
            FirstRunOnboarding {
                app: setup_app,
                platform: AppPlatform::Web,
                on_complete: move |_| setup.set(false),
            }
        };
    }
    let binding = authenticated();
    if binding.is_none() {
        return rsx! { EnterScreen { on_authenticated: move |_| {} } };
    }
    let key = binding
        .as_ref()
        .map(|b| format!("{}:{}", b.runtime_id, b.session_id))
        .unwrap_or_default();
    let authority = authority();
    let key = format!("{key}:{}", authority.key());
    rsx! { AuthenticatedApp { key: "{key}", platform: AppPlatform::Web, binding, authority } }
}
// Used by platform sign-in branches and the login tests.
#[allow(dead_code)]
pub(crate) fn sign_in_error(error: kanto_client::connection::ClientError) -> String {
    match error {
        kanto_client::connection::ClientError::Unauthorized => {
            "Username or password is incorrect.".into()
        }
        _ => "Couldn't sign in. Try again.".into(),
    }
}

#[cfg(test)]
mod surface_tests {
    #[test]
    fn popover_rules_reach_the_wide_layout_only() {
        let css = include_str!("components/desktop/surfaces.css");
        let mut rules = 0;
        for rule in css.split('}') {
            let selector = rule
                .rsplit("*/")
                .next()
                .unwrap()
                .split('{')
                .next()
                .unwrap()
                .trim();
            if selector.is_empty() {
                continue;
            }
            rules += 1;
            for part in selector.split(",\n") {
                assert!(
                    part.trim_start()
                        .starts_with(".kanto-app[data-phone=false] "),
                    "{part}"
                );
            }
        }
        assert!(rules > 20);
        for value in [
            "var(--menu-radius)",
            "var(--line-strong)",
            "var(--panel)",
            "var(--row)",
        ] {
            assert!(css.contains(value), "{value}");
        }
        assert!(!css.contains('#'), "colours come from tokens");
    }
}
