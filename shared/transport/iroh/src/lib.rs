//! Native-only Iroh transport for Kanto Bot bootstrap and authenticated device enrollment.
//!
//! This crate must never be linked into the browser/WASM target. UI contracts carry
//! connection tickets as opaque strings; parsing, endpoint keys, dialing, and protocol
//! handling stay in a trusted Rust backend.

pub mod application;
pub mod identity;
pub mod inspection;

use std::{fmt, str::FromStr, sync::Arc, time::Duration};

use iroh::{
    endpoint::{presets, Connection, SendStream},
    protocol::{AcceptError, ProtocolHandler, Router},
    Endpoint,
};
pub use iroh::{EndpointAddr, EndpointId, SecretKey};
use iroh_tickets::{ParseError, Ticket};
use rand::Rng;
use serde::{de::DeserializeOwned, Deserialize, Serialize};

pub const BOOTSTRAP_ALPN: &[u8] = b"kanto/bootstrap/1";
pub const CONTROL_ALPN: &[u8] = b"kanto/control/1";
pub const PROTOCOL_VERSION: u16 = 1;
pub const MAX_TICKET_CHARS: usize = 4096;
pub const MAX_BOOTSTRAP_MESSAGE_BYTES: usize = 64 * 1024;
const PROTOCOL_IO_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_CONCURRENT_BOOTSTRAPS: usize = 16;
const MAX_CONCURRENT_CONTROL_AUTHS: usize = 64;

/// Accept a copyable routing ticket or a manually entered public endpoint ID.
/// Parsing an address grants no permissions; enrollment/device proof is separate.
pub fn parse_endpoint(value: &str) -> anyhow::Result<EndpointAddr> {
    let value = value.trim();
    anyhow::ensure!(
        value.len() <= MAX_TICKET_CHARS,
        "Endpoint address is too large."
    );
    if value.starts_with("endpoint") {
        let ticket: iroh_tickets::endpoint::EndpointTicket = value.parse()?;
        Ok(ticket.endpoint_addr().clone())
    } else {
        Ok(EndpointAddr::new(
            value
                .strip_prefix("iroh://")
                .unwrap_or(value)
                .parse::<EndpointId>()?,
        ))
    }
}

pub fn encode_endpoint(endpoint: EndpointAddr) -> String {
    iroh_tickets::endpoint::EndpointTicket::new(endpoint).to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkMode {
    /// Internet-capable endpoint using Iroh's default address lookup and relays.
    N0,
    /// Loopback-only endpoint for deterministic tests and local development.
    Local,
}

#[derive(Clone, PartialEq, Eq)]
pub struct KantoTicket {
    endpoint: EndpointAddr,
    invitation_id: [u8; 16],
    invitation_secret: [u8; 32],
    expires_at: i64,
    protocol_min: u16,
    protocol_max: u16,
}

#[derive(Serialize, Deserialize)]
enum TicketWireFormat {
    V1(TicketV1),
}

#[derive(Serialize, Deserialize)]
struct TicketV1 {
    endpoint: EndpointAddr,
    invitation_id: [u8; 16],
    invitation_secret: [u8; 32],
    expires_at: i64,
    protocol_min: u16,
    protocol_max: u16,
}

impl KantoTicket {
    pub fn new(
        endpoint: EndpointAddr,
        invitation_id: [u8; 16],
        invitation_secret: [u8; 32],
        expires_at: i64,
    ) -> Self {
        Self {
            endpoint,
            invitation_id,
            invitation_secret,
            expires_at,
            protocol_min: PROTOCOL_VERSION,
            protocol_max: PROTOCOL_VERSION,
        }
    }

    pub fn generate(endpoint: EndpointAddr, expires_at: i64) -> Self {
        let mut invitation_id = [0_u8; 16];
        let mut invitation_secret = [0_u8; 32];
        rand::rng().fill_bytes(&mut invitation_id);
        rand::rng().fill_bytes(&mut invitation_secret);
        Self::new(endpoint, invitation_id, invitation_secret, expires_at)
    }

    pub fn endpoint(&self) -> &EndpointAddr {
        &self.endpoint
    }

    pub fn endpoint_id(&self) -> EndpointId {
        self.endpoint.id
    }

    pub fn invitation_id(&self) -> [u8; 16] {
        self.invitation_id
    }

    pub fn invitation_secret(&self) -> [u8; 32] {
        self.invitation_secret
    }

    pub fn expires_at(&self) -> i64 {
        self.expires_at
    }

    pub fn supports_current_protocol(&self) -> bool {
        self.protocol_min <= PROTOCOL_VERSION && self.protocol_max >= PROTOCOL_VERSION
    }

    pub fn endpoint_routing_ticket(&self) -> String {
        iroh_tickets::endpoint::EndpointTicket::new(self.endpoint.clone()).encode_string()
    }
}

impl Ticket for KantoTicket {
    const KIND: &'static str = "kanto";

    fn encode_bytes(&self) -> Vec<u8> {
        postcard::to_stdvec(&TicketWireFormat::V1(TicketV1 {
            endpoint: self.endpoint.clone(),
            invitation_id: self.invitation_id,
            invitation_secret: self.invitation_secret,
            expires_at: self.expires_at,
            protocol_min: self.protocol_min,
            protocol_max: self.protocol_max,
        }))
        .expect("Kanto Bot ticket serialization must succeed")
    }

    fn decode_bytes(bytes: &[u8]) -> Result<Self, ParseError> {
        let TicketWireFormat::V1(ticket) = postcard::from_bytes(bytes)?;
        if ticket.invitation_id == [0; 16] {
            return Err(ParseError::verification_failed("empty invitation id"));
        }
        if ticket.invitation_secret == [0; 32] {
            return Err(ParseError::verification_failed("empty invitation secret"));
        }
        if ticket.expires_at <= 0 {
            return Err(ParseError::verification_failed("invalid expiration"));
        }
        if ticket.protocol_min == 0 || ticket.protocol_min > ticket.protocol_max {
            return Err(ParseError::verification_failed("invalid protocol range"));
        }
        Ok(Self {
            endpoint: ticket.endpoint,
            invitation_id: ticket.invitation_id,
            invitation_secret: ticket.invitation_secret,
            expires_at: ticket.expires_at,
            protocol_min: ticket.protocol_min,
            protocol_max: ticket.protocol_max,
        })
    }

    fn decode_string(value: &str) -> Result<Self, ParseError> {
        let value = value.trim();
        if value.len() > MAX_TICKET_CHARS {
            return Err(ParseError::verification_failed("ticket is too large"));
        }
        let ticket = <Self as DecodeTicketUnbounded>::decode_string_unbounded(value)?;
        Ok(ticket)
    }
}

/// Private helper avoids recursively calling the overridden `decode_string`.
trait DecodeTicketUnbounded: Ticket {
    fn decode_string_unbounded(value: &str) -> Result<Self, ParseError> {
        let expected = Self::KIND;
        let Some(rest) = value.strip_prefix(expected) else {
            return Err(ParseError::wrong_prefix(expected));
        };
        let bytes = data_encoding::BASE32_NOPAD
            .decode(rest.to_ascii_uppercase().as_bytes())
            .map_err(|_| ParseError::verification_failed("ticket encoding is invalid"))?;
        Self::decode_bytes(&bytes)
    }
}
impl<T: Ticket> DecodeTicketUnbounded for T {}

impl FromStr for KantoTicket {
    type Err = ParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ticket::decode_string(value)
    }
}

impl fmt::Display for KantoTicket {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.encode_string())
    }
}

impl fmt::Debug for KantoTicket {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("KantoTicket")
            .field("endpoint_id", &self.endpoint_id())
            .field("expires_at", &self.expires_at)
            .field("protocol_min", &self.protocol_min)
            .field("protocol_max", &self.protocol_max)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub enum BootstrapRequest {
    Describe,
    PairDevice {
        invitation_id: [u8; 16],
        invitation_secret: [u8; 32],
        device_id: String,
        device_name: String,
        device_secret: [u8; 32],
    },
    Inspect {
        invitation_id: [u8; 16],
        invitation_secret: [u8; 32],
    },
    ClaimOwner {
        invitation_id: [u8; 16],
        invitation_secret: [u8; 32],
        username: String,
        password: String,
        device_id: String,
        device_name: String,
        device_secret: [u8; 32],
    },
}

impl BootstrapRequest {
    pub fn inspect(ticket: &KantoTicket) -> Self {
        Self::Inspect {
            invitation_id: ticket.invitation_id(),
            invitation_secret: ticket.invitation_secret(),
        }
    }

    pub fn claim_owner(
        ticket: &KantoTicket,
        username: String,
        password: String,
        device_id: String,
        device_name: String,
        device_secret: [u8; 32],
    ) -> Self {
        Self::ClaimOwner {
            invitation_id: ticket.invitation_id(),
            invitation_secret: ticket.invitation_secret(),
            username,
            password,
            device_id,
            device_name,
            device_secret,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum BootstrapResponse {
    Server {
        server_name: String,
        endpoint_id: String,
        protocol_version: u16,
        owner_configured: bool,
    },
    Invitation {
        server_name: String,
        endpoint_id: String,
        purpose: String,
        expires_at: i64,
        owner_configured: bool,
    },
    Claimed {
        server_name: String,
        endpoint_id: String,
        device_id: String,
        user_id: String,
        role: String,
    },
    Error {
        code: String,
        message: String,
    },
}

impl BootstrapResponse {
    pub fn error(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Error {
            code: code.into(),
            message: message.into(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ControlRequest {
    pub protocol_version: u16,
    pub device_id: String,
    pub device_secret: [u8; 32],
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ControlResponse {
    Authenticated {
        server_name: String,
        endpoint_id: String,
        user_id: String,
        role: String,
    },
    Error {
        code: String,
        message: String,
    },
}

impl ControlResponse {
    pub fn error(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Error {
            code: code.into(),
            message: message.into(),
        }
    }
}

pub trait BootstrapService: Clone + Send + Sync + 'static {
    fn handle(
        &self,
        remote_endpoint_id: EndpointId,
        request: BootstrapRequest,
    ) -> impl std::future::Future<Output = BootstrapResponse> + Send;
}

pub trait ControlService: Clone + Send + Sync + 'static {
    fn authenticate(
        &self,
        remote_endpoint_id: EndpointId,
        request: ControlRequest,
    ) -> impl std::future::Future<Output = ControlResponse> + Send;
}

#[derive(Clone)]
struct BootstrapProtocol<S> {
    service: S,
    permits: Arc<tokio::sync::Semaphore>,
}

impl<S> BootstrapProtocol<S> {
    fn new(service: S) -> Self {
        Self {
            service,
            permits: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_BOOTSTRAPS)),
        }
    }
}

impl<S> fmt::Debug for BootstrapProtocol<S> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("BootstrapProtocol")
    }
}

impl<S: BootstrapService> ProtocolHandler for BootstrapProtocol<S> {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let _permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| protocol_error("too many concurrent bootstrap requests"))?;
        let remote_endpoint_id = connection.remote_id();
        let (send, request) = read_request::<BootstrapRequest>(
            &connection,
            "bootstrap stream timed out",
            "bootstrap request timed out",
        )
        .await?;
        let response = match request {
            Ok(request) => self.service.handle(remote_endpoint_id, request).await,
            Err(_) => {
                BootstrapResponse::error("invalid_request", "The bootstrap request is invalid.")
            }
        };
        write_response(
            send,
            &response,
            "bootstrap response exceeded its size limit",
            "bootstrap response timed out",
        )
        .await
    }
}

#[derive(Clone)]
struct ControlProtocol<S> {
    service: S,
    permits: Arc<tokio::sync::Semaphore>,
}

impl<S> ControlProtocol<S> {
    fn new(service: S) -> Self {
        Self {
            service,
            permits: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_CONTROL_AUTHS)),
        }
    }
}

impl<S> fmt::Debug for ControlProtocol<S> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ControlProtocol")
    }
}

impl<S: ControlService> ProtocolHandler for ControlProtocol<S> {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let _permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| protocol_error("too many concurrent control authentications"))?;
        let remote_endpoint_id = connection.remote_id();
        let (send, request) = read_request::<ControlRequest>(
            &connection,
            "control stream timed out",
            "control authentication timed out",
        )
        .await?;
        let response = match request {
            Ok(request) if request.protocol_version == PROTOCOL_VERSION => {
                self.service.authenticate(remote_endpoint_id, request).await
            }
            Ok(_) => ControlResponse::error(
                "unsupported_protocol",
                "The control protocol version is unsupported.",
            ),
            Err(_) => ControlResponse::error("invalid_request", "The control request is invalid."),
        };
        write_response(
            send,
            &response,
            "control response exceeded its size limit",
            "control response timed out",
        )
        .await
    }
}

pub struct BootstrapServer {
    endpoint: Endpoint,
    router: Router,
}

impl BootstrapServer {
    pub async fn bind<S: BootstrapService>(
        secret_key: SecretKey,
        network: NetworkMode,
        service: S,
    ) -> anyhow::Result<Self> {
        let endpoint = bind_endpoint(secret_key, network, vec![BOOTSTRAP_ALPN.to_vec()]).await?;
        let router = Router::builder(endpoint.clone())
            .accept(BOOTSTRAP_ALPN, BootstrapProtocol::new(service))
            .spawn();
        Ok(Self { endpoint, router })
    }

    pub async fn bind_with_application<
        S: BootstrapService,
        C: ControlService,
        A: application::ApplicationService,
    >(
        secret_key: SecretKey,
        network: NetworkMode,
        bootstrap_service: S,
        control_service: C,
        application_service: A,
    ) -> anyhow::Result<Self> {
        let endpoint = bind_endpoint(
            secret_key,
            network,
            vec![
                BOOTSTRAP_ALPN.to_vec(),
                CONTROL_ALPN.to_vec(),
                application::APPLICATION_ALPN.to_vec(),
            ],
        )
        .await?;
        let router = Router::builder(endpoint.clone())
            .accept(BOOTSTRAP_ALPN, BootstrapProtocol::new(bootstrap_service))
            .accept(CONTROL_ALPN, ControlProtocol::new(control_service))
            .accept(
                application::APPLICATION_ALPN,
                application::ApplicationProtocol::new(application_service),
            )
            .spawn();
        Ok(Self { endpoint, router })
    }

    pub fn endpoint_addr(&self) -> EndpointAddr {
        self.endpoint.addr()
    }

    pub fn endpoint_id(&self) -> EndpointId {
        self.endpoint.id()
    }

    pub async fn wait_online(&self) {
        self.endpoint.online().await;
    }

    pub async fn shutdown(self) -> anyhow::Result<()> {
        self.router.shutdown().await.map_err(anyhow::Error::msg)?;
        self.endpoint.close().await;
        Ok(())
    }
}

#[derive(Clone)]
pub struct BootstrapClient {
    endpoint: Endpoint,
}

impl BootstrapClient {
    pub async fn bind(secret_key: SecretKey, network: NetworkMode) -> anyhow::Result<Self> {
        Ok(Self {
            endpoint: bind_endpoint(secret_key, network, Vec::new()).await?,
        })
    }

    pub fn endpoint_id(&self) -> EndpointId {
        self.endpoint.id()
    }

    pub async fn request(
        &self,
        ticket: &KantoTicket,
        request: BootstrapRequest,
    ) -> anyhow::Result<BootstrapResponse> {
        if !ticket.supports_current_protocol() {
            anyhow::bail!("the server ticket uses an unsupported protocol version")
        }
        self.request_endpoint(ticket.endpoint().clone(), request)
            .await
    }

    pub async fn request_endpoint(
        &self,
        address: EndpointAddr,
        request: BootstrapRequest,
    ) -> anyhow::Result<BootstrapResponse> {
        exchange_json(
            &self.endpoint,
            address,
            BOOTSTRAP_ALPN,
            &request,
            "Bootstrap request is too large.",
        )
        .await
    }

    pub async fn inspect(&self, ticket: &KantoTicket) -> anyhow::Result<BootstrapResponse> {
        self.request(ticket, BootstrapRequest::inspect(ticket))
            .await
    }

    pub async fn authenticate(
        &self,
        ticket: &KantoTicket,
        device_id: String,
        device_secret: [u8; 32],
    ) -> anyhow::Result<ControlResponse> {
        self.authenticate_endpoint(ticket.endpoint().clone(), device_id, device_secret)
            .await
    }

    pub async fn authenticate_endpoint(
        &self,
        address: EndpointAddr,
        device_id: String,
        device_secret: [u8; 32],
    ) -> anyhow::Result<ControlResponse> {
        anyhow::ensure!(device_id.len() <= 80, "Device identity is too large.");
        let request = ControlRequest {
            protocol_version: PROTOCOL_VERSION,
            device_id,
            device_secret,
        };
        exchange_json(
            &self.endpoint,
            address,
            CONTROL_ALPN,
            &request,
            "Control request is too large.",
        )
        .await
    }

    pub async fn close(self) {
        self.endpoint.close().await;
    }
}

async fn read_request<T: DeserializeOwned>(
    connection: &Connection,
    stream_timeout: &'static str,
    request_timeout: &'static str,
) -> Result<(SendStream, serde_json::Result<T>), AcceptError> {
    let (send, mut recv) = tokio::time::timeout(PROTOCOL_IO_TIMEOUT, connection.accept_bi())
        .await
        .map_err(|_| protocol_error(stream_timeout))?
        .map_err(AcceptError::from)?;
    let bytes = tokio::time::timeout(
        PROTOCOL_IO_TIMEOUT,
        recv.read_to_end(MAX_BOOTSTRAP_MESSAGE_BYTES),
    )
    .await
    .map_err(|_| protocol_error(request_timeout))?
    .map_err(|error| AcceptError::from_err(std::io::Error::other(error)))?;
    Ok((send, serde_json::from_slice(&bytes)))
}

async fn write_response(
    mut send: SendStream,
    response: &impl Serialize,
    too_large: &'static str,
    timeout: &'static str,
) -> Result<(), AcceptError> {
    let encoded = serde_json::to_vec(response)
        .map_err(|error| AcceptError::from_err(std::io::Error::other(error)))?;
    if encoded.len() > MAX_BOOTSTRAP_MESSAGE_BYTES {
        return Err(AcceptError::from_err(std::io::Error::other(too_large)));
    }
    // Writing and acknowledgement share a deadline so a stalled peer cannot
    // keep a handler's concurrency permit.
    tokio::time::timeout(PROTOCOL_IO_TIMEOUT, async {
        send.write_all(&encoded).await?;
        send.finish()?;
        send.stopped().await?;
        anyhow::Ok(())
    })
    .await
    .map_err(|_| protocol_error(timeout))?
    .map_err(|error| AcceptError::from_err(std::io::Error::other(error)))
}

async fn exchange_json<T: Serialize, R: DeserializeOwned>(
    endpoint: &Endpoint,
    address: EndpointAddr,
    alpn: &[u8],
    request: &T,
    too_large: &'static str,
) -> anyhow::Result<R> {
    let encoded = serde_json::to_vec(request)?;
    anyhow::ensure!(encoded.len() <= MAX_BOOTSTRAP_MESSAGE_BYTES, too_large);
    let deadline = tokio::time::Instant::now() + PROTOCOL_IO_TIMEOUT;
    let connection =
        tokio::time::timeout_at(deadline, endpoint.connect(address.clone(), alpn)).await??;
    let result = tokio::time::timeout_at(deadline, async {
        anyhow::ensure!(
            connection.remote_id() == address.id,
            "Connected endpoint identity mismatch."
        );
        let (mut send, mut recv) = connection.open_bi().await?;
        send.write_all(&encoded).await?;
        send.finish()?;
        let response = recv.read_to_end(MAX_BOOTSTRAP_MESSAGE_BYTES).await?;
        anyhow::Ok(serde_json::from_slice(&response)?)
    })
    .await;
    // Close on errors and timeouts as well as successful exchanges.
    connection.close(0_u32.into(), b"exchange complete");
    result?
}

fn protocol_error(message: &'static str) -> AcceptError {
    AcceptError::from_err(std::io::Error::new(std::io::ErrorKind::TimedOut, message))
}

async fn bind_endpoint(
    secret_key: SecretKey,
    network: NetworkMode,
    alpns: Vec<Vec<u8>>,
) -> anyhow::Result<Endpoint> {
    let endpoint = match network {
        NetworkMode::N0 => {
            let mut builder = Endpoint::builder(presets::N0).secret_key(secret_key);
            if !alpns.is_empty() {
                builder = builder.alpns(alpns);
            }
            builder.bind().await?
        }
        NetworkMode::Local => {
            let mut builder = Endpoint::builder(presets::Minimal)
                .secret_key(secret_key)
                .clear_ip_transports()
                .bind_addr("127.0.0.1:0")?;
            if !alpns.is_empty() {
                builder = builder.alpns(alpns);
            }
            builder.bind().await?
        }
    };
    Ok(endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    struct TestService;

    impl BootstrapService for TestService {
        async fn handle(
            &self,
            remote_endpoint_id: EndpointId,
            _request: BootstrapRequest,
        ) -> BootstrapResponse {
            BootstrapResponse::Invitation {
                server_name: "Test Kanto Bot".into(),
                endpoint_id: remote_endpoint_id.to_string(),
                purpose: "bootstrap_owner".into(),
                expires_at: i64::MAX,
                owner_configured: false,
            }
        }
    }

    #[derive(Clone)]
    struct TestControl;

    impl ControlService for TestControl {
        async fn authenticate(&self, peer: EndpointId, request: ControlRequest) -> ControlResponse {
            if request.device_id == "paired" && request.device_secret == [7; 32] {
                ControlResponse::Authenticated {
                    server_name: "Test Kanto Bot".into(),
                    endpoint_id: peer.to_string(),
                    user_id: "owner".into(),
                    role: "admin".into(),
                }
            } else {
                ControlResponse::error("unauthorized", "Device authentication failed.")
            }
        }
    }

    #[tokio::test]
    async fn bounded_exchanges_preserve_bootstrap_and_control_decisions() {
        let endpoint = bind_endpoint(
            SecretKey::generate(),
            NetworkMode::Local,
            vec![BOOTSTRAP_ALPN.to_vec(), CONTROL_ALPN.to_vec()],
        )
        .await
        .unwrap();
        let router = Router::builder(endpoint.clone())
            .accept(BOOTSTRAP_ALPN, BootstrapProtocol::new(TestService))
            .accept(CONTROL_ALPN, ControlProtocol::new(TestControl))
            .spawn();
        let client = BootstrapClient::bind(SecretKey::generate(), NetworkMode::Local)
            .await
            .unwrap();
        assert!(matches!(
            client
                .request_endpoint(endpoint.addr(), BootstrapRequest::Describe)
                .await
                .unwrap(),
            BootstrapResponse::Invitation { .. }
        ));
        assert!(matches!(
            client
                .authenticate_endpoint(endpoint.addr(), "paired".into(), [7; 32])
                .await
                .unwrap(),
            ControlResponse::Authenticated { .. }
        ));
        assert!(
            matches!(client.authenticate_endpoint(endpoint.addr(), "paired".into(), [8;32]).await.unwrap(), ControlResponse::Error { code, .. } if code == "unauthorized")
        );
        let unsupported: ControlResponse = exchange_json(
            &client.endpoint,
            endpoint.addr(),
            CONTROL_ALPN,
            &ControlRequest {
                protocol_version: PROTOCOL_VERSION + 1,
                device_id: "paired".into(),
                device_secret: [7; 32],
            },
            "too large",
        )
        .await
        .unwrap();
        assert!(
            matches!(unsupported, ControlResponse::Error { code, .. } if code == "unsupported_protocol")
        );
        let invalid: BootstrapResponse = exchange_json(
            &client.endpoint,
            endpoint.addr(),
            BOOTSTRAP_ALPN,
            &42,
            "too large",
        )
        .await
        .unwrap();
        assert!(
            matches!(invalid, BootstrapResponse::Error { code, .. } if code == "invalid_request")
        );
        let oversized = client
            .request_endpoint(
                endpoint.addr(),
                BootstrapRequest::PairDevice {
                    invitation_id: [1; 16],
                    invitation_secret: [2; 32],
                    device_id: "paired".into(),
                    device_name: "x".repeat(MAX_BOOTSTRAP_MESSAGE_BYTES),
                    device_secret: [7; 32],
                },
            )
            .await
            .unwrap_err();
        assert!(oversized
            .to_string()
            .contains("Bootstrap request is too large"));
        client.close().await;
        router.shutdown().await.unwrap();
        endpoint.close().await;
    }

    #[test]
    fn ticket_round_trips_without_debugging_its_secret() {
        let endpoint = EndpointAddr::new(SecretKey::generate().public());
        let ticket = KantoTicket::generate(endpoint, 42);
        let encoded = ticket.to_string();
        let decoded: KantoTicket = encoded.parse().unwrap();
        assert_eq!(ticket, decoded);
        assert!(!format!("{ticket:?}").contains(&encoded));
    }

    #[test]
    fn rejects_wrong_and_oversized_ticket_kinds() {
        assert!("endpoint123".parse::<KantoTicket>().is_err());
        assert!(format!("kanto{}", "a".repeat(MAX_TICKET_CHARS + 1))
            .parse::<KantoTicket>()
            .is_err());
    }

    #[tokio::test]
    async fn connects_to_the_node_pinned_by_the_ticket() {
        let server = BootstrapServer::bind(SecretKey::generate(), NetworkMode::Local, TestService)
            .await
            .unwrap();
        let ticket = KantoTicket::generate(server.endpoint_addr(), i64::MAX);
        let client = BootstrapClient::bind(SecretKey::generate(), NetworkMode::Local)
            .await
            .unwrap();
        let response = client.inspect(&ticket).await.unwrap();
        assert!(matches!(response, BootstrapResponse::Invitation { .. }));
        client.close().await;
        server.shutdown().await.unwrap();
    }
}
