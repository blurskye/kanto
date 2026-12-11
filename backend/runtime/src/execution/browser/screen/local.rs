//! Admission to a session's codec-free frame channel. The status stream gives each
//! private subscriber one code; the side channel also checks its OS peer.

use super::{Link, SOCKET_PATH_LIMIT};
use anyhow::{ensure, Result};
use kanto_contracts::browser::BrowserLocalPictures;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt as _, sync::watch, task::JoinHandle};

const OFFER_LIFETIME: Duration = Duration::from_secs(30);
const HELLO_TIMEOUT: Duration = Duration::from_secs(3);
type Code = [u8; 16];

struct Offer {
    code: Option<Code>,
    expires: Instant,
    alive: watch::Sender<()>,
}

pub(crate) struct LocalOffers {
    endpoint: String,
    viewers: Mutex<HashMap<u64, Offer>>,
}

impl LocalOffers {
    pub(crate) fn new(endpoint: String) -> Self {
        Self {
            endpoint,
            viewers: Mutex::default(),
        }
    }

    pub(crate) fn offer(&self, viewer: u64) -> Option<BrowserLocalPictures> {
        let mut viewers = self.viewers.lock().unwrap_or_else(|err| err.into_inner());
        let offer = viewers.entry(viewer).or_insert_with(|| Offer {
            code: Some(rand::random()),
            expires: Instant::now() + OFFER_LIFETIME,
            alive: watch::channel(()).0,
        });
        let code = offer.code?;
        if Instant::now() >= offer.expires {
            offer.code = None;
            return None;
        }
        Some(BrowserLocalPictures {
            socket: self.endpoint.clone(),
            nonce: hex(&code),
        })
    }

    pub(crate) fn revoke(&self, viewer: u64) {
        self.viewers
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .remove(&viewer);
    }

    async fn admit(
        &self,
        stream: &mut (impl tokio::io::AsyncRead + Unpin),
    ) -> Option<(u64, watch::Receiver<()>)> {
        let mut hello = [0; 25];
        tokio::time::timeout(HELLO_TIMEOUT, stream.read_exact(&mut hello))
            .await
            .ok()?
            .ok()?;
        if hello[0] != b'V' {
            return None;
        }
        let viewer = u64::from_le_bytes(hello[17..].try_into().ok()?);
        let mut viewers = self.viewers.lock().unwrap_or_else(|err| err.into_inner());
        let offer = viewers.get_mut(&viewer)?;
        if Instant::now() >= offer.expires || offer.code.as_ref()?.as_slice() != &hello[1..17] {
            return None;
        }
        offer.code = None;
        Some((viewer, offer.alive.subscribe()))
    }
}

fn hex(code: &Code) -> String {
    code.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) struct Frames {
    pub(super) offers: Arc<LocalOffers>,
    socket: Option<PathBuf>,
    task: JoinHandle<()>,
}

impl Drop for Frames {
    fn drop(&mut self) {
        self.task.abort();
        if let Some(socket) = &self.socket {
            let _ = std::fs::remove_file(socket);
        }
    }
}

#[cfg(unix)]
impl Frames {
    pub(crate) fn start(directory: &Path, link: Arc<Link>) -> Result<Self> {
        use std::os::unix::fs::PermissionsExt as _;
        let socket = directory.join("frames.sock");
        ensure!(
            socket.as_os_str().len() <= SOCKET_PATH_LIMIT,
            "local picture socket path is too long"
        );
        let _ = std::fs::remove_file(&socket);
        let listener = tokio::net::UnixListener::bind(&socket)?;
        if let Err(error) =
            std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))
        {
            let _ = std::fs::remove_file(&socket);
            return Err(error.into());
        }
        let offers = Arc::new(LocalOffers::new(socket.to_string_lossy().into_owned()));
        let task = tokio::spawn(unix_accept(listener, offers.clone(), link));
        Ok(Self {
            offers,
            socket: Some(socket),
            task,
        })
    }
}

#[cfg(unix)]
async fn unix_accept(
    listener: tokio::net::UnixListener,
    offers: Arc<LocalOffers>,
    link: Arc<Link>,
) {
    let uid = rustix::process::geteuid().as_raw();
    let mut viewers = tokio::task::JoinSet::new();
    loop {
        let accepted = tokio::select! {
            _ = viewers.join_next(), if !viewers.is_empty() => continue,
            accepted = listener.accept(), if viewers.len() < 32 => accepted,
        };
        let Ok((mut stream, _)) = accepted else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        if !stream.peer_cred().is_ok_and(|peer| peer.uid() == uid) {
            continue;
        }
        let link = link.clone();
        let offers = offers.clone();
        viewers.spawn(async move {
            let Some((viewer, mut alive)) = offers.admit(&mut stream).await else {
                return;
            };
            let Ok(stream) = stream.into_std() else {
                return;
            };
            let Ok(shutdown) = stream.try_clone() else {
                return;
            };
            let _shutdown = CloseUnix(shutdown);
            let mut command = vec![b'Q'];
            command.extend(viewer.to_le_bytes());
            if link.lock().send_fd(command, stream.into()) {
                let _ = alive.changed().await;
            }
        });
    }
}

#[cfg(unix)]
struct CloseUnix(std::os::unix::net::UnixStream);

#[cfg(unix)]
impl Drop for CloseUnix {
    fn drop(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use kanto_platform::private_file::{owner_pipe_client, OwnerOnlySecurity};
    use std::os::windows::io::AsRawHandle as _;
    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

    impl Frames {
        pub(crate) fn start(directory: &Path, link: Arc<Link>) -> Result<Self> {
            let name = format!(r"\\.\pipe\kanto-frames-{}", hex(&rand::random()));
            let security = OwnerOnlySecurity::new()?;
            let server = create(&name, &security, true)?;
            let offers = Arc::new(LocalOffers::new(name));
            let task = tokio::spawn(accept(
                offers.clone(),
                server,
                security,
                directory.to_owned(),
                link,
            ));
            Ok(Self {
                offers,
                socket: None,
                task,
            })
        }
    }

    fn create(
        name: &str,
        security: &OwnerOnlySecurity,
        first: bool,
    ) -> std::io::Result<NamedPipeServer> {
        // SAFETY: the security descriptor stays live through creation.
        unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(name, security.attributes())
        }
    }

    async fn accept(
        offers: Arc<LocalOffers>,
        mut server: NamedPipeServer,
        security: OwnerOnlySecurity,
        directory: PathBuf,
        link: Arc<Link>,
    ) {
        let mut viewers = tokio::task::JoinSet::new();
        loop {
            let accepted = tokio::select! {
                _ = viewers.join_next(), if !viewers.is_empty() => continue,
                accepted = server.connect(), if viewers.len() < 32 => accepted,
            };
            if accepted.is_err() {
                return;
            }
            let Ok(next) = create(&offers.endpoint, &security, false) else {
                return;
            };
            let mut pipe = std::mem::replace(&mut server, next);
            let Ok(Some((pid, process))) = owner_pipe_client(pipe.as_raw_handle()) else {
                continue;
            };
            let offers = offers.clone();
            let link = link.clone();
            let directory = directory.clone();
            viewers.spawn(async move {
                let Some((viewer, mut alive)) = offers.admit(&mut pipe).await else {
                    return;
                };
                // Holding the authenticated process object prevents PID reuse while the
                // engine opens it for duplication. The per-viewer socket is only a bridge.
                let _process = process;
                let attach = connect_engine(&directory, &link, viewer, pid);
                tokio::select! {
                    _ = alive.changed() => {},
                    result = attach => {
                        if let Ok((mut engine, _shutdown)) = result {
                            tokio::select! {
                                _ = alive.changed() => {},
                                _ = tokio::io::copy_bidirectional(&mut pipe, &mut engine) => {},
                            }
                        }
                    }
                }
            });
        }
    }

    struct SocketPath(PathBuf);

    impl Drop for SocketPath {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    async fn connect_engine(
        directory: &Path,
        link: &Link,
        viewer: u64,
        pid: u32,
    ) -> Result<(tokio::io::DuplexStream, super::super::ShutdownSocket)> {
        let path = directory.join(format!("f{viewer:x}"));
        let text = path
            .to_str()
            .filter(|s| s.len() <= SOCKET_PATH_LIMIT)
            .ok_or_else(|| anyhow::anyhow!("invalid local picture bridge path"))?;
        let listener = uds_windows::UnixListener::bind(&path)?;
        let _path = SocketPath(path.clone());
        listener.set_nonblocking(true)?;
        let proof: Code = rand::random();
        let mut command = vec![b'q'];
        command.extend(viewer.to_le_bytes());
        command.extend(pid.to_le_bytes());
        command.extend(proof);
        command.push(text.len() as u8);
        command.extend(text.as_bytes());
        ensure!(link.lock().send(command), "engine disconnected");
        let engine = tokio::time::timeout(HELLO_TIMEOUT, async {
            loop {
                match listener.accept() {
                    Ok((stream, _)) => break Ok::<_, std::io::Error>(stream),
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        tokio::time::sleep(Duration::from_millis(5)).await
                    }
                    Err(err) => return Err(err),
                }
            }
        })
        .await??;
        drop(listener);
        engine.set_nonblocking(false)?;
        let (mut io, shutdown) =
            super::super::bridge_io(engine, &tokio::runtime::Handle::current())?;
        let mut actual = [0; 16];
        tokio::time::timeout(HELLO_TIMEOUT, io.read_exact(&mut actual)).await??;
        ensure!(actual == proof, "wrong picture bridge peer");
        Ok((io, shutdown))
    }
}
