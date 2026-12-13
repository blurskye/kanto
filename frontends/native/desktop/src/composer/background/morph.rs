//! The composer box turning into the panel and back: a FLIP morph of its height (220 ms on the
//! app's ease, anchored to its bottom edge) while the old content fades out over 140 ms and the
//! new fades in. Reduced motion swaps at once; an interrupted morph starts where the box is.
use super::*;

/// Where the composer box stands: the draft or the panel, and the morph between them.
#[derive(Default)]
pub(in crate::composer) struct Morph {
    panel: Option<Entity<BackgroundPanel>>,
    open: bool,
    /// The swap being animated: when it began and the box's height then.
    swap: Option<(Instant, f32)>,
    /// The box's height as last painted, which a morph starts from (also mid-morph).
    painted: Rc<Cell<f32>>,
    /// The new content's own height, once painted.
    natural: Rc<Cell<Option<f32>>>,
    focus_panel: bool,
    _events: Option<Subscription>,
}

impl crate::composer::Composer {
    /// The panel the box turns into; the chat feeds it and acts on what it asks.
    pub(crate) fn set_background_panel(
        &mut self,
        panel: Entity<BackgroundPanel>,
        cx: &mut Context<Self>,
    ) {
        self.background._events = Some(cx.subscribe(
            &panel,
            |composer: &mut Self, _, event: &BackgroundEvent, cx| {
                if matches!(event, BackgroundEvent::Close | BackgroundEvent::Open { .. }) {
                    composer.close_background(cx);
                }
            },
        ));
        self.background.panel = Some(panel);
    }

    pub(crate) fn background_open(&self) -> bool {
        self.background.open
    }

    /// Turns the box into the panel on `tab`; an open panel just shows that tab.
    pub(crate) fn open_background(&mut self, tab: BackgroundTab, cx: &mut Context<Self>) {
        let Some(panel) = self.background.panel.clone() else {
            return;
        };
        if self.background.open {
            panel.update(cx, |panel, cx| panel.set_tab(tab, cx));
            self.background.focus_panel = true;
            cx.notify();
            return;
        }
        self.menu = None;
        panel.update(cx, |panel, cx| panel.opened(tab, cx));
        self.swap_background(true);
        self.background.focus_panel = true;
        cx.notify();
    }

    /// Turns the panel back into the draft, its text and caret as they were.
    pub(crate) fn close_background(&mut self, cx: &mut Context<Self>) {
        if !self.background.open {
            return;
        }
        if let Some(panel) = &self.background.panel {
            panel.update(cx, |panel, _| panel.closed());
        }
        self.swap_background(false);
        self.focus_input = true;
        cx.notify();
    }

    fn swap_background(&mut self, open: bool) {
        self.background.open = open;
        self.background.natural.set(None);
        self.background.swap = Some((Instant::now(), self.background.painted.get()));
    }

    /// The panel's focus while it is open, which the composer's focus goes to.
    pub(in crate::composer) fn background_focus(&self, cx: &gpui::App) -> Option<FocusHandle> {
        let panel = self
            .background
            .panel
            .as_ref()
            .filter(|_| self.background.open)?;
        Some(panel.read(cx).focus.clone())
    }

    /// Down on the draft's last line (or in an empty draft) opens the panel, unless a list
    /// above the draft (mentions, a menu, a question) has the arrows. Down is the field's own
    /// binding, which runs before any key listener, so the composer takes it as it is dispatched.
    pub(in crate::composer) fn background_down(
        &mut self,
        _: &crate::composer::input::MoveDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.background.open
            || self.background.panel.is_none()
            || self.menu.is_some()
            || self.question_focus.is_some()
            || self.field
            || !self.input.read(cx).focus_handle(cx).is_focused(window)
            || self.mentions_visible(cx)
            || !self.input.read(cx).caret_on_last_line()
        {
            return;
        }
        cx.stop_propagation();
        self.open_background(BackgroundTab::Subagents, cx);
    }

    /// Whether the draft is drawn: always but while the panel is open and settled.
    pub(in crate::composer) fn shows_draft(&self) -> bool {
        !self.background.open || self.background.swap.is_some()
    }

    /// The box's content: the draft, the panel, or both while one morphs into the other.
    pub(in crate::composer) fn surface_body(
        &mut self,
        draft: Option<AnyElement>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let morph = &mut self.background;
        if std::mem::take(&mut morph.focus_panel) {
            if let Some(panel) = morph.panel.as_ref().filter(|_| morph.open) {
                window.focus(&panel.read(cx).focus);
            }
        }
        let panel = morph
            .panel
            .clone()
            .filter(|_| morph.open || morph.swap.is_some());
        let painted = morph.painted.clone();
        let measure = canvas(
            move |bounds, _, _| painted.set(f32::from(bounds.size.height)),
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        let progress = morph.swap.map(|(at, _)| at.elapsed());
        let swap = match (progress, theme.motion) {
            (Some(elapsed), true) if elapsed < MORPH => morph.swap,
            _ => None,
        };
        if let (Some(elapsed), None) = (progress, swap) {
            motion_trace(|| {
                format!(
                    "morph-trace: open={} done ms={:.1} height={:.1}",
                    morph.open,
                    elapsed.as_secs_f64() * 1000.,
                    morph.painted.get()
                )
            });
        }
        morph.swap = swap;
        let (incoming, outgoing) = if morph.open {
            (panel.map(|panel| panel.into_any_element()), draft)
        } else {
            (draft, panel.map(|panel| panel.into_any_element()))
        };
        let Some((at, from)) = swap else {
            return div()
                .relative()
                .flex()
                .flex_col()
                .children(incoming)
                .child(measure)
                .into_any_element();
        };
        window.request_animation_frame();
        let elapsed = at.elapsed();
        let t = elapsed.as_secs_f32() / MORPH.as_secs_f32();
        let to = morph.natural.get().unwrap_or(from);
        let height = from + (to - from) * crate::motion::cubic_out(t);
        let fade_out = 1. - (elapsed.as_secs_f32() / FADE_OUT.as_secs_f32()).min(1.);
        motion_trace(|| {
            format!(
                "morph-trace: open={} ms={:.1} height={height:.1}",
                morph.open,
                elapsed.as_secs_f64() * 1000.
            )
        });
        let natural = morph.natural.clone();
        div()
            .relative()
            .h(px(height))
            .overflow_hidden()
            .flex()
            .flex_col()
            .justify_end()
            .child(
                div()
                    .relative()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .opacity(t.min(1.))
                    .children(incoming)
                    .child(
                        canvas(
                            move |bounds, _, _| natural.set(Some(f32::from(bounds.size.height))),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
            )
            .children((fade_out > 0.).then(|| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .flex()
                    .flex_col()
                    .opacity(fade_out)
                    .children(outgoing)
            }))
            .child(measure)
            .into_any_element()
    }
}

/// With KANTO_MOTION_TRACE set, each frame of the box's morph is written to stderr (the time since
/// the swap and the height drawn), so a capture can check the morph's frame timing.
fn motion_trace(line: impl FnOnce() -> String) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("KANTO_MOTION_TRACE").is_some()) {
        eprintln!("{}", line());
    }
}
