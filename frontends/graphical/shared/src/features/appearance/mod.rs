//! One appearance model, save flow and rendering policy for every GUI.
pub(crate) mod background;
mod fonts;
pub(crate) mod model;
mod style;
#[cfg(all(test, not(feature = "server"), target_os = "linux"))]
mod tests;
pub(crate) use fonts::FontFaces;
pub(crate) use model::{DeviceAppearance, Motion, SystemAppearance, Theme, SCALES};
pub(crate) use style::AppearanceStyle;
pub(crate) use style::{canvas_hex, shell_hex};

/// How long Rust keeps a leaving element mounted: `--kanto-motion-base`, the
/// longest exit any shared surface uses.
pub(crate) const MOTION_EXIT: std::time::Duration = std::time::Duration::from_millis(180);

/// The effective reduced-motion choice for the current component. Without an
/// appearance owner (isolated fixtures) nothing animates.
pub(crate) fn motion_reduced() -> bool {
    try_consume_context::<Appearance>().is_none_or(|a| a.value().reduce_motion(*a.system.read()))
}

/// Keep the native window chrome in step with the shell: the status bar sits
/// above the lifted card, so it reads the sidebar colour while the drawer is
/// open instead of a stale canvas colour.
pub(crate) fn paint_shell(lifted: bool) {
    let Some(appearance) = try_consume_context::<Appearance>() else {
        return;
    };
    let system = *appearance.system.read();
    let dark = appearance.value.read().dark(system);
    crate::platform::appearance::paint_native_chrome(shell_hex(dark, lifted));
}
use dioxus::{
    core::{current_scope_id, Runtime},
    prelude::*,
};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Setting {
    Scheme,
    Themes,
    Accent,
    Diff,
    Size,
    Density,
    Width,
    Motion,
    CodeSize,
    ComposerMotion,
    ComposerBottom,
    LegacyPanel,
    Import,
}

pub(crate) type SaveFeedback = Signal<Option<Setting>>;
pub(crate) const SAVE_ERROR: &str = "Couldn't save. Try again.";

#[derive(Clone, Copy)]
pub(crate) struct Appearance {
    pub(crate) value: Signal<DeviceAppearance>,
    pub(crate) scale: Memo<f64>,
    pub(crate) system: Signal<SystemAppearance>,
    pub(crate) ready: Signal<bool>,
    pub(crate) saving: Signal<bool>,
    owner: ScopeId,
}

fn use_appearance_state(initial: DeviceAppearance) -> Appearance {
    let value = use_signal(|| initial);
    let system = use_signal(SystemAppearance::default);
    let ready = use_signal(|| false);
    let saving = use_signal(|| false);
    let scale = use_memo(move || f64::from(value().scale) / 100.0);
    use_context_provider(|| Appearance {
        value,
        scale,
        system,
        ready,
        saving,
        owner: current_scope_id(),
    })
}

#[cfg(all(test, feature = "webview"))]
pub(crate) fn provide_test() -> Appearance {
    use_appearance_state(crate::platform::appearance::boot::initial())
}

/// A fixed appearance owner for component tests.
#[cfg(test)]
pub(crate) fn provide_fixed(value: DeviceAppearance) -> Appearance {
    use_appearance_state(value)
}

// A single delayed retry for an initial device read, scoped to the application
// by its caller. No periodic reads and no writes on a failed decode.
pub(crate) async fn retry_device_read<T, E, F>(mut read: impl FnMut() -> F) -> Result<T, E>
where
    F: std::future::Future<Output = Result<T, E>>,
{
    match read().await {
        Ok(value) => Ok(value),
        Err(_) => {
            futures_timer::Delay::new(std::time::Duration::from_millis(250)).await;
            read().await
        }
    }
}

pub(crate) fn provide() -> Appearance {
    use crate::platform::preferences::{self, Preference};
    background::provide();
    let mut appearance = use_appearance_state(crate::platform::appearance::boot::initial());
    crate::platform::appearance::observe_system(appearance.system);
    use_effect(move || {
        spawn(async move {
            let result = retry_device_read(|| async {
                preferences::load(Preference::Appearance)
                    .await?
                    .as_deref()
                    .map(DeviceAppearance::parse)
                    .transpose()
            })
            .await;
            appearance.accept_read(result);
        });
    });
    appearance
}

impl Appearance {
    pub(crate) fn value(self) -> DeviceAppearance {
        (self.value)()
    }

    fn accept_read(&mut self, result: Result<Option<DeviceAppearance>, String>) {
        // An unreadable record is not permission to overwrite it.
        if let Ok(value) = result {
            if let Some(value) = value {
                self.value.set(value);
            }
            self.ready.set(true);
        }
    }

    pub(crate) fn change(self, next: DeviceAppearance, feedback: SaveFeedback, setting: Setting) {
        self.persist(next, feedback, setting, async move {
            let raw = serde_json::to_string(&next).map_err(|_| ())?;
            crate::platform::preferences::save(
                crate::platform::preferences::Preference::Appearance,
                raw,
            )
            .await
            .map_err(|_| ())
        });
    }

    fn persist(
        mut self,
        next: DeviceAppearance,
        mut feedback: SaveFeedback,
        setting: Setting,
        write: impl std::future::Future<Output = Result<(), ()>> + 'static,
    ) {
        if !*self.ready.peek() || *self.saving.peek() {
            return;
        }
        if next.validate().is_err() {
            feedback.set(Some(setting));
            return;
        }
        self.saving.set(true);
        feedback.set(None);
        // The app owns the write even if the form closes. Only the submitting
        // form owns its feedback.
        Runtime::current().spawn(self.owner, async move {
            match write.await {
                Ok(()) => self.value.set(next),
                Err(()) => {
                    if let Ok(mut feedback) = feedback.try_write() {
                        *feedback = Some(setting);
                    }
                }
            }
            self.saving.set(false);
        });
    }
}
pub(crate) mod panel;
pub(crate) use panel::AppearanceSettingsPanel;
