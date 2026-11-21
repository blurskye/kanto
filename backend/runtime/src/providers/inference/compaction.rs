//! One authenticated, bounded native compaction request. Never retry delivery.
use crate::credentials::CredentialCustody;
use crate::providers;
use crate::providers::inference::client::{
    api_key_for_request, persist_rotated_credential, selected_model,
};
use crate::providers::inference::{
    headers_from_pairs, network, response_json_or_text, PROVIDER_TTFT_TIMEOUT,
};
use crate::storage::db::Database;
use kanto_contracts::inspection::RequestMetrics;
use kanto_contracts::providers::wire::ChatRequest;
use std::time::Instant;

pub struct Prepared {
    pub adapter: &'static dyn crate::providers::adapter::ProviderAdapter,
    pub network: crate::configuration::network::CapturedHttpClient,
    pub authenticated: crate::providers::adapter::AuthenticatedRequest,
    pub request: ChatRequest,
    pub model: kanto_contracts::providers::metadata::Model,
    pub started: Instant,
    /// Mandatory current accepted effect scope, including adapter fixtures.
    pub dispatch_guard: std::sync::Arc<dyn crate::configuration::network::HttpDispatchGuard>,
}

/// Finish credential rotation/persistence before cancellation can drop delivery.
pub async fn prepare(
    database: &Database,
    credentials: &CredentialCustody,
    operation: &tokio::sync::Mutex<()>,
    request: ChatRequest,
    principal: &str,
    revision: i64,
    dispatch_guard: std::sync::Arc<dyn crate::configuration::network::HttpDispatchGuard>,
) -> anyhow::Result<Option<Prepared>> {
    let started = Instant::now();
    let adapter = providers::adapters::account_adapter(
        database,
        &request.provider_id,
        request.account_id.as_deref(),
    )
    .await?;
    let model = selected_model(database, &request, principal, Some(revision)).await?;
    providers::validate_compaction_scope(&model, &request)?;
    let Some(prepared) = adapter.prepare_compaction(&model, &request)? else {
        return Ok(None);
    };
    dispatch_guard
        .authorize_effect(crate::configuration::network::HttpDispatchEffect::Current)
        .await?;
    let network = network::capture(
        database,
        credentials,
        operation,
        principal,
        &request.provider_id,
        request.account_id.as_deref(),
    )
    .await?;
    dispatch_guard
        .authorize_effect(crate::configuration::network::HttpDispatchEffect::Current)
        .await?;
    // Wait for ordinary contention, taking the account first so a busy account
    // never holds up unrelated credential operations. Recheck cancellation and
    // the accepted work while waiting, but never interrupt a received rotation.
    let (_refresh, _operation) = {
        let acquiring = async {
            let refresh = match request.account_id.as_deref() {
                Some(account) => Some(credentials.lock_account(account).await),
                None => None,
            };
            (refresh, operation.lock().await)
        };
        tokio::pin!(acquiring);
        loop {
            tokio::select! {
                guards = &mut acquiring => break guards,
                _ = tokio::time::sleep(std::time::Duration::from_millis(75)) => {
                    dispatch_guard
                        .authorize_effect(crate::configuration::network::HttpDispatchEffect::Current)
                        .await?;
                }
            }
        }
    };
    dispatch_guard
        .authorize_effect(crate::configuration::network::HttpDispatchEffect::Current)
        .await?;
    let credential = api_key_for_request(database, credentials, &request).await?;
    let client = crate::providers::data::AdapterClient::from_captured(
        network.clone(),
        database.clone(),
        adapter,
    )
    .with_dispatch_guard(std::sync::Arc::new(AuxiliaryDispatch(
        dispatch_guard.clone(),
    )))
    .with_token_received(crate::credentials::service::rotation_callback(
        database,
        credentials,
        request.account_id.as_deref(),
    ));
    // Adapter requests bound the network exchange. Do not time out the
    // token-received callback while it is saving an already rotated token.
    let mut authenticated = adapter
        .authenticate(&client, &model, prepared, &credential)
        .await?;
    persist_rotated_credential(
        database,
        credentials,
        &request,
        authenticated.updated_credential.as_deref(),
    )
    .await?;
    network.apply_user_agent_to(&mut authenticated.headers);
    drop(_operation);
    drop(_refresh);
    Ok(Some(Prepared {
        adapter,
        network,
        authenticated,
        request,
        model,
        started,
        dispatch_guard,
    }))
}

/// Auxiliary requests made while preparing a compaction (token refresh, release
/// metadata) only check current authority. The prepared body keeps the generation
/// claim, because `Prepared::send` authorizes it with `HttpDispatchEffect::Generation`.
struct AuxiliaryDispatch(std::sync::Arc<dyn crate::configuration::network::HttpDispatchGuard>);

impl crate::configuration::network::HttpDispatchGuard for AuxiliaryDispatch {
    fn authorize_after_transport(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<()>> + Send + '_>> {
        self.0.authorize_after_transport()
    }

    fn authorize(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<()>> + Send + '_>> {
        self.0
            .authorize_effect(crate::configuration::network::HttpDispatchEffect::Current)
    }
    fn authorize_effect(
        &self,
        effect: crate::configuration::network::HttpDispatchEffect,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<()>> + Send + '_>> {
        self.0.authorize_effect(effect)
    }
}

impl Prepared {
    pub async fn send(self) -> anyhow::Result<(Vec<providers::ChatMessage>, RequestMetrics)> {
        let Self {
            adapter,
            network,
            authenticated,
            request,
            model,
            started,
            dispatch_guard,
        } = self;
        let raw = tokio::time::timeout(PROVIDER_TTFT_TIMEOUT, async {
            let response = network
                .post(authenticated.endpoint)
                .guarded(dispatch_guard)
                .generation()
                .headers(headers_from_pairs(authenticated.headers)?)
                .json(&authenticated.body)
                .send()
                .await?;
            let status = response.status();
            let raw = response_json_or_text(response).await?;
            anyhow::ensure!(
                status.is_success(),
                "Couldn't compact the chat (HTTP {}). History is unchanged.",
                status.as_u16()
            );
            Ok::<_, anyhow::Error>(raw)
        })
        .await
        .map_err(|_| anyhow::anyhow!("Compacting the chat timed out. History is unchanged."))??;
        let compacted = adapter.parse_compaction(&model, &request, &raw)?;
        let metrics = RequestMetrics {
            provider: request.provider_id,
            model: request.model_id.clone(),
            purpose: "native compaction".into(),
            elapsed_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
            input_tokens: compacted.input_tokens,
            output_tokens: compacted.output_tokens,
            cache_read_tokens: compacted.cache_read_tokens,
            cache_write_tokens: compacted.cache_write_tokens,
            // A non-streamed response cannot establish first-token/generation timings.
            ..Default::default()
        };
        Ok((compacted.continuation, metrics))
    }
}
