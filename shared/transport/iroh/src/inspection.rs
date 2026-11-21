//! Read-only ticket verification shared by native enrollment and backend ingress.
//! No selected machine, protected profile registry or process-global endpoint.
use std::{str::FromStr, time::Duration};

use kanto_contracts::machines::IrohTicketInspection;

use crate::{BootstrapClient, BootstrapResponse, KantoTicket};

/// Every way of failing to reach the other machine reads the same to a person.
pub const UNREACHABLE: &str =
    "Couldn't reach that machine; check that it's running and online, then try again.";

pub fn parse_live_ticket(value: &str, now: i64) -> anyhow::Result<KantoTicket> {
    let ticket = KantoTicket::from_str(value).map_err(|_| {
        anyhow::anyhow!("That isn't a pairing ticket; copy it again from the other machine.")
    })?;
    anyhow::ensure!(
        ticket.supports_current_protocol(),
        "This pairing ticket is from a different Kanto Bot version; update both machines."
    );
    anyhow::ensure!(
        ticket.expires_at() > now,
        "This pairing ticket has expired; create a new one on the other machine."
    );
    Ok(ticket)
}

pub async fn inspect_ticket(
    client: &BootstrapClient,
    ticket: &KantoTicket,
) -> anyhow::Result<IrohTicketInspection> {
    let response = tokio::time::timeout(Duration::from_secs(30), client.inspect(ticket))
        .await
        .map_err(|_| anyhow::anyhow!(UNREACHABLE))?
        .map_err(|error| {
            if error.is::<tokio::time::error::Elapsed>() {
                anyhow::anyhow!(UNREACHABLE)
            } else {
                error
            }
        })?;
    response_to_inspection(ticket, response)
}

fn response_to_inspection(
    ticket: &KantoTicket,
    response: BootstrapResponse,
) -> anyhow::Result<IrohTicketInspection> {
    match response {
        BootstrapResponse::Invitation {
            server_name,
            endpoint_id,
            purpose,
            expires_at,
            owner_configured,
        } => {
            anyhow::ensure!(
                endpoint_id == ticket.endpoint_id().to_string(),
                "the connected server identity does not match the ticket"
            );
            Ok(IrohTicketInspection {
                server_name,
                endpoint_fingerprint: fingerprint(&endpoint_id),
                endpoint_id,
                purpose,
                expires_at,
                owner_configured,
            })
        }
        other => Err(response_error(other)),
    }
}

pub fn response_error(response: BootstrapResponse) -> anyhow::Error {
    match response {
        BootstrapResponse::Error { message, .. } => anyhow::anyhow!(message),
        _ => anyhow::anyhow!("The server returned an unexpected bootstrap response."),
    }
}

/// Display only, never endpoint authentication proof.
pub fn fingerprint(endpoint_id: &str) -> String {
    let compact = endpoint_id
        .chars()
        .filter(|value| *value != '-')
        .collect::<String>();
    let prefix = compact.get(..8).unwrap_or(&compact);
    let suffix_start = compact.len().saturating_sub(8);
    format!("{prefix}…{}", &compact[suffix_start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticket() -> KantoTicket {
        KantoTicket::generate(
            crate::EndpointAddr::new(crate::SecretKey::generate().public()),
            100,
        )
    }

    #[tokio::test]
    async fn withheld_bootstrap_response_has_the_friendly_offline_message() {
        #[derive(Clone)]
        struct Silent;
        impl crate::BootstrapService for Silent {
            async fn handle(
                &self,
                _: crate::EndpointId,
                _: crate::BootstrapRequest,
            ) -> BootstrapResponse {
                std::future::pending().await
            }
        }
        let server = crate::BootstrapServer::bind(
            crate::SecretKey::generate(),
            crate::NetworkMode::Local,
            Silent,
        )
        .await
        .unwrap();
        let client = BootstrapClient::bind(crate::SecretKey::generate(), crate::NetworkMode::Local)
            .await
            .unwrap();
        let ticket = KantoTicket::generate(server.endpoint_addr(), i64::MAX);
        assert_eq!(
            inspect_ticket(&client, &ticket)
                .await
                .unwrap_err()
                .to_string(),
            UNREACHABLE
        );
        client.close().await;
        server.shutdown().await.unwrap();
    }

    #[test]
    fn live_ticket_rejects_expiry_at_the_boundary_and_invalid_input() {
        let ticket = ticket().to_string();
        assert!(parse_live_ticket(&ticket, 99).is_ok());
        assert!(parse_live_ticket(&ticket, 100).is_err());
        assert!(parse_live_ticket(&ticket, 101).is_err());
        assert!(parse_live_ticket("not a ticket", 1).is_err());
    }

    #[test]
    fn inspection_is_pinned_and_rejects_claim_or_error_responses() {
        let ticket = ticket();
        let response = BootstrapResponse::Invitation {
            server_name: "Remote".into(),
            endpoint_id: ticket.endpoint_id().to_string(),
            purpose: "bootstrap_owner".into(),
            expires_at: 100,
            owner_configured: false,
        };
        let inspected = response_to_inspection(&ticket, response.clone()).unwrap();
        assert_eq!(inspected.endpoint_id, ticket.endpoint_id().to_string());
        let BootstrapResponse::Invitation {
            server_name,
            purpose,
            expires_at,
            owner_configured,
            ..
        } = response
        else {
            unreachable!()
        };
        assert!(response_to_inspection(
            &ticket,
            BootstrapResponse::Invitation {
                server_name,
                endpoint_id: crate::SecretKey::generate().public().to_string(),
                purpose,
                expires_at,
                owner_configured,
            },
        )
        .is_err());
        assert!(response_to_inspection(
            &ticket,
            BootstrapResponse::Claimed {
                server_name: "Remote".into(),
                endpoint_id: ticket.endpoint_id().to_string(),
                device_id: "device".into(),
                user_id: "user".into(),
                role: "admin".into(),
            },
        )
        .is_err());
        assert!(
            response_to_inspection(&ticket, BootstrapResponse::error("expired", "expired"),)
                .is_err()
        );
    }
}
