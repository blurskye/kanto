//! Startup against the installed runtime: attach to the local daemon (starting it
//! when needed) and use this computer's owner session. The daemon signs the owner
//! in itself, so there is no sign-in screen here.

use kanto_client::local::{ensure_default_running, LocalDaemon};
use kanto_client::native::NativeConnection;

/// An authenticated connection to the local runtime.
#[derive(Clone)]
pub struct Session {
    pub connection: NativeConnection,
    /// The runtime the connection is signed in to.
    pub runtime_id: String,
}

impl Session {
    /// Verify the saved device credential before mounting a paired machine's features.
    pub async fn paired(id: &str) -> Result<Self, String> {
        let principal = kanto_client::machines_client::paired_principal(id)
            .map_err(|error| error.to_string())?;
        let connection = kanto_client::machines_client::saved_connection(id)
            .map_err(|error| error.to_string())?;
        let identity = connection
            .verify_paired_device(&principal)
            .await
            .map_err(|error| error.to_string())?;
        Ok(Self {
            connection: connection.into(),
            runtime_id: identity.runtime_id,
        })
    }
}

/// Read startup state without minting a credential. Safe to retry after a lost read.
pub async fn read_startup() -> Result<(LocalDaemon, Option<Session>), ()> {
    let daemon = ensure_default_running().await.map_err(|_| ())?;
    let saved = daemon.saved_connection().await.map_err(|_| ())?;
    let session = saved.map(|(_, connection)| Session {
        connection: connection.into(),
        runtime_id: daemon.runtime_id().to_owned(),
    });
    Ok((daemon, session))
}

/// Use a verified saved credential, or sign in once. An uncertain sign-in is not replayed.
pub async fn sign_in((daemon, saved): (LocalDaemon, Option<Session>)) -> Result<Session, ()> {
    if let Some(session) = saved {
        return Ok(session);
    }
    let (_, connection) = daemon.connection().await.map_err(|_| ())?;
    Ok(Session {
        connection: connection.into(),
        runtime_id: daemon.runtime_id().to_owned(),
    })
}
