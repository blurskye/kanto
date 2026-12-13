//! Profile-specific Shields, shared with Browser settings on the same runtime.
use super::BrowserView;
use crate::{
    icons, net,
    session::Session,
    settings::layout,
    theme::{px, Theme},
};
use futures_channel::oneshot;
use gpui::{div, prelude::*, AnyElement, App, ClickEvent, Context, Global, Hsla, MouseButton};
use kanto_client::browser_sessions::BrowserSessionConnection;
use kanto_contracts::browser::{
    adblock_site, BrowserAdblock, BrowserAdblockChange, BrowserPageShields,
    BrowserPageShieldsRequest, BrowserShieldsAvailability, BrowserSiteBlocking, BrowserSiteShields,
    BrowserSiteShieldsView, ChangeBrowserAdblock,
};

/// The owner's ad blocking settings, shared by the shield and Settings › Browser so a
/// change in one shows in the other at once.
#[derive(Default)]
pub(crate) struct AdblockStore(std::collections::HashMap<String, RuntimeSettings>);

#[derive(Default)]
struct RuntimeSettings {
    saved: Option<BrowserAdblock>,
    preview: Option<BrowserAdblock>,
    pending: std::collections::VecDeque<BrowserAdblockChange>,
    /// Start each write after the previous reply was applied, even over a paired connection.
    tail: Option<oneshot::Receiver<()>>,
}

impl RuntimeSettings {
    fn visible(&self) -> Option<&BrowserAdblock> {
        self.preview.as_ref().or(self.saved.as_ref())
    }

    fn take(&mut self, settings: BrowserAdblock) {
        self.merge(settings);
        self.refresh();
    }

    fn merge(&mut self, settings: BrowserAdblock) {
        if self
            .saved
            .as_ref()
            .is_none_or(|old| settings.revision >= old.revision)
        {
            self.saved = Some(settings);
        }
    }

    fn enqueue(&mut self, change: &BrowserAdblockChange) -> bool {
        // A filter list first has to pass the runtime's download check.
        if !matches!(change, BrowserAdblockChange::AddList { .. }) {
            let Some(saved) = &self.saved else {
                return false;
            };
            if self
                .preview
                .get_or_insert_with(|| saved.clone())
                .apply(change)
                .is_err()
            {
                return false;
            }
        }
        self.pending.push_back(change.clone());
        true
    }

    fn finish(&mut self, saved: Option<BrowserAdblock>) {
        self.pending.pop_front();
        if self.pending.is_empty() {
            self.tail = None;
        }
        if let Some(settings) = saved {
            self.merge(settings);
        }
        self.refresh();
    }

    fn refresh(&mut self) {
        self.preview = None;
        for change in &self.pending {
            if !matches!(change, BrowserAdblockChange::AddList { .. }) {
                // A concurrent edit may have removed the target. The runtime
                // will report that refusal when this change reaches it.
                if let Some(saved) = &self.saved {
                    let _ = self
                        .preview
                        .get_or_insert_with(|| saved.clone())
                        .apply(change);
                }
            }
        }
    }
}

impl Global for AdblockStore {}

impl AdblockStore {
    pub(crate) fn settings<'a>(session: &Session, cx: &'a App) -> Option<&'a BrowserAdblock> {
        cx.try_global::<Self>()
            .and_then(|store| store.0.get(&session.runtime_id))
            .and_then(RuntimeSettings::visible)
    }

    fn update<T>(
        session: &Session,
        cx: &mut App,
        change: impl FnOnce(&mut RuntimeSettings) -> T,
    ) -> T {
        cx.default_global::<Self>();
        cx.update_global::<Self, _>(|store, _| {
            change(store.0.entry(session.runtime_id.clone()).or_default())
        })
    }
}

/// Reads the settings into the store.
pub(crate) fn load(session: Session, cx: &mut App) {
    let connection = session.connection.clone();
    let pending = net::spawn(cx, async move { connection.browser_adblock().await });
    cx.spawn(async move |cx| {
        if let Ok(Ok(settings)) = pending.await {
            cx.update(|cx| AdblockStore::update(&session, cx, |store| store.take(settings)))
                .ok();
        }
    })
    .detach();
}

/// Paint clicks immediately, but save them in order. On failure roll back
/// just that edit, even if a newer choice is already on screen.
pub(crate) fn change(
    session: Session,
    change: BrowserAdblockChange,
    cx: &mut App,
    done: impl FnOnce(bool, &mut App) + 'static,
) {
    let (complete, wait) = oneshot::channel();
    let Some(previous) = AdblockStore::update(&session, cx, |store| {
        store.enqueue(&change).then(|| store.tail.replace(wait))
    }) else {
        done(false, cx);
        return;
    };
    let connection = session.connection.clone();
    let pending = net::spawn(cx, async move {
        if let Some(previous) = previous {
            let _ = previous.await;
        }
        connection
            .change_browser_adblock(ChangeBrowserAdblock { change })
            .await
    });
    cx.spawn(async move |cx| {
        let result = pending.await;
        cx.update(|cx| {
            let saved = match result {
                Ok(Ok(saved)) => {
                    if saved.rules_rejected {
                        crate::toast::show("Some of your rules aren't valid.", cx);
                    }
                    Some(saved.settings)
                }
                failed => {
                    let message = match failed {
                        Ok(Err(error)) => error.to_string(),
                        _ => "Couldn't save ad blocking.".to_owned(),
                    };
                    crate::toast::show(message, cx);
                    // A lost reply may have committed. Reconcile without
                    // undoing clicks still waiting for their turn.
                    load(session.clone(), cx);
                    None
                }
            };
            let ok = saved.is_some();
            AdblockStore::update(&session, cx, |store| store.finish(saved));
            let _ = complete.send(());
            done(ok, cx);
        })
        .ok();
    })
    .detach();
}

/// The plain two-tone shield: the accent with its right half 22% darker. Off, it is grey
/// at half strength.
pub(crate) fn mark(on: bool, size: f32, theme: Theme) -> AnyElement {
    let fill = if on { theme.accent } else { theme.muted };
    div()
        .relative()
        .size(px(size))
        .flex_none()
        .when(!on, |mark| mark.opacity(0.5))
        .child(
            div()
                .absolute()
                .inset_0()
                .child(icons::icon(icons::ADBLOCK_SHIELD, px(size), fill)),
        )
        .child(div().absolute().inset_0().child(icons::icon(
            icons::ADBLOCK_SHIELD_HALF,
            px(size),
            Hsla::black().opacity(0.22),
        )))
        .into_any_element()
}

impl BrowserView {
    /// The site the bound tab shows, as the ad blocker names it.
    pub(super) fn shield_site(&self) -> Option<String> {
        let tab = self.tab?;
        let url = &self
            .view
            .as_ref()?
            .tabs
            .iter()
            .find(|entry| entry.id == tab)?
            .url;
        adblock_site(url)
    }

    fn open_shield(&mut self, cx: &mut Context<Self>) {
        if self
            .shield_dismissed
            .take()
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(400))
            || self.dismiss_shield(cx)
        {
            return;
        }
        self.menu = false;
        self.profile_menu = false;
        self.shield_open = true;
        load(self.session.clone(), cx);
        self.read_shield_count(cx);
        cx.notify();
    }

    /// Keep only the request for the current page. Navigation and closing cancel it.
    pub(super) fn read_shield_count(&mut self, cx: &mut Context<Self>) {
        self.shield_blocked = None;
        self.shield_read = None;
        let (Some(view), Some(tab)) = (self.view.as_ref(), self.tab) else {
            return;
        };
        let request = BrowserPageShieldsRequest {
            profile: view.profile.clone(),
            session: view.session,
            tab,
        };
        let connection = self.session.connection.clone();
        self.shield_read = Some(net::run_owned(
            cx,
            async move { connection.browser_page_shields(request).await },
            |this: &mut Self, result, cx| {
                if let Ok(Ok(BrowserPageShields { blocked })) = result {
                    this.shield_blocked = Some(blocked);
                    cx.notify();
                }
            },
        ));
    }

    fn save_shields(&mut self, update: BrowserSiteShields, cx: &mut Context<Self>) {
        let (Some(view), Some(tab), Some(site)) = (&self.view, self.tab, self.shield_site()) else {
            return;
        };
        let this = cx.entity().downgrade();
        let profile = view.profile.clone();
        let session = view.session;
        change(
            self.session.clone(),
            BrowserAdblockChange::SiteShields {
                profile: profile.clone(),
                site: site.clone(),
                change: update,
            },
            cx,
            move |saved, cx| {
                this.update(cx, |panel, cx| {
                    if saved
                        && panel.tab == Some(tab)
                        && panel
                            .view
                            .as_ref()
                            .is_some_and(|view| view.session == session && view.profile == profile)
                        && panel.shield_site().as_deref() == Some(site.as_str())
                    {
                        panel.shield_read = None;
                        panel.shield_blocked = None;
                        if panel.active && panel.controls_enabled() && !panel.agent_using() {
                            panel.press_toolbar("F5", cx);
                        } else {
                            crate::toast::show("Reload this page to apply Shields.", cx);
                        }
                    }
                    cx.notify();
                })
                .ok();
            },
        );
    }

    fn shield_switch(
        id: &'static str,
        label: &'static str,
        on: bool,
        change: BrowserSiteShields,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id((id, 0_usize))
            .flex()
            .items_center()
            .gap(px(10.))
            .min_h(px(38.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(move |row| row.bg(theme.hover))
            .child(div().flex_1().min_w_0().child(label))
            .child(layout::switch(id, on, theme))
            .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.save_shields(change, cx);
            }))
            .into_any_element()
    }

    fn advanced_shields(
        site: BrowserSiteShieldsView,
        availability: BrowserShieldsAvailability,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut levels = layout::segments(theme);
        for (index, (level, label)) in [
            (BrowserSiteBlocking::Inherit, "Default"),
            (BrowserSiteBlocking::Standard, "Standard"),
            (BrowserSiteBlocking::Strict, "Strict"),
        ]
        .into_iter()
        .enumerate()
        {
            levels = levels.child(
                layout::segment(("shield-level", index), label, site.level == level, theme)
                    .flex_1()
                    .min_w_0()
                    .px(px(2.))
                    .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if site.level != level {
                            this.save_shields(
                                BrowserSiteShields {
                                    level: Some(level),
                                    ..Default::default()
                                },
                                cx,
                            );
                        }
                    })),
            );
        }
        let mut options = div()
            .flex()
            .flex_col()
            .mx(px(10.))
            .mb(px(10.))
            .p(px(4.))
            .rounded(px(10.))
            .bg(theme.chrome)
            .child(
                div()
                    .mx(px(10.))
                    .pt(px(8.))
                    .pb(px(12.))
                    .border_b_1()
                    .border_color(theme.line)
                    .child(
                        div()
                            .mb(px(8.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child("Trackers and ads"),
                    )
                    .child(levels),
            );
        for (id, label, available, on, change) in [
            (
                "shield-annoyances",
                "Hide annoyances and cookie notices",
                true,
                site.annoyances,
                BrowserSiteShields {
                    annoyances: Some(!site.annoyances),
                    ..Default::default()
                },
            ),
            (
                "shield-cookies",
                "Block third-party cookies",
                availability.cookies_applied,
                site.cookies,
                BrowserSiteShields {
                    cookies: Some(!site.cookies),
                    ..Default::default()
                },
            ),
            (
                "shield-fingerprinting",
                "Block fingerprinting",
                availability.fingerprinting_applied,
                site.fingerprinting,
                BrowserSiteShields {
                    fingerprinting: Some(!site.fingerprinting),
                    ..Default::default()
                },
            ),
            (
                "shield-forget",
                "Forget me when I close this site",
                true,
                site.forget,
                BrowserSiteShields {
                    forget: Some(!site.forget),
                    ..Default::default()
                },
            ),
        ] {
            if available {
                options = options.child(Self::shield_switch(id, label, on, change, theme, cx));
            }
        }
        options.into_any_element()
    }

    fn shields_panel(
        &self,
        host: String,
        profile: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let site = AdblockStore::settings(&self.session, cx)
            .map(|settings| (settings.site_shields(profile, &host), settings.availability));
        let on = site.is_some_and(|(site, _)| !site.down);
        let advanced = on && self.shield_advanced;
        let status = match site {
            None => "Checking Shields…",
            Some(_) if on => "Shields up for this site",
            Some(_) => "Shields down for this site",
        };
        // The toolbar sits above the measured page. On narrow panes let the
        // popover extend under the profile and menu buttons instead of clipping.
        let bounds = self.bounds.get();
        let width = bounds.map_or(px(344.), |b| {
            (b.size.width - px(16.)).clamp(px(0.), px(344.))
        });
        let height = bounds.map_or(px(480.), |b| {
            (b.size.height - px(16.)).clamp(px(0.), px(540.))
        });
        let mut panel = div()
            .id("browser-shield-panel")
            .occlude()
            .w(width)
            .max_h(height)
            .overflow_y_scroll()
            .rounded(px(14.))
            .border_1()
            .border_color(theme.line_strong)
            .bg(theme.raised)
            .shadow(crate::theme::shadow(theme))
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(theme.text)
            .cursor_default()
            .on_mouse_down_out(cx.listener(|this: &mut Self, _, _, cx| {
                this.dismiss_shield(cx);
                this.shield_dismissed = Some(std::time::Instant::now());
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pl(px(18.))
                    .pr(px(12.))
                    .pt(px(14.))
                    .pb(px(8.))
                    .child(mark(on, 22., theme))
                    .child(
                        div()
                            .id("shield-site")
                            .flex_1()
                            .min_w_0()
                            .text_size(px(16.))
                            .line_height(px(22.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .tooltip(crate::tooltip::text(host.clone()))
                            .child(host),
                    )
                    .child(
                        super::toolbar_button("shield-close", theme)
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.hover))
                            .tooltip(crate::tooltip::text("Close Shields"))
                            .child(icons::icon(icons::LU_X, px(15.), theme.secondary))
                            .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.dismiss_shield(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .mx(px(8.))
                    .mb(px(6.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(if site.is_some() {
                        Self::shield_switch(
                            "browser-shield-switch",
                            status,
                            on,
                            BrowserSiteShields {
                                down: Some(on),
                                ..Default::default()
                            },
                            theme,
                            cx,
                        )
                    } else {
                        div()
                            .p(px(10.))
                            .text_color(theme.secondary)
                            .child(status)
                            .into_any_element()
                    }),
            )
            .when(site.is_some(), |panel| {
                panel.child(
                    div()
                        .mx(px(14.))
                        .mb(px(12.))
                        .py(px(14.))
                        .px(px(16.))
                        .rounded(px(10.))
                        .bg(if on {
                            crate::motion::mix(theme.raised, theme.accent, 0.10)
                        } else {
                            theme.hover
                        })
                        .flex()
                        .items_center()
                        .gap(px(14.))
                        .when(on, |line| {
                            line.child(
                                div()
                                    .text_size(px(32.))
                                    .line_height(px(38.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(
                                        self.shield_blocked
                                            .map_or_else(|| "–".into(), |n| n.to_string()),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().font_weight(gpui::FontWeight::MEDIUM).child(if on {
                                    "Trackers and ads blocked"
                                } else {
                                    "Protection paused"
                                }))
                                .child(div().text_size(px(12.)).text_color(theme.secondary).child(
                                    if on {
                                        "On this page"
                                    } else {
                                        "Turn Shields up to resume blocking."
                                    },
                                )),
                        ),
                )
            })
            .when(on, |panel| {
                panel.child(
                    div()
                        .id("shields-advanced")
                        .flex()
                        .items_center()
                        .h(px(42.))
                        .px(px(18.))
                        .gap(px(10.))
                        .border_t_1()
                        .border_color(theme.line)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.hover))
                        .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.shield_advanced = !this.shield_advanced;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child("Advanced options"),
                        )
                        .child(icons::icon(
                            if advanced {
                                icons::LU_CHEVRON_DOWN
                            } else {
                                icons::LU_CHEVRON_RIGHT
                            },
                            px(15.),
                            theme.secondary,
                        )),
                )
            });
        if let Some((site, availability)) = site.filter(|_| advanced) {
            panel = panel.child(Self::advanced_shields(site, availability, theme, cx));
        }
        let panel = panel.child(
            div()
                .border_t_1()
                .border_color(theme.line)
                .p(px(8.))
                .child(
                    div()
                        .id("shield-settings")
                        .min_h(px(36.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.hover))
                        .child(icons::icon(icons::SETTINGS, px(15.), theme.secondary))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child("Filter lists and global settings"),
                        )
                        .child(icons::icon(icons::LU_ARROW_RIGHT, px(15.), theme.secondary))
                        .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.dismiss_shield(cx);
                            cx.emit(super::BrowserEvent::ManageProfiles);
                        })),
                )
                .child(
                    div()
                        .mx(px(10.))
                        .my(px(6.))
                        .text_size(px(12.))
                        .text_color(theme.secondary)
                        .when(on, |hint| {
                            hint.child(div().child("Site not working? Try turning Shields down."))
                        })
                        .child("Changing Shields reloads the page."),
                ),
        );
        if let Some(bounds) = bounds {
            let inset = (bounds.size.width - width - px(8.)).clamp(px(8.), px(70.));
            gpui::anchored()
                .position_mode(gpui::AnchoredPositionMode::Window)
                .position(gpui::point(
                    bounds.right() - width - inset,
                    bounds.top() + px(6.),
                ))
                .snap_to_window_with_margin(px(8.))
                .child(panel)
                .into_any_element()
        } else {
            panel
                .absolute()
                .top(px(34.))
                .right(px(-4.))
                .into_any_element()
        }
    }

    pub(super) fn shield(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let site = self.shield_site()?;
        let profile = &self.view.as_ref()?.profile;
        let on = AdblockStore::settings(&self.session, cx)
            .map(|settings| !settings.site_shields(profile, &site).down);
        let state = match on {
            Some(true) => "Shields up",
            Some(false) => "Shields down",
            None => "Shields",
        };
        let button = div()
            .id("browser-shield")
            .size(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .when(self.shield_open, |s| s.bg(theme.selected))
            .hover(move |s| s.bg(theme.hover))
            .tooltip(crate::tooltip::text(format!("{state} for {site}")))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.open_shield(cx);
            }))
            .child(mark(on == Some(true), 16., theme));
        Some(
            div()
                .relative()
                .size(px(24.))
                .flex_none()
                .child(button)
                .children(self.shield_open.then(|| {
                    gpui::deferred(self.shields_panel(site, profile, theme, cx)).with_priority(2)
                }))
                .into_any_element(),
        )
    }

    pub(crate) fn dismiss_shield(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.shield_open {
            return false;
        }
        self.shield_open = false;
        self.shield_read = None;
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_edits_survive_reads_and_rollback_only_the_failed_click() {
        use kanto_contracts::browser::BrowserBlocking;
        let mut store = RuntimeSettings::default();
        store.take(BrowserAdblock::default());
        assert!(store.enqueue(&BrowserAdblockChange::Level {
            level: BrowserBlocking::Off
        }));
        assert!(store.enqueue(&BrowserAdblockChange::Level {
            level: BrowserBlocking::Strict
        }));
        let mut external = BrowserAdblock {
            revision: 3,
            rules: "example.org".into(),
            ..Default::default()
        };
        store.take(external.clone());
        assert_eq!(store.visible().unwrap().level, BrowserBlocking::Strict);
        store.finish(None);
        assert_eq!(store.visible().unwrap().level, BrowserBlocking::Strict);
        assert_eq!(store.visible().unwrap().rules, "example.org");
        external.level = BrowserBlocking::Strict;
        external.revision = 4;
        store.finish(Some(external.clone()));
        store.take(BrowserAdblock::default());
        assert_eq!(store.visible(), Some(&external));
        assert!(store.enqueue(&BrowserAdblockChange::Level {
            level: BrowserBlocking::Off
        }));
        store.finish(None);
        assert_eq!(store.visible(), Some(&external));
    }
    #[test]
    fn the_switch_updates_only_the_open_profiles_shields() {
        let mut settings = BrowserAdblock::default();
        for on in [false, true] {
            settings
                .apply(&BrowserAdblockChange::SiteShields {
                    profile: "personal".into(),
                    site: "news.example".into(),
                    change: kanto_contracts::browser::BrowserSiteShields {
                        down: Some(!on),
                        ..Default::default()
                    },
                })
                .unwrap();
            assert_eq!(settings.site_shields("personal", "news.example").down, !on);
            assert!(!settings.site_shields("work", "news.example").down);
        }
    }
}
