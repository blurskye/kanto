//! Genuine one-operation admission for direct provider ingress. This delegates
//! inference to the SAME client and lifecycle; no agent run/loop is fabricated.
use crate::providers::usage_reporting::{AttemptObservation, UsageReporting};
use crate::{
    configuration::network::{HttpDispatchEffect, HttpDispatchGuard},
    identity::caller::AuthenticatedCaller,
    providers::{inference::client, pools},
    resources::{Admission, RuntimeResources},
    storage::db::queries::providers::{inference as queries, pools as route_queries},
};
use kanto_contracts::providers::usage::reporting::{AttemptView, Origin, Outcome, Route, Tokens};
use kanto_contracts::providers::wire::{ChatRequest, ChatStreamEvent};
use sha2::{Digest, Sha256};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};

#[derive(Clone)]
struct Binding {
    provider: String,
    account: String,
    model: String,
    protocol: crate::providers::ModelProtocol,
    account_revision: i64,
    model_revision: i64,
    subject: Option<String>,
    subject_revision: Option<i64>,
    account_capacity_revision: Option<i64>,
    subject_capacity_revision: Option<i64>,
}
/// Backend-only accepted scope. No Debug/serde/raw credential/session projection.
#[derive(Clone)]
pub struct AcceptedOperation {
    resources: RuntimeResources,
    caller: AuthenticatedCaller,
    operation: String,
    hash: String,
    binding: Binding,
    deadline: i64,
    observation: Arc<Mutex<AttemptObservation>>,
    started: std::time::Instant,
}

/// Explicit elapsed bound and stable operation identity are intent, not grants.
/// Any existing identity is inspect-only: neither failed ACK nor Unknown replay.
pub async fn accept(
    resources: &RuntimeResources,
    caller: &AuthenticatedCaller,
    operation: &str,
    elapsed_seconds: u32,
    request: &ChatRequest,
) -> anyhow::Result<(AcceptedOperation, Admission)> {
    anyhow::ensure!(
        caller.runtime_matches(resources),
        "Provider caller belongs to another installed runtime."
    );
    let admission = caller
        .admit_for(
            &resources.store.database,
            caller.principal().user_id(),
            &resources.credentials,
        )
        .await?;
    anyhow::ensure!(
        std::sync::Arc::ptr_eq(
            resources.credentials.operations(),
            &resources.store.provider_operations
        ) && std::sync::Arc::ptr_eq(
            &resources.handles.provider_operations,
            &resources.store.provider_operations
        ),
        "Provider request and captured runtime custody do not match."
    );
    anyhow::ensure!(
        !operation.is_empty()
            && operation.len() <= 128
            && operation
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
        "Choose a stable provider operation identity."
    );
    anyhow::ensure!(
        (1..=3600).contains(&elapsed_seconds),
        "Choose an explicit provider elapsed bound from 1 to 3600 seconds."
    );
    anyhow::ensure!(
        request.api_key.is_empty()
            && request.cache_key.is_none()
            && request.messages.iter().all(|m| m.native.is_none()),
        "Direct provider intent cannot supply credentials or protected continuation."
    );
    let json = serde_json::to_string(request)?;
    anyhow::ensure!(
        json.len() <= 8 * 1024 * 1024,
        "Provider intent exceeds the supported bound."
    );
    let hash = data_encoding::HEXLOWER.encode(&Sha256::digest(serde_json::to_vec(&(
        request,
        elapsed_seconds,
    ))?));
    let principal = caller.principal().user_id();
    // Reconcile accepted identity BEFORE resolving today's account/model.
    let mut tx = resources.store.database.write_transaction().await?;
    if let Some((old_hash, _)) = queries::existing(&mut tx, principal, operation).await? {
        anyhow::ensure!(
            old_hash == hash,
            "Provider operation identity has different intent."
        );
        anyhow::bail!("This provider request was already sent.");
    }
    tx.rollback().await?;
    let model = client::selected_model(&resources.store.database, request, principal, None).await?;
    let adapter = crate::providers::adapters::account_adapter(
        &resources.store.database,
        &request.provider_id,
        request.account_id.as_deref(),
    )
    .await?;
    crate::providers::session::require_http(adapter, &model)?;
    crate::providers::model_settings::validate_selection(
        &request.provider_id,
        adapter.connection_method(),
        &model,
        &request.model_settings,
        request.thinking_variant,
    )?;
    crate::providers::adapters::account_adapter(
        &resources.store.database,
        &request.provider_id,
        request.account_id.as_deref(),
    )
    .await
    .map_err(|_| anyhow::anyhow!("Provider is unavailable."))?;
    crate::providers::require_model_operation(
        &model,
        crate::providers::ProviderOperation::Conversation,
    )?;
    // No exact tokenizer is installed. Conservatively reserve the real model's
    // full known input ceiling, not a caller-declared small token measurement.
    let ceilings =
        pools::direct_reservation_ceilings(&model, request.model_settings.max_output_tokens)?;
    let (input, output) = (ceilings.input, ceilings.output);
    let account = request
        .account_id
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Choose a provider account."))?;
    let now = now()?;
    pools::synchronize_usage_quota(
        &resources.store.database,
        principal,
        &request.provider_id,
        account,
        now,
    )
    .await?;
    let deadline = now
        .checked_add(i64::from(elapsed_seconds))
        .ok_or_else(|| anyhow::anyhow!("Provider deadline overflow."))?;
    caller.verify().await?;
    let mut tx = resources.store.database.write_transaction().await?;
    caller.verify_in_transaction(&mut tx).await?;
    anyhow::ensure!(
        queries::existing(&mut tx, principal, operation)
            .await?
            .is_none(),
        "This provider request was already sent."
    );
    let snapshot = route_queries::account_snapshot(&mut tx, principal, account, true)
        .await?
        .filter(|a| a.provider_id == request.provider_id && a.enabled && a.valid)
        .ok_or_else(|| anyhow::anyhow!("The provider account changed. Try again."))?;
    let observed: crate::providers::accounts::observation::Observation = serde_json::from_str(
        snapshot
            .observation
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("The provider account isn't available."))?,
    )?;
    anyhow::ensure!(
        observed.models.iter().any(|m| m == &model),
        "The model changed. Try again."
    );
    let subject = route_queries::subject_binding(&mut tx, account).await?;
    let account_capacity_revision =
        route_queries::capacity_facts(&mut tx, &format!("account:{account}"))
            .await?
            .map(|facts| facts.revision);
    let subject_capacity_revision = match &subject {
        Some((key, _)) => route_queries::capacity_facts(&mut tx, key)
            .await?
            .map(|facts| facts.revision),
        None => None,
    };
    let binding = Binding {
        provider: request.provider_id.clone(),
        account: account.into(),
        model: request.model_id.clone(),
        protocol: model.protocol,
        account_revision: snapshot.revision,
        model_revision: snapshot.model_revision,
        subject: subject.as_ref().map(|(key, _)| key.clone()),
        subject_revision: subject.map(|(_, revision)| revision),
        account_capacity_revision,
        subject_capacity_revision,
    };
    capacity(&mut tx, &binding, false, now).await?;
    queries::accept(
        &mut tx,
        &queries::AcceptedIntent {
            principal,
            operation,
            hash: &hash,
            provider: &binding.provider,
            account: &binding.account,
            model: &binding.model,
            model_revision: binding.model_revision,
            account_revision: binding.account_revision,
            subject: binding.subject.as_deref(),
            subject_revision: binding.subject_revision,
            input_ceiling: input,
            output_ceiling: output,
            deadline,
            now,
        },
    )
    .await?;
    let label = crate::storage::db::queries::providers::usage_reporting::account_label_in(
        &mut tx,
        principal,
        &binding.provider,
        &binding.account,
    )
    .await?;
    let attempt_id =
        crate::storage::db::queries::providers::inference::usage_attempt_id(principal, operation)?;
    let observation = AttemptObservation {
        principal_id: principal.into(),
        attempt: AttemptView {
            logical_id: attempt_id.clone(),
            attempt_id,
            revision: 0,
            logical_started_at: now,
            started_at: now,
            observed_at: now,
            run_id: None,
            project_id: None,
            agent_id: None,
            operation: "conversation".into(),
            origin: Origin::Other,
            route: Route {
                provider_id: binding.provider.clone(),
                account_id: binding.account.clone(),
                account_label: label,
                model_id: binding.model.clone(),
                protocol: binding.protocol.label().into(),
                pool_id: None,
                alias_id: None,
                pool_revision: None,
                requested_tier: None,
                observed_tier: None,
            },
            outcome: Outcome::Pending,
            duration_ms: None,
            first_token_ms: None,
            generation_ms: None,
            tokens: Tokens::default(),
            costs: vec![],
            failover_reason: None,
        },
    };
    UsageReporting::record_attempt_in(&mut tx, &observation).await?;
    caller.verify_in_transaction(&mut tx).await?;
    tx.commit().await?;
    Ok((
        AcceptedOperation {
            resources: resources.clone(),
            caller: caller.clone(),
            operation: operation.into(),
            hash,
            binding,
            deadline,
            observation: Arc::new(Mutex::new(observation)),
            started: std::time::Instant::now(),
        },
        admission,
    ))
}

async fn capacity(
    tx: &mut crate::storage::db::Transaction<'_>,
    binding: &Binding,
    included: bool,
    now: i64,
) -> anyhow::Result<()> {
    let account =
        route_queries::capacity_facts(tx, &format!("account:{}", binding.account)).await?;
    if included {
        anyhow::ensure!(
            account.as_ref().map(|facts| facts.revision) == binding.account_capacity_revision,
            "Captured provider account capacity changed."
        );
    }
    let pressure = route_queries::pressure(tx, Some(&binding.account), None, None).await?;
    let limit = u64::from(account.as_ref().map_or(1, |f| f.max_concurrent));
    anyhow::ensure!(
        if included {
            pressure.active <= limit
        } else {
            pressure.active < limit
        },
        "Provider shared account capacity is committed."
    );
    let subject = match &binding.subject {
        Some(key) => {
            let facts = route_queries::capacity_facts(tx, key).await?;
            if included {
                anyhow::ensure!(
                    facts.as_ref().map(|facts| facts.revision) == binding.subject_capacity_revision,
                    "Captured provider quota-subject capacity changed."
                );
            }
            if let Some(facts) = &facts {
                let pressure = route_queries::pressure(tx, None, Some(key), None).await?;
                let limit = u64::from(facts.max_concurrent);
                anyhow::ensure!(
                    if included {
                        pressure.active <= limit
                    } else {
                        pressure.active < limit
                    },
                    "Provider shared quota-subject capacity is committed."
                );
            }
            facts
        }
        None => None,
    };
    let target = pools::target_capacity_key(&pools::ExactRoute {
        provider_id: binding.provider.clone(),
        account_id: binding.account.clone(),
        model_id: binding.model.clone(),
        protocol: binding.protocol,
    })?;
    for key in [format!("provider:{}", binding.provider), target] {
        anyhow::ensure!(
            !route_queries::capacity_facts(tx, &key)
                .await?
                .is_some_and(|f| f.cooldown_until.is_some_and(|until| now < until)),
            "This account is rate limited. Try again later."
        );
    }
    for facts in [account, subject].into_iter().flatten() {
        anyhow::ensure!(
            facts.quota_blocked != Some(true)
                && !facts.cooldown_until.is_some_and(|until| now < until),
            "This account's usage limit is reached. Try again later."
        );
    }
    Ok(())
}

impl AcceptedOperation {
    pub async fn verify_caller(&self) -> anyhow::Result<()> {
        self.caller.verify().await
    }
    pub fn deadline(&self) -> i64 {
        self.deadline
    }
    pub fn catalog_revision(&self) -> i64 {
        self.binding.model_revision
    }
    pub fn operation_id(&self) -> &str {
        &self.operation
    }
    pub async fn cancel(&self) -> anyhow::Result<()> {
        queries::cancel(
            &self.resources.store.database,
            self.caller.principal().user_id(),
            &self.operation,
            now()?,
        )
        .await
    }
    pub async fn settle(&self, completed: bool) -> anyhow::Result<()> {
        let now = now()?;
        let mut tx = self.resources.store.database.write_transaction().await?;
        if let Some(state) = queries::settle_in(
            &mut tx,
            self.caller.principal().user_id(),
            &self.operation,
            completed,
            now,
        )
        .await?
        {
            let mut observation = {
                let stored = self
                    .observation
                    .lock()
                    .map_err(|_| anyhow::anyhow!("Provider observation custody unavailable."))?;
                AttemptObservation {
                    principal_id: stored.principal_id.clone(),
                    attempt: stored.attempt.clone(),
                }
            };
            observation.attempt.revision = 1;
            observation.attempt.observed_at = now;
            observation.attempt.duration_ms =
                Some(self.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
            observation.attempt.outcome = match state.as_str() {
                "completed" => Outcome::Succeeded,
                "not_sent" => Outcome::Rejected,
                _ => Outcome::Unknown,
            };
            UsageReporting::settle_attempt_in(&mut tx, &observation, 0).await?;
        }
        tx.commit().await
    }
    pub async fn record(&self, event: &ChatStreamEvent) -> anyhow::Result<()> {
        anyhow::ensure!(
            !matches!(event, ChatStreamEvent::NativeReplay { .. }),
            "Protected replay cannot enter direct provider evidence."
        );
        queries::receive(
            &self.resources.store.database,
            self.caller.principal().user_id(),
            &self.operation,
            &serde_json::to_string(event)?,
        )
        .await?;
        if let ChatStreamEvent::Usage {
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_write_tokens,
        } = event
        {
            let mut observation = self
                .observation
                .lock()
                .map_err(|_| anyhow::anyhow!("Provider observation custody unavailable."))?;
            let tokens = &mut observation.attempt.tokens;
            tokens.input = input_tokens.or(tokens.input);
            tokens.output = output_tokens.or(tokens.output);
            tokens.cached_input = cache_read_tokens.or(tokens.cached_input);
            tokens.cache_write = cache_write_tokens.or(tokens.cache_write);
            tokens.source =
                "Provider stream; cache/reasoning subset semantics and billed total unavailable"
                    .into();
        }
        Ok(())
    }
    pub async fn record_response(
        &self,
        response: &kanto_contracts::providers::wire::ChatResponse,
    ) -> anyhow::Result<()> {
        if let Some(usage) = &response.usage {
            self.record(&ChatStreamEvent::Usage {
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cache_read_tokens: usage.cache_read_tokens,
                cache_write_tokens: usage.cache_write_tokens,
            })
            .await?;
        }
        // Store the full accepted answer/tool intent; this does not execute tools.
        queries::receive(
            &self.resources.store.database,
            self.caller.principal().user_id(),
            &self.operation,
            &serde_json::to_string(response)?,
        )
        .await
    }
}
impl AcceptedOperation {
    async fn authorize_current(&self, effect: HttpDispatchEffect) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.caller.runtime_matches(&self.resources),
            "Provider operation runtime changed."
        );
        self.caller.verify().await?;
        let principal = self.caller.principal().user_id();
        let mut tx = self.resources.store.database.write_transaction().await?;
        // Waiting for the writer cannot borrow a fresh equal login. Claim,
        // capacity, exact binding and original session/device epochs agree.
        self.caller.verify_in_transaction(&mut tx).await?;
        let snapshot =
            route_queries::account_snapshot(&mut tx, principal, &self.binding.account, false)
                .await?;
        anyhow::ensure!(
            snapshot
                .as_ref()
                .is_some_and(|a| a.account_id == self.binding.account
                    && a.provider_id == self.binding.provider
                    && a.enabled
                    && a.valid
                    && a.revision == self.binding.account_revision
                    && a.model_revision == self.binding.model_revision),
            "Captured provider account/model changed."
        );
        let subject = route_queries::subject_binding(&mut tx, &self.binding.account).await?;
        anyhow::ensure!(
            subject.as_ref().map(|(key, _)| key) == self.binding.subject.as_ref()
                && subject.map(|(_, revision)| revision) == self.binding.subject_revision,
            "Captured quota subject changed."
        );
        capacity(&mut tx, &self.binding, true, now()?).await?;
        match effect {
            HttpDispatchEffect::Current | HttpDispatchEffect::TransportProbe => {
                queries::check_current_in(&mut tx, principal, &self.operation, &self.hash, now()?)
                    .await?
            }
            HttpDispatchEffect::Generation => {
                queries::begin_generation_in(
                    &mut tx,
                    principal,
                    &self.operation,
                    &self.hash,
                    now()?,
                )
                .await?
            }
        }
        self.caller.verify_in_transaction(&mut tx).await?;
        tx.commit().await
    }
}
impl HttpDispatchGuard for AcceptedOperation {
    fn authorize_after_transport(
        &self,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + '_>> {
        Box::pin(self.authorize_current(HttpDispatchEffect::Current))
    }

    // Generic auxiliary HTTP effects retain conservative uncertainty. Only the
    // explicit no-generation path may check without changing the journal.
    fn authorize(&self) -> Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + '_>> {
        Box::pin(self.authorize_current(HttpDispatchEffect::Generation))
    }
    fn authorize_effect(
        &self,
        effect: HttpDispatchEffect,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + '_>> {
        Box::pin(self.authorize_current(effect))
    }
}
fn now() -> anyhow::Result<i64> {
    Ok(i64::try_from(crate::storage::unix_timestamp()?)?)
}

#[cfg(test)]
mod tests;
