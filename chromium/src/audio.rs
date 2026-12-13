//! Chromium's audio service is independent of Viz. Keep a small PCM queue
//! separate from video and discard data from retired tabs, even on resize.
use anyhow::{ensure, Result};
use std::{
    ffi::OsString,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    net::{UnixListener, UnixStream},
    sync::mpsc,
    task::JoinSet,
    time::timeout,
};

pub struct Listener {
    socket: UnixListener,
    path: PathBuf,
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Listener {
    // The video endpoint has already checked ownership and private directory mode.
    pub fn bind(video: &Path, args: &mut Vec<OsString>) -> Result<Self> {
        let path = video.with_file_name("a.sock");
        let socket = UnixListener::bind(&path)?;
        let listener = Self { socket, path };
        std::fs::set_permissions(&listener.path, std::fs::Permissions::from_mode(0o600))?;
        let mut flag = OsString::from("--kanto-audio-socket=");
        flag.push(&listener.path);
        args.push(flag);
        Ok(listener)
    }

    pub fn start(self, pid: u32) -> mpsc::Receiver<(u32, Vec<u8>)> {
        let (tx, rx) = mpsc::channel(4);
        tokio::spawn(async move {
            let mut peers = JoinSet::new();
            loop {
                tokio::select! {
                    () = tx.closed() => return,
                    Some(_) = peers.join_next(), if !peers.is_empty() => {},
                    peer = self.socket.accept(), if peers.len() < 4 => {
                        let Ok((stream, _)) = peer else { return };
                        let Ok(cred) = stream.peer_cred() else { continue };
                        // SAFETY: geteuid has no arguments or preconditions.
                        if cred.uid() == unsafe { libc::geteuid() } && cred.pid() == Some(pid as i32) {
                            peers.spawn(receive(stream, tx.clone()));
                        }
                    }
                }
            }
        });
        rx
    }
}

async fn receive(mut stream: UnixStream, tx: mpsc::Sender<(u32, Vec<u8>)>) -> Result<()> {
    let generation = timeout(Duration::from_secs(3), stream.read_u32_le()).await??;
    ensure!(
        (1..=i32::MAX as u32).contains(&generation),
        "Invalid audio generation"
    );
    loop {
        let size = stream.read_u32_le().await? as usize;
        // U, timestamp in microseconds, frame count, 48 kHz stereo s16le.
        ensure!((17..=13 + 4800 * 4).contains(&size), "Invalid audio size");
        let mut body = vec![0; size];
        timeout(Duration::from_secs(1), stream.read_exact(&mut body)).await??;
        let frames = u32::from_le_bytes(body[9..13].try_into()?) as usize;
        ensure!(
            body[0] == b'U' && frames <= 4800 && frames * 4 == size - 13,
            "Invalid PCM"
        );
        // A busy viewer must never back up the audio service.
        if let Err(mpsc::error::TrySendError::Closed(_)) = tx.try_send((generation, body)) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn fragmented_pcm_keeps_its_generation_and_bad_counts_close_only_audio() {
        let (mut browser, helper) = UnixStream::pair().unwrap();
        let (tx, mut rx) = mpsc::channel(1);
        let task = tokio::spawn(receive(helper, tx));
        browser.write_u32_le(7).await.unwrap();
        let mut body = vec![b'U'];
        body.extend(123u64.to_le_bytes());
        body.extend(1u32.to_le_bytes());
        body.extend([1, 0, 255, 255]);
        browser.write_u32_le(17).await.unwrap();
        browser.write_all(&body[..6]).await.unwrap();
        tokio::task::yield_now().await;
        browser.write_all(&body[6..]).await.unwrap();
        assert_eq!(rx.recv().await.unwrap(), (7, body.clone()));
        body[9] = 2;
        browser.write_u32_le(17).await.unwrap();
        browser.write_all(&body).await.unwrap();
        assert!(task.await.unwrap().is_err());
        assert!(rx.recv().await.is_none());
    }
}
