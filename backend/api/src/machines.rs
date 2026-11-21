//! Exposes runtime connection details, pairing offers, paired devices and device names.
//! `connection_info`, `create_pairing_offer`, `paired_devices`, `revoke_device`
//! and `save_device_name` use verified caller and device context.
//! It does not own invitation validation or device credentials;
//! `kanto_runtime::machines` enforces pairing rules and native clients keep their credentials.
use dioxus::prelude::*;
use kanto_contracts::machines::{MachineConnectionInfo, PairedDevice, PairingOffer};

#[cfg(feature = "server")]
use dioxus::server::axum::Extension;
#[cfg(feature = "server")]
use kanto_runtime::identity::Principal;

#[cfg(feature = "server")]
#[derive(Clone)]
pub(crate) struct MachineIngress {
    pub service: kanto_runtime::machines::MachineService,
    pub endpoint: std::sync::Arc<std::sync::OnceLock<MachineConnectionInfo>>,
}

#[post("/api/machines/connection", principal: Extension<Principal>, ingress: Option<Extension<MachineIngress>>)]
pub async fn connection_info() -> Result<MachineConnectionInfo, ServerFnError> {
    #[cfg(feature = "iroh")]
    {
        let Extension(ingress) =
            ingress.ok_or_else(|| ServerFnError::new("Machine endpoint is unavailable."))?;
        ingress
            .service
            .require_admin(&principal.0)
            .await
            .map_err(rejected)?;
        let endpoint = ingress
            .endpoint
            .get()
            .ok_or_else(|| ServerFnError::new("Machine endpoint is starting."))?;
        Ok(endpoint.clone())
    }
    #[cfg(not(feature = "iroh"))]
    Err(ServerFnError::new(
        "Iroh is unavailable in this runtime build.",
    ))
}

#[post("/api/machines/pairing/create", principal: Extension<Principal>, ingress: Option<Extension<MachineIngress>>)]
pub async fn create_pairing_offer() -> Result<PairingOffer, ServerFnError> {
    #[cfg(feature = "iroh")]
    {
        use base64::Engine;
        let Extension(ingress) =
            ingress.ok_or_else(|| ServerFnError::new("Machine endpoint is unavailable."))?;
        let endpoint = ingress
            .endpoint
            .get()
            .ok_or_else(|| ServerFnError::new("Machine endpoint is starting."))?;
        let now =
            crate::auth::http::now().map_err(|_| ServerFnError::new("Clock is unavailable."))?;
        let expires_at = now
            .checked_add(900)
            .ok_or_else(|| ServerFnError::new("Clock is invalid."))?;
        let ticket = kanto_iroh_transport::KantoTicket::generate(
            kanto_iroh_transport::parse_endpoint(&endpoint.address).map_err(rejected)?,
            expires_at,
        );
        ingress
            .service
            .create_pairing_invitation(
                &principal.0,
                &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(ticket.invitation_id()),
                &kanto_runtime::machines::secret_hash(&ticket.invitation_secret()),
                expires_at,
                now,
            )
            .await
            .map_err(rejected)?;
        Ok(PairingOffer {
            ticket: ticket.to_string(),
            expires_at,
            endpoint_id: endpoint.endpoint_id.clone(),
        })
    }
    #[cfg(not(feature = "iroh"))]
    Err(ServerFnError::new(
        "Iroh is unavailable in this runtime build.",
    ))
}

#[post("/api/machines/devices", principal: Extension<Principal>, ingress: Option<Extension<MachineIngress>>)]
pub async fn paired_devices() -> Result<Vec<PairedDevice>, ServerFnError> {
    #[cfg(feature = "iroh")]
    {
        let Extension(ingress) =
            ingress.ok_or_else(|| ServerFnError::new("Machine endpoint is unavailable."))?;
        Ok(ingress
            .service
            .devices(&principal.0)
            .await
            .map_err(rejected)?
            .into_iter()
            .map(|d| PairedDevice {
                id: d.id,
                name: d.device_name,
                endpoint_id: d.endpoint_id,
                enabled: d.enabled,
                last_seen_at: d.last_seen_at,
            })
            .collect())
    }
    #[cfg(not(feature = "iroh"))]
    Err(ServerFnError::new(
        "Iroh is unavailable in this runtime build.",
    ))
}

#[post("/api/machines/devices/revoke", principal: Extension<Principal>, ingress: Option<Extension<MachineIngress>>)]
pub async fn revoke_device(device_id: String) -> Result<bool, ServerFnError> {
    #[cfg(feature = "iroh")]
    {
        let Extension(ingress) =
            ingress.ok_or_else(|| ServerFnError::new("Machine endpoint is unavailable."))?;
        let now =
            crate::auth::http::now().map_err(|_| ServerFnError::new("Clock is unavailable."))?;
        ingress
            .service
            .revoke_device(&principal.0, &device_id, now)
            .await
            .map_err(rejected)
    }
    #[cfg(not(feature = "iroh"))]
    {
        let _ = device_id;
        Err(ServerFnError::new(
            "Iroh is unavailable in this runtime build.",
        ))
    }
}

/// Only ApplicationRpc constructs this from authenticated device proof.
#[cfg(feature = "server")]
#[derive(Clone)]
pub(crate) struct VerifiedProfileDevice(pub(crate) String);

#[post("/api/machines/device/name", principal: Extension<Principal>, device: Option<Extension<VerifiedProfileDevice>>, ingress: Option<Extension<MachineIngress>>)]
pub async fn device_name() -> Result<String, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let Extension(device) =
            device.ok_or_else(|| ServerFnError::new("A paired device connection is required."))?;
        let Extension(ingress) =
            ingress.ok_or_else(|| ServerFnError::new("Machine endpoint unavailable."))?;
        ingress
            .service
            .device_name(&principal.0, &device.0)
            .await
            .map_err(|_| ServerFnError::new("Device profile unavailable."))
    }
}

#[post("/api/machines/device/name/save", principal: Extension<Principal>, device: Option<Extension<VerifiedProfileDevice>>, ingress: Option<Extension<MachineIngress>>)]
pub async fn save_device_name(expected: String, name: String) -> Result<String, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let Extension(device) =
            device.ok_or_else(|| ServerFnError::new("A paired device connection is required."))?;
        let Extension(ingress) =
            ingress.ok_or_else(|| ServerFnError::new("Machine endpoint unavailable."))?;
        ingress
            .service
            .rename_device(&principal.0, &device.0, &expected, &name)
            .await
            .map_err(|_| {
                ServerFnError::new("Device changed or is unavailable. Reload before saving.")
            })
    }
}

#[cfg(feature = "iroh")]
fn rejected(_: anyhow::Error) -> ServerFnError {
    ServerFnError::new("Machine operation rejected. Check your access and retry.")
}
