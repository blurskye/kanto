//! A native window selects one authenticated local or paired transport.
//! The shared typed service implementation keeps all operations on that transport.
use crate::connection::ClientError;
use crate::{
    http::{HttpBody, HttpConnection, HttpTransport},
    iroh::{IrohBody, IrohConnection, IrohTransport},
    service::{Body, Deadline, ServiceConnection, Transport},
};
use serde_json::Value;

pub type NativeConnection = ServiceConnection<NativeTransport>;
#[derive(Clone)]
pub enum NativeTransport {
    Local(HttpTransport),
    Remote(IrohTransport),
}
pub enum NativeBody {
    Local(HttpBody),
    Remote(IrohBody),
}
impl NativeConnection {
    /// Transport shape only, never authentication or an execution grant.
    /// Keep protected transport internals private to the client owner.
    pub fn uses_cookie_identity(&self) -> bool {
        matches!(&self.0, NativeTransport::Local(_))
    }
}
impl From<HttpConnection> for NativeConnection {
    fn from(value: HttpConnection) -> Self {
        Self(NativeTransport::Local(value.0))
    }
}
impl From<IrohConnection> for NativeConnection {
    fn from(value: IrohConnection) -> Self {
        Self(NativeTransport::Remote(value.0))
    }
}
impl Body for NativeBody {
    async fn chunk(&mut self) -> Result<Option<Vec<u8>>, ClientError> {
        match self {
            Self::Local(body) => body.chunk().await,
            Self::Remote(body) => body.chunk().await,
        }
    }
}
impl Transport for NativeTransport {
    type Body = NativeBody;
    async fn post(
        &self,
        path: &str,
        body: Value,
        deadline: Deadline,
    ) -> Result<NativeBody, ClientError> {
        self.request("POST", path, body, deadline).await
    }

    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Value,
        deadline: Deadline,
    ) -> Result<NativeBody, ClientError> {
        match self {
            Self::Local(connection) => connection
                .request(method, path, body, deadline)
                .await
                .map(NativeBody::Local),
            Self::Remote(connection) => connection
                .request(method, path, body, deadline)
                .await
                .map(NativeBody::Remote),
        }
    }
}
