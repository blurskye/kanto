//! Adapts authenticated Iroh application requests to the registered HTTP router.
//! `ApplicationRpc::new` supplies the router and machine service, while its
//! `ApplicationService::handle` implementation verifies the device and forwards the request.
//! It does not implement a second set of domain operations; HTTP handlers and
//! runtime modules perform the requested work.

use crate::{
    auth::http::{now, VerifiedDevice},
    machines::MachineIngress,
};
use dioxus::server::axum::{body::Body, http::Request, Router};
use futures_util::StreamExt;
use kanto_iroh_transport::{
    application::{ApplicationRequest, ApplicationResponse, ApplicationService, ResponseHead},
    ControlRequest, EndpointId,
};
use tower::ServiceExt;

#[derive(Clone)]
pub(crate) struct ApplicationRpc {
    router: Router,
    machines: MachineIngress,
    origin: String,
    authority: String,
}

impl ApplicationRpc {
    pub fn new(router: Router, machines: MachineIngress, origin: &str) -> anyhow::Result<Self> {
        let url = url::Url::parse(origin)?;
        // HttpPolicy already validates this origin. Keep host/origin construction in ingress.
        let authority = url[url::Position::BeforeHost..url::Position::AfterPort].to_string();
        Ok(Self {
            router: router.layer(dioxus::server::axum::Extension(machines.clone())),
            machines,
            origin: url.origin().ascii_serialization(),
            authority,
        })
    }

    async fn verified(
        &self,
        peer: EndpointId,
        auth: &ControlRequest,
    ) -> anyhow::Result<VerifiedDevice> {
        anyhow::ensure!(
            auth.protocol_version == kanto_iroh_transport::PROTOCOL_VERSION,
            "Unsupported device protocol."
        );
        let authority = self
            .machines
            .service
            .authenticate_device_authority(
                &peer.to_string(),
                &auth.device_id,
                &auth.device_secret,
                now().map_err(|_| anyhow::anyhow!("Clock is unavailable."))?,
            )
            .await?;
        self.machines
            .service
            .require_admin(authority.principal())
            .await?;
        Ok(VerifiedDevice::from_device(authority))
    }
}

impl ApplicationService for ApplicationRpc {
    async fn authorized(&self, peer: EndpointId, auth: &ControlRequest) -> bool {
        auth.protocol_version == kanto_iroh_transport::PROTOCOL_VERSION
            && self.verified(peer, auth).await.is_ok()
    }

    async fn handle(&self, peer: EndpointId, request: ApplicationRequest) -> ApplicationResponse {
        let Ok(verified) = self.verified(peer, &request.auth).await else {
            return ApplicationResponse::error(403);
        };
        if !kanto_iroh_transport::application::valid_request(&request) {
            return ApplicationResponse::error(400);
        }
        // The registered router is the application operation allowlist. Retired
        // admission URLs are never a device fallback, even with valid pairing.
        if matches!(
            request.path.split('?').next(),
            Some("/api/agent/run/start" | "/api/tasks/submit")
        ) {
            return ApplicationResponse::error(404);
        }
        let device = crate::machines::VerifiedProfileDevice(request.auth.device_id.clone());
        let built = Request::builder()
            .method(request.method.as_str())
            .uri(&request.path)
            .header("host", &self.authority)
            .header("origin", &self.origin)
            .header("content-type", &request.content_type)
            .body(Body::from(request.body));
        let Ok(mut request) = built else {
            return ApplicationResponse::error(400);
        };
        request.extensions_mut().insert(verified);
        request.extensions_mut().insert(device);
        let response = match self.router.clone().oneshot(request).await {
            Ok(response) => response,
            Err(never) => match never {},
        };
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|h| h.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_owned();
        let status = response.status().as_u16();
        // Only a safe content type crosses back. Cookies, deployment headers and native
        // device proof are never serialized into a renderer's API response.
        let body = response
            .into_body()
            .into_data_stream()
            .map(|chunk| chunk.map(|c| c.to_vec()).map_err(Into::into));
        ApplicationResponse {
            head: ResponseHead {
                status,
                content_type,
            },
            body: Box::pin(body),
        }
    }
}
