//! Honest composer context presentation. A project directory is not a sandbox.
use super::{
    access::{self, Store},
    layout::{ComposerLayout, Slot},
    restore_mounted_focus,
};
use crate::{
    models::AppState,
    primitives::controls::{Button, Div},
};
use dioxus::prelude::*;
use kanto_contracts::runs::access::AccessScope;

const DEFAULT_TITLE: &str = "Choose what this chat may do.";

/// Only a failed explicit change belongs in the menu's action feedback.
fn access_notice(error: Option<&str>, has_store: bool) -> Option<&str> {
    error.filter(|_| has_store)
}

/// One plain line under each access level.
fn option_hint(scope: AccessScope) -> &'static str {
    match scope {
        AccessScope::ReadOnly => "Reads files. Changes nothing.",
        AccessScope::WorkspaceWrite => "Edits files, runs commands and uses the web.",
        AccessScope::AutoReview => {
            "Works anywhere on this computer. A reviewer agent blocks risky commands."
        }
        AccessScope::FullAccess => "Anything on this machine, without asking.",
    }
}

/// The wide menu's hint: short enough to sit on the name's line. The full
/// line is the row's tooltip.
fn short_hint(scope: AccessScope) -> &'static str {
    match scope {
        AccessScope::ReadOnly => "Changes nothing",
        AccessScope::WorkspaceWrite => "Edits, runs commands",
        AccessScope::AutoReview => "Checks risky commands",
        AccessScope::FullAccess => "Never asks",
    }
}

#[component]
pub(crate) fn AccessStatus(app: Signal<AppState>) -> Element {
    let mut open = use_signal(|| false);
    let mut trigger = use_signal(|| None::<MountedEvent>);
    let geometry = try_use_context::<ComposerLayout>();
    let store = try_use_context::<Store>();
    let state = app.read();
    let value = store
        .filter(|store| store.ready(&state))
        .map(|store| access::label(store.view(&state).0));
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
    let wide = crate::routes::use_wide_layout();
    let Some(value) = value else {
        return VNode::empty();
    };
    rsx! {
        Div { class: "composer-access relative min-w-0 flex-none",
            onresize: move |event: ResizeEvent| {
                if let (Some(geometry), Ok(size)) = (geometry, event.data().get_border_box_size()) {
                    geometry.measure(Some(Slot::Access), size.width);
                }
            },
            onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape && open() {
                event.prevent_default(); event.stop_propagation(); open.set(false);
                restore_mounted_focus(trigger());
            },
            Button {
                class: "composer-access-trigger inline-flex h-8 min-w-0 cursor-pointer items-center gap-1 rounded-md border-0 bg-transparent px-1.5 text-[12px] text-kanto-secondary [line-height:inherit] whitespace-nowrap hover:bg-kanto-hover focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-kanto-accent [&>svg]:size-3 [&>svg]:flex-none [&>svg]:text-kanto-muted", r#type: "button",
                aria_label: format!("Access: {value}"),
                aria_haspopup: "dialog", aria_expanded: open(),
                disabled: app.read().chat.loading_chat,
                title: DEFAULT_TITLE,
                onmounted: move |node| trigger.set(Some(node)),
                onclick: move |_| open.toggle(),
                if wide { crate::components::shared::icons::IconShield {} }
                span { class: "composer-access-label", "Access:" }
                span { "{value}" }
                crate::components::shared::icons::IconChevronDown {}
            }
            if open() {
                Button { class: "composer-context-dismiss fixed inset-0 z-[80] border-0 bg-transparent", r#type: "button", tabindex: "-1", aria_hidden: "true",
                    aria_label: "Close access details",
                    onclick: move |_| { open.set(false); restore_mounted_focus(trigger()); },
                }
                Div { class: "composer-access-menu absolute bottom-[calc(100%+6px)] left-0 z-[100] rounded-xl border border-kanto-border bg-kanto-panel p-1.5 text-kanto-primary", role: "dialog", aria_label: "Run access", aria_modal: "true",
                    AccessOptions { app, menu: wide, on_choose: move |_| { open.set(false); restore_mounted_focus(trigger()); } }
                }
            }
        }
    }
}

/// The same typed selection operation in desktop popup and phone nested page.
#[component]
pub(crate) fn AccessOptions(
    app: Signal<AppState>,
    #[props(default)] on_choose: Option<EventHandler<()>>,
    /// The wide layout's popup: icon, name and hint on one line, the check at the right.
    #[props(default)]
    menu: bool,
) -> Element {
    let store = try_use_context::<Store>();
    let state = app.read();
    let (selected, pending, error) =
        store
            .map(|store| store.view(&state))
            .unwrap_or((AccessScope::WorkspaceWrite, false, None));
    let ready = store.is_some_and(|store| store.ready(&state));
    let locked = state.chat.loading_chat
        || state.chat.conversation_pending
        || state.chat.draft_activity.composing
        || state.chat.pending_submission.is_some()
        || state.chat.pending_run_chat_id.is_some()
        || state.projects.pending.is_some();
    let notice = access_notice(error.as_deref(), store.is_some());
    let mut choosing = use_signal(|| false);
    let saved = ready && error.is_none();
    let new_chat = state.chat.selected_chat == 0;
    use_effect(use_reactive!(|(pending, saved)| {
        if choosing() && !pending {
            choosing.set(false);
            if saved {
                if let Some(on_choose) = on_choose {
                    on_choose.call(());
                }
            }
        }
    }));
    rsx! {
        Div { class: "composer-access-options", aria_busy: pending,
            for scope in [AccessScope::ReadOnly, AccessScope::WorkspaceWrite, AccessScope::AutoReview, AccessScope::FullAccess] {
                Button { class: "composer-access-option flex min-h-9 w-full items-center justify-between gap-2 rounded-lg border-0 bg-transparent px-2 py-1.5 text-left text-[13px] text-kanto-primary [line-height:inherit] aria-pressed:bg-kanto-selected enabled:hover:bg-kanto-hover aria-pressed:enabled:hover:bg-kanto-hover disabled:cursor-not-allowed disabled:text-kanto-muted focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-kanto-accent", r#type: "button", disabled: !ready || locked || pending,
                    aria_pressed: ready && scope == selected,
                    onclick: move |_| {
                        access::select(app, scope);
                        if let Some(on_choose) = on_choose {
                            if new_chat { on_choose.call(()); } else { choosing.set(true); }
                        }
                    },
                    if menu {
                        AccessIcon { scope }
                        span { class: "menu-label", title: option_hint(scope),
                            span { "{access::label(scope)}" }
                            small { "{short_hint(scope)}" }
                        }
                        if ready && scope == selected {
                            svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, view_box: "0 0 24 24", "aria-hidden": "true", path { d: "M20 6 9 17l-5-5" } }
                        }
                    } else {
                        span { class: "flex min-w-0 flex-1 items-center gap-3",
                            span { class: "shrink-0 [&_svg]:size-4", AccessIcon { scope } }
                            span { class: "min-w-0 [&>span]:block",
                                span { "{access::label(scope)}" }
                                span { class: "text-[11px] leading-4 text-kanto-muted", "{option_hint(scope)}" }
                            }
                        }
                        if ready && scope == selected { span { class: "text-[11px] text-kanto-muted", aria_hidden: "true", "✓" } }
                    }
                }
            }
            if let Some(notice) = notice {
                p { class: "m-2 text-xs leading-[18px] text-kanto-secondary [overflow-wrap:anywhere] [&[role=alert]]:text-kanto-danger", role: "alert", "{notice}" }
            }
        }
    }
}

/// Different glyphs for read, workspace, reviewed and full access.
#[component]
fn AccessIcon(scope: AccessScope) -> Element {
    let style = crate::components::shared::icons::OUTLINE_ICON_STYLE;
    match scope {
        AccessScope::ReadOnly => rsx! { svg { style, view_box: "0 0 24 24", "aria-hidden": "true",
            path { d: "M2.06 12.35a1 1 0 0 1 0-.7 10.75 10.75 0 0 1 19.88 0 1 1 0 0 1 0 .7 10.75 10.75 0 0 1-19.88 0" }
            circle { cx: "12", cy: "12", r: "3" }
        } },
        AccessScope::WorkspaceWrite => {
            rsx! { svg { style, view_box: "0 0 24 24", "aria-hidden": "true",
                path { d: "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z" }
            } }
        }
        AccessScope::AutoReview => {
            rsx! { svg { style, view_box: "0 0 24 24", "aria-hidden": "true",
                path { d: "M12 22s7-3 7-10V5l-7-3-7 3v7c0 7 7 10 7 10Zm-3-10 2 2 4-4" }
            } }
        }
        AccessScope::FullAccess => {
            rsx! { svg { style, view_box: "0 0 24 24", "aria-hidden": "true",
                rect { x: "2", y: "3", width: "20", height: "14", rx: "2" }
                path { d: "M8 21h8M12 17v4" }
            } }
        }
    }
}

#[component]
pub(crate) fn CheckoutStatus(#[props(default)] phone: bool) -> Element {
    rsx! {
        for label in ["Branch", "Worktree"] {
            Button {
                class: if phone { "composer-checkout-unavailable composer-checkout-phone" } else { "composer-checkout-unavailable" },
                r#type: "button", disabled: true,
                aria_label: "{label}: Auto, not available yet",
                title: "Chats can't choose a branch or worktree yet.",
                span { class: "composer-checkout-kind", "{label}:" }
                span { "Auto" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_store_omits_unconfirmed_access() {
        fn fixture() -> Element {
            let app = use_signal(AppState::default);
            rsx! { AccessStatus { app } CheckoutStatus {} }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(!html.contains("composer-access-trigger"));
        assert!(!html.contains("Access: Project only"));
        assert!(html.contains("Branch: Auto, not available yet"));
        assert!(html.contains("Worktree: Auto, not available yet"));
        assert!(!html.contains("main"));
        assert!(!html.contains("selected=true"));
    }

    #[test]
    fn each_access_level_has_one_plain_line_and_no_long_paragraph() {
        fn fixture() -> Element {
            let app = use_signal(AppState::default);
            access::provide();
            rsx! { AccessOptions { app } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Reads files. Changes nothing."));
        assert!(html.contains("Edits files, runs commands and uses the web."));
        assert!(html.contains("Anything on this machine, without asking."));
        assert!(html.contains(&format!(
            "<span>{}</span>",
            access::label(AccessScope::FullAccess)
        )));
        assert!(!html.contains("enforced by runtime admission"));
        assert!(!html.contains("role=\"status\""));
        assert!(!html.contains("Unavailable"));
        assert!(!html.contains("Wait for"));
        assert_eq!(html.matches("class=\"composer-access-option ").count(), 4);
    }

    #[test]
    fn the_wide_menu_keeps_each_hint_on_the_name_line() {
        fn fixture() -> Element {
            let app = use_signal(AppState::default);
            access::provide();
            rsx! { AccessOptions { app, menu: true } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains(&format!(
            "<span>{}</span>",
            access::label(AccessScope::FullAccess)
        )));
        for (short, full) in [
            ("Changes nothing", "Reads files. Changes nothing."),
            (
                "Edits, runs commands",
                "Edits files, runs commands and uses the web.",
            ),
            (
                "Checks risky commands",
                "Works anywhere on this computer. A reviewer agent blocks risky commands.",
            ),
            ("Never asks", "Anything on this machine, without asking."),
        ] {
            assert!(html.contains(&format!("<small>{short}</small>")), "{html}");
            assert!(html.contains(&format!("title=\"{full}\"")), "{html}");
        }
    }

    #[test]
    fn notice_only_when_access_cannot_be_chosen_or_failed() {
        assert_eq!(access_notice(None, true), None);
        assert_eq!(access_notice(None, false), None);
        assert_eq!(
            access_notice(Some("Save failed."), true),
            Some("Save failed.")
        );
    }

    // Clicks need the WebView renderer's serialized event feature, as in the other event tests.
    #[cfg(all(target_os = "linux", feature = "webview"))]
    #[test]
    fn choosing_an_access_level_closes_the_popup() {
        use dioxus::core::{AttributeValue, ElementId, Mutation};
        use dioxus::html::{PlatformEventData, SerializedMouseData};
        fn fixture() -> Element {
            let app = use_signal(AppState::default);
            access::provide();
            rsx! { AccessStatus { app } }
        }
        fn with_class(edits: &[Mutation], class: &str) -> Vec<ElementId> {
            edits
                .iter()
                .filter_map(|edit| match edit {
                    Mutation::SetAttribute {
                        name: "class",
                        value: AttributeValue::Text(value),
                        id,
                        ..
                    } if value.starts_with(class) => Some(*id),
                    _ => None,
                })
                .collect()
        }
        fn click(dom: &VirtualDom, id: ElementId) {
            dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
            let data: std::rc::Rc<dyn std::any::Any> = std::rc::Rc::new(PlatformEventData::new(
                Box::new(SerializedMouseData::default()),
            ));
            dom.runtime()
                .handle_event("click", Event::new(data, true), id);
        }
        let mut dom = VirtualDom::new(fixture);
        let first = dom.rebuild_to_vec();
        let trigger = with_class(&first.edits, "composer-access-trigger")[0];
        click(&dom, trigger);
        let opened = dom.render_immediate_to_vec();
        let options = with_class(&opened.edits, "composer-access-option ");
        assert_eq!(options.len(), 3);
        assert!(dioxus::ssr::render(&dom).contains("Run access"));
        click(&dom, options[2]);
        dom.render_immediate_to_vec();
        assert!(!dioxus::ssr::render(&dom).contains("Run access"));
    }
}
