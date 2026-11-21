//! Shared selected-machine configuration, captured revision required for writes.
pub mod operations;
use crate::connection::ClientError;
use kanto_contracts::configuration::Configuration;
use std::future::Future;
pub trait ConfigurationConnection {
    fn load_configuration(&self) -> impl Future<Output = Result<Configuration, ClientError>>;
    fn save_configuration(
        &self,
        configuration: Configuration,
    ) -> impl Future<Output = Result<Configuration, ClientError>>;
}

#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use crate::service::{ServiceConnection, Transport};
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use serde_json::json;
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: Transport> ConfigurationConnection for ServiceConnection<T> {
    async fn load_configuration(&self) -> Result<Configuration, ClientError> {
        let value: Configuration = self.json("/api/app/configuration/load", json!({})).await?;
        if value.revision < 1 {
            return Err(ClientError::InvalidResponse);
        }
        Ok(value)
    }
    async fn save_configuration(
        &self,
        configuration: Configuration,
    ) -> Result<Configuration, ClientError> {
        let revision = configuration
            .revision
            .checked_add(1)
            .ok_or(ClientError::InvalidRequest)?;
        let value: Configuration = self
            .json(
                "/api/app/configuration/save",
                json!({"configuration":configuration}),
            )
            .await?;
        if value.revision != revision {
            return Err(ClientError::InvalidResponse);
        }
        Ok(value)
    }
}
