//! Provider-owned list/editor. Credential values exist only in the write-only form.
use super::state::{
    blocks_connection, method_kind, region_choices, AccountDraft, ConfirmedMethods, MethodKind,
};
use super::*;
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::settings::kit::{DetailPage, SkIcon, SkRow, SkSeg};
use kanto_contracts::providers::accounts::*;
use kanto_frontend_shared::presentation::connection_methods::{
    connectable_providers, methods, offers_method_choice, provider_connection_label, support_tag,
};

#[component]
pub(crate) fn ProvidersAccountsPanel(
    mut app: Signal<AppState>,
    #[props(default = true)] active: bool,
    #[props(default)] compact: bool,
) -> Element {
    let mut query = use_signal(String::new);
    let mut open = use_signal(|| false);
    let mut detail = use_signal(|| true);
    let mut discard = use_signal(|| false);
    let mut draft = use_signal(AccountDraft::default);
    let mut provider_drafts = use_signal(crate::features::connections::CredentialDrafts::default);
    let mut pending = use_signal(|| false);
    let mut error = use_signal(|| Option::<String>::None);
    let action = use_signal(|| Option::<String>::None);
    let mut refreshes = use_signal(Refreshes::default);
    let mut flight = use_signal(crate::features::draft::Edit::default);
    let mut journal = use_signal(|| Option::<AccountOperationPage>::None);
    let mut journal_source = use_signal(|| Option::<crate::features::run_view::Source>::None);
    let mut journal_generation = use_signal(crate::features::draft::Edit::default);
    let mut journal_refresh = use_signal(|| 0u64);
    let live = try_consume_context::<crate::features::attention::Live>();
    let scope = use_memo(move || {
        let s = app.read();
        (
            s.auth.binding.clone(),
            s.auth.selection_epoch.clone(),
            s.runtime.selection_epoch.clone(),
            s.chat.selected_chat,
            s.chat.attachment_epoch,
            s.projects.selected_id.clone(),
        )
    });
    use_effect(use_reactive!(|active| {
        let _ = scope.read().clone();
        let _ = journal_refresh();
        let _ = live.map(|live| (live.accounts)());
        let generation = crate::features::draft::Edit::default();
        journal_generation.set(generation.clone());
        if !active {
            return;
        }
        let source = crate::features::run_view::capture(app);
        source.clone().spawn(async move {
            refresh_journal(
                || {
                    source.current()
                        && journal_generation
                            .try_peek()
                            .is_ok_and(|g| *g == generation)
                },
                || async {
                    source
                        .endpoint()?
                        .pending_provider_account_operations()
                        .await
                },
                |page| {
                    journal_source.set(Some(source.clone()));
                    journal.set(Some(page));
                },
            )
            .await;
        });
    }));
    let mut remove = use_signal(|| Option::<String>::None);
    let mut confirmed = use_signal(ConfirmedMethods::default);
    let mut oauth = use_signal(|| Option::<OAuthAttemptView>::None);
    let mut usage =
        use_signal(|| Option::<kanto_contracts::providers::usage::ProviderUsageView>::None);
    // Wide layout: a saved account opens as its own page at settings/providers/<id>.
    let nav = crate::features::settings::kit::use_detail();
    let mut closing = use_signal(|| Option::<String>::None);
    let mut picked = use_signal(|| false);
    // Closes the editor, and on the wide layout goes back to the list.
    let mut leave = move || {
        open.set(false);
        if !compact {
            if let Some(id) = nav.item() {
                closing.set(Some(id));
                nav.close();
            }
        }
    };
    let providers = connectable_providers();
    let initial_provider = providers[0].id.to_owned();
    let options = providers
        .iter()
        .map(|p| DropdownOption {
            value: p.id.into(),
            label: p.label.into(),
        })
        .collect::<Vec<_>>();
    let provider_id = draft.read().provider.clone();
    let provider = kanto_contracts::providers::inventory::find_provider(&provider_id);
    let method = draft.read().method_spec();
    let is_oauth = method.is_some_and(|m| method_kind(m) == MethodKind::SignIn);
    let existing = !draft.read().id.is_empty();
    // An Unofficial method asks once, before anything else is filled in.
    let warning = method
        .filter(|_| !existing)
        .and_then(|m| confirmed.read().needs_confirm(&provider_id, m.id));
    let current_journal =
        journal().filter(|_| journal_source.peek().as_ref().is_some_and(|s| s.current()));
    let connection_blocked = current_journal
        .as_ref()
        .is_none_or(|p| blocks_connection(p, &provider_id, &draft.read().id));
    let can_save = active
        && !pending()
        && draft.read().scope_current()
        && (existing && draft.read().secret.is_empty() || !connection_blocked)
        && (!existing || draft.read().revision.is_some())
        && !draft.read().activity.composing
        && !draft.read().uncertain
        && !draft.read().retained()
        && draft.read().dirty()
        && !draft.read().label.trim().is_empty()
        && provider.is_some()
        && warning.is_none()
        && (existing
            || !is_oauth
                && provider.is_some_and(|p| {
                    kanto_frontend_shared::presentation::provider_accounts::new_connection_ready(
                        &draft.read().label,
                        &draft.read().secret,
                        p.requires_credential,
                    )
                }));
    let mut save = move || {
        if !can_save
            || pending()
            || !draft.read().scope_current()
            || draft.read().uncertain
            || draft.read().activity.composing
        {
            return;
        }
        let edit = draft.read().activity.edit.clone();
        let operation = crate::features::connections::capture(app);
        let metadata_only = !draft.read().id.is_empty() && draft.read().secret.is_empty();
        let metadata = if metadata_only {
            draft.write().begin_metadata()
        } else {
            None
        };
        let connect = if metadata_only {
            None
        } else {
            draft.write().begin_connect()
        };
        if metadata_only && metadata.is_none() || !metadata_only && connect.is_none() {
            return;
        }
        let ticket = crate::features::draft::Edit::default();
        flight.set(ticket.clone());
        pending.set(true);
        error.set(None);
        spawn(async move {
            let result = if metadata_only {
                operation.update(metadata.unwrap()).await
            } else {
                operation.connect(connect.unwrap()).await
            };
            if *flight.peek() != ticket {
                return;
            }
            pending.set(false);
            match result {
                Ok(view) => {
                    let matching = draft.try_peek().is_ok_and(|d| {
                        d.activity.accepts(&edit)
                            && if metadata_only {
                                d.acknowledges_metadata(&view)
                            } else {
                                d.acknowledges(&view)
                            }
                    });
                    if matching {
                        draft.with_mut(|d| {
                            d.secret.clear();
                            d.connect_operation = None;
                            d.metadata_operation = None;
                            d.oauth_id = None;
                        });
                        leave();
                    } else {
                        draft.write().uncertain = true;
                        error.set(Some("Saved, but your later edits weren't included.".into()));
                    }
                    // A late ACK cannot consume newer exact bytes or Undo history.
                }
                Err(kanto_client::connection::ClientError::StaleContext) => {
                    draft.write().uncertain = true;
                }
                Err(refusal)
                    if refusal.definitely_rejected()
                        || matches!(refusal, kanto_client::connection::ClientError::Conflict) =>
                {
                    // A definite refusal changed nothing: release the operation and keep the input for correction.
                    error.set(Some(refused_save(&mut draft.write()).into()));
                }
                Err(_) => {
                    draft.write().uncertain = true;
                    error.set(Some("Couldn't confirm the save. Check if it saved.".into()));
                }
            }
        });
    };
    let mut save_key = save.clone();
    let oauth_provider = provider_id.clone();
    let start_oauth = move |_| {
        let waiting = oauth.peek().clone();
        if !active
            || pending()
            || !draft.read().scope_current()
            || draft.read().activity.composing
            || (draft.read().uncertain && waiting.is_none())
        {
            return;
        }
        // OAuth account discovery creates an upstream-identity record. There is
        // no ID-preserving reconnect bridge; don't silently replace this account.
        if !draft.read().id.is_empty()
            || !journal_source.peek().as_ref().is_some_and(|s| s.current())
            || journal
                .peek()
                .as_ref()
                .is_none_or(|p| blocks_connection(p, &oauth_provider, ""))
        {
            return;
        }
        // Starting again replaces a sign-in that is still waiting.
        if let Some(waiting) = waiting {
            if !draft.write().release_waiting_oauth(&waiting) {
                return;
            }
        }
        let Some(attempt_id) = draft.write().begin_oauth() else {
            return;
        };
        // Retain BEFORE sending, so even a failed/lost start ACK is inspectable.
        oauth.set(Some(OAuthAttemptView {
            id: attempt_id.clone(),
            provider_id: oauth_provider.clone(),
            status: "outcome_unknown".into(),
            verification_uri: None,
            user_code: None,
            account_id: None,
            error: None,
        }));
        let request = crate::features::connections::capture(app).oauth_start(OAuthStartIntent {
            provider_id: oauth_provider.clone(),
            method: draft.read().oauth_method().to_owned(),
            attempt_id,
            flow: draft.read().oauth_flow(),
            target: None,
        });
        pending.set(true);
        error.set(None);
        let edit = draft.read().activity.edit.clone();
        spawn(async move {
            let result = request.await;
            pending.set(false);
            if !draft.try_peek().is_ok_and(|d| d.activity.accepts(&edit)) {
                return;
            }
            match result {
                Ok(value) => oauth.set(Some(value)),
                Err(kanto_client::connection::ClientError::StaleContext) => {}
                Err(_) => {
                    draft.write().uncertain = true;
                    error.set(Some("The sign-in did not start. Start again.".into()));
                }
            }
        });
    };
    let mut check_oauth = move |_: ()| {
        if !active || pending() {
            return;
        }
        let Some(source) = draft
            .peek()
            .source
            .clone()
            .filter(|s| s.authority_current())
        else {
            return;
        };
        let Some(request) = draft.peek().original_oauth_status() else {
            return;
        };
        let provider = draft.peek().provider.clone();
        let ticket = crate::features::draft::Edit::default();
        flight.set(ticket.clone());
        pending.set(true);
        source.clone().spawn(async move {
            let result = async {
                let receipt = request.await?;
                if receipt.provider_id != provider {
                    return Err(kanto_client::connection::ClientError::InvalidResponse);
                }
                let account = if receipt.status == "connected" {
                    let id = receipt
                        .account_id
                        .clone()
                        .ok_or(kanto_client::connection::ClientError::InvalidResponse)?;
                    Some(
                        crate::features::connections::read_original_account(
                            source.clone(),
                            provider,
                            id,
                        )
                        .await?,
                    )
                } else {
                    None
                };
                Ok::<_, kanto_client::connection::ClientError>((receipt, account))
            }
            .await;
            if !flight.try_peek().is_ok_and(|current| *current == ticket) {
                return;
            }
            let Ok(mut latch) = pending.try_write() else {
                return;
            };
            *latch = false;
            drop(latch);
            if !source.authority_current() {
                return;
            }
            let Ok(mut retained) = draft.try_write() else {
                return;
            };
            match result {
                Ok((receipt, account)) if retained.oauth_id.as_ref() == Some(&receipt.id) => {
                    if retained.release_ended_oauth(&receipt) {
                        drop(retained);
                        if let Ok(mut value) = oauth.try_write() {
                            *value = None;
                        }
                        if let Ok(mut note) = error.try_write() {
                            *note = Some(
                                receipt
                                    .error
                                    .unwrap_or_else(|| "The sign-in ended. Start again.".into()),
                            );
                        }
                        journal_refresh += 1;
                        return;
                    }
                    // Still waiting on the browser or the device code: nothing to report.
                    if matches!(
                        receipt.status.as_str(),
                        "browser_authorization_required" | "device_code_required"
                    ) {
                        drop(retained);
                        if let Ok(mut value) = oauth.try_write() {
                            *value = Some(receipt);
                        }
                        return;
                    }
                    let confirmed = account
                        .as_ref()
                        .is_some_and(|row| retained.reconcile_oauth(&receipt, row));
                    // A confirmed account joins the list now, without a reload or a new selection.
                    if let Some(row) = account.as_ref().filter(|_| confirmed) {
                        crate::features::connections::upsert(&mut app.write(), row);
                    }
                    retained.uncertain = !confirmed;
                    drop(retained);
                    // Signed in: the new account is in the list, so the dialog is done.
                    if confirmed {
                        draft.set(AccountDraft::default());
                        provider_drafts.set(Default::default());
                        oauth.set(None);
                        error.set(None);
                        open.set(false);
                        return;
                    }
                    if let Ok(mut value) = oauth.try_write() {
                        *value = Some(receipt);
                    }
                    if let Ok(mut note) = error.try_write() {
                        *note = Some(
                            if confirmed {
                                "Signed in."
                            } else {
                                "The sign-in may not have finished. Check again."
                            }
                            .into(),
                        );
                    }
                }
                Ok(_) => {}
                Err(_) => {
                    if let Ok(mut note) = error.try_write() {
                        *note = Some("Couldn't check the sign-in.".into());
                    }
                }
            }
        });
    };
    let read_accounts = move |_| {
        if !active || pending() {
            return;
        }
        let Some(source) = draft
            .peek()
            .source
            .clone()
            .filter(|s| s.authority_current())
        else {
            return;
        };
        let Some(request) = draft.peek().original_status() else {
            return;
        };
        let provider = draft.peek().provider.clone();
        let ticket = crate::features::draft::Edit::default();
        flight.set(ticket.clone());
        pending.set(true);
        source.clone().spawn(async move {
            let result = async {
                let receipt = request.await?;
                if receipt.provider_id != provider {
                    return Err(kanto_client::connection::ClientError::InvalidResponse);
                }
                let account = if receipt.status == "connected" {
                    let id = receipt
                        .account_id
                        .clone()
                        .ok_or(kanto_client::connection::ClientError::InvalidResponse)?;
                    Some(
                        crate::features::connections::read_original_account(
                            source.clone(),
                            provider,
                            id,
                        )
                        .await?,
                    )
                } else {
                    None
                };
                Ok::<_, kanto_client::connection::ClientError>((receipt, account))
            }
            .await;
            if !flight.try_peek().is_ok_and(|current| *current == ticket) {
                return;
            }
            let Ok(mut latch) = pending.try_write() else {
                return;
            };
            *latch = false;
            drop(latch);
            if !source.authority_current() {
                return;
            }
            let Ok(mut retained) = draft.try_write() else {
                return;
            };
            let confirmed = match result {
                Ok((receipt, Some(account))) => retained.reconcile_account(&receipt, &account),
                Ok((receipt, None)) if retained.release_failed_account(&receipt) => {
                    drop(retained);
                    error.set(Some(
                        "The account change failed. Your input was kept.".to_owned(),
                    ));
                    journal_refresh += 1;
                    return;
                }
                _ => false,
            };
            drop(retained);
            if let Ok(mut note) = error.try_write() {
                *note = Some(
                    if confirmed {
                        "Done. Text you typed since then wasn't included."
                    } else {
                        "Not confirmed yet."
                    }
                    .into(),
                );
            }
        });
    };
    let filtered = app
        .read()
        .auth
        .accounts
        .iter()
        .filter(|a| {
            let q = query().to_lowercase();
            q.split_whitespace().all(|word| {
                format!("{} {}", a.label, a.provider_id)
                    .to_lowercase()
                    .contains(word)
            })
        })
        .cloned()
        .collect::<Vec<_>>();
    let uncertain_operations = refreshes()
        .into_iter()
        .filter(|(_, r)| !r.confirmed)
        .map(|((provider, account), r)| (provider, account, r.request.operation_id, r.source))
        .collect::<Vec<_>>();
    let no_accounts = app.read().auth.accounts.is_empty();
    // While a sign-in waits on the browser or a device code, look for its
    // result every two seconds so the dialog finishes on its own.
    use_future(move || async move {
        loop {
            futures_timer::Delay::new(std::time::Duration::from_secs(2)).await;
            let waiting = oauth.peek().as_ref().is_some_and(|attempt| {
                matches!(
                    attempt.status.as_str(),
                    "browser_authorization_required" | "device_code_required"
                )
            });
            if waiting && *open.peek() && !*pending.peek() {
                check_oauth(());
            }
        }
    });
    let mut begin_edit = move |id: String| {
        let Some(account) = app
            .peek()
            .auth
            .accounts
            .iter()
            .find(|a| a.id == id)
            .cloned()
        else {
            return;
        };
        let operation = crate::features::connections::capture(app);
        let request = operation.usage(account.provider_id.clone(), account.id.clone());
        let source = crate::features::run_view::capture(app);
        let mut retained = AccountDraft::existing(&account);
        retained.source = Some(source.clone());
        draft.set(retained);
        open.set(true);
        detail.set(true);
        oauth.set(None);
        usage.set(None);
        let edit = draft.read().activity.edit.clone();
        let provider = account.provider_id.clone();
        let id = account.id.clone();
        spawn(async move {
            let rows = match source.endpoint() {
                Ok(endpoint) => endpoint.list_provider_accounts(provider).await,
                Err(e) => Err(e),
            };
            if source.current()
                && draft
                    .try_peek()
                    .is_ok_and(|d| d.activity.accepts(&edit) && d.id == id)
            {
                match rows {
                    Ok(rows) => {
                        let saved = rows.iter().find(|a| a.id == id);
                        let matches_baseline = saved.is_some_and(|row| {
                            row.label == draft.read().baseline_label
                                && row.enabled == draft.read().enabled
                        });
                        if matches_baseline {
                            draft.write().revision = saved.and_then(|a| a.revision);
                        } else {
                            error.set(Some(
                                "This connection changed. Discard your edits to reopen it.".into(),
                            ));
                        }
                    }
                    Err(_) => error.set(Some(
                        "Could not read the account's current version. Your edits were kept."
                            .into(),
                    )),
                }
            }
            if let Ok(value) = request.await {
                if draft.try_peek().is_ok_and(|d| d.activity.accepts(&edit)) {
                    usage.set(Some(value));
                }
            }
        });
    };
    // The route's item decides which account page is open. The crumb leaving
    // a page with unsaved edits asks first and keeps the page.
    use_effect(move || {
        if compact {
            return;
        }
        let item = nav.item();
        let known = item
            .as_ref()
            .is_some_and(|id| app.read().auth.accounts.iter().any(|a| &a.id == id));
        let is_open = *open.peek();
        let current = draft.peek().id.clone();
        match item {
            Some(id) if closing.peek().as_ref() == Some(&id) => {}
            // An unconfirmed change is kept: reopen it as it is.
            Some(id) if draft.peek().retained() && current == id && !is_open => open.set(true),
            Some(id) if known && !draft.peek().retained() && (!is_open || current != id) => {
                if !is_open || !current.is_empty() {
                    error.set(None);
                    begin_edit(id);
                }
            }
            None => {
                closing.set(None);
                if is_open && !current.is_empty() {
                    if draft.peek().dirty() && !draft.peek().retained() && !*pending.peek() {
                        discard.set(true);
                        nav.open(current);
                    } else {
                        open.set(false);
                    }
                }
            }
            _ => {}
        }
    });
    let mut close = move || {
        if pending() || draft.read().activity.composing {
            return;
        }
        if draft.read().retained() {
            leave();
        } else if draft.read().dirty() {
            discard.set(true);
        } else {
            leave();
        }
    };
    let mut switch_provider = move |value: String| {
        if draft.read().activity.composing || draft.read().retained() {
            return;
        }
        // Provider-local write-only drafts, never carried into another adapter's request.
        let previous = draft.read();
        let (label, secret) = provider_drafts.write().switch(
            previous.provider.clone(),
            &value,
            previous.label.clone(),
            previous.secret.clone(),
        );
        drop(previous);
        draft.with_mut(|d| {
            d.choose_provider(&value);
            d.label = label;
            d.secret = secret;
            // The method resets, so a key typed under another one is not kept.
            d.secret.clear();
            d.edited();
        });
        oauth.set(None);
    };
    let mut check_journal = move |operation: AccountOperationView| {
        let source = crate::features::run_view::capture(app);
        let original = operation.clone();
        pending.set(true);
        spawn(async move {
            let result = async {
                let endpoint = source.endpoint()?;
                if original.kind == AccountOperationKind::OAuthSignIn {
                    let value = endpoint.provider_oauth_status(original.id.clone()).await?;
                    if !source.current() {
                        return Err(kanto_client::connection::ClientError::StaleContext);
                    }
                    // Restore only safe authorization metadata. No
                    // protected credential is read back after restart.
                    if matches!(value.status.as_str(), "failed" | "expired") {
                        if let Ok(mut retained) = draft.try_write() {
                            if retained.release_ended_oauth(&value) {
                                if let Ok(mut shown) = oauth.try_write() {
                                    *shown = None;
                                }
                            }
                        }
                        error.set(Some(
                            value
                                .error
                                .clone()
                                .unwrap_or_else(|| "The sign-in ended. Start again.".into()),
                        ));
                    } else if !open() && !draft.read().retained() {
                        let flow = if value.status == "device_code_required" {
                            OAuthFlow::DeviceCode
                        } else {
                            OAuthFlow::Browser
                        };
                        draft.set(AccountDraft {
                            provider: original.provider_id,
                            oauth_id: Some(original.id),
                            flow: Some(flow),
                            source: Some(source.clone()),
                            ..Default::default()
                        });
                        oauth.set(Some(value));
                        open.set(true);
                        detail.set(true);
                    }
                } else {
                    let _ = endpoint
                        .provider_account_operation_status(original.id)
                        .await?;
                }
                Ok::<_, kanto_client::connection::ClientError>(())
            }
            .await;
            pending.set(false);
            if !source.current() {
                return;
            }
            match result {
                Ok(()) => journal_refresh += 1,
                Err(_) => error.set(Some("Couldn't check the status.".into())),
            }
        });
    };
    let mut check_refresh =
        move |provider: String,
              account: String,
              operation_id: String,
              retained_source: crate::features::run_view::Source| {
            let source = crate::features::run_view::capture(app);
            if !retained_source.authority_current() {
                return;
            }
            let id = format!("observation-refresh:{operation_id}");
            let key = (provider.clone(), account.clone());
            let expected = id.clone();
            let original = operation_id.clone();
            let read = crate::features::connections::capture(app);
            pending.set(true);
            spawn(async move {
                let result = match source.endpoint() {
                    Ok(endpoint) => endpoint.provider_account_operation_status(id).await,
                    Err(e) => Err(e),
                };
                pending.set(false);
                if !source.current() {
                    return;
                }
                match result {
                    Ok(receipt)
                        if receipt.id == expected
                            && receipt.provider_id == key.0
                            && receipt.kind == AccountOperationKind::ObservationRefresh
                            && receipt.status == "connected"
                            && receipt.account_id.as_deref() == Some(key.1.as_str()) =>
                    {
                        if let Some(value) = refreshes.write().get_mut(&key) {
                            if value.request.operation_id == original {
                                value.confirmed = true;
                            }
                        }
                        error.set(None);
                        // Cached-read only, through the original feature
                        // projection; never infer state from a badge.
                        let _ = read.accounts(key.0).await;
                    }
                    Ok(receipt)
                        if receipt.id == expected
                            && receipt.provider_id == key.0
                            && receipt.kind == AccountOperationKind::ObservationRefresh
                            && receipt.status == "failed"
                            && receipt.account_id.as_deref() == Some(key.1.as_str()) =>
                    {
                        refreshes.write().remove(&key);
                        error.set(Some(REFRESH_ERROR.into()));
                    }
                    Ok(_) => error.set(Some("Still not confirmed.".into())),
                    Err(_) => error.set(Some("Couldn't check the status.".into())),
                }
            });
        };
    let many = app.read().auth.accounts.len() > 8;
    let filtered_empty = filtered.is_empty();
    let adding = !compact && open() && !existing;
    let editing_item =
        !compact && open() && existing && nav.item().as_deref() == Some(draft.read().id.as_str());
    let regions = method
        .map(region_choices)
        .filter(|_| !existing)
        .unwrap_or(&[]);
    let both_flows = method.is_some_and(|m| {
        m.auth.supports_oauth_flow(OAuthFlow::Browser)
            && m.auth.supports_oauth_flow(OAuthFlow::DeviceCode)
    });
    let sign_in_disabled = pending()
        || connection_blocked
        || !draft.read().scope_current()
        || !oauth().as_ref().is_none_or(|a| {
            matches!(
                a.status.as_str(),
                "browser_authorization_required" | "device_code_required"
            )
        })
        || (draft.read().uncertain && oauth().is_none());
    let remove_title = remove()
        .and_then(|id| {
            app.read()
                .auth
                .accounts
                .iter()
                .find(|a| a.id == id)
                .map(|a| {
                    format!(
                        "Remove {} · {}?",
                        provider_connection_label(&a.provider_id, &a.method, &a.region),
                        a.label
                    )
                })
        })
        .unwrap_or_else(|| "Remove connection?".to_owned());
    rsx! {
        if compact {
        Div { class: "grid gap-4",
            Div { class: "settings-provider-toolbar",
                Input { class: "kanto-field", r#type: "search", aria_label: "Search provider accounts", placeholder: "Search accounts", value: query(), oninput: move |e: FormEvent| query.set(e.value()) }
                Button { class: "kanto-button settings-primary", disabled: !active || pending() || open() || draft.read().retained(), onclick: move |_| {
                    if !active || pending() || open() || draft.read().retained() { return; }
                    draft.set(AccountDraft::adding(&initial_provider, crate::features::run_view::capture(app)));
                    oauth.set(None); usage.set(None); open.set(true); detail.set(true); error.set(None);
                },
                    if compact { "+ Add connection" } else { crate::features::settings_controls::SettingsMenuIcon { name: "add" } "Add connection" }
                }
            }
            if !open() { if let Some(message) = error() { p { class: "text-xs text-kanto-danger", role: "alert", "{message}" } } }
            if let Some(page) = current_journal.clone() {
                if page.has_more { p { class: "text-xs text-kanto-warning", "Too many account changes are waiting. Check them before adding more." } }
                for operation in page.operations {
                    Div { key: "journal/{operation.id}", class: "flex flex-wrap items-center gap-2 border-b border-kanto-border py-2 text-xs",
                        span { {pending_label(&operation)} }
                        Button { class: "kanto-button", disabled: pending() || !active, onclick: move |_| check_journal(operation.clone()), "Check status" }
                    }
                }
            }
            if !open() && draft.read().retained() { Button { class: "kanto-button", disabled: !active, onclick: move |_| { open.set(true); detail.set(true); }, "Continue (does not send again)" } }
            if compact && open() && !detail() { Button { class: "kanto-button", disabled: !active, onclick: move |_| detail.set(true), "Continue editing connection" } }
            Div { class: "grid min-h-0 gap-4",
            Div { class: if no_accounts && compact { "min-h-0" } else { "settings-card" },
                for account in filtered {
                    ProviderAccountRow { key: "{account.provider_id}/{account.id}", account: account.clone(), busy: action().as_deref() == Some(account.id.as_str()) || pending() && draft.read().id == account.id, blocked: open() || !active || draft.read().retained(),
                        on_edit: move |id: String| {
                            if open() || draft.read().retained() {
                                error.set(Some("Finish or check the connection in progress before editing another. Your input was kept.".into())); return;
                            }
                            begin_edit(id);
                        },
                        on_refresh: move |id: String| refresh_account(&mut app, &id, action, error, refreshes),
                        on_toggle_enabled: move |id: String| toggle_account_enabled(&mut app, &id, action, error),
                        on_remove: move |id: String| remove.set(Some(id)),
                    }
                }
                if app.read().auth.accounts.is_empty() { p { class: "settings-empty", "No connections yet" } }
            }
            if open() {
                crate::features::settings_controls::SettingsModal { open: active && detail(), compact, fixed: !existing,
                    title: if existing { draft.read().label.clone() } else { "Add connection".to_owned() },
                    subtitle: if existing { provider_connection_label(&provider_id, &draft.read().method, &draft.read().region) } else { String::new() },
                    on_close: move |_| close(),
                    Div { class: "grid gap-4", aria_label: "Connection editor",
                    if let Some(message) = error() { p { class: "text-xs text-kanto-danger", role: "alert", "{message}" } }
                    if !draft.read().scope_current() { p { class: "text-xs text-kanto-warning", "This form is from an earlier session." } }
                    if draft.read().confirmed && !draft.read().scope_current() && !draft.read().retained() && !draft.read().uncertain {
                        Button { class: "kanto-button", disabled: pending() || !active || draft.read().activity.composing,
                            onclick: move |_| {
                                if !active || pending() || !draft.peek().confirmed || draft.peek().retained() || draft.peek().uncertain || draft.peek().activity.composing { return; }
                                let source = crate::features::run_view::capture(app);
                                let ticket = crate::features::draft::Edit::default(); flight.set(ticket.clone()); pending.set(true);
                                source.clone().spawn(async move {
                                    let verified = source.revalidate().await.is_ok();
                                    if !flight.try_peek().is_ok_and(|current| *current == ticket) { return; }
                                    let Ok(mut latch) = pending.try_write() else { return; }; *latch = false; drop(latch);
                                    let resumed = verified && draft.try_write().is_ok_and(|mut retained| retained.resume_confirmed_input(source));
                                    if let Ok(mut note) = error.try_write() { *note = Some(if resumed {
                                        "Ready to save again."
                                    } else { "Couldn't check the sign-in, or your input changed." }.into()); }
                                });
                            }, "Continue with confirmed input" }
                    }
                    if existing && draft.read().revision.is_none() { p { class: "text-xs text-kanto-muted", "Waiting for this connection's current version. Saving is disabled until it loads." } }
                    // Reads/late settlement must not disable a composing native
                    // input. Effect controls keep their own pending/custody gates.
                    fieldset { class: "grid gap-4 border-0 p-0", disabled: !active,
                        if !existing { Div { class: "settings-provider-field", span { "Provider" } Dropdown { value: provider_id.clone(), options, aria_label: "Provider".to_owned(), searchable: true, on_change: move |value: String| {
                            if draft.read().activity.composing || draft.read().retained() { return; }
                            // Provider-local write-only drafts, never serialized,
                            // logged, or carried into another adapter's request.
                            let previous = draft.read();
                            let (label, secret) = provider_drafts.write().switch(previous.provider.clone(), &value, previous.label.clone(), previous.secret.clone());
                            drop(previous);
                            draft.with_mut(|d| { d.choose_provider(&value); d.label = label; d.secret = secret; /* the method resets, so a key typed under another one is not kept */ d.secret.clear(); d.edited(); }); oauth.set(None);
                        } } } }
                        if !existing && offers_method_choice(&provider_id) {
                            Div { class: "grid gap-2 text-xs", role: "group", aria_label: "Connection method",
                                span { "Connect with" }
                                Div { class: "settings-card",
                                    for choice in methods(&provider_id) {
                                        Button { key: "{choice.id}", class: "settings-row-button", r#type: "button",
                                            aria_pressed: method.is_some_and(|m| m.id == choice.id),
                                            disabled: pending() || draft.read().retained(),
                                            onclick: move |_| {
                                                if draft.read().activity.composing { return; }
                                                if draft.write().choose_method(choice.id) { draft.write().edited(); oauth.set(None); }
                                            },
                                            span { class: "settings-row-copy", strong { {super::desktop::method_title(choice.label)} } small { "{choice.hint}" } }
                                            span { class: if choice.is_official() { "text-[11px] text-kanto-muted" } else { "text-[11px] text-kanto-warning" }, {support_tag(choice)} }
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(text) = warning {
                            p { class: "m-0 text-xs text-kanto-warning", role: "alert", "{text}" }
                            Div { class: "settings-modal-actions",
                                span { class: "grow" }
                                Button { class: "kanto-button settings-primary", r#type: "button", disabled: pending() || draft.read().retained(),
                                    onclick: move |_| confirmed.write().confirm(&draft.read().provider, &draft.read().method), "Continue" }
                            }
                        } else {
                        if let Some(regions) = method.map(region_choices).filter(|r| !existing && !r.is_empty()) {
                            Div { class: "settings-provider-field", span { "Region" } Dropdown { value: draft.read().region.clone(), options: regions.iter().map(|r| DropdownOption { value: r.id.into(), label: r.label.into() }).collect::<Vec<_>>(), aria_label: "Region".to_owned(), on_change: move |value: String| {
                                if draft.read().activity.composing { return; }
                                if draft.write().choose_region(&value) { draft.write().edited(); }
                            } } }
                        }
                        label { class: "grid gap-2 text-xs", "Name",
                            Input { class: "kanto-field", placeholder: "Personal", value: draft.read().label.clone(), oninput: move |e: FormEvent| draft.with_mut(|d| { d.label = e.value(); d.edited(); }), oncompositionstart: move |_| draft.write().activity.composition(true), oncompositionend: move |_| draft.write().activity.composition(false), onkeydown: move |e: KeyboardEvent| { if crate::features::draft::submit_key(&e) { e.prevent_default(); save_key(); } } }
                        }
                        if !is_oauth {
                            label { class: "grid gap-2 text-xs", if existing { "Replace API key" } else { "API key" },
                                Input { class: "kanto-field", r#type: "password", autocomplete: "new-password", value: draft.read().secret.clone(), placeholder: if existing { "Leave blank to keep saved key" } else { "" }, oninput: move |e: FormEvent| draft.with_mut(|d| { d.secret = e.value(); d.edited(); }), oncompositionstart: move |_| draft.write().activity.composition(true), oncompositionend: move |_| draft.write().activity.composition(false) }
                            }
                        } else if existing {
                            p { class: "text-xs text-kanto-warning", "To sign in again, add a new connection. Refreshing may renew the token." }
                        } else {
                            if let Some(method) = method {
                                Div { class: "settings-release-choice-group", style: "justify-content:flex-start", role: "group", aria_label: "Sign-in method",
                                    for (target, label) in [(OAuthFlow::Browser, "Browser sign-in"), (OAuthFlow::DeviceCode, "Device code")] {
                                        if method.auth.supports_oauth_flow(target) {
                                            Button { key: "{label}", class: "settings-release-action", r#type: "button", aria_pressed: draft.read().oauth_flow() == target, disabled: pending() || draft.read().retained(),
                                                onclick: move |_| { draft.write().choose_flow(target); }, "{label}" }
                                        }
                                    }
                                }
                                if oauth().is_none() { p { class: "m-0 text-xs text-kanto-muted", {match draft.read().oauth_flow() {
                                    OAuthFlow::Browser => "Opens the provider's sign-in page in your browser.",
                                    OAuthFlow::DeviceCode => "Shows a code to enter on the provider's sign-in page. Use this when the browser is on another device.",
                                }} } }
                            }
                            Button { class: "kanto-button", disabled: pending() || connection_blocked || !draft.read().scope_current() || !oauth().as_ref().is_none_or(|a| matches!(a.status.as_str(), "browser_authorization_required" | "device_code_required")) || (draft.read().uncertain && oauth().is_none()), onclick: start_oauth, if oauth().is_some() { "Start again" } else { "Start sign-in" } }
                            if let Some(attempt) = oauth() {
                                SettingsOAuthStatus { attempt, on_forwarded: move |_| error.set(None) }
                            }
                        }
                        }
                    }
                    if existing { Button { r#type: "button", class: "kanto-button", disabled: !active || pending() || !draft.read().scope_current() || draft.read().activity.composing || draft.read().revision.is_none()
                        || refreshes.peek().get(&(draft.read().provider.clone(), draft.read().id.clone())).is_some_and(|r| !r.confirmed), onclick: move |_| {
                        if !active || pending() || !draft.read().scope_current() || draft.read().activity.composing { return; }
                        let Some(expected_revision) = draft.read().revision else { return; };
                        if refreshes.peek().get(&(draft.read().provider.clone(), draft.read().id.clone())).is_some_and(|r| !r.confirmed) { return; }
                        let source = crate::features::run_view::capture(app);
                        let intent = RefreshProviderAccountRequest { provider_id: draft.read().provider.clone(), account_id: draft.read().id.clone(), operation_id: new_operation_id(), expected_revision };
                        let key = (intent.provider_id.clone(), intent.account_id.clone());
                        refreshes.write().insert(key.clone(), RetainedRefresh { request: intent.clone(), source, confirmed: false });
                        let request = crate::features::connections::capture(app).refresh(intent);
                        let edit = draft.read().activity.edit.clone();
                        pending.set(true);
                        error.set(None);
                        spawn(async move {
                            let result = request.await;
                            pending.set(false);
                            match result {
                                Ok(value) => {
                                    if let Some(retained) = refreshes.write().get_mut(&key) { retained.confirmed = true; }
                                    if draft.try_peek().is_ok_and(|d| d.activity.accepts(&edit)) {
                                        draft.write().revision = Some(value.revision); draft.write().source = Some(crate::features::run_view::capture(app)); usage.set(Some(value.usage));
                                    }
                                },
                                Err(kanto_client::connection::ClientError::StaleContext) => {},
                                Err(refusal) => {
                                    if refusal.definitely_rejected() || matches!(refusal, kanto_client::connection::ClientError::Conflict) {
                                        refreshes.write().remove(&key);
                                    }
                                    error.set(Some(REFRESH_ERROR.into()));
                                }
                            }
                        });
                    }, "Refresh account" } }
                    if let Some(value) = usage() { ProviderUsageSummary { usage: value } }
                    Div { class: "settings-modal-actions",
                        if existing { Button { class: "kanto-button text-kanto-danger", disabled: pending() || draft.read().retained(), onclick: move |_| remove.set(Some(draft.read().id.clone())), "Remove" } }
                        span { class: "grow" }
                        Button { class: "kanto-button", disabled: pending() || draft.read().activity.composing, onclick: move |_| close(), "Cancel" }
                        if !is_oauth || existing { Button { class: "kanto-button settings-primary", disabled: !can_save, onclick: move |_| save(), if pending() { "Saving…" } else if existing { "Save" } else { "Connect" } } }
                    }
                    if draft.read().uncertain {
                        p { class: "text-xs text-kanto-warning", "Couldn't confirm the change. Check the saved accounts." }
                        if draft.read().connect_operation.is_some() || draft.read().metadata_operation.is_some() {
                            Button { class: "kanto-button", disabled: pending() || !active, onclick: read_accounts, "Check status (does not send again)" }
                        }
                    }
                    }
                }
            }
            }
            for (provider, account, operation_id, retained_source) in uncertain_operations {
                Div { key: "{provider}/{account}", class: "flex flex-wrap items-center gap-2 text-xs",
                    span { "Changes to {account} aren't confirmed. Check its status." }
                    Button { class: "kanto-button", disabled: !active || pending(), onclick: move |_| check_refresh(provider.clone(), account.clone(), operation_id.clone(), retained_source.clone()), "Check status" }
                }
            }
            if active {
                if discard() { crate::features::dialogs::ConfirmSettingsActionDialog {
                    title: "Discard your changes?", description: "", action: "Discard",
                    on_cancel: move |_| discard.set(false),
                    on_confirm: move |_| { draft.set(AccountDraft::default()); provider_drafts.set(Default::default()); oauth.set(None); usage.set(None); open.set(false); discard.set(false); }
                } }
                crate::primitives::motion::Presented { open: remove().is_some(),
                if let Some(id) = remove() { crate::features::dialogs::ConfirmSettingsActionDialog {
                    title: "Remove connection?".to_owned(), description: "Deletes this connection and its saved key. Chats using it won't switch to another account.".to_owned(), action: "Remove connection".to_owned(),
                    on_cancel: move |_| remove.set(None), on_confirm: move |_| { remove.set(None); remove_account(app, &id, pending, error, move || open.set(false)); },
                } }
                }
            }
        }
        } else {
        div { class: "sk-page sk-providers",
            style { dangerous_inner_html: super::desktop::CSS }
            div { class: "sk-toolbar",
                if many {
                    Input { class: "sk-input", r#type: "search", aria_label: "Search provider accounts", placeholder: "Search accounts", value: query(), oninput: move |e: FormEvent| query.set(e.value()) }
                } else {
                    span { class: "grow" }
                }
                Button { r#type: "button", class: "sk-btn primary", disabled: !active || pending() || open() || draft.read().retained(),
                    onclick: move |_| {
                        if !active || pending() || open() || draft.read().retained() { return; }
                        draft.set(AccountDraft::adding(&initial_provider, crate::features::run_view::capture(app)));
                        picked.set(false); oauth.set(None); usage.set(None); open.set(true); detail.set(true); error.set(None);
                    },
                    SkIcon { name: "plus", size: 14 }
                    "Add provider"
                }
            }
            if !open() { if let Some(message) = error() { p { class: "sk-alert", role: "alert", "{message}" } } }
            if let Some(page) = current_journal.clone() {
                if page.has_more { p { class: "sk-note", "Too many account changes are waiting. Check them before adding more." } }
                if !page.operations.is_empty() {
                    div { class: "sk-card",
                        for (title, operation) in page.operations.into_iter().map(|operation| (pending_label(&operation), operation)) {
                            SkRow { key: "journal/{operation.id}", title,
                                end: rsx! { Button { r#type: "button", class: "sk-btn", disabled: pending() || !active, onclick: move |_| check_journal(operation.clone()), "Check status" } } }
                        }
                    }
                }
            }
            if !open() && draft.read().retained() {
                div { Button { r#type: "button", class: "sk-btn ghost", disabled: !active,
                    onclick: move |_| { let id = draft.peek().id.clone(); if id.is_empty() { open.set(true); } else { nav.open(id); } },
                    "Continue" } }
            }
            if !uncertain_operations.is_empty() {
                div { class: "sk-card",
                    for (provider, account, operation_id, retained_source) in uncertain_operations {
                        SkRow { key: "{provider}/{account}", title: "Changes to {account} aren't confirmed",
                            end: rsx! { Button { r#type: "button", class: "sk-btn", disabled: !active || pending(),
                                onclick: move |_| check_refresh(provider.clone(), account.clone(), operation_id.clone(), retained_source.clone()), "Check status" } } }
                    }
                }
            }
            div { class: "sk-card sk-provider-rows",
                for account in filtered {
                    super::desktop::AccountRow { key: "{account.provider_id}/{account.id}", account: account.clone(),
                        busy: action().as_deref() == Some(account.id.as_str()) || pending() && draft.read().id == account.id,
                        blocked: open() || !active || draft.read().retained(),
                        on_open: move |id: String| nav.open(id),
                        on_claim: move |id: String| refresh_account(&mut app, &id, action, error, refreshes),
                        on_toggle: move |id: String| toggle_account_enabled(&mut app, &id, action, error) }
                }
                if filtered_empty { div { class: "sk-empty", if query().trim().is_empty() { "No providers" } else { "No matching providers" } } }
            }
        }
        if adding {
            crate::features::settings_controls::SettingsModal { open: active, title: "Add provider", on_close: move |_| close(),
                footer: rsx! {
                    Button { r#type: "button", class: "sk-btn", disabled: pending() || draft.read().activity.composing, onclick: move |_| close(), "Cancel" }
                    if !picked() {
                        Button { r#type: "button", class: "sk-btn primary", disabled: true, "Add" }
                    } else if warning.is_some() {
                        Button { r#type: "button", class: "sk-btn primary", disabled: pending() || draft.read().retained(),
                            onclick: move |_| confirmed.write().confirm(&draft.read().provider, &draft.read().method), "Continue" }
                    } else if is_oauth {
                        Button { r#type: "button", class: "sk-btn primary", disabled: sign_in_disabled, onclick: start_oauth, "Sign in" }
                    } else {
                        Button { r#type: "button", class: "sk-btn primary", disabled: !can_save, onclick: move |_| save(), if pending() { "Saving…" } else { "Add" } }
                    }
                },
                div { class: "sk-form", aria_label: "Connection editor",
                    if let Some(message) = error() { p { class: "sk-alert", role: "alert", "{message}" } }
                    if !draft.read().scope_current() { p { class: "sk-note", "This form is from an earlier session." } }
                    if !picked() {
                        super::desktop::ConnectPicker { disabled: pending() || draft.read().retained(),
                            on_pick: move |id: &'static str| { switch_provider(id.to_owned()); picked.set(true); } }
                    } else {
                        super::desktop::ConnectPicked { provider: provider_id.clone(), disabled: pending() || draft.read().retained() || oauth().is_some(),
                            on_change: move |_| picked.set(false) }
                        if offers_method_choice(&provider_id) {
                            super::desktop::MethodChoice { provider: provider_id.clone(), selected: method.map(|m| m.id.to_owned()).unwrap_or_default(),
                                disabled: pending() || draft.read().retained() || oauth().is_some(),
                                on_choose: move |id: &'static str| {
                                    if draft.read().activity.composing { return; }
                                    if draft.write().choose_method(id) { draft.write().edited(); oauth.set(None); }
                                } }
                        }
                        if let Some(text) = warning {
                            p { class: "connect-warning", role: "note", "{text}" }
                        } else {
                            if !regions.is_empty() {
                                div { class: "sk-field", span { "Region" }
                                    SkSeg { label: "Region", labels: regions.iter().map(|r| r.label).collect::<Vec<_>>(),
                                        selected: regions.iter().position(|r| r.id == draft.read().region),
                                        disabled: pending() || draft.read().retained(),
                                        on_change: move |index: usize| {
                                            if draft.read().activity.composing { return; }
                                            if let Some(region) = regions.get(index) { if draft.write().choose_region(region.id) { draft.write().edited(); } }
                                        } }
                                }
                            }
                            label { class: "sk-field", span { "Name" }
                                Input { class: "sk-input", value: draft.read().label.clone(),
                                    oninput: move |e: FormEvent| draft.with_mut(|d| { d.label = e.value(); d.edited(); }),
                                    oncompositionstart: move |_| draft.write().activity.composition(true), oncompositionend: move |_| draft.write().activity.composition(false),
                                    onkeydown: move |e: KeyboardEvent| { if !is_oauth && crate::features::draft::submit_key(&e) { e.prevent_default(); save(); } } }
                            }
                            if !is_oauth {
                                label { class: "sk-field", span { "API key" }
                                    super::desktop::SecretField { value: draft.read().secret.clone(), label: "API key", placeholder: "••••••••",
                                        on_input: move |value: String| draft.with_mut(|d| { d.secret = value; d.edited(); }),
                                        on_composition: move |on: bool| draft.write().activity.composition(on) }
                                }
                            } else {
                                if both_flows {
                                    div { class: "sk-field", span { "Sign in with" }
                                        SkSeg { label: "Sign-in method", labels: vec!["Browser", "Device code"],
                                            selected: Some(if draft.read().oauth_flow() == OAuthFlow::Browser { 0 } else { 1 }),
                                            disabled: pending() || draft.read().retained() || oauth().is_some(),
                                            on_change: move |index: usize| { draft.write().choose_flow(if index == 0 { OAuthFlow::Browser } else { OAuthFlow::DeviceCode }); } }
                                    }
                                }
                                if let Some(attempt) = oauth() {
                                    div { class: "sk-oauth", SettingsOAuthStatus { attempt, on_forwarded: move |_| error.set(None) } }
                                }
                            }
                        }
                    }
                    if draft.read().uncertain {
                        p { class: "sk-note", "Couldn't confirm the change. Check the saved accounts." }
                        if draft.read().connect_operation.is_some() || draft.read().metadata_operation.is_some() {
                            div { Button { r#type: "button", class: "sk-btn", disabled: pending() || !active, onclick: read_accounts, "Check status" } }
                        }
                    }
                }
            }
        }
        if editing_item {
            DetailPage { title: provider_connection_label(&provider_id, &draft.read().method, &draft.read().region),
                footer: rsx! {
                    Button { r#type: "button", class: "sk-btn danger", disabled: pending() || draft.read().retained(), onclick: move |_| remove.set(Some(draft.read().id.clone())), "Remove" }
                    span { class: "grow" }
                    if let Some(message) = error() { p { class: "sk-alert", role: "alert", "{message}" } }
                    Button { r#type: "button", class: "sk-btn", disabled: pending() || draft.read().activity.composing, onclick: move |_| close(), "Cancel" }
                    Button { r#type: "button", class: "sk-btn primary", disabled: !can_save, onclick: move |_| save(), if pending() { "Saving…" } else { "Save" } }
                },
                div { class: "sk-form", aria_label: "Connection editor",
                    if !draft.read().scope_current() { p { class: "sk-note", "This form is from an earlier session." } }
                    label { class: "sk-field", span { "Name" }
                        Input { class: "sk-input", value: draft.read().label.clone(),
                            oninput: move |e: FormEvent| draft.with_mut(|d| { d.label = e.value(); d.edited(); }),
                            oncompositionstart: move |_| draft.write().activity.composition(true), oncompositionend: move |_| draft.write().activity.composition(false),
                            onkeydown: move |e: KeyboardEvent| { if crate::features::draft::submit_key(&e) { e.prevent_default(); save(); } } }
                    }
                    if !is_oauth {
                        label { class: "sk-field", span { "API key" }
                            super::desktop::SecretField { value: draft.read().secret.clone(), label: "API key", placeholder: "••••••••",
                                on_input: move |value: String| draft.with_mut(|d| { d.secret = value; d.edited(); }),
                                on_composition: move |on: bool| draft.write().activity.composition(on) }
                        }
                    } else {
                        p { class: "sk-note", "To sign in again, add a new connection." }
                    }
                    if draft.read().uncertain {
                        p { class: "sk-note", "Couldn't confirm the change. Check the saved accounts." }
                        if draft.read().connect_operation.is_some() || draft.read().metadata_operation.is_some() {
                            div { Button { r#type: "button", class: "sk-btn", disabled: pending() || !active, onclick: read_accounts, "Check status" } }
                        }
                    }
                    if let Some(value) = usage() { super::desktop::PlanUsage { usage: value, now: crate::platform::clock::now_seconds() } }
                }
            }
        }
        if active {
            if discard() { crate::features::dialogs::ConfirmSettingsActionDialog {
                title: "Close without saving?", description: "", action: "Close",
                on_cancel: move |_| discard.set(false),
                on_confirm: move |_| { draft.set(AccountDraft::default()); provider_drafts.set(Default::default()); oauth.set(None); usage.set(None); discard.set(false); leave(); }
            } }
            crate::primitives::motion::Presented { open: remove().is_some(),
            if let Some(id) = remove() { crate::features::dialogs::ConfirmSettingsActionDialog {
                title: remove_title.clone(), description: String::new(), action: "Remove".to_owned(),
                on_cancel: move |_| remove.set(None), on_confirm: move |_| { remove.set(None); remove_account(app, &id, pending, error, leave); },
            } }
            }
        }
        }
    }
}

async fn refresh_journal<F>(
    current: impl Fn() -> bool,
    read: impl FnMut() -> F,
    publish: impl FnOnce(AccountOperationPage),
) where
    F: std::future::Future<
        Output = Result<AccountOperationPage, kanto_client::connection::ClientError>,
    >,
{
    if let Ok(page) = crate::features::settings_services::retry_read(&current, read).await {
        if current() {
            publish(page);
        }
    }
}

fn refused_save(draft: &mut AccountDraft) -> &'static str {
    draft.connect_operation = None;
    draft.metadata_operation = None;
    "Couldn't save the provider. Try again."
}

/// Plain row label for a pending account change, e.g. "OpenAI · Waiting for sign-in".
use kanto_frontend_shared::presentation::provider_accounts::pending_label;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refused_save_releases_the_request_but_keeps_the_form() {
        let mut draft = AccountDraft {
            provider: "openai".into(),
            label: "Work".into(),
            secret: "key entered verbatim ".into(),
            ..Default::default()
        };
        let submitted = draft.begin_connect().unwrap();
        assert_eq!(
            refused_save(&mut draft),
            "Couldn't save the provider. Try again."
        );
        assert!(!draft.retained());
        let retry = draft.begin_connect().unwrap();
        assert_eq!(retry.credential, submitted.credential);
        assert_eq!(retry.label, submitted.label);
        assert_ne!(retry.operation_id, submitted.operation_id);
    }

    #[tokio::test]
    async fn journal_retry_keeps_connection_actions_open_and_recovers() {
        use kanto_client::connection::ClientError;
        use std::{
            cell::{Cell, RefCell},
            future::ready,
        };

        let page = |pending: bool| AccountOperationPage {
            operations: pending
                .then(|| AccountOperationView {
                    kind: AccountOperationKind::CredentialReplacement,
                    id: "pending".into(),
                    provider_id: "claude".into(),
                    account_id: None,
                    status: "in_progress".into(),
                    error: None,
                })
                .into_iter()
                .collect(),
            has_more: false,
        };
        let cached = RefCell::new(page(false));
        let calls = Cell::new(0);
        refresh_journal(
            || true,
            || {
                assert!(!blocks_connection(&cached.borrow(), "claude", ""));
                calls.set(calls.get() + 1);
                ready(if calls.get() == 1 {
                    Err(ClientError::Offline)
                } else {
                    Ok(page(true))
                })
            },
            |page| {
                cached.replace(page);
            },
        )
        .await;
        assert_eq!(calls.get(), 2);
        assert!(blocks_connection(&cached.borrow(), "claude", ""));
    }

    #[test]
    fn edit_is_write_only_keep_and_preserves_identity_disabled_state_and_exact_text() {
        let account = ProviderAccount {
            id: "stable".into(),
            provider_id: "openai".into(),
            label: "原\r\nlabel".into(),
            credential_present: true,
            status: ProviderAccountStatus::Disabled,
            detail: None,
            method: String::new(),
            region: String::new(),
        };
        let mut draft = AccountDraft::existing(&account);
        draft.revision = Some(7);
        assert!(draft.secret.is_empty());
        assert_eq!(draft.metadata().unwrap().id, "stable");
        assert!(!draft.metadata().unwrap().enabled);
        assert_eq!(draft.metadata().unwrap().label, "原\r\nlabel");
        draft.secret = "replacement-only".into();
        let request = draft.begin_connect().unwrap();
        assert_eq!(request.id, "stable");
        assert_eq!(request.credential, "replacement-only");
        assert_eq!(draft.metadata().unwrap().provider_id, "openai");
    }
}
