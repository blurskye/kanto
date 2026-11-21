//! Saved aliases in normal selectors, separate from provider adapter catalogs.
//! Reads/preflight never infer, refresh provider metadata or redeem a reset.
use crate::{
    features::{draft::Edit, run_view},
    models::AppState,
    primitives::controls::{Button, Input},
};
use dioxus::prelude::*;
use kanto_client::providers::pools::PoolsConnection;
use kanto_contracts::providers::pools::*;

#[derive(Clone, Default)]
struct Picker {
    page: Option<PoolPage>,
    source: Option<run_view::Source>,
    request: Edit,
    pending: bool,
    error: Option<String>,
    search: String,
}
fn refresh(app: Signal<AppState>, mut state: Signal<Picker>, more: bool) {
    if state.peek().pending {
        return;
    }
    let source = run_view::capture(app);
    let request = Edit::default();
    let after = if more {
        state
            .peek()
            .page
            .as_ref()
            .and_then(|p| p.next_after.clone())
    } else {
        None
    };
    state.with_mut(|s| {
        s.pending = true;
        s.request = request.clone();
        s.error = None;
        s.source = Some(source.clone());
    });
    source.clone().spawn(async move {
        let result = match source.endpoint() {
            Ok(endpoint) => endpoint.list_pools(ListPools { after, limit: 50 }).await,
            Err(error) => Err(error),
        };
        if !source.current() || state.try_peek().is_err() || state.peek().request != request {
            return;
        }
        state.with_mut(|s| {
            s.pending = false;
            match result {
                Ok(page) => {
                    if more {
                        if let Some(existing) = s.page.as_mut() {
                            existing.pools.extend(page.pools);
                            existing.next_after = page.next_after;
                            return;
                        }
                    }
                    s.page = Some(page);
                }
                Err(_) => {
                    s.error = Some("Saved aliases could not be read. No selection changed.".into())
                }
            }
        });
    });
}
fn choose(
    app: Signal<AppState>,
    mut state: Signal<Picker>,
    pool: PoolView,
    alias: AliasDraft,
    actual: CapabilityRequirements,
    on_select: EventHandler<(ModelSelection, String)>,
) {
    if state.peek().pending || pool.retired || pool.configuration.paused {
        return;
    }
    let Some(alias_id) = alias.id else {
        return;
    };
    // The runtime preflight checks the selected adapter's contract. SDK session
    // aliases require zero token ceilings; HTTP reservations are checked there.
    let reset_policy = pool.configuration.reset_policy;
    let selection = ModelSelection::PoolAlias {
        pool_id: pool.id,
        alias_id,
        revision: pool.revision,
    };
    let label = format!("{}/{}", pool.configuration.slug, alias.slug);
    let source = run_view::capture(app);
    let request = Edit::default();
    state.with_mut(|s| {
        s.pending = true;
        s.request = request.clone();
        s.error = None;
    });
    source.clone().spawn(async move {
        let result = match source.endpoint() {
            Ok(endpoint) => {
                endpoint
                    .preflight_pool(PreflightPool {
                        selection: selection.clone(),
                        requirements: actual,
                    })
                    .await
            }
            Err(error) => Err(error),
        };
        if !source.current() || state.try_peek().is_err() || state.peek().request != request {
            return;
        }
        state.with_mut(|s| {
            s.pending = false;
            match result {
                Ok(view)
                    if view.selection == selection
                        && view
                            .routes
                            .iter()
                            .any(|r| r.admission_eligible(reset_policy)) =>
                {
                    on_select.call((selection, label))
                }
                Ok(view) => s.error = Some(unavailable_reason(&view.routes)),
                Err(_) => {
                    s.error =
                        Some("Couldn't check this alias. Your selection wasn't changed.".into())
                }
            }
        });
    });
}

fn unavailable_reason(routes: &[RoutePreflight]) -> String {
    let reasons = routes
        .iter()
        .flat_map(|r| &r.reasons)
        .map(|r| r.label())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join("; ");
    if reasons.is_empty() {
        if routes.is_empty() {
            "No routes are configured for this alias.".into()
        } else {
            "Couldn't select this alias. Your selection wasn't changed.".into()
        }
    } else {
        reasons
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_routes_and_missing_reasons_have_visible_explanations() {
        assert_eq!(
            unavailable_reason(&[]),
            "No routes are configured for this alias."
        );
        let mut route = RoutePreflight {
            target_id: "t".into(),
            provider_id: "p".into(),
            account_id: "a".into(),
            model_id: "m".into(),
            reasons: vec![],
        };
        assert!(!unavailable_reason(&[route.clone()]).is_empty());
        route.reasons.push(RouteUnavailable::AccountDisabled);
        assert_eq!(
            unavailable_reason(&[route]),
            RouteUnavailable::AccountDisabled.label()
        );
    }
}

#[component]
pub(crate) fn PoolAliasPicker(
    app: Signal<AppState>,
    selected: Option<ModelSelection>,
    on_select: EventHandler<(ModelSelection, String)>,
    #[props(default)] requirements: CapabilityRequirements,
    #[props(default = true)] active: bool,
) -> Element {
    let mut state = use_signal(Picker::default);
    use_effect(move || {
        if active
            && state.peek().page.is_none()
            && state.peek().source.is_none()
            && !state.peek().pending
        {
            refresh(app, state, false);
        }
    });
    let stale = state.read().source.as_ref().is_some_and(|s| !s.current());
    let search = state.read().search.to_lowercase();
    let rows = state
        .read()
        .page
        .as_ref()
        .map(|p| {
            p.pools
                .iter()
                .flat_map(|pool| {
                    pool.configuration
                        .aliases
                        .iter()
                        .map(move |alias| (pool.clone(), alias.clone()))
                })
                .filter(|(pool, alias)| {
                    format!(
                        "{} {} {} {}",
                        pool.configuration.slug, pool.configuration.label, alias.slug, alias.label
                    )
                    .to_lowercase()
                    .contains(&search)
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    rsx! {
        section { aria_label: "Saved pool aliases", class: "grid gap-2",
            Input { value: state.read().search.clone(), aria_label: "Search saved pool aliases", placeholder: "Search Pools", disabled: !active,
                oninput: move |e: FormEvent| state.with_mut(|s| s.search = e.value()) }
            if stale { p { role: "status", class: "text-xs text-kanto-muted", "Something changed. Refresh the aliases." } }
            if let Some(error) = state.read().error.clone() { p { role: "alert", class: "text-xs text-kanto-warning", "{error}" } }
            Button { disabled: !active || (!stale && state.read().pending), onclick: move |_| {
                if stale { state.with_mut(|s| { s.pending = false; s.request = Edit::default(); }); }
                refresh(app, state, false);
            }, "Read saved aliases" }
            if state.read().pending && !stale { p { role: "status", "Checking saved routes…" } }
            else if state.read().page.as_ref().is_some_and(|p| p.pools.is_empty()) { p { class: "text-xs text-kanto-muted", "No pools yet. Create one in Pools & models." } }
            for (pool, alias) in rows {
                Button { key: "{pool.id}:{alias.id.clone().unwrap_or_default()}", disabled: !active || stale || state.read().pending || pool.retired || pool.configuration.paused,
                    aria_pressed: selected.as_ref().is_some_and(|s| matches!(s, ModelSelection::PoolAlias { pool_id, alias_id, revision } if pool_id == &pool.id && Some(alias_id) == alias.id.as_ref() && *revision == pool.revision)),
                    onclick: { let pool = pool.clone(); let alias = alias.clone(); let required = requirements.clone(); move |_| choose(app, state, pool.clone(), alias.clone(), required.clone(), on_select) },
                    span { "{pool.configuration.slug}/{alias.slug}" }
                    small { " · {alias.label} · {alias.targets.iter().filter(|t| t.enabled).count()} mapped targets" }
                    if pool.retired { " · Retired" } else if pool.configuration.paused { " · Paused" }
                }
            }
            if state.read().page.as_ref().is_some_and(|p| p.next_after.is_some()) {
                Button { disabled: !active || stale || state.read().pending, onclick: move |_| refresh(app, state, true), "More aliases" }
            }
        }
    }
}

#[component]
pub(crate) fn ComposerPoolSelection(
    mut app: Signal<AppState>,
    #[props(default = true)] active: bool,
    #[props(default)] on_selected: EventHandler<()>,
) -> Element {
    let selected = app.read().runtime.model_selection.clone();
    let requirements = CapabilityRequirements {
        reasoning: Some(app.read().effective_thinking()),
        ..Default::default()
    };
    rsx! { PoolAliasPicker { app, selected, requirements, active,
        on_select: move |(selection, label): (ModelSelection, String)| {
            app.with_mut(|s| s.runtime.select_pool(selection, label));
            crate::features::conversations::run::persist_runtime(app);
            on_selected.call(());
        }
    } }
}
