//! Android configuration and animator settings, observed through the native
//! window subscription. Theme/motion policy stays in the shared Rust feature.
use super::*;

pub(super) fn observe(mut system: Signal<SystemAppearance>) {
    let window = use_context::<crate::platform::android::window::Window>();
    use_effect(move || {
        if let Some(facts) = (window.0)() {
            let next = SystemAppearance {
                dark: Some(facts.dark),
                reduced_motion: Some(facts.motion),
            };
            if *system.peek() != next {
                system.set(next);
            }
        }
    });
}
