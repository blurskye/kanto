//! Settings parts for cards and detail pages: sections of rows in a card, the one
//! switch, segmented choices, an action menu, and a list item opened as its
//! own page with a breadcrumb back to its list (`Bots / Kanto`).
//!
//! The wide layout uses the full kit. Compact settings share the card and control styles.
use super::catalog::DesktopPage;
use super::navigation::Navigation;
use crate::primitives::controls::{Button, Div, Input};
use dioxus::prelude::*;
use std::rc::Rc;

/// What the desktop shell shares with the pages it holds.
#[derive(Clone, Copy)]
pub(crate) struct DesktopSettingsState {
    pub(crate) navigation: Signal<Navigation>,
    /// The open detail page's title, for the header's breadcrumb.
    pub(crate) crumb: Signal<Option<(DesktopPage, String)>>,
    /// The row search last opened, so it can scroll into view and flash.
    pub(crate) target: Signal<Option<SearchTarget>>,
    /// A page opened from the detail page, as the crumb after it.
    pub(crate) sub: Signal<Option<SubCrumb>>,
}

/// The last crumb (`Bots / Kanto / Research channel`); its parent's crumb closes it.
#[derive(Clone)]
pub(crate) struct SubCrumb {
    pub(crate) title: String,
    pub(crate) close: EventHandler<()>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct SearchTarget {
    pub(crate) page: DesktopPage,
    pub(crate) title: &'static str,
    pub(crate) nonce: u64,
}

/// The page a part is mounted on. Each retained desktop page provides it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct PageScope(pub(crate) DesktopPage);

/// A list item opened as its own page: `settings/<page>/<id>`.
#[derive(Clone, Copy)]
pub(crate) struct Detail {
    page: Option<DesktopPage>,
    state: Option<DesktopSettingsState>,
    navigator: dioxus::router::Navigator,
}
impl Detail {
    /// The id of the item open on this page, if any.
    pub(crate) fn item(&self) -> Option<String> {
        let (page, state) = (self.page?, self.state?);
        let navigation = state.navigation.read();
        (navigation.page == page)
            .then(|| navigation.item.clone())
            .flatten()
    }
    pub(crate) fn open(&self, id: impl Into<String>) {
        if let Some(page) = self.page {
            self.navigator
                .push(crate::routes::AppRoute::SettingsDetail {
                    section: page.slug().into(),
                    item: id.into(),
                });
        }
    }
    /// Back to the list.
    pub(crate) fn close(&self) {
        if let Some(page) = self.page {
            self.navigator
                .push(crate::routes::AppRoute::SettingsSection {
                    section: page.slug().into(),
                });
        }
    }
}

pub(crate) fn use_detail() -> Detail {
    Detail {
        page: try_consume_context::<PageScope>().map(|scope| scope.0),
        state: try_consume_context::<DesktopSettingsState>(),
        navigator: use_navigator(),
    }
}

/// Lucide glyphs the settings pages draw, as single paths.
pub(crate) fn icon_path(name: &str) -> Option<&'static str> {
    Some(match name {
        "settings" => "M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915M9 12a3 3 0 1 0 6 0a3 3 0 1 0 -6 0",
        "chat" => "M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z",
        "panel" => "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-14a2 2 0 0 1 2 -2zM9 3v18",
        "bell" => "M10.268 21a2 2 0 0 0 3.464 0M3.262 15.326A1 1 0 0 0 4 17h16a1 1 0 0 0 .74-1.673C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8c0 4.499-1.411 5.956-2.738 7.326",
        "keyboard" => "M10 8h.01M12 12h.01M14 8h.01M16 12h.01M18 8h.01M6 8h.01M7 16h10M8 12h.01M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-16a2 2 0 0 1 -2 -2v-12a2 2 0 0 1 2 -2z",
        "plug" => "M12 22v-5M15 8V2M17 8a1 1 0 0 1 1 1v4a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V9a1 1 0 0 1 1-1zM9 8V2",
        "layers" => "M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83zM2 12a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 12M2 17a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 17",
        "bot" => "M12 8V4H8M6 8h12a2 2 0 0 1 2 2v8a2 2 0 0 1 -2 2h-12a2 2 0 0 1 -2 -2v-8a2 2 0 0 1 2 -2zM2 14h2M20 14h2M15 13v2M9 13v2",
        "messages" => "M16 10a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 14.286V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2zM20 9a2 2 0 0 1 2 2v10.286a.71.71 0 0 1-1.212.502l-2.202-2.202A2 2 0 0 0 17.172 19H10a2 2 0 0 1-2-2v-1",
        "brain" => "M12 18V5M15 13a4.17 4.17 0 0 1-3-4 4.17 4.17 0 0 1-3 4M17.598 6.5A3 3 0 1 0 12 5a3 3 0 1 0-5.598 1.5M17.997 5.125a4 4 0 0 1 2.526 5.77M18 18a4 4 0 0 0 2-7.464M19.967 17.483A4 4 0 1 1 12 18a4 4 0 1 1-7.967-.517M6 18a4 4 0 0 1-2-7.464M6.003 5.125a4 4 0 0 0-2.526 5.77",
        "image" => "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-14a2 2 0 0 1 2 -2zM7 9a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M21 15l-3.086-3.086a2 2 0 0 0-2.828 0L6 21",
        "chart" => "M12 16v5M16 14v7M20 10v11M22 3l-8.646 8.646a.5.5 0 0 1-.708 0L9.354 8.354a.5.5 0 0 0-.707 0L2 15M4 18v3M8 14v7",
        "wrench" => "M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.106-3.105c.32-.322.863-.22.983.218a6 6 0 0 1-8.259 7.057l-7.91 7.91a1 1 0 0 1-2.999-3l7.91-7.91a6 6 0 0 1 7.057-8.259c.438.12.54.662.219.984z",
        "puzzle" => "M15.39 4.39a1 1 0 0 0 1.68-.474 2.5 2.5 0 1 1 3.014 3.015 1 1 0 0 0-.474 1.68l1.683 1.682a2.414 2.414 0 0 1 0 3.414L19.61 15.39a1 1 0 0 1-1.68-.474 2.5 2.5 0 1 0-3.014 3.015 1 1 0 0 1 .474 1.68l-1.683 1.682a2.414 2.414 0 0 1-3.414 0L8.61 19.61a1 1 0 0 0-1.68.474 2.5 2.5 0 1 1-3.014-3.015 1 1 0 0 0 .474-1.68l-1.683-1.682a2.414 2.414 0 0 1 0-3.414L4.39 8.61a1 1 0 0 1 1.68.474 2.5 2.5 0 1 0 3.014-3.015 1 1 0 0 1-.474-1.68l1.683-1.682a2.414 2.414 0 0 1 3.414 0z",
        "book" => "M12 7v14M3 18a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h5a4 4 0 0 1 4 4 4 4 0 0 1 4-4h5a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1h-6a3 3 0 0 0-3 3 3 3 0 0 0-3-3z",
        "bolt" => "M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z",
        "terminal" => "M12 19h8M4 17l6-6-6-6",
        "window" => "M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-16a2 2 0 0 1 -2 -2v-12a2 2 0 0 1 2 -2zM10 4v4M2 8h20M6 4v4",
        "monitor" => "M4 3h16a2 2 0 0 1 2 2v10a2 2 0 0 1 -2 2h-16a2 2 0 0 1 -2 -2v-10a2 2 0 0 1 2 -2zM8 21L16 21M12 17L12 21",
        "folder" => "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z",
        "key" => "M2.586 17.414A2 2 0 0 0 2 18.828V21a1 1 0 0 0 1 1h3a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h1a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h.172a2 2 0 0 0 1.414-.586l.814-.814a6.5 6.5 0 1 0-4-4zM16 7.5a0.5 0.5 0 1 0 1 0a0.5 0.5 0 1 0 -1 0",
        "network" => "M17 16h4a1 1 0 0 1 1 1v4a1 1 0 0 1 -1 1h-4a1 1 0 0 1 -1 -1v-4a1 1 0 0 1 1 -1zM3 16h4a1 1 0 0 1 1 1v4a1 1 0 0 1 -1 1h-4a1 1 0 0 1 -1 -1v-4a1 1 0 0 1 1 -1zM10 2h4a1 1 0 0 1 1 1v4a1 1 0 0 1 -1 1h-4a1 1 0 0 1 -1 -1v-4a1 1 0 0 1 1 -1zM5 16v-3a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v3M12 12V8",
        "database" => "M3 5a9 3 0 1 0 18 0a9 3 0 1 0 -18 0M3 5V19A9 3 0 0 0 21 19V5M3 12A9 3 0 0 0 21 12",
        "search" => "M21 21l-4.34-4.34M3 11a8 8 0 1 0 16 0a8 8 0 1 0 -16 0",
        "back" => "M12 19l-7-7 7-7M19 12H5",
        "right" => "M9 18l6-6-6-6",
        "chevron" => "M6 9l6 6 6-6",
        "plus" => "M5 12h14M12 5v14",
        "x" => "M18 6 6 18M6 6l12 12",
        "download" => "M12 15V3M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5",
        "refresh" => "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5",
        "check" => "M20 6 9 17l-5-5",
        "calendar" => "M8 2v4M16 2v4M5 4h14a2 2 0 0 1 2 2v14a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-14a2 2 0 0 1 2 -2zM3 10h18",
        "external" => "M15 3h6v6M10 14 21 3M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6",
        "users" => "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M16 3.128a4 4 0 0 1 0 7.744M22 21v-2a4 4 0 0 0-3-3.87M5 7a4 4 0 1 0 8 0a4 4 0 1 0 -8 0",
        "send" => "M14.536 21.686a.5.5 0 0 0 .937-.024l6.5-19a.496.496 0 0 0-.635-.635l-19 6.5a.5.5 0 0 0-.024.937l7.93 3.18a2 2 0 0 1 1.112 1.11zM21.854 2.147l-10.94 10.939",
        "eye" => "M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0M9 12a3 3 0 1 0 6 0a3 3 0 1 0 -6 0",
        "eye-off" => "M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49M14.084 14.158a3 3 0 0 1-4.242-4.242M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143M2 2l20 20",
        "copy" => "M10 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H10a2 2 0 0 1-2-2V10a2 2 0 0 1 2-2zM4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2",
        "trash" => "M3 6h18M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2",
        "edit" => "M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497zM15 5l4 4",
        "globe" => "M2 12a10 10 0 1 0 20 0a10 10 0 1 0 -20 0M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20M2 12h20",
        "checks" => "M18 6 7 17l-5-5M22 10l-7.5 7.5L13 16",
        "error" => "M2 12a10 10 0 1 0 20 0a10 10 0 1 0 -20 0M12 8v4M12 16h.01",
        "info" => "M2 12a10 10 0 1 0 20 0a10 10 0 1 0 -20 0M12 16v-4M12 8h.01",
        "code" => "M16 18l6-6-6-6M8 6l-6 6 6 6",
        "play" => "M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z",
        "grip" => "M8 12a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M8 5a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M8 19a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M14 12a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M14 5a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M14 19a1 1 0 1 0 2 0a1 1 0 1 0 -2 0",
        "more" => "M11 12a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M18 12a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M4 12a1 1 0 1 0 2 0a1 1 0 1 0 -2 0",
        "git" => "M6 3v12M15 6a3 3 0 1 0 6 0a3 3 0 1 0 -6 0M3 18a3 3 0 1 0 6 0a3 3 0 1 0 -6 0M18 9a9 9 0 0 1-9 9",
        _ => return None,
    })
}

#[component]
pub(crate) fn SkIcon(name: String, #[props(default = 14)] size: u32) -> Element {
    let Some(d) = icon_path(&name) else {
        return rsx! {};
    };
    rsx! {
        svg { class: "lucide-icon", width: "{size}", height: "{size}", view_box: "0 0 24 24", fill: "none",
            stroke: "currentColor", stroke_width: "1.5", stroke_linecap: "round", stroke_linejoin: "round", "aria-hidden": "true",
            path { d }
        }
    }
}

#[component]
pub(crate) fn SkPage(label: String, children: Element) -> Element {
    rsx! { section { class: "sk-page", aria_label: label, {children} } }
}

/// A titled group: a small label over its card. `note` sits on the right of
/// the label, `actions` after it.
#[component]
pub(crate) fn SkSection(
    title: String,
    #[props(default)] note: Option<String>,
    #[props(default)] actions: Option<Element>,
    children: Element,
) -> Element {
    let (flash, onmounted) = use_flash(title.clone());
    rsx! {
        section { aria_label: title.clone(),
            Div { class: if flash { "sk-section-head sk-flash" } else { "sk-section-head" }, onmounted,
                h2 { "{title}" }
                if let Some(note) = note { span { class: "sk-note", "{note}" } }
                {actions}
            }
            {children}
        }
    }
}

/// A quiet placeholder for a settings card while its first read is pending.
#[component]
pub(crate) fn SettingsSkeleton() -> Element {
    rsx! { div { class: "sk-card sk-skeleton", role: "status", aria_label: "Loading",
        for row in 0..3 {
            div { class: "sk-row", key: "{row}", aria_hidden: "true",
                span { class: "sk-skeleton-label" }
                span { class: "sk-skeleton-control" }
            }
        }
    } }
}

#[component]
pub(crate) fn SkCard(children: Element) -> Element {
    rsx! { div { class: "sk-card", {children} } }
}

/// One row: title and an optional second line, then its control. A row with
/// `onclick` and no control opens something and shows a chevron.
#[component]
pub(crate) fn SkRow(
    title: String,
    #[props(default)] meta: String,
    #[props(default)] icon: Option<String>,
    #[props(default)] leading: Option<Element>,
    #[props(default)] onclick: Option<EventHandler<()>>,
    #[props(default)] end: Option<Element>,
    /// The pointer moves over the row: a list being reordered by dragging.
    #[props(default)]
    on_pointer_over: Option<EventHandler<()>>,
) -> Element {
    let (flash, onmounted) = use_flash(title.clone());
    let class = match (onclick.is_some(), flash) {
        (true, true) => "sk-row clickable sk-flash",
        (true, false) => "sk-row clickable",
        (false, true) => "sk-row sk-flash",
        (false, false) => "sk-row",
    };
    let has_end = end.is_some();
    let body = rsx! {
        if let Some(leading) = leading { {leading} }
        else if let Some(icon) = icon { span { class: "sk-row-icon", SkIcon { name: icon, size: 16 } } }
        span { class: "sk-row-text",
            span { class: "sk-row-title", "{title}" }
            if !meta.is_empty() { span { class: "sk-row-meta", "{meta}" } }
        }
    };
    rsx! {
        Div { class, onmounted, onpointermove: move |_| if let Some(over) = on_pointer_over { over.call(()) },
            if let Some(onclick) = onclick {
                Button { r#type: "button", class: "sk-row-main", onclick: move |_| onclick.call(()), {body} }
            } else {
                div { class: "sk-row-main", {body} }
            }
            if let Some(end) = end { div { class: "sk-row-end", {end} } }
            if onclick.is_some() && !has_end { span { class: "sk-chevron", SkIcon { name: "right", size: 15 } } }
        }
    }
}

/// The one switch: a native checkbox, so labels and keys behave as usual.
#[component]
pub(crate) fn SkSwitch(
    label: String,
    value: bool,
    #[props(default)] disabled: bool,
    on_change: EventHandler<bool>,
) -> Element {
    rsx! {
        Input { r#type: "checkbox", class: "sk-switch", role: "switch", aria_label: label, checked: value, aria_checked: value.to_string(), disabled,
            onchange: move |event: FormEvent| on_change.call(event.checked()) }
    }
}

/// Segmented choice. `selected` indexes `labels`; `on_change` gets the index.
#[component]
pub(crate) fn SkSeg(
    label: String,
    labels: Vec<&'static str>,
    selected: Option<usize>,
    #[props(default)] disabled: bool,
    on_change: EventHandler<usize>,
) -> Element {
    rsx! {
        div { class: "sk-seg", role: "group", aria_label: label,
            for (index, text) in labels.into_iter().enumerate() {
                Button { key: "{text}", r#type: "button", class: if selected == Some(index) { "on" } else { "" },
                    aria_pressed: (selected == Some(index)).to_string(), disabled,
                    onclick: move |_| if selected != Some(index) { on_change.call(index) }, "{text}" }
            }
        }
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct MenuItem {
    pub(crate) value: String,
    pub(crate) label: String,
    pub(crate) icon: Option<String>,
}

/// A button that opens a short list of actions: "Add" → Telegram, Discord…
#[component]
pub(crate) fn MenuButton(
    label: String,
    #[props(default = Some("plus".to_owned()))] icon: Option<String>,
    items: Vec<MenuItem>,
    #[props(default)] disabled: bool,
    on_pick: EventHandler<String>,
) -> Element {
    let mut open = use_signal(|| false);
    let mut highlight = use_signal(|| 0usize);
    let count = items.len();
    let mut pick = move |value: String| {
        open.set(false);
        on_pick.call(value);
    };
    let keys = {
        let items = items.clone();
        move |event: KeyboardEvent| {
            if !open() || count == 0 {
                return;
            }
            match event.key() {
                Key::Escape => {
                    event.prevent_default();
                    event.stop_propagation();
                    open.set(false);
                }
                Key::ArrowDown | Key::ArrowUp => {
                    event.prevent_default();
                    let step = if event.key() == Key::ArrowDown {
                        1
                    } else {
                        count - 1
                    };
                    highlight.set((highlight() + step) % count);
                }
                Key::Enter => {
                    event.prevent_default();
                    if let Some(item) = items.get(highlight()) {
                        pick(item.value.clone());
                    }
                }
                _ => {}
            }
        }
    };
    rsx! {
        span { class: "sk-menu-wrap", onkeydown: keys,
            if open() { Button { r#type: "button", class: "sk-menu-veil", tabindex: "-1", aria_label: "Close menu", onclick: move |_| open.set(false) } }
            Button { r#type: "button", class: "sk-btn", disabled, aria_haspopup: "menu", aria_expanded: open().to_string(),
                onclick: move |_| { highlight.set(0); open.toggle(); },
                if let Some(icon) = icon { SkIcon { name: icon, size: 14 } }
                "{label}"
                SkIcon { name: "chevron", size: 12 }
            }
            if open() {
                div { class: "kanto-dropdown sk-menu", role: "menu", aria_label: label,
                    for (index, item) in items.into_iter().enumerate() {
                        Button { key: "{item.value}", r#type: "button", class: "kanto-dropdown-row", role: "menuitem",
                            "data-highlighted": (index == highlight()).to_string(),
                            onmouseenter: move |_| highlight.set(index),
                            onclick: { let value = item.value.clone(); move |_| pick(value.clone()) },
                            if let Some(icon) = item.icon { SkIcon { name: icon, size: 14 } }
                            span { "{item.label}" }
                        }
                    }
                }
            }
        }
    }
}

/// The "⋯" button in a dialog's header or a row, opening a short list of actions.
/// `danger` names the item drawn in red; `off` lists items that can't run now.
#[component]
pub(crate) fn MoreMenu(
    items: Vec<MenuItem>,
    disabled: bool,
    #[props(default = "More".to_owned())] label: String,
    #[props(default)] danger: Option<String>,
    #[props(default)] off: Vec<String>,
    on_pick: EventHandler<String>,
) -> Element {
    let mut open = use_signal(|| false);
    rsx! {
        span { class: "sk-menu-wrap",
            if open() { Button { r#type: "button", class: "sk-menu-veil", tabindex: "-1", aria_label: "Close menu", onclick: move |_| open.set(false) } }
            Button { r#type: "button", class: "sk-modal-close", aria_label: label, aria_haspopup: "menu", aria_expanded: open().to_string(),
                onclick: move |_| open.toggle(), SkIcon { name: "more", size: 16 } }
            if open() {
                div { class: "kanto-dropdown sk-menu", role: "menu", aria_label: "More",
                    for item in items {
                        Button { key: "{item.value}", r#type: "button", role: "menuitem",
                            class: if danger.as_ref() == Some(&item.value) { "kanto-dropdown-row sk-danger" } else { "kanto-dropdown-row" },
                            disabled: disabled || off.contains(&item.value),
                            onclick: { let value = item.value.clone(); move |_| { open.set(false); on_pick.call(value.clone()) } },
                            if let Some(icon) = item.icon { SkIcon { name: icon, size: 14 } }
                            span { "{item.label}" }
                        }
                    }
                }
            }
        }
    }
}

/// A list item opened as its own page over the list. The header shows
/// `List / title`; the list's crumb, Escape or the page's own Cancel close it.
/// Render it at the top level of a page's panel, not inside a card.
#[component]
pub(crate) fn DetailPage(
    title: String,
    children: Element,
    #[props(default)] footer: Option<Element>,
) -> Element {
    let state = try_consume_context::<DesktopSettingsState>();
    let page = try_consume_context::<PageScope>().map(|scope| scope.0);
    let label = if title.trim().is_empty() {
        "Untitled".to_owned()
    } else {
        title.clone()
    };
    use_effect(use_reactive!(|label| {
        if let (Some(mut state), Some(page)) = (state, page) {
            let next = Some((page, label));
            if *state.crumb.peek() != next {
                state.crumb.set(next);
            }
        }
    }));
    use_drop(move || {
        if let (Some(mut state), Some(page)) = (state, page) {
            let owned = state
                .crumb
                .peek()
                .as_ref()
                .is_some_and(|(at, _)| *at == page);
            if owned {
                state.crumb.set(None);
            }
        }
    });
    rsx! {
        div { class: "sk-detail", role: "region", aria_label: title,
            div { class: "sk-detail-scroll", div { class: "sk-detail-body", {children} } }
            if let Some(actions) = footer {
                footer { class: "sk-detail-foot", div { class: "sk-detail-foot-inner", {actions} } }
            }
        }
    }
}

/// A page opened from a detail page: `Bots / Kanto / Research channel`. Render
/// it next to its parent's DetailPage, not inside it; it draws over the parent.
/// The parent's crumb or Escape closes it.
#[component]
pub(crate) fn SubDetailPage(
    title: String,
    on_close: EventHandler<()>,
    children: Element,
    #[props(default)] footer: Option<Element>,
) -> Element {
    let state = try_consume_context::<DesktopSettingsState>();
    let label = if title.trim().is_empty() {
        "Untitled".to_owned()
    } else {
        title.clone()
    };
    use_effect(use_reactive!(|label| {
        if let Some(mut state) = state {
            if state.sub.peek().as_ref().map(|sub| &sub.title) != Some(&label) {
                state.sub.set(Some(SubCrumb {
                    title: label,
                    close: on_close,
                }));
            }
        }
    }));
    use_drop(move || {
        if let Some(mut state) = state {
            state.sub.set(None);
        }
    });
    rsx! {
        div { class: "sk-detail", role: "region", aria_label: title,
            onkeydown: move |event: KeyboardEvent| {
                if event.key() == Key::Escape && !event.is_composing() && event.default_action_enabled() {
                    event.prevent_default();
                    event.stop_propagation();
                    on_close.call(());
                }
            },
            div { class: "sk-detail-scroll", div { class: "sk-detail-body", {children} } }
            if let Some(actions) = footer {
                footer { class: "sk-detail-foot", div { class: "sk-detail-foot-inner", {actions} } }
            }
        }
    }
}

/// Search opened this title's row: scroll it into the middle and flash it once.
fn use_flash(title: String) -> (bool, EventHandler<MountedEvent>) {
    let state = try_consume_context::<DesktopSettingsState>();
    let scope = try_consume_context::<PageScope>();
    let mut node = use_signal(|| None::<Rc<MountedData>>);
    let mut seen = use_signal(|| 0u64);
    let mut flashing = use_signal(|| false);
    use_effect(move || {
        let (Some(state), Some(PageScope(page))) = (state, scope) else {
            return;
        };
        let Some(target) = (state.target)() else {
            return;
        };
        let Some(mounted) = node() else {
            return;
        };
        if target.page != page || target.title != title || *seen.peek() == target.nonce {
            return;
        }
        seen.set(target.nonce);
        flashing.set(true);
        spawn(async move {
            let _ = mounted
                .scroll_to_with_options(ScrollToOptions {
                    behavior: ScrollBehavior::Instant,
                    vertical: ScrollLogicalPosition::Center,
                    horizontal: ScrollLogicalPosition::Nearest,
                })
                .await;
            futures_timer::Delay::new(std::time::Duration::from_millis(1200)).await;
            if *seen.peek() == target.nonce {
                flashing.set(false);
            }
        });
    });
    (
        flashing(),
        EventHandler::new(move |event: MountedEvent| node.set(Some(event.data()))),
    )
}
