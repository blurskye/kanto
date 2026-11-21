use crate::connection::ClientError;
use kanto_contracts::machines::{MachineConnectionInfo, PairedDevice, PairingOffer};
use std::future::Future;

/// Machine pairing and paired-device administration for the selected runtime.
pub trait MachinesConnection {
    fn device_name(&self) -> impl Future<Output = Result<String, ClientError>>;
    fn save_device_name(
        &self,
        expected: String,
        name: String,
    ) -> impl Future<Output = Result<String, ClientError>>;
    fn machine_connection_info(
        &self,
    ) -> impl Future<Output = Result<MachineConnectionInfo, ClientError>>;
    fn create_pairing_offer(&self) -> impl Future<Output = Result<PairingOffer, ClientError>>;
    fn paired_devices(&self) -> impl Future<Output = Result<Vec<PairedDevice>, ClientError>>;
    fn revoke_device(&self, device_id: String) -> impl Future<Output = Result<bool, ClientError>>;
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
impl<T: Transport> MachinesConnection for ServiceConnection<T> {
    async fn device_name(&self) -> Result<String, ClientError> {
        self.json("/api/machines/device/name", json!({})).await
    }
    async fn save_device_name(
        &self,
        expected: String,
        name: String,
    ) -> Result<String, ClientError> {
        self.json(
            "/api/machines/device/name/save",
            json!({"expected":expected,"name":name}),
        )
        .await
    }
    async fn machine_connection_info(&self) -> Result<MachineConnectionInfo, ClientError> {
        self.json("/api/machines/connection", json!({})).await
    }
    async fn create_pairing_offer(&self) -> Result<PairingOffer, ClientError> {
        self.json("/api/machines/pairing/create", json!({})).await
    }
    async fn paired_devices(&self) -> Result<Vec<PairedDevice>, ClientError> {
        self.json("/api/machines/devices", json!({})).await
    }
    async fn revoke_device(&self, device_id: String) -> Result<bool, ClientError> {
        self.json(
            "/api/machines/devices/revoke",
            json!({ "device_id": device_id }),
        )
        .await
    }
}
