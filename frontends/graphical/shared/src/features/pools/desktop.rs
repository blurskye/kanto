//! Wide Pools: "Default for new chats", then the pool list. A pool opens as
//! its own page (`settings/models/<pool id>`, `unsaved-<n>` for a new one)
//! with its name, the accounts it routes to and how it picks between them.
//! Each account row is a route of the pool's alias; its members follow the
//! routes, so the backend's member list never needs editing by hand.
use super::form::{number, parse_reset_policy, parse_strategy, reset_policy_id, strategy_id};
use super::*;
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::settings::kit::{
    use_detail, DetailPage, SkCard, SkIcon, SkPage, SkRow, SkSection, SkSwitch,
};
use kanto_contracts::providers::catalog::AccountCatalog;
use kanto_contracts::providers::usage::reporting::ResetPolicy;
use kanto_frontend_shared::presentation::pools::{
    alternates_label, reset_policy_label, routing_strategy_label, ROUTING_STRATEGIES,
};

const RESETS: [ResetPolicy; 3] = [
    ResetPolicy::ManualOnly,
    ResetPolicy::OnAccountExhaustion,
    ResetPolicy::OnPoolExhaustion,
];

/// The route segment an editor key opens as: the part after its scope.
fn item_of(key: &str) -> &str {
    key.split_once(':').map_or(key, |(_, item)| item)
}

/// An account choice's dropdown value. Ids never hold a newline.
fn account_value(provider_id: &str, account_id: &str) -> String {
    format!("{provider_id}\n{account_id}")
}

fn parse_account_value(value: &str) -> Option<(String, String)> {
    let (provider, account) = value.split_once('\n')?;
    (!provider.is_empty() && !account.is_empty()).then(|| (provider.to_owned(), account.to_owned()))
}

fn accounts_meta(count: usize) -> String {
    if count == 1 {
        "1 account".to_owned()
    } else {
        format!("{count} accounts")
    }
}

fn provider_label(provider_id: &str) -> String {
    kanto_contracts::providers::inventory::find_provider(provider_id)
        .map_or_else(|| provider_id.to_owned(), |p| p.label.to_owned())
}

/// Selects the editor the route names: a kept draft, else the saved pool.
fn follow_route(app: Signal<AppState>, mut state: Signal<State>, item: Option<&str>) {
    let Some(item) = item else {
        if state.peek().selected.is_some() {
            state.with_mut(|s| s.selected = None);
        }
        return;
    };
    let selected = state.peek().selected.clone();
    if selected.as_deref().is_some_and(|key| item_of(key) == item) {
        return;
    }
    let wanted = format!("scope-{}:{item}", state.peek().scope_number);
    let kept = if state.peek().editors.contains_key(&wanted) {
        Some(wanted)
    } else {
        state
            .peek()
            .editors
            .keys()
            .find(|key| item_of(key) == item)
            .cloned()
    };
    if let Some(key) = kept {
        state.with_mut(|s| {
            s.selected = Some(key);
            s.error = None;
            s.preflight = None;
            s.conflict = None;
        });
        return;
    }
    let pool = state
        .peek()
        .page
        .as_ref()
        .and_then(|page| page.pools.iter().find(|p| p.id == item).cloned());
    match pool {
        Some(pool) => open(app, state, pool),
        None if selected.is_some() => state.with_mut(|s| s.selected = None),
        None => {}
    }
}

/// The list switch: saves the pool with only `paused` flipped.
fn set_paused(mut state: Signal<State>, source: run_view::Source, pool: PoolView, paused: bool) {
    if state.peek().pending || !source.current() {
        return;
    }
    let mut draft = pool.configuration.clone();
    draft.paused = paused;
    let request = SavePool {
        pool_id: Some(pool.id.clone()),
        expected_revision: pool.revision,
        draft,
    };
    state.with_mut(|s| {
        s.pending = true;
        s.error = None;
    });
    source.clone().spawn(async move {
        let result = match source.endpoint() {
            Ok(c) => c.save_pool(request).await,
            Err(error) => Err(error),
        };
        if !reply_current(state, &source) {
            return;
        }
        state.with_mut(|s| {
            s.pending = false;
            match result {
                Ok(view) => {
                    // A clean open page follows the saved pool; edits in progress stay.
                    for editor in s.editors.values_mut() {
                        let same = editor.base.as_ref().is_some_and(|b| b.id == view.id);
                        if same && !editor.dirty() {
                            editor.draft = view.configuration.clone();
                            editor.base = Some(view.clone());
                            editor.rekey();
                        }
                    }
                    s.publish(view);
                }
                Err(error) => s.error = Some(error.to_string()),
            }
        });
    });
}

/// Reads the models of an account a route uses, once, when the app's own
/// catalogs don't already hold it.
fn load_route_catalog(app: Signal<AppState>, mut state: Signal<State>, key: (String, String)) {
    if state.peek().route_catalogs.contains_key(&key)
        || app.peek().account_catalogs.contains_key(&key)
    {
        return;
    }
    let source = run_view::capture(app);
    state.with_mut(|s| {
        s.route_catalogs.insert(key.clone(), None);
    });
    source.clone().spawn(async move {
        let (provider, account) = key.clone();
        let result = match source.endpoint() {
            Ok(c) => c.list_provider_models(provider, account).await,
            Err(error) => Err(error),
        };
        if !reply_current(state, &source) {
            return;
        }
        if let Ok(catalog) = result {
            state.with_mut(|s| {
                s.route_catalogs.insert(key, Some(catalog));
            });
        }
    });
}

fn route_catalog(app: &AppState, state: &State, key: &(String, String)) -> Option<AccountCatalog> {
    app.account_catalogs
        .get(key)
        .cloned()
        .or_else(|| state.route_catalogs.get(key).cloned().flatten())
}

/// After the machine or account changed: keep drafts read-only, read again.
fn rescope(app: Signal<AppState>, mut state: Signal<State>) {
    state.with_mut(|s| {
        s.scope_number = s
            .scope_number
            .checked_add(1)
            .expect("scope epoch exhausted");
        s.source = None;
        s.page = None;
        s.selected = None;
        s.pending = false;
        s.loading = false;
        s.unconfirmed = false;
        s.error = None;
        s.conflict = None;
        s.preflight = None;
        s.catalog = None;
        s.account_lists.clear();
        s.route_catalogs.clear();
        s.request = Edit::default();
    });
    refresh(app, state, false);
}

#[component]
pub(crate) fn DesktopPools(
    app: Signal<AppState>,
    #[props(default = true)] active: bool,
) -> Element {
    let mut state = use_signal(State::default);
    let mut confirm = use_signal(|| None::<PoolRevision>);
    let mut closing = use_signal(|| false);
    let mut query = use_signal(String::new);
    let detail = use_detail();
    let item = detail.item();
    use_effect(move || {
        if active
            && state.peek().page.is_none()
            && !state.peek().loading
            && state.peek().error.is_none()
        {
            refresh(app, state, false);
        }
    });
    let loaded = use_memo(move || state.read().page.is_some());
    use_effect(use_reactive!(|item| {
        let _ = loaded();
        follow_route(app, state, item.as_deref());
    }));
    // Save or Delete went through: back to the list.
    use_effect(move || {
        if !closing() {
            return;
        }
        let done = {
            let s = state.read();
            if s.pending {
                return;
            }
            s.error.is_none()
                && s.conflict.is_none()
                && !s.unconfirmed
                && s.editor().is_some_and(|e| e.base.is_some() && !e.dirty())
        };
        closing.set(false);
        if done {
            detail.close();
        }
    });
    let stale = state.read().source.as_ref().is_some_and(|s| !s.current());
    let busy = !active || stale || state.read().pending;
    let body = if let Some(item) = item {
        let editor = state.read().editor().cloned();
        let key = state.read().selected.clone();
        match (editor, key) {
            (Some(_), Some(key)) => rsx! {
                PoolDetail { key: "{key}", app, state, editor_key: key.clone(), active: active && !stale,
                    on_save: move |_| {
                        save_editor(state);
                        if state.peek().pending { closing.set(true); }
                    },
                    on_cancel: move |_| {
                        state.with_mut(|s| {
                            let Some(key) = s.selected.clone() else { return };
                            let Some(e) = s.editors.get_mut(&key) else { return };
                            match e.base.clone() {
                                Some(base) if e.dirty() => {
                                    e.draft = base.configuration;
                                    e.numbers.clear();
                                    e.invalid_numbers.clear();
                                    e.activity.edited();
                                    e.rekey();
                                }
                                Some(_) => {}
                                None => {
                                    s.editors.remove(&key);
                                    s.selected = None;
                                }
                            }
                            s.error = None;
                        });
                        detail.close();
                    },
                    on_delete: move |request: PoolRevision| confirm.set(Some(request)),
                }
            },
            _ => rsx! {
                DetailPage { title: if item.starts_with("unsaved-") { "Add pool".to_owned() } else { item.clone() },
                    p { class: "sk-note", role: "status",
                        if !loaded() { "Loading…" }
                        else if item.starts_with("unsaved-") { "This draft is gone." }
                        else { "This pool no longer exists." }
                    }
                }
            },
        }
    } else {
        let needle = query().to_lowercase();
        let pools: Vec<_> = state
            .read()
            .page
            .as_ref()
            .map(|p| p.pools.iter().filter(|p| !p.retired).cloned().collect())
            .unwrap_or_default();
        let searchable = pools.len() > 4;
        let rows: Vec<_> = pools
            .into_iter()
            .filter(|p| {
                p.configuration.label.to_lowercase().contains(&needle)
                    || p.configuration.slug.contains(&needle)
            })
            .collect();
        let kept: Vec<_> = state
            .read()
            .editors
            .iter()
            .filter(|(_, e)| e.base.is_none() || !e.source.current())
            .map(|(key, e)| {
                let title = if e.draft.label.trim().is_empty() {
                    "New pool".to_owned()
                } else {
                    e.draft.label.clone()
                };
                let meta = if e.source.current() {
                    "Not saved yet"
                } else {
                    "Read-only draft"
                };
                (key.clone(), title, meta)
            })
            .collect();
        let empty = loaded() && rows.is_empty() && kept.is_empty();
        let more = state
            .read()
            .page
            .as_ref()
            .is_some_and(|p| p.next_after.is_some());
        let source = state.read().source.clone();
        rsx! {
          SkPage { label: "Pools and models",
            crate::features::settings::defaults::DesktopDefaults { app, active }
            SkSection { title: "Pools",
                actions: rsx! {
                    Button { r#type: "button", class: "sk-btn", disabled: busy,
                        onclick: move |_| {
                            new_pool(app, state, false);
                            if let Some(key) = state.peek().selected.clone() { detail.open(item_of(&key)); }
                        },
                        SkIcon { name: "plus" } "Add pool"
                    }
                },
                if searchable {
                    Input { class: "sk-input pool-search", r#type: "search", aria_label: "Search pools", placeholder: "Search pools", value: query(), oninput: move |e: FormEvent| query.set(e.value()) }
                }
                SkCard {
                    for pool in rows {
                        SkRow { key: "{pool.id}", title: pool.configuration.label.clone(), meta: accounts_meta(pool.configuration.members.len()),
                            onclick: { let id = pool.id.clone(); move |_| detail.open(id.clone()) },
                            end: rsx! {
                                SkSwitch { label: "{pool.configuration.label} on", value: !pool.configuration.paused, disabled: busy || source.is_none(),
                                    on_change: { let pool = pool.clone(); let source = source.clone(); move |on: bool| if let Some(source) = source.clone() { set_paused(state, source, pool.clone(), !on) } } }
                            },
                        }
                    }
                    for (key, title, meta) in kept {
                        SkRow { key: "{key}", title, meta, onclick: { let key = key.clone(); move |_| detail.open(item_of(&key)) } }
                    }
                    if empty { div { class: "sk-empty", "No pools" } }
                    else if !loaded() && state.read().loading { div { class: "sk-empty", "Loading…" } }
                }
                if more {
                    Button { r#type: "button", class: "sk-btn ghost pool-more", disabled: busy || state.read().loading, onclick: move |_| refresh(app, state, true), "Show more" }
                }
            }
          }
        }
    };
    rsx! {
        style { dangerous_inner_html: include_str!("../../../assets/settings-ai-models.css") }
        if stale {
            p { class: "sk-alert", role: "alert", "The machine or account changed. Drafts here are read-only." }
            Button { r#type: "button", class: "sk-btn", disabled: !active, onclick: move |_| rescope(app, state), "Use current computer" }
        }
        if let Some(error) = state.read().error.clone().filter(|_| detail.item().is_none()) {
            p { class: "sk-alert", role: "alert", "{error}" }
        }
        {body}
        crate::primitives::motion::Presented { open: active && state.read().conflict.is_some() && state.read().conflict_key.is_some(),
            if active { if let (Some(remote), Some(editor_key)) = (state.read().conflict.clone(), state.read().conflict_key.clone()) {
                conflict::PoolConflictDialog { state, remote, editor_key }
            } }
        }
        crate::primitives::motion::Presented { open: active && confirm().is_some(),
            if active { if let Some(request) = confirm() {
                crate::features::dialogs::ConfirmSettingsActionDialog { title: "Delete this pool?", description: "", action: "Delete",
                    on_cancel: move |_| confirm.set(None),
                    on_confirm: move |_| {
                        confirm.set(None);
                        retire(state, request.clone());
                        if state.peek().pending { closing.set(true); }
                    }
                }
            } }
        }
    }
}

/// One pool as its own page: Name, Accounts, Routing, then Delete / Cancel / Save.
#[component]
fn PoolDetail(
    app: Signal<AppState>,
    mut state: Signal<State>,
    editor_key: String,
    active: bool,
    on_save: EventHandler<()>,
    on_cancel: EventHandler<()>,
    on_delete: EventHandler<PoolRevision>,
) -> Element {
    // Model lists for every account a route uses.
    use_effect(move || {
        let wanted: Vec<_> = state
            .read()
            .editor()
            .map(|e| {
                e.draft
                    .aliases
                    .iter()
                    .flat_map(|a| &a.targets)
                    .map(|t| (t.provider_id.clone(), t.account_id.clone()))
                    .collect()
            })
            .unwrap_or_default();
        for key in wanted {
            load_route_catalog(app, state, key);
        }
    });
    let s = state.read();
    let Some(editor) = s.editors.get(&editor_key).cloned() else {
        return rsx! {};
    };
    let pending = s.pending;
    let editable =
        active && editor.source.current() && !editor.base.as_ref().is_some_and(|p| p.retired);
    let can_save = editable
        && !pending
        && !s.unconfirmed
        && editor.dirty()
        && !editor.activity.composing
        && editor.invalid_numbers.is_empty();
    let draft = editor.draft.clone();
    let title = if draft.label.trim().is_empty() {
        if editor.base.is_some() {
            draft.slug.clone()
        } else {
            "Add pool".to_owned()
        }
    } else {
        draft.label.clone()
    };
    let picked_as = draft
        .aliases
        .first()
        .map(|a| a.slug.clone())
        .filter(|slug| !slug.is_empty())
        .unwrap_or_else(|| draft.slug.clone());
    let accounts = account_choices(&app.read(), &s);
    let account_options: Vec<DropdownOption> = accounts
        .iter()
        .map(|a| DropdownOption {
            value: account_value(&a.provider_id, &a.id),
            label: format!("{} · {}", provider_label(&a.provider_id), a.label),
        })
        .collect();
    let first_free = accounts
        .iter()
        .find(|a| {
            !draft.aliases.first().is_some_and(|alias| {
                alias
                    .targets
                    .iter()
                    .any(|t| t.provider_id == a.provider_id && t.account_id == a.id)
            })
        })
        .or(accounts.first())
        .map(|a| (a.provider_id.clone(), a.id.clone()));
    let several = draft.aliases.len() > 1;
    let mut routes = vec![];
    let mut count = 0;
    for (alias_index, alias) in draft.aliases.iter().enumerate() {
        let heading = several.then(|| alias.label.clone());
        for (target_index, target) in alias.targets.iter().enumerate() {
            count += 1;
            let key = (target.provider_id.clone(), target.account_id.clone());
            let value = account_value(&key.0, &key.1);
            let mut accounts = account_options.clone();
            if !accounts.iter().any(|o| o.value == value) {
                accounts.push(DropdownOption {
                    value: value.clone(),
                    label: format!("{} (unavailable)", key.1),
                });
            }
            let mut models: Vec<DropdownOption> = route_catalog(&app.read(), &s, &key)
                .map(|c| {
                    c.models
                        .iter()
                        .map(|m| DropdownOption {
                            value: m.id.clone(),
                            label: m.label.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !target.model_id.is_empty() && !models.iter().any(|o| o.value == target.model_id) {
                models.push(DropdownOption {
                    value: target.model_id.clone(),
                    label: target.model_id.clone(),
                });
            }
            let row_key = editor
                .target_keys
                .get(alias_index)
                .and_then(|k| k.get(target_index))
                .copied()
                .unwrap_or_default();
            routes.push((
                (target_index == 0).then(|| heading.clone()).flatten(),
                alias_index,
                target_index,
                count,
                row_key,
                value,
                accounts,
                target.model_id.clone(),
                models,
                target.enabled,
                key,
            ));
        }
    }
    let invalid = editor
        .invalid_numbers
        .iter()
        .any(|f| f == "concurrency" || f == "queue-deadline");
    let error = s.error.clone();
    let unconfirmed = s.unconfirmed;
    let conflict = s.conflict.is_some();
    let base = editor.base.clone().filter(|p| !p.retired);
    let is_new = editor.base.is_none();
    let strategies: Vec<DropdownOption> = ROUTING_STRATEGIES
        .iter()
        .map(|&r| DropdownOption {
            value: strategy_id(r).into(),
            label: routing_strategy_label(r).into(),
        })
        .collect();
    let alternates: Vec<DropdownOption> = (0..=2u8)
        .map(|n| DropdownOption {
            value: n.to_string(),
            label: alternates_label(n).into(),
        })
        .collect();
    let resets: Vec<DropdownOption> = RESETS
        .iter()
        .map(|&r| DropdownOption {
            value: reset_policy_id(r).into(),
            label: reset_policy_label(r).into(),
        })
        .collect();
    drop(s);
    rsx! {
        DetailPage { title,
            footer: rsx! {
                if let Some(base) = base {
                    Button { r#type: "button", class: "sk-btn danger", disabled: !editable || pending,
                        onclick: move |_| on_delete.call(PoolRevision { pool_id: base.id.clone(), expected_revision: base.revision }), "Delete" }
                }
                span { class: "grow" }
                Button { r#type: "button", class: "sk-btn", disabled: pending, onclick: move |_| on_cancel.call(()), "Cancel" }
                Button { r#type: "button", class: "sk-btn primary", disabled: !can_save, onclick: move |_| on_save.call(()),
                    if pending { "Saving…" } else if is_new { "Add" } else { "Save" }
                }
            },
            fieldset { class: "sk-form sk-fieldset pool-form", disabled: !editable,
                oncompositionstart: move |_| state.with_mut(|s| { let Some(key) = s.selected.clone() else { return }; if let Some(e) = s.editors.get_mut(&key) { e.activity.composition(true); } }),
                oncompositionend: move |_| state.with_mut(|s| { let Some(key) = s.selected.clone() else { return }; if let Some(e) = s.editors.get_mut(&key) { e.activity.composition(false); } }),
                label { class: "sk-field",
                    span { "Name" }
                    Input { class: "sk-input", value: draft.label.clone(), oninput: move |e: FormEvent| state.with_mut(|s| s.set_name_with_alias(e.value())) }
                    if !picked_as.is_empty() { small { "Chats pick it as " code { "{picked_as}" } } }
                }
                section { aria_label: "Accounts",
                    div { class: "sk-section-head",
                        h2 { "Accounts" }
                        Button { r#type: "button", class: "sk-btn", disabled: !editable || first_free.is_none(),
                            onclick: move |_| if let Some((provider, account)) = first_free.clone() { state.with_mut(|s| s.add_route(provider, account)) },
                            SkIcon { name: "plus" } "Add account"
                        }
                    }
                    div { class: "sk-card",
                        for (heading, alias_index, target_index, n, row_key, value, accounts, model, models, enabled, account) in routes {
                            Fragment { key: "{row_key}",
                            if let Some(heading) = heading { div { class: "mdl-eyebrow", span { "{heading}" } } }
                            div { class: "pool-account", role: "group", aria_label: "Account {n}",
                                div { class: "pool-pick",
                                    Dropdown { value, options: accounts, aria_label: "Account {n}",
                                        on_change: move |value: String| if let Some((provider, account)) = parse_account_value(&value) {
                                            state.with_mut(|s| s.set_route_account(alias_index, target_index, provider, account));
                                        } }
                                }
                                div { class: "pool-pick",
                                    Dropdown { value: model, options: models, aria_label: "Account {n} model", searchable: true,
                                        on_change: { let account = account.clone(); move |id: String| {
                                            let found = route_catalog(&app.peek(), &state.peek(), &account).and_then(|c| c.models.into_iter().find(|m| m.id == id));
                                            if let Some(model) = found {
                                                state.with_mut(|s| s.edit(|d| { if let Some(t) = d.aliases.get_mut(alias_index).and_then(|a| a.targets.get_mut(target_index)) { t.model_id = model.id; t.protocol = model.protocol; } }));
                                            }
                                        } } }
                                }
                                SkSwitch { label: "Account {n} on", value: enabled, disabled: !editable,
                                    on_change: move |on: bool| state.with_mut(|s| s.edit(|d| { if let Some(t) = d.aliases.get_mut(alias_index).and_then(|a| a.targets.get_mut(target_index)) { t.enabled = on; } })) }
                                Button { r#type: "button", class: "sk-btn ghost pool-remove", aria_label: "Remove account {n}", disabled: !editable,
                                    onclick: move |_| state.with_mut(|s| s.remove_route(alias_index, target_index)),
                                    SkIcon { name: "x" }
                                }
                            }
                            }
                        }
                        if count == 0 { div { class: "sk-empty", "No accounts" } }
                    }
                }
                section { aria_label: "Routing",
                    div { class: "sk-section-head", h2 { "Routing" } }
                    SkCard {
                        SkRow { title: "Pick accounts by",
                            end: rsx! { div { class: "sk-control",
                                Dropdown { value: strategy_id(draft.strategy), options: strategies, aria_label: "Pick accounts by",
                                    on_change: move |v: String| state.with_mut(|s| s.edit(|d| d.strategy = parse_strategy(&v))) }
                            } }
                        }
                        SkRow { title: "Try other accounts",
                            end: rsx! { div { class: "sk-control",
                                Dropdown { value: draft.max_alternates.min(2).to_string(), options: alternates, aria_label: "Try other accounts",
                                    on_change: move |v: String| if let Ok(n) = v.parse::<u8>() { state.with_mut(|s| s.edit(|d| d.max_alternates = n)) } }
                            } }
                        }
                        SkRow { title: "Requests at once",
                            end: rsx! { div { class: "sk-control",
                                RoutingNumber { state, field: "concurrency", label: "Requests at once", value: u64::from(draft.limits.concurrent_operations), min: 1, max: 256,
                                    on_value: move |n: u64| state.with_mut(|s| s.edit(|d| d.limits.concurrent_operations = n as u16)) }
                            } }
                        }
                        SkRow { title: "Max queue wait",
                            end: rsx! { div { class: "sk-control",
                                span { class: "sk-suffix",
                                    RoutingNumber { state, field: "queue-deadline", label: "Max queue wait in seconds", value: u64::from(draft.queue_deadline_seconds), min: 0, max: 3600,
                                        on_value: move |n: u64| state.with_mut(|s| s.edit(|d| d.queue_deadline_seconds = n as u32)) }
                                    small { "seconds" }
                                }
                            } }
                        }
                        SkRow { title: "Use a saved reset",
                            end: rsx! { div { class: "sk-control",
                                Dropdown { value: reset_policy_id(draft.reset_policy), options: resets, aria_label: "Use a saved reset",
                                    on_change: move |v: String| state.with_mut(|s| s.edit(|d| d.reset_policy = parse_reset_policy(&v))) }
                            } }
                        }
                    }
                    if invalid { p { class: "sk-alert pool-alert", role: "alert", "Requests at once takes 1 to 256; Max queue wait takes 0 to 3600." } }
                }
            }
            if !editor.source.current() { p { class: "sk-note", role: "status", "Draft from another machine. It's read-only here." } }
            if conflict { p { class: "sk-note", role: "status", "This pool changed elsewhere. Review the comparison." } }
            if unconfirmed {
                p { class: "sk-alert", role: "alert", "Couldn't confirm the save. Check the saved pools before saving again." }
                Button { r#type: "button", class: "sk-btn", disabled: !active, onclick: move |_| refresh(app, state, false), "Check saved pools" }
            } else if let Some(error) = error { p { class: "sk-alert", role: "alert", "{error}" } }
        }
    }
}

/// A whole-number routing field. What was typed stays as typed; only a valid
/// number reaches the draft, and an invalid one blocks Save.
#[component]
fn RoutingNumber(
    mut state: Signal<State>,
    field: String,
    label: String,
    value: u64,
    min: u64,
    max: u64,
    on_value: EventHandler<u64>,
) -> Element {
    let text = state
        .read()
        .editor()
        .and_then(|e| e.numbers.get(&field))
        .cloned()
        .unwrap_or_else(|| value.to_string());
    let invalid = number(&text, min, max).is_none();
    rsx! {
        Input { class: "sk-input", r#type: "text", inputmode: "numeric", aria_label: label, aria_invalid: invalid, value: text,
            oninput: move |event: FormEvent| {
                let text = event.value();
                let parsed = number(&text, min, max);
                state.with_mut(|s| {
                    let Some(key) = s.selected.clone() else { return };
                    if let Some(editor) = s.editors.get_mut(&key) {
                        editor.numbers.insert(field.clone(), text);
                        editor.activity.edited();
                        if parsed.is_some() { editor.invalid_numbers.remove(&field); } else { editor.invalid_numbers.insert(field.clone()); }
                    }
                });
                if let Some(value) = parsed { on_value.call(value); }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Editors hold a run source, which needs a Dioxus scope to capture.
    fn with_source(test: impl FnOnce(run_view::Source)) {
        let mut dom = VirtualDom::new(|| rsx! {});
        dom.rebuild_in_place();
        dom.in_scope(ScopeId::ROOT, || {
            let app = Signal::new(AppState::default());
            test(run_view::capture(app));
        });
    }

    fn editing(draft: PoolDraft, source: run_view::Source) -> State {
        let mut state = State::default();
        state
            .editors
            .insert("scope-0:unsaved-0".into(), Editor::new(None, draft, source));
        state.selected = Some("scope-0:unsaved-0".into());
        state
    }

    #[test]
    fn route_items_and_account_values_round_trip() {
        assert_eq!(item_of("scope-3:pool-42"), "pool-42");
        assert_eq!(item_of("scope-0:unsaved-7"), "unsaved-7");
        let value = account_value("openai", "work account");
        assert_eq!(
            parse_account_value(&value),
            Some(("openai".into(), "work account".into()))
        );
        assert_eq!(parse_account_value("openai"), None);
        assert_eq!(accounts_meta(1), "1 account");
        assert_eq!(accounts_meta(3), "3 accounts");
    }

    #[test]
    fn accounts_are_routes_of_one_alias_and_members_follow_them() {
        with_source(|source| {
            let mut state = editing(PoolDraft::default(), source);
            state.set_name_with_alias("Opus 5.5".into());
            state.add_route("anthropic".into(), "work".into());
            state.add_route("anthropic".into(), "home".into());
            let draft = &state.editor().unwrap().draft;
            assert_eq!(draft.slug, "opus-5-5");
            assert_eq!(draft.aliases.len(), 1);
            assert_eq!(draft.aliases[0].slug, "opus-5-5");
            assert_eq!(draft.aliases[0].label, "Opus 5.5");
            assert_eq!(draft.aliases[0].targets.len(), 2);
            assert_eq!(draft.members.len(), 2);

            // Renaming keeps the alias in step while it still matches.
            state.set_name_with_alias("Opus".into());
            let draft = &state.editor().unwrap().draft;
            assert_eq!(
                (
                    draft.aliases[0].label.as_str(),
                    draft.aliases[0].slug.as_str()
                ),
                ("Opus", "opus")
            );
            assert_eq!(draft.aliases[0].declared_identity, "Opus");

            // Moving a route to an account already used drops the one left unrouted.
            state.set_route_account(0, 1, "anthropic".into(), "work".into());
            let draft = &state.editor().unwrap().draft;
            assert_eq!(draft.members.len(), 1);
            assert_eq!(draft.members[0].account_id, "work");
            assert!(draft.aliases[0].targets[1].model_id.is_empty());

            state.remove_route(0, 0);
            assert_eq!(state.editor().unwrap().draft.members.len(), 1);
            state.remove_route(0, 0);
            let editor = state.editor().unwrap();
            assert!(editor.draft.members.is_empty());
            assert_eq!(editor.target_keys[0].len(), 0);
        });
    }

    #[test]
    fn a_saved_pool_keeps_its_slugs_when_renamed() {
        with_source(|source| {
            let mut draft = PoolDraft::default();
            draft.slug = "team".into();
            draft.label = "Team".into();
            let mut state = editing(draft.clone(), source.clone());
            state.add_route("openai".into(), "a".into());
            let draft = state.editor().unwrap().draft.clone();
            let base = PoolView {
                id: "p1".into(),
                revision: 1,
                retired: false,
                default_provider: None,
                configuration: draft.clone(),
            };
            state
                .editors
                .insert("scope-0:p1".into(), Editor::new(Some(base), draft, source));
            state.selected = Some("scope-0:p1".into());
            state.set_name_with_alias("Team two".into());
            let draft = &state.editor().unwrap().draft;
            assert_eq!(draft.slug, "team");
            assert_eq!(draft.aliases[0].slug, "team");
            assert_eq!(draft.aliases[0].label, "Team two");
        });
    }
}
