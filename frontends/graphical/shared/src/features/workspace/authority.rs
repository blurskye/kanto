//! Current private projection gate for the existing mounted workspace owners.
//! This is not a grant, transport, store or replacement for physical permits.
use crate::{
    features::run_view::{self, Source},
    models::AppState,
};
use dioxus::prelude::*;

/// Recheck through the exact captured Source before exposing retained private
/// contents. Failed/stale validation hides projections, never drops models or
/// rearms retired roots. Each refresh captures BEFORE await; a reply cannot
/// acquire today's endpoint or epoch. Backend effects still validate separately.
pub(crate) fn use_verified_source(app: Signal<AppState>, enabled: bool) -> Option<Source> {
    let mut refresh = use_signal(|| 0_u64);
    let shown = use_memo(use_reactive!(|enabled| enabled));
    let identity = use_memo(move || super::state::Stamp::capture(&app.read()));
    let mut retained = use_signal(|| None::<Source>);
    let validated = use_resource(move || {
        let _ = identity();
        let _ = refresh();
        let enabled = shown();
        let source = run_view::capture(app);
        async move {
            if !enabled {
                return (false, source, false);
            }
            let valid = source.revalidate().await.is_ok();
            (true, source, valid)
        }
    });
    use_future(move || async move {
        loop {
            futures_timer::Delay::new(std::time::Duration::from_secs(2)).await;
            if *shown.peek() {
                refresh += 1;
            }
        }
    });
    use_effect(move || {
        if let Some((enabled, source, valid)) = validated.read().as_ref() {
            if *enabled && source.runtime_current() {
                retained.set(valid.then(|| source.clone()));
            }
        }
    });
    let current = retained.read().clone();
    current.filter(Source::current)
}
