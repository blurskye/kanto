//! One item of a settings list (a bot, a project, a hook...) opened as its own page. It draws
//! over the list below the header, and the header's breadcrumb leads back: the page's crumb,
//! Escape or the page's own Cancel closes it.

use super::catalog::Page;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, AnyElement, Context, Div, EventEmitter, SharedString};

/// One open detail: the page it belongs to and its title in the breadcrumb.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    pub page: Page,
    pub label: SharedString,
}

/// What the trail asks a page to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrailEvent {
    /// A crumb above this detail was chosen: close the detail at `depth` (1 is the first).
    Close { page: Page, depth: usize },
}

/// The details open over the current page, outermost first. The settings header draws them.
#[derive(Default)]
pub struct Trail {
    crumbs: Vec<Crumb>,
}

impl EventEmitter<TrailEvent> for Trail {}

impl Trail {
    pub fn crumbs(&self) -> &[Crumb] {
        &self.crumbs
    }

    /// The crumbs open over `page`.
    pub fn on(&self, page: Page) -> impl Iterator<Item = &Crumb> {
        self.crumbs.iter().filter(move |crumb| crumb.page == page)
    }

    /// Opens a detail one step deeper.
    pub fn open(&mut self, page: Page, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.crumbs.push(Crumb {
            page,
            label: label.into(),
        });
        cx.notify();
    }

    /// Renames the innermost detail, as its title changes.
    pub fn rename(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        if let Some(crumb) = self.crumbs.last_mut() {
            crumb.label = label.into();
            cx.notify();
        }
    }

    /// The innermost detail closed itself.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.crumbs.pop().is_some() {
            cx.notify();
        }
    }

    /// Keeps the first `depth` details and asks the owners of the others to close, innermost
    /// first. `0` returns to the page's list.
    pub fn back_to(&mut self, depth: usize, cx: &mut Context<Self>) -> bool {
        if self.crumbs.len() <= depth {
            return false;
        }
        while self.crumbs.len() > depth {
            let crumb = self.crumbs.pop().expect("a crumb is open");
            cx.emit(TrailEvent::Close {
                page: crumb.page,
                depth: self.crumbs.len() + 1,
            });
        }
        cx.notify();
        true
    }
}

/// The detail page: a scrolling column at the reading width, with an optional footer bar.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn view(body: impl IntoElement, footer: Option<AnyElement>, theme: Theme) -> Div {
    let page = div().size_full().flex().flex_col().bg(theme.bg).child(
        div()
            .id("settings-detail-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pt(px(24.))
            .px(px(28.))
            .pb(px(28.))
            .child(
                div()
                    .w_full()
                    .max_w(px(768.))
                    .mx_auto()
                    .flex()
                    .flex_col()
                    .gap(px(20.))
                    .child(body),
            ),
    );
    match footer {
        None => page,
        Some(footer) => page.child(
            div()
                .flex_none()
                .border_t_1()
                .border_color(theme.line)
                .py(px(10.))
                .px(px(28.))
                .child(
                    div()
                        .w_full()
                        .max_w(px(768.))
                        .mx_auto()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(footer),
                ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn crumbs_close_innermost_first_and_report_their_depth(cx: &mut gpui::TestAppContext) {
        let trail = cx.new(|_| Trail::default());
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = events.clone();
        cx.update(|cx| {
            cx.subscribe(&trail, move |_, event: &TrailEvent, _| {
                seen.borrow_mut().push(event.clone())
            })
            .detach()
        });
        trail.update(cx, |trail, cx| {
            trail.open(Page::Bots, "New bot", cx);
            trail.rename("Reviewer", cx);
            trail.open(Page::Bots, "Telegram", cx);
            assert_eq!(trail.on(Page::Bots).count(), 2);
            assert_eq!(trail.on(Page::General).count(), 0);
            assert!(trail.back_to(0, cx));
            assert!(!trail.back_to(0, cx));
            trail.open(Page::Machines, "kanto", cx);
            trail.close(cx);
            assert!(trail.crumbs().is_empty());
        });
        assert_eq!(
            *events.borrow(),
            [
                TrailEvent::Close {
                    page: Page::Bots,
                    depth: 2
                },
                TrailEvent::Close {
                    page: Page::Bots,
                    depth: 1
                },
            ]
        );
    }

    #[gpui::test]
    fn detail_page_renders_with_and_without_a_footer(cx: &mut gpui::TestAppContext) {
        struct Host(bool);
        impl gpui::Render for Host {
            fn render(
                &mut self,
                window: &mut gpui::Window,
                _: &mut Context<Self>,
            ) -> impl IntoElement {
                let theme = Theme::for_appearance(window.appearance());
                view(
                    div().child("Body"),
                    self.0.then(|| div().child("Save").into_any_element()),
                    theme,
                )
            }
        }
        for footer in [false, true] {
            let window = cx.add_window(|_, _| Host(footer));
            window
                .update(cx, |host, window, cx| {
                    let _ = host.render(window, cx);
                })
                .unwrap();
        }
    }
}
