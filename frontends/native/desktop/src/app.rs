//! Root view: starting the runtime, then the signed-in workspace.

use crate::theme::px;
use crate::{
    net,
    session::{self, Session},
    theme::{Theme, LINE_HEIGHT, TEXT_BASE},
    workspace::Workspace,
};
use gpui::{div, prelude::*, AnyElement, Context, Entity, IntoElement, Render, Task, Window};
use std::{future::Future, time::Duration};

const STARTUP_GRACE: Duration = Duration::from_secs(10);
const STARTUP_PROBLEM: &str = "Can't reach Kanto on this computer.";

/// Only reads are retried. A sign-in that may have taken effect is never replayed here.
async fn retry_reads<T, F: Future<Output = Result<T, ()>>>(
    mut read: impl FnMut() -> F,
    grace: Duration,
) -> Result<T, ()> {
    tokio::time::timeout(grace, async {
        let mut delay = Duration::from_millis(200);
        loop {
            if let Ok(value) = read().await {
                return value;
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(2));
        }
    })
    .await
    .map_err(|_| ())
}

type Startup = (Session, Option<(String, Session)>);

async fn startup() -> Result<Startup, ()> {
    let deadline = tokio::time::Instant::now() + STARTUP_GRACE;
    let result = match retry_reads(session::read_startup, STARTUP_GRACE).await {
        Ok(read) => tokio::time::timeout_at(deadline, session::sign_in(read))
            .await
            .map_err(|_| ())
            .and_then(|result| result),
        Err(()) => Err(()),
    };
    let local = match result {
        Ok(local) => local,
        Err(()) => {
            tokio::time::sleep_until(deadline).await;
            return Err(());
        }
    };
    let paired = match crate::settings::prefs::startup_machine() {
        kanto_contracts::device_preferences::StartupMachine::Pinned(id) => {
            // An offline or unpaired machine should never stop this computer opening.
            tokio::time::timeout(Duration::from_secs(2), Session::paired(&id))
                .await
                .ok()
                .and_then(Result::ok)
                .map(|session| (id, session))
        }
        _ => None,
    };
    Ok((local, paired))
}

gpui::actions!(kanto_native, [ToggleTools]);

pub struct AppView {
    phase: Phase,
    _startup: Option<Task<()>>,
}

enum Phase {
    Starting,
    NeedsRetry,
    Ready(Entity<Workspace>),
}

impl AppView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            phase: Phase::Starting,
            _startup: None,
        };
        view.start(cx);
        view
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.phase = Phase::Starting;
        let pending = net::spawn(cx, startup());
        self._startup = Some(cx.spawn(async move |this, cx| {
            let result = pending.await;
            this.update(cx, |view, cx| view.on_startup(result, cx)).ok();
        }));
        cx.notify();
    }

    fn on_startup(&mut self, result: Result<Startup, ()>, cx: &mut Context<Self>) {
        self.phase = match result {
            Ok((local, Some((id, session)))) => {
                Phase::Ready(cx.new(|cx| Workspace::new_on(local, session, Some(id), cx)))
            }
            Ok((local, None)) => Phase::Ready(cx.new(|cx| Workspace::new(local, cx))),
            Err(()) => Phase::NeedsRetry,
        };
        cx.notify();
    }

    fn toggle_tools(&mut self, _: &ToggleTools, _: &mut Window, cx: &mut Context<Self>) {
        if let Phase::Ready(workspace) = &self.phase {
            workspace.update(cx, |workspace, cx| workspace.toggle_tools(cx));
        }
    }
}

fn message(theme: Theme, text: &str) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme.muted)
        .child(text.to_owned())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn startup_recovers_from_one_quiet_read_failure() {
        let mut attempts = 0;
        let result = retry_reads(
            || {
                attempts += 1;
                std::future::ready(if attempts == 1 { Err(()) } else { Ok("ready") })
            },
            Duration::from_secs(1),
        )
        .await;
        assert_eq!(result, Ok("ready"));
        assert_eq!(attempts, 2);
    }

    #[tokio::test]
    async fn stalled_startup_ends_without_an_error_label() {
        let result = retry_reads(
            std::future::pending::<Result<(), ()>>,
            Duration::from_millis(5),
        )
        .await;
        assert_eq!(result, Err(()));
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let body = match &self.phase {
            Phase::Starting => message(theme, "Starting Kanto…"),
            Phase::NeedsRetry => div()
                .size_full()
                .p(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .child(div().mb(px(16.)).child(STARTUP_PROBLEM))
                        .child(
                            crate::motion::feedback(
                                div()
                                    .id("startup-retry")
                                    .h(px(28.))
                                    .px(px(10.))
                                    .border_1()
                                    .border_color(theme.line_strong)
                                    .rounded(px(6.))
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        if matches!(view.phase, Phase::NeedsRetry) {
                                            view.start(cx);
                                        }
                                    })),
                                gpui::transparent_black(),
                                theme.hover,
                                theme.hover,
                                theme.motion,
                            )
                            .focus_outline(theme.secondary)
                            .child("Try again"),
                        ),
                )
                .into_any_element(),
            Phase::Ready(workspace) => workspace.clone().into_any_element(),
        };
        // The body's font: Inter with the web's character variants, 13px at a 1.5 line height.
        // Every element under it inherits the family and the features.
        div()
            .size_full()
            .bg(theme.chrome)
            .text_color(theme.text)
            .font(gpui::Font {
                family: theme.sans.into(),
                features: crate::theme::font_features(),
                fallbacks: None,
                weight: gpui::FontWeight::NORMAL,
                style: gpui::FontStyle::Normal,
            })
            .text_size(px(TEXT_BASE))
            .line_height(gpui::relative(LINE_HEIGHT))
            .on_action(cx.listener(Self::toggle_tools))
            .child(body)
    }
}
