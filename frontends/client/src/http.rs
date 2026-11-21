//! Native HTTP transport. No Dioxus global URL, cookie jar or request headers.
use crate::connection::ClientError;
use crate::service::{check_response_body, Body, Deadline, ServiceConnection, Transport};
use reqwest::{
    header::{HeaderValue, AUTHORIZATION},
    Client, Response,
};
use serde_json::Value;
use std::time::Duration;
use url::Url;

pub type HttpConnection = ServiceConnection<HttpTransport>;
#[derive(Clone)]
pub struct HttpTransport {
    origin: Url,
    client: Client,
    authorization: HeaderValue,
    binding: Option<kanto_contracts::identity::SessionBinding>,
}
impl HttpConnection {
    /// Supply a protected native session token, never a provider key. Daemon
    /// identity/version negotiation is separately required at startup.
    pub fn new(origin: &str, session_token: &str) -> Result<Self, ClientError> {
        let origin = Url::parse(origin).map_err(|_| ClientError::InvalidRequest)?;
        let local = origin.host_str().is_some_and(|host| {
            host == "localhost"
                || host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        });
        if !(origin.scheme() == "https" || origin.scheme() == "http" && local)
            || !origin.username().is_empty()
            || origin.password().is_some()
            || origin.path() != "/"
            || origin.query().is_some()
            || origin.fragment().is_some()
            || session_token.is_empty()
            || session_token.len() > 4096
            || !session_token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(ClientError::InvalidRequest);
        }
        let mut authorization = HeaderValue::from_str(&format!("Bearer {session_token}"))
            .map_err(|_| ClientError::InvalidRequest)?;
        authorization.set_sensitive(true);
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(3))
            // No read timeout: a quiet run must not look offline. The OS keepalive
            // finds a dead remote peer instead.
            .tcp_keepalive(Duration::from_secs(30))
            .build()
            .map_err(|_| ClientError::InvalidRequest)?;
        Ok(ServiceConnection(HttpTransport {
            origin,
            client,
            authorization,
            binding: None,
        }))
    }
}
#[cfg(all(target_os = "linux", feature = "local-client"))]
impl HttpConnection {
    pub(crate) fn with_local_client(
        origin: &str,
        token: &str,
        client: Client,
        binding: kanto_contracts::identity::SessionBinding,
    ) -> Result<Self, ClientError> {
        if !binding.is_valid() {
            return Err(ClientError::InvalidResponse);
        }
        let mut connection = Self::new(origin, token)?;
        connection.0.client = client;
        connection.0.binding = Some(binding);
        Ok(connection)
    }
}
/// A stream must return its response head within this time. The body may then
/// stay quiet, so no read timeout applies to it.
const STREAM_HEAD_DEADLINE: Duration = Duration::from_secs(30);
impl Transport for HttpTransport {
    type Body = HttpBody;
    async fn post(
        &self,
        path: &str,
        body: Value,
        deadline: Deadline,
    ) -> Result<HttpBody, ClientError> {
        self.request("POST", path, body, deadline).await
    }

    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Value,
        deadline: Deadline,
    ) -> Result<HttpBody, ClientError> {
        let url = self
            .origin
            .join(path)
            .map_err(|_| ClientError::InvalidRequest)?;
        let mut request = self
            .client
            .request(
                reqwest::Method::from_bytes(method.as_bytes())
                    .map_err(|_| ClientError::InvalidRequest)?,
                url,
            )
            .header(AUTHORIZATION, self.authorization.clone())
            .header("origin", self.origin.origin().ascii_serialization())
            .json(&body);
        if let Some(binding) = &self.binding {
            request = request
                .header("x-kanto-runtime", &binding.runtime_id)
                .header("x-kanto-principal", &binding.principal_id)
                .header("x-kanto-session", &binding.session_id);
        }
        let streaming = matches!(deadline, Deadline::Stream);
        let sent = match deadline {
            Deadline::Unary(limit) => request
                .timeout(limit)
                .send()
                .await
                .map_err(|_| ClientError::Offline),
            Deadline::Stream => {
                match tokio::time::timeout(STREAM_HEAD_DEADLINE, request.send()).await {
                    Ok(sent) => sent.map_err(|_| ClientError::Offline),
                    Err(_) => Err(ClientError::Offline),
                }
            }
        };
        let response = sent?;
        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let mut body = HttpBody(response);
        check_response_body(status, content_type.as_deref(), streaming, &mut body).await?;
        Ok(body)
    }
}
pub struct HttpBody(Response);
impl Body for HttpBody {
    async fn chunk(&mut self) -> Result<Option<Vec<u8>>, ClientError> {
        self.0
            .chunk()
            .await
            .map(|chunk| chunk.map(|c| c.to_vec()))
            .map_err(|_| ClientError::Offline)
    }
}
#[cfg(test)]
mod tests;
