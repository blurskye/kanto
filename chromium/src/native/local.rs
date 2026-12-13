//! Each GPUI slot holds a Chromium lease until the viewer's GPU lets go.
//! A slow viewer can pin only a few leases, even across resizes.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use anyhow::{bail, ensure, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader, Interest};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::UnixStream;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::timeout;

use super::Frame;

const IO_TIMEOUT: Duration = Duration::from_secs(3);
// Leave two of Viz's four pictures available for capture and encoding.
// A per-viewer limit alone would let two slow windows pin the entire pool.
const MAX_HELD: usize = 2;

pub(super) struct Budget {
    held: Mutex<Vec<Weak<LocalFrame>>>,
    available: watch::Sender<()>,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            held: Mutex::new(Vec::with_capacity(MAX_HELD)),
            available: watch::channel(()).0,
        }
    }
}

struct LocalFrame {
    frame: Arc<Frame>,
    available: watch::Sender<()>,
}

impl Drop for LocalFrame {
    fn drop(&mut self) {
        self.available.send_replace(());
    }
}

impl Budget {
    fn acquire(&self, frame: Arc<Frame>) -> Option<Arc<LocalFrame>> {
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut count = 0;
        held.retain(|entry| entry.strong_count() != 0);
        for picture in held.iter().filter_map(Weak::upgrade) {
            if Arc::ptr_eq(&picture.frame, &frame) {
                return Some(picture);
            }
            // Retired generations use independent Viz pools. A compositor
            // finishing a previous resize must not block a new generation.
            if picture.frame.generation == frame.generation {
                count += 1;
            }
        }
        if count >= MAX_HELD {
            return None;
        }
        let picture = Arc::new(LocalFrame {
            frame,
            available: self.available.clone(),
        });
        held.push(Arc::downgrade(&picture));
        Some(picture)
    }
}

const XRGB: u32 = u32::from_le_bytes(*b"XR24");
const ARGB: u32 = u32::from_le_bytes(*b"AR24");
const NV12: u32 = u32::from_le_bytes(*b"NV12");
const INVALID_MODIFIER: u64 = 0x00ff_ffff_ffff_ffff;

struct Modifiers {
    xrgb: Vec<u64>,
    nv12: Vec<u64>,
    lifetime_fd: bool,
}

/// A viewer normally drains these before exiting. If its task is cancelled
/// instead, the completion waiters still own their individual Chromium leases.
#[derive(Default)]
struct GpuLeases(JoinSet<usize>);

impl Drop for GpuLeases {
    fn drop(&mut self) {
        self.0.detach_all();
    }
}

pub(super) async fn serve(
    viewer: u64,
    socket: OwnedFd,
    frames: watch::Receiver<Option<Arc<Frame>>>,
    output: mpsc::Sender<Vec<u8>>,
    budget: Arc<Budget>,
) -> Result<()> {
    let mut leases = GpuLeases::default();
    let result = publish(viewer, socket, frames, &output, &mut leases.0, &budget).await;
    if !leases.0.is_empty() {
        // Close the picture socket and restore video now. Keep this viewer's
        // admission slot while draining so repeated disconnects can't build
        // an unbounded queue of retired leases. There is no GPU timeout.
        let _ = report(&output, viewer, false).await;
        while leases.0.join_next().await.is_some() {}
    }
    result
}

async fn report(output: &mpsc::Sender<Vec<u8>>, viewer: u64, drawing: bool) -> Result<()> {
    let mut report = vec![b'Q'];
    report.extend(viewer.to_le_bytes());
    report.push(u8::from(drawing));
    timeout(IO_TIMEOUT, output.send(report)).await??;
    Ok(())
}

async fn publish(
    viewer: u64,
    socket: OwnedFd,
    mut frames: watch::Receiver<Option<Arc<Frame>>>,
    output: &mpsc::Sender<Vec<u8>>,
    leases: &mut JoinSet<usize>,
    budget: &Budget,
) -> Result<()> {
    let socket = std::os::unix::net::UnixStream::from(socket);
    socket.set_nonblocking(true)?;
    // The daemon holds a duplicate for revocation. Dropping the owned write
    // half shuts down writes, so GPUI still sees EOF when this task ends.
    let (read, mut write) = UnixStream::from_std(socket)?.into_split();
    let mut read = BufReader::new(read);
    let modifiers = timeout(IO_TIMEOUT, hello(&mut read)).await??;
    let mut available = budget.available.subscribe();
    let mut blocked = None;
    let mut held: [Option<Arc<LocalFrame>>; MAX_HELD] = Default::default();
    let mut pending = true;
    let mut sent_picture = false;
    let mut confirmed = false;
    let mut active = false;
    let mut drawing = false;

    // Both the length + kind and the payload of R are five bytes. Keep
    // partial reads across watch updates (read_exact isn't cancel safe).
    let mut bytes = [0; 5];
    let mut used = 0;
    let mut releasing = false;
    loop {
        if pending {
            // While all slots are busy leave the newest lease on the watch.
            // A release must pick up any intervening resize or pause too.
            // Observe releases before trying to reserve the newest frame.
            // Never wait for credit while holding a stale watch value.
            available.borrow_and_update();
            let latest = frames.borrow_and_update().clone();
            match (latest, held.iter().position(Option::is_none)) {
                (Some(frame), Some(slot)) => {
                    if let Some(picture) = budget.acquire(frame) {
                        timeout(
                            IO_TIMEOUT,
                            send(&mut write, &picture, slot, &modifiers, leases),
                        )
                        .await??;
                        held[slot] = Some(picture);
                        sent_picture = true;
                        active = true;
                        pending = false;
                    }
                }
                (None, _) => {
                    active = false;
                    pending = false;
                }
                (Some(_), None) => {}
            }
        }

        // Only time out a stalled viewer when there is a newer picture.
        // Never time out the GPU lease itself, even after disconnect.
        let expires = if pending {
            *blocked.get_or_insert_with(|| tokio::time::Instant::now() + IO_TIMEOUT)
        } else {
            blocked = None;
            tokio::time::Instant::now()
        };

        // GPUI confirms only once per connection, including across pauses.
        if drawing != (confirmed && active) {
            drawing = confirmed && active;
            report(output, viewer, drawing).await?;
        }

        tokio::select! {
            _ = output.closed() => return Ok(()),
            _ = tokio::time::sleep_until(expires), if pending => bail!("local viewer stopped returning pictures"),
            _ = available.changed(), if pending && held.iter().any(Option::is_none) => {},
            Some(released) = leases.join_next(), if !leases.is_empty() => {
                held[released?] = None;
            }
            update = frames.changed() => {
                if update.is_err() {
                    return Ok(());
                }
                pending = true;
            }
            result = read.read(&mut bytes[used..]) => {
                let count = result?;
                if count == 0 {
                    return Ok(());
                }
                used += count;
                if used < bytes.len() {
                    continue;
                }
                used = 0;
                if releasing {
                    releasing = false;
                    let [a, b, c, d, slot] = bytes;
                    let generation = u32::from_le_bytes([a, b, c, d]);
                    // A resize never frees an older picture or lets its
                    // eventual release free a picture from the new pool.
                    if let Some(entry) = held.get_mut(usize::from(slot)) {
                        entry.take_if(|picture| picture.frame.generation == generation);
                    }
                } else {
                    match bytes {
                        [1, 0, 0, 0, b'D'] if !confirmed && sent_picture => {
                            confirmed = true;
                        }
                        [6, 0, 0, 0, b'R'] if !modifiers.lifetime_fd => releasing = true,
                        _ => bail!("invalid local picture acknowledgement"),
                    }
                }
            }
        }
    }
}

async fn hello(read: &mut (impl AsyncRead + Unpin)) -> Result<Modifiers> {
    let length = read.read_u32_le().await?;
    let mut body = read.take(u64::from(length));
    ensure!(
        body.read_u8().await? == b'H',
        "expected a local picture hello"
    );
    // Chromium supplies no node ID. GPUI must successfully import the
    // descriptor on its advertised render node before it can send D.
    let _node = (body.read_u32_le().await?, body.read_u32_le().await?);
    let xrgb = layouts(&mut body).await?;
    // A plain H lists layouts common to both formats. The optional second
    // list is the intersection of the window's R8 and GR88 layouts.
    let nv12 = if body.limit() == 0 {
        xrgb.clone()
    } else {
        layouts(&mut body).await?
    };
    let lifetime_fd = match body.limit() {
        0 => false,
        1 => {
            ensure!(
                body.read_u8().await? == b'L',
                "unknown local picture option"
            );
            true
        }
        _ => bail!("invalid local picture hello"),
    };
    ensure!(
        !(xrgb.is_empty() && nv12.is_empty()),
        "no local picture layouts"
    );
    Ok(Modifiers {
        xrgb,
        nv12,
        lifetime_fd,
    })
}

async fn layouts(read: &mut (impl AsyncRead + Unpin)) -> Result<Vec<u64>> {
    let count = read.read_u16_le().await?;
    ensure!(count <= 256, "too many local picture modifiers");
    let mut modifiers = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        modifiers.push(read.read_u64_le().await?);
    }
    Ok(modifiers)
}

async fn send(
    write: &mut OwnedWriteHalf,
    local: &Arc<LocalFrame>,
    slot: usize,
    modifiers: &Modifiers,
    leases: &mut JoinSet<usize>,
) -> Result<()> {
    let frame = &local.frame;
    let packet = match picture(frame, slot as u8, modifiers) {
        Ok(packet) => packet,
        Err(error) => {
            let reason = error.to_string();
            let mut refusal = (1 + reason.len() as u32).to_le_bytes().to_vec();
            refusal.push(b'N');
            refusal.extend(reason.as_bytes());
            let _ = write.write_all(&refusal).await;
            return Err(error);
        }
    };
    // L viewers get an independent close-only token after the plane fds.
    // The kernel also closes an unread token if the stream is torn down in
    // transit. Arm the lease before sendmsg, including for short writes.
    let token = if modifiers.lifetime_fd {
        let (mut completion, token) = UnixStream::pair()?;
        let lease = local.clone();
        leases.spawn(async move {
            let mut bytes = [0; 64];
            loop {
                match completion.read(&mut bytes).await {
                    Ok(0) => break,
                    Ok(_) => continue,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            drop(lease);
            slot
        });
        Some(token)
    } else {
        None
    };
    let socket = write.as_ref();
    let sent = socket
        .async_io(Interest::WRITABLE, || {
            send_fds(socket, &packet, frame, token.as_ref())
        })
        .await?;
    // SCM_RIGHTS travels with the first byte, even on a short write.
    write.write_all(&packet[sent..]).await?;
    Ok(())
}

fn picture(frame: &Frame, slot: u8, modifiers: &Modifiers) -> Result<Vec<u8>> {
    // GPUI samples Bgra8Unorm and forces alpha to one. The opaque browser
    // picture has the same RGB bytes in both of these DRM formats.
    let (fourcc, layouts) = match (frame.fourcc, frame.planes.len()) {
        (XRGB | ARGB, 1) => (XRGB, &modifiers.xrgb),
        (NV12, 2) => (NV12, &modifiers.nv12),
        _ => bail!("expected a single-plane RGB or two-plane NV12 dmabuf"),
    };
    ensure!(
        frame.modifier != INVALID_MODIFIER && layouts.contains(&frame.modifier),
        "the window does not support the browser's dmabuf modifier"
    );
    let (width, height) = (u16::try_from(frame.width)?, u16::try_from(frame.height)?);
    ensure!(width != 0 && height != 0, "empty browser dmabuf");

    // A Chromium lease doesn't identify a reusable allocation. Announce the
    // fd with each picture so that GPUI never samples a stale slot import.
    let mut packet = Vec::with_capacity(68);
    packet.extend((22 + 8 * frame.planes.len() as u32).to_le_bytes());
    packet.push(b'B');
    packet.extend(frame.generation.to_le_bytes());
    packet.push(slot);
    packet.extend(width.to_le_bytes());
    packet.extend(height.to_le_bytes());
    packet.extend(fourcc.to_le_bytes());
    packet.extend(frame.modifier.to_le_bytes());
    for (index, plane) in frame.planes.iter().enumerate() {
        let (bytes, rows) = match (fourcc, index) {
            (NV12, 0) => (frame.width, frame.height),
            (NV12, _) => (frame.width.div_ceil(2) * 2, frame.height.div_ceil(2)),
            _ => (frame.width * 4, frame.height),
        };
        ensure!(
            plane.stride >= bytes
                && plane.size >= u64::from(plane.stride) * u64::from(rows - 1) + u64::from(bytes),
            "short browser dmabuf plane"
        );
        packet.extend(u32::try_from(plane.offset)?.to_le_bytes());
        packet.extend(plane.stride.to_le_bytes());
    }

    packet.extend(22u32.to_le_bytes());
    packet.push(b'F');
    packet.extend(frame.generation.to_le_bytes());
    packet.push(slot);
    packet.extend(frame.captured.to_le_bytes());
    packet.extend(monotonic_micros()?.to_le_bytes());
    Ok(packet)
}

fn monotonic_micros() -> io::Result<u64> {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: now is writable for the duration of the call.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1_000)
}

fn send_fds(
    socket: &UnixStream,
    packet: &[u8],
    frame: &Frame,
    token: Option<&UnixStream>,
) -> io::Result<usize> {
    let mut iov = libc::iovec {
        iov_base: packet.as_ptr().cast_mut().cast(),
        iov_len: packet.len(),
    };
    let mut control = [0usize; 6];
    let count = frame.planes.len() + usize::from(token.is_some());
    let size = (count * std::mem::size_of::<libc::c_int>()) as u32;
    // SAFETY: msghdr is plain data. The buffers are live for sendmsg and
    // control is aligned for cmsghdr and sized for two planes and a token.
    let sent = unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = libc::CMSG_SPACE(size) as _;
        assert!(msg.msg_controllen as usize <= std::mem::size_of_val(&control));
        let header = libc::CMSG_FIRSTHDR(&msg);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(size) as _;
        let data = libc::CMSG_DATA(header).cast::<libc::c_int>();
        for (index, plane) in frame.planes.iter().enumerate() {
            data.add(index).write(plane.fd.as_raw_fd());
        }
        if let Some(token) = token {
            data.add(frame.planes.len()).write(token.as_raw_fd());
        }
        libc::sendmsg(
            socket.as_raw_fd(),
            &msg,
            libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
        )
    };
    match sent {
        -1 => Err(io::Error::last_os_error()),
        0 => Err(io::ErrorKind::WriteZero.into()),
        _ => Ok(sent as usize),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{socket, Plane};
    use super::*;
    use std::fs::File;
    use std::io::Read;

    fn nv12(generation: u32) -> Frame {
        Frame {
            generation,
            lease: u64::from(generation),
            captured: 123,
            width: 63,
            height: 33,
            fourcc: NV12,
            modifier: 0,
            planes: vec![
                Plane {
                    fd: File::open("/dev/null").unwrap().into(),
                    stride: 64,
                    offset: 0,
                    size: 64 * 33,
                },
                Plane {
                    fd: File::open("/dev/zero").unwrap().into(),
                    stride: 128,
                    offset: 4096,
                    size: 128 * 17,
                },
            ],
            release: None,
        }
    }

    #[tokio::test]
    async fn independent_layouts_and_incomplete_chroma() -> Result<()> {
        // Only NV12 can use linear; only XRGB can use modifier 7.
        let mut h = b"\x1d\0\0\0H\xe2\0\0\0\x80\0\0\0\x01\0".to_vec();
        h.extend(7u64.to_le_bytes());
        h.extend(1u16.to_le_bytes());
        h.extend(0u64.to_le_bytes());
        let modifiers = hello(&mut h.as_slice()).await?;
        let mut frame = nv12(1);
        assert!(picture(&frame, 0, &modifiers).is_ok());
        frame.planes[1].size = 128 * 16 + 63;
        assert!(picture(&frame, 0, &modifiers).is_err());
        frame.planes.pop();
        assert!(picture(&frame, 0, &modifiers).is_err());
        frame.fourcc = ARGB;
        frame.planes[0].stride = 256;
        frame.planes[0].size = 256 * 33;
        assert!(picture(&frame, 0, &modifiers).is_err());
        frame.modifier = 7;
        assert_eq!(&picture(&frame, 0, &modifiers)?[14..18], b"XR24");
        Ok(())
    }

    #[tokio::test]
    async fn revocation_restores_video_before_the_gpu_returns_the_picture() -> Result<()> {
        timeout(IO_TIMEOUT, async {
            let (client, server) = UnixStream::pair()?;
            let (receiver, mut client) = socket::reader(client)?;
            let server = server.into_std()?;
            let revoke = server.try_clone()?;
            let (release, mut released) = mpsc::channel(1);
            let mut frame = nv12(7);
            frame.release = Some(release);
            let (pictures, frames) = watch::channel(Some(Arc::new(frame)));
            let (output, mut reports) = mpsc::channel(4);
            let task = tokio::spawn(serve(42, server.into(), frames, output, Arc::default()));
            // NV12 linear only, with a separate lifetime fd.
            client
                .write_all(b"\x16\0\0\0H\xe2\0\0\0\x80\0\0\0\0\0\x01\0")
                .await?;
            client.write_u64_le(0).await?;
            client.write_u8(b'L').await?;
            let mut packet = [0; 68];
            let (_, mut fds) = socket::packet(&receiver, &mut packet[..1]).await?;
            assert_eq!(fds.len(), 3);
            let gpu = fds.pop().unwrap();
            client.read_exact(&mut packet[1..]).await?;
            client.write_all(b"\x01\0\0\0D").await?;
            assert_eq!(reports.recv().await.unwrap()[9], 1);
            revoke.shutdown(std::net::Shutdown::Both)?;
            assert_eq!(reports.recv().await.unwrap()[9], 0);
            pictures.send_replace(None);
            assert!(released.try_recv().is_err());
            drop(gpu);
            assert_eq!(
                released.recv().await,
                Some(crate::native::Feedback::Release(7))
            );
            task.await??;
            Ok(())
        })
        .await?
    }

    #[tokio::test]
    async fn stalled_viewers_share_two_credits_and_resume_on_the_latest_picture() -> Result<()> {
        timeout(IO_TIMEOUT, async {
            let budget = Arc::new(Budget::default());
            let (release, mut released) = mpsc::channel(16);
            let frame = |id| {
                let mut f = nv12(1);
                f.lease = id;
                f.captured = id;
                f.release = Some(release.clone());
                Some(Arc::new(f))
            };
            let (pictures, frames) = watch::channel(frame(1));
            let (output, _reports) = mpsc::channel(8);
            let mut clients = vec![];
            let mut tasks = JoinSet::new();
            for viewer in 0..2 {
                let (mut client, server) = UnixStream::pair()?;
                tasks.spawn(serve(
                    viewer,
                    server.into_std()?.into(),
                    frames.clone(),
                    output.clone(),
                    budget.clone(),
                ));
                client
                    .write_all(b"\x16\0\0\0H\xe2\0\0\0\x80\0\0\0\0\0\x01\0")
                    .await?;
                client.write_u64_le(0).await?;
                client.write_u8(b'L').await?;
                clients.push(socket::reader(client)?);
            }
            let mut tokens = Vec::new();
            let mut packet = [0; 68];
            for id in 1..=2 {
                if id != 1 {
                    pictures.send_replace(frame(id));
                }
                for (reader, client) in &mut clients {
                    let (_, mut fds) = socket::packet(reader, &mut packet[..1]).await?;
                    assert_eq!(fds.len(), 3);
                    tokens.push(fds.pop().unwrap());
                    client.read_exact(&mut packet[1..]).await?;
                    assert_eq!(&packet[52..60], &id.to_le_bytes());
                }
            }
            // Simulate a remote encoder taking each new picture. Both local
            // GPUs have stopped releasing. Viz must still have recycled slots.
            for id in 3..=12 {
                pictures.send_replace(frame(id));
                assert_eq!(frames.borrow().as_ref().unwrap().lease, id);
                if id > 3 {
                    assert_eq!(
                        released.recv().await,
                        Some(super::super::Feedback::Release(id - 1))
                    );
                }
            }
            // One GPU finishing doesn't let the other one's frame go.
            drop(tokens.remove(0));
            assert!(timeout(Duration::from_millis(50), clients[0].1.read_u8())
                .await
                .is_err());
            drop(tokens.remove(0));
            assert_eq!(
                released.recv().await,
                Some(super::super::Feedback::Release(1))
            );
            for (reader, client) in &mut clients {
                let (_, fds) = socket::packet(reader, &mut packet[..1]).await?;
                assert_eq!(fds.len(), 3);
                client.read_exact(&mut packet[1..]).await?;
                assert_eq!(&packet[52..60], &12u64.to_le_bytes());
            }
            drop(clients);
            drop(tokens);
            while let Some(done) = tasks.join_next().await {
                done??;
            }
            Ok(())
        })
        .await?
    }

    #[tokio::test]
    async fn plain_hello_delivers_both_fds_and_resize_keeps_gpu_leases() -> Result<()> {
        timeout(IO_TIMEOUT, async {
            let (client, server) = UnixStream::pair()?;
            let (receiver, mut client) = socket::reader(client)?;
            let server = server.into_std()?;
            let _daemon = server.try_clone()?;
            let (release, mut released) = mpsc::channel(4);
            let frame = |generation| {
                let mut frame = nv12(generation);
                frame.release = Some(release.clone());
                Some(Arc::new(frame))
            };
            let (pictures, frames) = watch::channel(frame(1));
            let (output, mut reports) = mpsc::channel(4);
            let task = tokio::spawn(serve(42, server.into(), frames, output, Arc::default()));
            client
                .write_all(b"\x13\0\0\0H\xe2\0\0\0\x80\0\0\0\x01\0")
                .await?;
            client.write_u64_le(0).await?;

            let mut packet = [0; 68];
            let (_, fds) = socket::packet(&receiver, &mut packet[..1]).await?;
            let mut files = fds.into_iter().map(File::from);
            assert_eq!(files.next().unwrap().read(&mut [0])?, 0);
            assert_eq!(files.next().unwrap().read(&mut [0])?, 1);
            assert!(files.next().is_none());
            client.read_exact(&mut packet[1..]).await?;
            assert_eq!(&packet[..5], b"\x26\0\0\0B");
            assert_eq!(&packet[14..18], b"NV12");
            assert_eq!(&packet[34..38], &4096u32.to_le_bytes());
            assert_eq!(&packet[38..42], &128u32.to_le_bytes());
            assert_eq!(&packet[42..47], b"\x16\0\0\0F");
            assert_eq!(&packet[5..10], &packet[47..52]);
            assert_eq!(&packet[52..60], &123u64.to_le_bytes());
            let old = packet[9];
            assert!(reports.try_recv().is_err());
            client.write_all(b"\x01\0\0\0D").await?;
            let mut report = b"Q*\0\0\0\0\0\0\0\x01".to_vec();
            assert_eq!(reports.recv().await, Some(report.clone()));

            pictures.send_replace(None);
            report[9] = 0;
            assert_eq!(reports.recv().await, Some(report.clone()));
            client.write_all(b"\x06\0\0\0R\x01\0").await?;
            pictures.send_replace(frame(2));
            client.read_exact(&mut packet).await?;
            report[9] = 1;
            assert_eq!(reports.recv().await, Some(report));
            assert!(released.try_recv().is_err());
            // Finish a stale release for the new slot, then release the old one.
            client.write_all(&[0, 0, packet[9]]).await?;
            client.write_all(b"\x06\0\0\0R\x01\0\0\0").await?;
            client.write_u8(old).await?;
            assert_eq!(
                released.recv().await,
                Some(crate::native::Feedback::Release(1))
            );
            pictures.send_replace(None);
            assert_eq!(reports.recv().await.unwrap()[9], 0);
            assert!(released.try_recv().is_err());
            client.write_all(b"\x06\0\0\0R\x02\0\0\0").await?;
            client.write_u8(packet[9]).await?;
            assert_eq!(
                released.recv().await,
                Some(crate::native::Feedback::Release(2))
            );
            drop(pictures);
            task.await??;
            assert_eq!(client.read(&mut [0]).await?, 0);
            Ok(())
        })
        .await?
    }
}
