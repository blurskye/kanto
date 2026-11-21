//! The private Unix socket, the only ingress that can act as this computer's own
//! user. Only connections whose peer uid equals the daemon's uid are served. The
//! socket file is already 0600 in a 0700 directory, so this check is defense in
//! depth against root and other accounts. It cannot tell the user's terminal from
//! another process of the same user, which is the same trust as the data directory.
use dioxus::server::axum::serve::Listener;
use std::time::Duration;

/// Installed in-process ONLY on the private Unix ingress; never grants a principal.
#[derive(Clone)]
pub(super) struct LocalIngress;

pub(super) struct PrivateSocket {
    listener: tokio::net::UnixListener,
    owner_uid: u32,
}

impl PrivateSocket {
    pub(super) fn new(listener: tokio::net::UnixListener) -> Self {
        Self {
            listener,
            owner_uid: rustix::process::geteuid().as_raw(),
        }
    }
}

impl Listener for PrivateSocket {
    type Io = tokio::net::UnixStream;
    type Addr = ();

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.listener.accept().await {
                Ok((stream, _)) => {
                    // A refused peer is dropped without a response or any bytes.
                    let peer = stream.peer_cred().map(|cred| cred.uid());
                    if peer.is_ok_and(|uid| accepts_peer(uid, self.owner_uid)) {
                        return (stream, ());
                    }
                }
                Err(error) => {
                    eprintln!("Private socket accept failed: {error}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(())
    }
}

/// Only the daemon's own user is local: never a group, never root.
fn accepts_peer(peer_uid: u32, owner_uid: u32) -> bool {
    peer_uid == owner_uid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_daemon_user_is_local() {
        assert!(accepts_peer(1000, 1000));
        assert!(!accepts_peer(0, 1000), "root is not the owner's local user");
        assert!(
            !accepts_peer(1001, 1000),
            "another account is not the owner's local user"
        );
    }

    #[tokio::test]
    async fn serves_a_connection_from_the_daemon_user() {
        let path = std::env::temp_dir().join(format!(
            "kanto-private-{:032x}.sock",
            rand::random::<u128>()
        ));
        let mut socket = PrivateSocket::new(tokio::net::UnixListener::bind(&path).unwrap());
        let _client = tokio::net::UnixStream::connect(&path).await.unwrap();
        let accepted = tokio::time::timeout(Duration::from_secs(5), socket.accept()).await;
        std::fs::remove_file(&path).unwrap();
        assert!(
            accepted.is_ok(),
            "the daemon user's own connection is served"
        );
    }
}
