//! Desktop menu presentation; attachment feature retains acquisition and custody.
use super::*;
use crate::features::conversations::composer::layout::ComposerLayout;

#[component]
pub(super) fn UploadMenu(app: Signal<AppState>) -> Element {
    let mut open = use_signal(|| false);
    let media = try_consume_context::<crate::features::media_interaction::ForegroundMedia>();
    let voice = try_consume_context::<crate::features::voice_call::VoiceCall>();
    let mut trigger = use_signal(|| None::<MountedEvent>);
    let mut menu = use_signal(|| None::<MountedEvent>);
    let mut placement = use_signal(|| (false, 240.0, 280.0));
    let viewport = try_use_context::<crate::platform::viewport::Viewport>();
    let appearance = try_use_context::<crate::features::appearance::Appearance>();
    let geometry = try_use_context::<ComposerLayout>();
    let _measurement = use_resource(move || {
        let active = open();
        let anchor = trigger();
        let menu = menu();
        let _ = geometry.map(|layout| (layout.revision)());
        let size = viewport.map(|v| (v.0)()).unwrap_or((1200.0, 800.0));
        let scale = appearance.map(|a| (a.scale)()).unwrap_or(1.0);
        async move {
            if !active {
                return;
            }
            let Some(anchor) = anchor else { return };
            let Ok(rect) = anchor.get_client_rect().await else {
                return;
            };
            let natural = match menu {
                Some(menu) => menu
                    .get_scroll_size()
                    .await
                    .ok()
                    .map(|size| size.height)
                    .unwrap_or(112.0),
                None => 112.0,
            };
            let next = file_menu_placement(
                rect.origin.y / scale,
                (rect.origin.y + rect.size.height) / scale,
                rect.origin.x / scale,
                size.0,
                size.1,
                natural,
            );
            if *placement.peek() != next {
                placement.set(next);
            }
        }
    });
    let scope = {
        let state = app.read();
        (
            state.auth.binding.clone(),
            state.chat.selected_chat,
            state.chat.attachment_epoch,
            state.chat.loading_chat,
        )
    };
    use_effect(use_reactive!(|scope| {
        let _ = &scope;
        if *open.peek() {
            open.set(false);
        }
    }));
    let (upward, room, width) = placement();
    rsx! {
        Div { class: "composer-files text-xs", inert: if app.read().chat.loading_chat { Some("true") } else { None },
            onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape && open() {
                event.prevent_default(); event.stop_propagation(); open.set(false); restore_mounted_focus(trigger());
            },
            Button { id: "desktop-add-files", class: "composer-add hover:bg-kanto-hover", r#type: "button",
                aria_label: "Add files", title: "Add files", aria_haspopup: "dialog", aria_expanded: open(),
                onmounted: move |node| trigger.set(Some(node)), onclick: move |_| open.toggle(),
                crate::components::shared::icons::IconPlus {}
            }
            if open() {
                Button { class: "composer-context-dismiss fixed inset-0 z-[80] border-0 bg-transparent", r#type: "button", tabindex: "-1", aria_hidden: "true", aria_label: "Close file menu",
                    onclick: move |_| { open.set(false); restore_mounted_focus(trigger()); },
                }
                Div { class: "composer-popover", role: "dialog", aria_label: "Composer files", aria_modal: "true",
                    "data-upward": upward.to_string(), style: "--file-menu-room:{room}px;--file-menu-width:{width}px",
                    onmounted: move |node| menu.set(Some(node)),
                    crate::features::attachments::FilePicker { app, class: "composer-menu-row hover:bg-kanto-hover focus-within:outline-2 focus-within:outline-kanto-accent",
                        onpick: move |_| { open.set(false); restore_mounted_focus(trigger()); },
                        crate::components::shared::icons::IconPlus {} "Upload files…"
                    }
                    Button { class: "composer-menu-row hover:bg-kanto-hover", r#type: "button",
                        onclick: move |_| { open.set(false); crate::features::attachments::open_library(app); },
                        crate::components::shared::icons::MatchIcon { name: "folder" } "Saved files"
                    }
                    if voice.is_some() {
                        Button { class: "composer-menu-row hover:bg-kanto-hover", r#type: "button",
                            onclick: move |_| { open.set(false); crate::features::voice_call::open_from_drawer(app); },
                            "Call"
                        }
                    }
                    if let Some(media) = media {
                        crate::features::media_interaction::DictationMic {
                            app, media, class: "composer-menu-row hover:bg-kanto-hover".to_string(),
                            on_insert: move |dictation| crate::features::conversations::composer::dictation::insert(app, dictation),
                        }
                    }
                }
            }
        }
    }
}

fn file_menu_placement(
    top: f64,
    bottom: f64,
    left: f64,
    width: f64,
    height: f64,
    natural: f64,
) -> (bool, f64, f64) {
    let below = (height - bottom - 16.0).max(0.0);
    let above = (top - 16.0).max(0.0);
    let upward = below < natural && above > below;
    (
        upward,
        if upward { above } else { below }.min(520.0),
        (width - left - 16.0).clamp(0.0, 280.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_actions_open_below_until_their_actual_height_does_not_fit() {
        assert_eq!(
            file_menu_placement(500.0, 536.0, 600.0, 1280.0, 800.0, 112.0),
            (false, 248.0, 280.0)
        );
        assert_eq!(
            file_menu_placement(700.0, 736.0, 600.0, 1280.0, 800.0, 112.0),
            (true, 520.0, 280.0)
        );
        assert_eq!(
            file_menu_placement(500.0, 536.0, 600.0, 800.0, 800.0, 112.0),
            (false, 248.0, 184.0)
        );
    }
}
