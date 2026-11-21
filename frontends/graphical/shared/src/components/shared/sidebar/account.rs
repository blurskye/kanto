//! Shared account chrome. Root-layer presentation escapes clipped/transformed
//! rails; machine actions retain their native authority and draft switch guard.
use super::*;
use crate::components::shared::icons::{IconChevronDown, IconSettings};
use crate::primitives::motion::Rect;
use kanto_contracts::identity::SessionBinding;

#[derive(Clone, PartialEq)]
enum Surface {
    Menu {
        anchor: Rect,
        on_settings: EventHandler<()>,
    },
    Machines {
        mobile: bool,
        /// The wide layout's popup sits above this control (the machine row).
        anchor: Option<Rect>,
    },
}
#[derive(Clone, PartialEq)]
struct Request {
    owner: ScopeId,
    binding: Option<SessionBinding>,
    surface: Surface,
}
#[derive(Clone, Copy)]
struct AccountSurfaces(Signal<Option<Request>>);

pub(crate) fn provide() {
    use_context_provider(|| AccountSurfaces(Signal::new(None)));
}

fn display_name(saved: Option<String>, username: Option<String>, native: bool) -> String {
    saved
        .filter(|name| !name.trim().is_empty())
        .or_else(|| {
            (!native)
                .then_some(username)
                .flatten()
                .filter(|name| !name.trim().is_empty())
        })
        .unwrap_or_else(|| if native { "This device" } else { "Account" }.into())
}
fn account_name(app: Signal<crate::models::AppState>) -> String {
    display_name(
        crate::features::identity::device_name(),
        app.read().auth.username.clone(),
        try_consume_context::<crate::models::AppPlatform>()
            .is_some_and(|p| p != crate::models::AppPlatform::Web),
    )
}

#[component]
pub(crate) fn AccountMenu(
    on_settings: EventHandler<()>,
    #[props(default)] mobile: bool,
    #[props(default)] navigation: bool,
    #[props(default = true)] active: bool,
) -> Element {
    let app = use_context::<Signal<crate::models::AppState>>();
    // Compact layout is not a phone identity. A narrow desktop still opens its
    // ordinary machine dialog, not the phone account menu/sheet flow.
    let mobile = mobile
        && try_consume_context::<crate::models::AppPlatform>()
            != Some(crate::models::AppPlatform::Desktop);
    let username = account_name(app);
    let surfaces = try_consume_context::<AccountSurfaces>();
    let owner = dioxus::core::current_scope_id();
    let mut opening = use_signal(crate::features::draft::Edit::default);
    let binding = app.read().auth.binding.clone();
    use_effect(use_reactive!(|(active, binding)| {
        if !active {
            opening.set(Default::default());
        }
        if let Some(mut surfaces) = surfaces {
            if surfaces
                .0
                .peek()
                .as_ref()
                .is_some_and(|r| r.owner == owner && (!active || r.binding != binding))
            {
                surfaces.0.set(None);
            }
        }
    }));
    use_drop(move || {
        if let Some(mut surfaces) = surfaces {
            if surfaces
                .0
                .try_peek()
                .is_ok_and(|r| r.as_ref().is_some_and(|r| r.owner == owner))
            {
                surfaces.0.set(None);
            }
        }
    });
    let expanded = surfaces.is_some_and(|s| s.0.read().as_ref().is_some_and(|r| r.owner == owner));
    // Scoped important minima preserve the exact phone footer geometry against
    // the shared drawer's generic, scale-aware button hit-target selectors.
    rsx! {
        Div { class: "account-footer relative flex items-center gap-[8px] bg-transparent data-[phone=true]:justify-between", "data-phone": mobile.to_string(), "data-navigation": navigation.to_string(),
            Button {
                id: "account-profile", class: if mobile { "account-trigger grid h-[48px] min-h-[48px]! w-[48px] min-w-[48px]! flex-[0_0_48px] cursor-pointer place-items-center rounded-full border-0 bg-kanto-raised p-[4px] text-[13px] text-kanto-primary hover:bg-kanto-selected focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-kanto-accent" } else { "account-trigger flex min-h-[44px] min-w-0 flex-1 cursor-pointer items-center gap-[8px] rounded-[8px] border-0 bg-transparent p-[8px] text-left text-[13px] text-kanto-primary hover:bg-kanto-hover focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-kanto-accent max-[760px]:min-h-[max(44px,calc(44px/var(--ui-scale,1)))] [@media(pointer:coarse)]:min-h-[max(44px,calc(44px/var(--ui-scale,1)))]" }, r#type: "button",
                title: "Account and machines", aria_label: if navigation { "Choose a machine".to_owned() } else { format!("Account: {username}") },
                aria_haspopup: "dialog", aria_expanded: expanded,
                aria_controls: if mobile && !navigation { "account-menu" } else { "machine-picker" },
                disabled: !active || surfaces.is_none(),
                onclick: move |_| {
                    let Some(mut surfaces) = surfaces else { return; };
                    opening.set(Default::default());
                    if expanded { surfaces.0.set(None); return; }
                    let binding = app.peek().auth.binding.clone();
                    let generation = opening.peek().clone();
                    let source = crate::features::run_view::capture(app);
                    let focus = crate::primitives::focus::current();
                    if !mobile || navigation {
                        surfaces.0.set(Some(Request { owner, binding, surface: Surface::Machines { mobile, anchor: None } }));
                        return;
                    }
                    spawn(async move {
                        let Some(anchor) = focus.rect("account-profile").await else { return; };
                        if source.current() && opening.try_peek().is_ok_and(|edit| *edit == generation) {
                            surfaces.0.set(Some(Request { owner, binding, surface: Surface::Menu { anchor, on_settings } }));
                        }
                    });
                },
                if navigation { crate::components::shared::icons::MatchIcon { name: "monitor" } }
                else { AccountAvatar { username: username.clone(), class: if mobile { "size-[40px] text-[12px]" } else { "size-[30px] text-[11px]" } } }
                span { class: if mobile && !navigation { "account-label hidden min-w-0 flex-1 truncate" } else { "account-label min-w-0 flex-1 truncate" },
                    if navigation { if app.read().machine_name.is_empty() { "Machine" } else { "{app.read().machine_name}" } } else { "{username}" }
                }
            }
            if !navigation { Button { id: "account-settings", class: if mobile { "account-settings-button grid h-[48px] min-h-[48px]! w-[48px] min-w-[48px]! flex-[0_0_48px] cursor-pointer place-items-center rounded-full border-0 bg-kanto-raised p-[4px] text-kanto-secondary hover:bg-kanto-selected hover:text-kanto-primary focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-kanto-primary [&_svg]:size-[22px]" } else { "account-settings-button grid size-[44px] shrink-0 cursor-pointer place-items-center rounded-full border-0 bg-transparent text-kanto-secondary hover:bg-kanto-hover hover:text-kanto-primary focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-kanto-primary [&_svg]:size-[20px]" }, r#type: "button", aria_label: "Settings",
                title: crate::features::shortcuts::hint(kanto_frontend_shared::commands::shortcuts::ShortcutAction::OpenSettings, "Settings"),
                disabled: !active,
                onclick: move |_| {
                    opening.set(Default::default());
                    if let Some(mut surfaces) = surfaces { surfaces.0.set(None); }
                    on_settings.call(());
                }, IconSettings {}
            } }
        }
    }
}

/// The sidebar's machine row: the machine this window works on. The wide
/// layout opens the machine menu above it; a narrow window opens the machine
/// dialog. An offline glyph shows only while the machine cannot be reached.
/// `phone`: the drawer's touch-sized row, which says "Offline" in words and
/// opens the phone's machine sheet.
#[component]
pub(crate) fn MachineRow(#[props(default)] phone: bool) -> Element {
    let app = use_context::<Signal<crate::models::AppState>>();
    let surfaces = try_consume_context::<AccountSurfaces>();
    let owner = dioxus::core::current_scope_id();
    let mut opening = use_signal(crate::features::draft::Edit::default);
    use_drop(move || {
        if let Some(mut surfaces) = surfaces {
            if surfaces
                .0
                .try_peek()
                .is_ok_and(|r| r.as_ref().is_some_and(|r| r.owner == owner))
            {
                surfaces.0.set(None);
            }
        }
    });
    let wide = crate::routes::use_wide_layout() && !phone;
    // A narrow desktop window is not a phone: it keeps the machine dialog.
    let sheet = phone
        && try_consume_context::<crate::models::AppPlatform>()
            != Some(crate::models::AppPlatform::Desktop);
    let expanded = surfaces.is_some_and(|s| s.0.read().as_ref().is_some_and(|r| r.owner == owner));
    let offline = try_consume_context::<crate::features::bootstrap::notice::RefreshStatus>()
        .is_some_and(|status| status.error.read().is_some());
    let name = machine_label(&app.read().machine_name);
    let icon = if crate::features::machines::remote_selected() {
        "monitor"
    } else {
        "laptop"
    };
    rsx! {
        Button { id: "sidebar-machine", class: if phone { "phone-machine" } else { "sidebar-machine" }, r#type: "button",
            aria_haspopup: if wide { "menu" } else { "dialog" }, aria_expanded: expanded,
            aria_controls: "machine-picker", aria_label: "Machine: {name}",
            disabled: surfaces.is_none(),
            onclick: move |_| {
                let Some(mut surfaces) = surfaces else { return; };
                opening.set(Default::default());
                if expanded { surfaces.0.set(None); return; }
                let binding = app.peek().auth.binding.clone();
                if !wide {
                    surfaces.0.set(Some(Request { owner, binding, surface: Surface::Machines { mobile: sheet, anchor: None } }));
                    return;
                }
                let generation = opening.peek().clone();
                let source = crate::features::run_view::capture(app);
                let focus = crate::primitives::focus::current();
                spawn(async move {
                    let Some(anchor) = focus.rect("sidebar-machine").await else { return; };
                    if source.current() && opening.try_peek().is_ok_and(|edit| *edit == generation) {
                        surfaces.0.set(Some(Request { owner, binding, surface: Surface::Machines { mobile: false, anchor: Some(anchor) } }));
                    }
                });
            },
            crate::components::desktop::sidebar::icons::Icon { name: icon }
            span { class: "ellipsis", "{name}" }
            if offline {
                if phone { small { "Offline" } }
                else { span { class: "status-glyph", "data-state": "attention", role: "img", aria_label: "Offline" } }
            }
            crate::components::desktop::sidebar::icons::Icon { name: "updown" }
        }
    }
}

/// The machine's saved name, or a plain fallback before it loads.
fn machine_label(name: &str) -> String {
    if name.trim().is_empty() {
        "This machine".into()
    } else {
        name.to_owned()
    }
}

/// Composed beside the profile editor at its existing root-layer host.
#[component]
pub(crate) fn AccountHost(app: Signal<crate::models::AppState>) -> Element {
    let Some(mut surfaces) = try_consume_context::<AccountSurfaces>() else {
        return rsx! {};
    };
    let request = (surfaces.0)();
    let binding = app.read().auth.binding.clone();
    use_effect(use_reactive!(|binding| {
        if surfaces
            .0
            .peek()
            .as_ref()
            .is_some_and(|r| r.binding != binding)
        {
            surfaces.0.set(None);
        }
    }));
    let request = request.filter(|r| r.binding == app.peek().auth.binding);
    rsx! {
        crate::primitives::motion::Presented { open: request.is_some(),
            if let Some(request) = request { AccountSurface { app, request } }
        }
    }
}

#[component]
fn AccountSurface(app: Signal<crate::models::AppState>, request: Request) -> Element {
    let mut surfaces = use_context::<AccountSurfaces>();
    crate::features::back::use_back_handler(move || {
        if surfaces.0.peek().is_none() {
            return false;
        }
        surfaces.0.set(None);
        true
    });
    let username = account_name(app);
    match request.surface.clone() {
        Surface::Menu {
            anchor,
            on_settings,
        } => rsx! {
            PhoneAccountPopup { username, anchor,
                on_machines: move |_| surfaces.0.set(Some(Request { surface: Surface::Machines { mobile: true, anchor: None }, ..request.clone() })),
                on_profile: move |_| { surfaces.0.set(None); crate::features::identity::edit_device_profile(); },
                on_settings: move |_| { surfaces.0.set(None); on_settings.call(()); },
                on_close: move |_| surfaces.0.set(None),
            }
        },
        Surface::Machines {
            mobile: false,
            anchor: Some(anchor),
        } => rsx! {
            MachinePopup { anchor, on_close: move |_| surfaces.0.set(None) }
        },
        Surface::Machines { mobile, .. } => rsx! {
            Div { class: "account-machine-layer fixed inset-0 z-[6900]", "data-phone": mobile.to_string(),
                Button { class: "account-machine-backdrop absolute inset-0 size-full cursor-default border-0 bg-[var(--kanto-scrim)]", r#type: "button", tabindex: "-1", aria_hidden: "true",
                    aria_label: "Close machine picker", onclick: move |_| surfaces.0.set(None) }
                Div { id: "machine-picker", class: "account-machine-surface absolute m-auto box-border h-fit overflow-auto rounded-[16px] border border-kanto-border bg-kanto-raised p-[16px] text-kanto-primary", role: "dialog", tabindex: "-1", aria_label: "Choose a machine", aria_modal: "true",
                    onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape && !event.is_composing() {
                        event.prevent_default(); event.stop_propagation(); surfaces.0.set(None);
                    },
                    Div { class: "account-menu-header mx-[8px] mb-[4px] flex min-h-[34px] items-center gap-[8px] border-b border-kanto-border pb-[8px] pt-[4px] text-[13px]",
                        AccountAvatar { username: username.clone() }
                        span { class: "min-w-0 flex-1 truncate", title: username.clone(), "{username}" }
                        Button { class: "account-settings-button grid size-[44px] shrink-0 cursor-pointer place-items-center rounded-full border-0 bg-transparent text-kanto-secondary hover:bg-kanto-hover hover:text-kanto-primary focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-kanto-primary [&_svg]:size-[20px]", aria_label: "Close machine picker", autofocus: true,
                            onclick: move |_| surfaces.0.set(None), IconChevronDown {} }
                    }
                    crate::features::machines::MachinesPanel {}
                    {sign_out()}
                }
            }
        },
    }
}

/// The wide layout's machine menu: a popover above the machine row, the
/// machines first and their actions after a hairline. No title or close button.
#[component]
fn MachinePopup(anchor: Rect, on_close: EventHandler<()>) -> Element {
    let viewport = try_consume_context::<crate::platform::viewport::Viewport>();
    let appearance = try_consume_context::<crate::features::appearance::Appearance>();
    let dimensions = viewport.map(|v| v.0()).unwrap_or((1280.0, 800.0));
    let scale = appearance.map(|a| (a.scale)()).unwrap_or(1.0);
    rsx! {
        Div { class: "account-machine-layer fixed inset-0 z-[6900]", "data-phone": "false",
            Button { class: "account-machine-dismiss absolute inset-0 size-full cursor-default border-0 bg-transparent", r#type: "button", tabindex: "-1", aria_hidden: "true",
                aria_label: "Close machine menu", onclick: move |_| on_close.call(()) }
            Div { id: "machine-picker", class: "machine-popup", role: "menu", tabindex: "-1", aria_label: "Machines",
                style: popup_style(anchor, dimensions, scale),
                onmounted: move |event: MountedEvent| async move { let _ = event.set_focus(true).await; },
                onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape && !event.is_composing() {
                    event.prevent_default(); event.stop_propagation(); on_close.call(());
                },
                crate::features::machines::MachinesPanel { menu: true, on_close }
                Div { class: "popup-separator", role: "separator" }
                {sign_out()}
            }
        }
    }
}

/// Above the anchor, as wide as it (at least 220px), clamped to the window.
fn popup_style(anchor: Rect, viewport: (f64, f64), scale: f64) -> String {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let width = (anchor.w / scale)
        .max(220.0)
        .min((viewport.0 - 16.0).max(0.0));
    let left = (anchor.x / scale).clamp(8.0, (viewport.0 - width - 8.0).max(8.0));
    let top = anchor.y / scale;
    let bottom = (viewport.1 - top + 4.0).max(8.0);
    let room = (top - 12.0).max(0.0);
    format!("left:{left}px;bottom:{bottom}px;width:{width}px;max-height:{room}px")
}

// DOM rectangles are physical; viewport dimensions are already UI-scale logical.
fn menu_style(anchor: Rect, viewport: (f64, f64), scale: f64) -> String {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let width = 280.0_f64.min((viewport.0 - 16.0).max(0.0));
    let left = (anchor.x / scale).clamp(8.0, (viewport.0 - width - 8.0).max(8.0));
    let above = anchor.y / scale - 8.0;
    let available = (viewport.1 - 16.0).max(0.0);
    let above_room = (above - 8.0).clamp(0.0, available);
    let below_top = ((anchor.y + anchor.h) / scale + 8.0).max(8.0);
    let below_room = (viewport.1 - below_top - 8.0).clamp(0.0, available);
    if above_room >= 144.0 || above_room >= below_room {
        let bottom = (viewport.1 - above).clamp(8.0, (viewport.1 - 8.0).max(8.0));
        format!("left:{left}px;width:{width}px;bottom:{bottom}px;max-height:{above_room}px")
    } else {
        format!("left:{left}px;width:{width}px;top:{below_top}px;max-height:{below_room}px")
    }
}

#[component]
fn PhoneAccountPopup(
    username: String,
    anchor: Rect,
    on_machines: EventHandler<()>,
    on_profile: EventHandler<()>,
    on_settings: EventHandler<()>,
    on_close: EventHandler<()>,
) -> Element {
    let viewport = try_consume_context::<crate::platform::viewport::Viewport>();
    let appearance = try_consume_context::<crate::features::appearance::Appearance>();
    let dimensions = viewport.map(|v| v.0()).unwrap_or((390.0, 800.0));
    let scale = appearance.map(|a| (a.scale)()).unwrap_or(1.0);
    let mut live_anchor = use_signal(|| anchor);
    let focus = crate::primitives::focus::current();
    use_resource(use_reactive!(|(dimensions, scale)| {
        let focus = focus.clone();
        async move {
            // Typed geometry follows rotation/zoom; unloading this popup cancels
            // its resource so an older query cannot position a reopened menu.
            let _ = (dimensions, scale);
            if let Some(rect) = focus.rect("account-profile").await {
                if let Ok(mut current) = live_anchor.try_write() {
                    *current = rect;
                }
            }
        }
    }));
    let style = menu_style(live_anchor(), dimensions, scale);
    rsx! {
        Div { class: "phone-account-layer mobile-sheet fixed inset-0 z-[6900]",
            Button { class: "account-dismiss absolute inset-0 size-full cursor-default border-0 bg-transparent active:bg-transparent", r#type: "button", tabindex: "-1", aria_hidden: "true",
                aria_label: "Close account menu", onclick: move |_| on_close.call(()) }
            Div { id: "account-menu", class: "phone-account-menu absolute box-border overflow-auto rounded-[20px] border border-kanto-border bg-kanto-raised p-[8px] text-kanto-primary shadow-[0_8px_24px_rgb(0_0_0_/_0.12)]", style, role: "dialog", tabindex: "-1", aria_label: "Account", aria_modal: "true",
                onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape && !event.is_composing() {
                    event.prevent_default(); event.stop_propagation(); on_close.call(());
                },
                Div { class: "account-menu-header mx-[8px] mb-[4px] flex min-h-[44px] items-center gap-[8px] border-b border-kanto-border px-[2px] pb-[12px] pt-[8px] text-[13px]",
                    AccountAvatar { username: username.clone(), class: "size-[32px] text-[12px]" }
                    span { class: "min-w-0 flex-1 truncate", title: username.clone(), "{username}" }
                }
                Button { class: "account-menu-item", autofocus: true, onclick: move |_| on_machines.call(()),
                    crate::features::settings_controls::SettingsMenuIcon { name: "server" } span { "Machines" }
                }
                if crate::features::identity::device_profile_available() {
                    Button { class: "account-menu-item", onclick: move |_| on_profile.call(()),
                        MatchIcon { name: "new" } span { "Device profile" }
                    }
                }
                Button { class: "account-menu-item", onclick: move |_| on_settings.call(()), IconSettings {} span { "Settings" } }
                {sign_out()}
            }
        }
    }
}

#[component]
fn AccountAvatar(
    username: String,
    #[props(default = "size-[18px] text-[7px]".to_owned())] class: String,
) -> Element {
    // The same saved device-local projection feeds the footer and anchored
    // account menu. Authentication/account identifiers never supply its pixels.
    rsx! { span { class: "account-avatar grid shrink-0 place-items-center overflow-hidden rounded-full bg-kanto-switch font-medium leading-none text-kanto-primary {class}", aria_hidden: "true",
        crate::features::identity::DeviceImage { name: username, avatar: crate::features::identity::device_avatar() }
    } }
}

fn sign_out() -> Element {
    #[cfg(all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    ))]
    {
        rsx! { crate::native::NativeAccountButton {} }
    }
    #[cfg(target_arch = "wasm32")]
    {
        rsx! { crate::features::browser_identity::SignOut {} }
    }
    #[cfg(not(any(
        target_arch = "wasm32",
        all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )
    )))]
    {
        rsx! {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_label_wins_and_native_missing_profile_never_uses_an_account_id() {
        assert_eq!(
            display_name(Some("猫 手机".into()), Some("owner-id".into()), true),
            "猫 手机"
        );
        assert_eq!(
            display_name(None, Some("owner-id".into()), true),
            "This device"
        );
        assert_eq!(
            display_name(Some(" ".into()), Some("alice".into()), false),
            "alice"
        );
        assert_eq!(display_name(None, None, false), "Account");
    }

    #[test]
    fn anchored_menu_clamps_to_logical_viewport_and_flips_near_the_top() {
        let rect = Rect {
            x: 470.0,
            y: 900.0,
            w: 60.0,
            h: 60.0,
        };
        let style = menu_style(rect, (390.0, 800.0), 1.25);
        assert!(style.contains("left:102px"));
        assert!(style.contains("bottom:88px"));
        let style = menu_style(Rect { y: 12.0, ..rect }, (390.0, 800.0), 1.0);
        assert!(style.contains("top:80px"));
        assert!(!style.contains("bottom:"));
        let style = menu_style(rect, (390.0, 180.0), 1.25);
        assert!(style.contains("bottom:8px"));
        assert!(
            style.contains("max-height:164px"),
            "keyboard-sized viewport must bound the popup"
        );
    }

    #[test]
    fn phone_footer_and_anchored_menu_bind_the_same_saved_device_pixels() {
        fn fixture(avatar: String) -> Element {
            let app = use_signal(|| {
                let mut app = crate::models::AppState::default();
                app.auth.username = Some("principal-id-not-a-profile".into());
                app
            });
            use_context_provider(|| app);
            use_context_provider(|| crate::models::AppPlatform::Mobile);
            crate::features::identity::fixture_device(app, "My phone".into(), Some(avatar));
            rsx! {
                AccountMenu { mobile: true, on_settings: |_| {} }
                PhoneAccountPopup { username: account_name(app), anchor: Rect { x: 8.0, y: 700.0, w: 48.0, h: 48.0 },
                    on_machines: |_| {}, on_profile: |_| {}, on_settings: |_| {}, on_close: |_| {} }
            }
        }
        let avatar = crate::platform::avatar::svg(br#"<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128"><rect width="128" height="128" fill="red"/></svg>"#).unwrap();
        let mut dom = VirtualDom::new_with_props(fixture, avatar.clone());
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert_eq!(html.matches(&format!("src=\"{avatar}\"")).count(), 2);
        assert!(html.contains("Account: My phone"));
        assert!(html.contains("id=\"account-menu\""));
        assert!(html.contains("id=\"account-settings\""));
        assert!(!html.contains("principal-id-not-a-profile"));
    }

    #[test]
    fn wide_machine_menu_is_a_popover_above_the_row_without_a_title_or_close() {
        fn fixture() -> Element {
            let app = use_signal(crate::models::AppState::default);
            use_context_provider(|| app);
            rsx! { MachinePopup { anchor: Rect { x: 8.0, y: 760.0, w: 280.0, h: 28.0 }, on_close: |_| {} } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("class=\"machine-popup\""));
        assert!(html.contains("left:8px;bottom:44px;width:280px;max-height:748px"));
        assert!(html.contains("role=\"menuitemradio\""));
        assert!(html.contains("This machine"));
        assert!(
            html.contains("quota</button>"),
            "the usage row closes the menu"
        );
        assert!(!html.contains("account-menu-header"));
        assert!(!html.contains("Close machine picker"));
        assert!(!html.contains("Connected machines"));
    }

    #[test]
    fn footer_separates_profile_from_the_settings_action() {
        fn fixture(mobile: bool) -> Element {
            let app = use_signal(crate::models::AppState::default);
            use_context_provider(|| app);
            provide();
            rsx! { AccountMenu { mobile, on_settings: |_| {} } }
        }
        for mobile in [false, true] {
            let mut dom = VirtualDom::new_with_props(fixture, mobile);
            dom.rebuild_in_place();
            let html = dioxus::ssr::render(&dom);
            assert!(html.contains("id=\"account-profile\""));
            assert!(html.contains("id=\"account-settings\""));
            assert!(!html.contains("account-dropup"));
            assert!(!html.contains("owner-id"));
        }
    }
}
