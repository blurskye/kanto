//! Evaluate the EXISTING bootstrap owner's pure merge before publishing it.
//! No second selection reducer, cache grant or restored execution authority.
use super::{Epoch, Refusal};
use crate::{
    features::bootstrap::{self, AppBootstrap},
    models::AppState,
};
use dioxus::prelude::*;
use kanto_client::connection::ResourceContext;

pub(crate) fn matches(bootstrap: &AppBootstrap, expected: &ResourceContext, cookie: bool) -> bool {
    bootstrap.principal_id.as_deref() == Some(expected.principal_id.as_str())
        && match bootstrap.binding.as_ref() {
            Some(binding) => {
                cookie
                    && binding.is_valid()
                    && binding.runtime_id == expected.runtime_id
                    && binding.principal_id == expected.principal_id
            }
            None => !cookie,
        }
}
/// The caller must have verified this exact captured transport/session and
/// checked its runtime before calling. Cached data never calls this seam.
#[cfg(any(
    test,
    all(target_os = "android", feature = "remote-client"),
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
))]
pub(crate) fn apply(
    mut app: Signal<AppState>,
    initial: &AppState,
    bootstrap: AppBootstrap,
    epoch: &Epoch,
) -> Result<Epoch, Refusal> {
    if !epoch.current() {
        return Err(Refusal::Stale);
    }
    let current = app.try_peek().map_err(|_| Refusal::Stale)?.clone();
    let mut candidate = current.clone();
    let initialized_runtime = bootstrap::refresh(&mut candidate, initial, bootstrap);
    // Fresh catalog rows are not a new selection. Preserve the genuine opaque
    // epoch and the mounted picker when the selected policy itself is unchanged.
    let mut comparable = candidate.runtime.clone();
    comparable.selection_epoch = current.runtime.selection_epoch.clone();
    comparable.picker = current.runtime.picker;
    let selection_changed = comparable != current.runtime
        || candidate.auth.active_account_id != current.auth.active_account_id;
    if !selection_changed {
        candidate.runtime = current.runtime.clone();
        if !initialized_runtime {
            candidate.empty_runtime = current.empty_runtime.clone();
        }
    } else {
        candidate.runtime.picker = current.runtime.picker;
    }
    let authority_changed = candidate.auth.owner_identity() != current.auth.owner_identity()
        || candidate.auth.principal_id != current.auth.principal_id;
    // Filling the first saved choice is not replacement of an earlier runtime
    // selection. Its new selection epochs fence placeholder callbacks without
    // retiring the root which has already recovered the user's unsent draft.
    let next = if authority_changed || (selection_changed && !initialized_runtime) {
        let next = epoch.relay()?.retire(epoch)?;
        // Keep the invalidation performed AFTER physical retirement; never put
        // the old epoch back (even when binding labels later return A-B-A).
        candidate.auth.selection_epoch = app.peek().auth.selection_epoch.clone();
        next
    } else {
        epoch.clone()
    };
    if !next.current() {
        return Err(Refusal::Stale);
    }
    app.set(candidate);
    Ok(next)
}
