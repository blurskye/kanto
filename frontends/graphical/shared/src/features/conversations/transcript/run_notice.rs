//! Retry countdown and the controls for one stopped chat run.
use crate::{
    features::{
        attention,
        conversations::state::{ChatMessage, MessageRole},
        run_view,
    },
    models::AppState,
    platform::clock::{now_nanos, now_seconds},
    primitives::controls::Button,
};
use dioxus::prelude::*;
use kanto_client::{
    connection::{ClientError, RuntimeConnection},
    providers::ProviderAccountsConnection,
};
use kanto_contracts::{
    providers::inventory,
    runs::{RunStop, UsageLimitResume},
};
use kanto_frontend_shared::presentation::{resets::resets_in, runtime_selection::is_ready};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Retry {
    pub(super) deadline: u128,
    pub(super) attempt: u32,
}

impl Retry {
    pub(crate) fn new(attempt: u32, delay_ms: u64) -> Self {
        Self {
            deadline: now_nanos() / 1_000_000 + u128::from(delay_ms),
            attempt,
        }
    }

    fn label(self, now: u128) -> String {
        let seconds = self.deadline.saturating_sub(now).div_ceil(1000);
        if seconds == 0 {
            "Retrying…".into()
        } else {
            format!("Retrying in {seconds}s…")
        }
    }
}

#[component]
pub(super) fn RetryLabel(retry: Retry) -> Element {
    let mut now = use_signal(|| now_nanos() / 1_000_000);
    use_future(move || async move {
        loop {
            let remaining = retry.deadline.saturating_sub(now_nanos() / 1_000_000);
            if remaining == 0 {
                now.set(retry.deadline);
                break;
            }
            let tick = 1 + (remaining - 1) % 1000;
            futures_timer::Delay::new(Duration::from_millis(tick as u64)).await;
            now.set(now_nanos() / 1_000_000);
        }
    });
    rsx! { span { class: "activity-label", aria_live: "polite", {retry.label(now())} } }
}

// The server writes this marker in history; the typed inspection supplies its controls.
pub(super) fn is_limit(message: &ChatMessage) -> bool {
    message.content == "Usage limit reached."
        && (message.role == MessageRole::Error
            || (message.role == MessageRole::Assistant && !message.persisted))
}

#[component]
pub(super) fn LimitNotice(app: Signal<AppState>, chat_id: i64, latest: bool) -> Element {
    let live = try_consume_context::<attention::Live>();
    let popover = crate::routes::use_wide_layout() && cfg!(target_arch = "wasm32");
    let menu_id = format!("limit-accounts-{}", dioxus::core::current_scope_id().0);
    let mut open = use_signal(|| false);
    let mut saving = use_signal(|| false);
    let mut notice = use_signal(|| None::<(String, UsageLimitResume)>);
    let mut accounts = use_signal(|| None::<Vec<(String, String)>>);

    use_resource(use_reactive!(|(chat_id, latest)| {
        if let Some(live) = live {
            let _ = (live.runs)();
        }
        let source = run_view::capture(app);
        let known_run = notice.peek().as_ref().map(|(id, _)| id.clone());
        async move {
            if !latest || chat_id <= 0 || source.chat_id != chat_id {
                return;
            }
            let result = async {
                source.revalidate().await?;
                let endpoint = source.endpoint()?;
                if let Some(id) = known_run {
                    let run = endpoint
                        .inspect_run(&id)
                        .await?
                        .ok_or(ClientError::InvalidResponse)?;
                    if run.chat_id != chat_id {
                        return Err(ClientError::InvalidResponse);
                    }
                    return run
                        .usage_limit
                        .map(|state| (id, state))
                        .ok_or(ClientError::InvalidResponse);
                }
                let tree = endpoint.workers(chat_id).await?;
                let root = tree.root_run_id.ok_or(ClientError::InvalidResponse)?;
                let root = endpoint
                    .inspect_run(&root)
                    .await?
                    .ok_or(ClientError::InvalidResponse)?;
                if root.chat_id != chat_id {
                    return Err(ClientError::InvalidResponse);
                }
                if let Some(next) = &root.latest_continuation_run_id {
                    if let Some(run) = endpoint.inspect_run(next).await? {
                        if run.chat_id == chat_id {
                            if let Some(state) = run.usage_limit {
                                return Ok((run.run_id, state));
                            }
                        }
                    }
                }
                root.usage_limit
                    .map(|state| (root.run_id, state))
                    .ok_or(ClientError::InvalidResponse)
            }
            .await;
            if source.current() && !saving() {
                if let Ok(result) = result {
                    notice.set(Some(result));
                }
            }
        }
    }));

    let Some((run_id, state)) = notice() else {
        return rsx! { div { class: "activity-line text-kanto-primary", "Usage limit reached" } };
    };
    let RunStop::UsageLimit {
        provider,
        account_label,
        account_id,
        model,
        resets_at,
    } = &state.stop;
    let provider_id = provider.clone();
    let excluded = account_id.clone();
    let provider = inventory::find_provider(provider).map_or(provider.as_str(), |info| info.label);
    let details = format!("{provider} · {account_label} · {model}");
    let title = format!("Usage limit reached · {provider}");
    let resumed = state.resumed.as_ref().map(|resumed| {
        if resumed.account_label == *account_label && resets_at.is_some_and(|at| resumed.at >= at) {
            "Resumed at reset".into()
        } else {
            format!("Resumed on {provider} · {}", resumed.account_label)
        }
    });
    let pending = saving();
    let armed = state.resume_at_reset;
    let change = EventHandler::new(move |account: Option<String>| {
        if saving() {
            return;
        }
        let source = run_view::capture(app);
        if !source.current() || source.chat_id != chat_id {
            return;
        }
        let run_id = run_id.clone();
        saving.set(true);
        open.set(false);
        source.clone().spawn(async move {
            let result = async {
                source.revalidate().await?;
                let endpoint = source.endpoint()?;
                if let Some(account) = account {
                    endpoint.resume_run(&run_id, &account).await?;
                    // The continuation is already committed; a missed read cannot turn it into a write failure.
                    Ok(endpoint
                        .inspect_run(&run_id)
                        .await
                        .ok()
                        .flatten()
                        .and_then(|run| run.usage_limit))
                } else {
                    endpoint
                        .set_resume_at_reset(&run_id, !armed)
                        .await
                        .map(Some)
                }
            }
            .await;
            if source.current() {
                saving.set(false);
                match result {
                    Ok(Some(saved)) => notice.set(Some((run_id, saved))),
                    Ok(None) => {}
                    Err(_) => {
                        let mut app = app;
                        app.write().ui.shortcut_status = Some("Couldn't save. Try again.".into());
                        crate::features::shortcuts::clear_shortcut_status(app);
                    }
                }
            }
        });
    });

    let load_accounts = EventHandler::new(move |()| {
        accounts.set(None);
        let source = run_view::capture(app);
        let provider_id = provider_id.clone();
        let excluded = excluded.clone();
        source.clone().spawn(async move {
            let result = async {
                source.revalidate().await?;
                source.endpoint()?.list_provider_accounts(provider_id).await
            }
            .await;
            if source.current() && (popover || open()) {
                if let Ok(items) = result {
                    accounts.set(Some(
                        items
                            .into_iter()
                            .filter(|account| account.id != excluded && is_ready(account))
                            .map(|account| (account.id, account.label))
                            .collect(),
                    ));
                }
            }
        });
    });
    let choices = rsx! {
        div { class: "limit-choices flex min-w-52 flex-col p-1",
            if let Some(accounts) = accounts() {
                if accounts.is_empty() {
                    span { class: "px-2 py-1 text-kanto-muted", "No other account" }
                }
                for (id, label) in accounts {
                    button { key: "{id}", r#type: "button", class: "cursor-pointer rounded px-2 py-1.5 text-left transition-colors duration-150 hover:bg-kanto-hover active:bg-kanto-selected motion-reduce:transition-none",
                        popovertarget: popover.then(|| menu_id.clone()),
                        popovertargetaction: popover.then_some("hide"),
                        onclick: move |_| change.call(Some(id.clone())), "{provider} · {label}"
                    }
                }
            }
            button { r#type: "button", class: "cursor-pointer border-t border-kanto-border px-2 py-1.5 text-left transition-colors duration-150 hover:bg-kanto-hover active:bg-kanto-selected motion-reduce:transition-none",
                popovertarget: popover.then(|| menu_id.clone()),
                popovertargetaction: popover.then_some("hide"),
                onclick: move |_| {
                    open.set(false);
                    dioxus::router::navigator().push(crate::routes::AppRoute::SettingsSection { section: "pools-models".into() });
                },
                "Pools & models"
            }
        }
    };
    const CONTROL: &str = "cursor-pointer rounded-md border border-kanto-border px-2 py-0.5 transition-colors duration-150 hover:bg-kanto-hover active:bg-kanto-selected aria-pressed:border-kanto-accent motion-reduce:transition-none disabled:cursor-default";
    rsx! {
        div { class: "activity-line limit-notice", title: details,
            onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape && open() { event.stop_propagation(); open.set(false); },
            svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, view_box: "0 0 24 24", class: "size-3", "aria-hidden": "true",
                circle { cx: "12", cy: "12", r: "9" }
                path { d: "M12 7v5l3 2" }
            }
            span { "{title}" }
            if let Some(resumed) = resumed {
                span { class: "activity-time", "{resumed}" }
            } else {
                if let Some(reset) = *resets_at {
                    ResetTime { key: "{reset}", reset }
                    Button { class: CONTROL, disabled: pending, aria_pressed: armed,
                        onclick: move |_| change.call(None), "Resume at reset"
                    }
                }
                if popover {
                    // The browser's top layer escapes the transcript's scroll clip and stacking context.
                    button { class: CONTROL, r#type: "button", disabled: pending,
                        popovertarget: menu_id.clone(),
                        onclick: move |_| load_accounts.call(()),
                        "Use another account"
                    }
                    div { id: menu_id, class: "limit-account-popover", "popover": "auto",
                        role: "group", aria_label: "Use another account",
                        {choices}
                    }
                } else {
                    Button { class: CONTROL, disabled: pending, aria_expanded: open(),
                        onclick: move |_| {
                            if open() { open.set(false); return; }
                            open.set(true);
                            load_accounts.call(());
                        },
                        "Use another account"
                    }
                    if open() { {choices} }
                }
            }
        }
    }
}

#[component]
fn ResetTime(reset: i64) -> Element {
    let mut now = use_signal(now_seconds);
    use_future(move || async move {
        while now() < reset {
            futures_timer::Delay::new(Duration::from_secs(1)).await;
            now.set(now_seconds());
        }
    });
    rsx! { span { class: "limit-reset-time", {resets_in(reset, now())} } }
}

#[cfg(test)]
#[test]
fn retry_label_counts_down_and_clamps_at_zero() {
    let retry = Retry {
        deadline: 1740,
        attempt: 2,
    };
    assert_eq!(retry.label(600), "Retrying in 2s…");
    assert_eq!(retry.label(1900), "Retrying…");
}
