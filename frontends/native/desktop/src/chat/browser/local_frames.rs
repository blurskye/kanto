//! The live picture straight from the browser engine on this machine: no encoder and
//! no decoder. The runtime names its socket for viewers on its machine in the stream's
//! status; a viewer that greets with that status's nonce is handed to the engine, which
//! blits each picture into one of a few dmabufs it shares with this window. The window
//! samples the picture where the engine wrote it and gives it back once it drew a newer
//! one. Anything that fails (another machine, another GPU, a layout neither takes) ends
//! the connection, and the runtime sends video again.
//!
//! Messages are a u32 little-endian length of the rest, a kind byte and its fields (the
//! engine's AgentFoxLocalFrames.h): this side sends 'H' (render node, layouts), 'D' (first
//! draw), and 'R' (generation, slot: done with it); the engine sends 'B' (a dmabuf, with
//! its fd), 'F' (a picture in one) and 'N' (why it cannot).

use super::local_frame_wire::{parse_nonce, scroll, u16_at, u32_at, u64_at};
use kanto_contracts::browser::{BrowserVideoScroll, BrowserVideoTiming};
#[cfg(test)]
use kanto_platform::browser_capture::SCROLL_BLOCK;
use std::{
    collections::VecDeque,
    io::Write as _,
    os::{
        fd::{AsRawFd as _, FromRawFd as _, OwnedFd},
        unix::net::UnixStream,
    },
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, PoisonError,
    },
    time::Duration,
};

/// A picture ready to draw.
pub(super) struct LocalPicture {
    pub(super) surface: gpui::DmabufSurface,
    pub(super) timing: BrowserVideoTiming,
    pub(super) scroll: Option<BrowserVideoScroll>,
    /// When it arrived here, on the app trace's clock.
    pub(super) received: u64,
}

impl LocalPicture {
    pub(super) fn size(&self) -> (u32, u32) {
        (self.surface.width, self.surface.height)
    }

    pub(super) fn into_surface(self) -> Option<gpui::SurfaceSource> {
        Some(gpui::SurfaceSource::Dmabuf(self.surface))
    }
}

/// One dmabuf the engine shares, and the picture generation it belongs to.
struct Buffer {
    fd: Arc<OwnedFd>,
    generation: u32,
    width: u32,
    height: u32,
    modifier: u64,
    offset: u32,
    pitch: u32,
    /// Names the memory to the window, which imports it once.
    key: u64,
}

struct Shared {
    /// The newest picture nobody took yet.
    newest: Mutex<Option<LocalPicture>>,
    /// Where pictures go back to the engine.
    writer: Mutex<UnixStream>,
    /// The window drew one of its pictures: video is not needed while this holds.
    drawing: AtomicBool,
    ended: AtomicBool,
}

impl Shared {
    fn drew(&self) {
        if self.drawing.load(Ordering::SeqCst) || self.ended.load(Ordering::SeqCst) {
            return;
        }
        let mut writer = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        if writer.write_all(b"\x01\0\0\0D").is_ok() {
            self.drawing.store(true, Ordering::SeqCst);
        } else {
            let _ = writer.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// Gives a picture back to the engine once the window let go of it.
struct Release {
    shared: Arc<Shared>,
    generation: u32,
    slot: u8,
    /// Keeps the dmabuf open while the window may still import it.
    _fd: Arc<OwnedFd>,
}

impl Drop for Release {
    fn drop(&mut self) {
        if self.shared.ended.load(Ordering::SeqCst) {
            return;
        }
        let mut message = Vec::with_capacity(10);
        message.extend(6u32.to_le_bytes());
        message.push(b'R');
        message.extend(self.generation.to_le_bytes());
        message.push(self.slot);
        let mut writer = self
            .shared
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if writer.write_all(&message).is_err() {
            // A lost release can strand the engine's last slot. Wake the reader
            // so the viewer returns to video even if the engine sends no more.
            let _ = writer.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// What this window takes: its GPU's render node and the layouts it samples XRGB8888 in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LocalTarget {
    pub(super) render_node: (u32, u32),
    pub(super) modifiers: Vec<u64>,
}

/// The engine's pictures for this window, while they come.
pub(super) struct LocalFrames {
    shared: Arc<Shared>,
    stream: UnixStream,
}

impl LocalFrames {
    /// Connects to the runtime's `socket` as `viewer` with the status's `nonce` (32 hex
    /// digits) and says what `target` takes. `ready` runs on the reading thread when a
    /// picture lands where nobody took one yet; `ended` once, with why, when the pictures
    /// stop for good. `clock` stamps arrivals in microseconds.
    pub(super) fn start(
        _: &tokio::runtime::Handle,
        socket: PathBuf,
        nonce: &str,
        viewer: u64,
        target: LocalTarget,
        clock: fn() -> u64,
        ready: impl Fn() + Send + 'static,
        ended: impl FnOnce(String) + Send + 'static,
    ) -> std::io::Result<Self> {
        let nonce = parse_nonce(nonce).ok_or(std::io::ErrorKind::InvalidInput)?;
        let mut stream = UnixStream::connect(socket)?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut greeting = vec![b'V'];
        greeting.extend(nonce);
        greeting.extend(viewer.to_le_bytes());
        stream.write_all(&greeting)?;
        stream.write_all(&hello(&target))?;
        let shared = Arc::new(Shared {
            newest: Mutex::new(None),
            writer: Mutex::new(stream.try_clone()?),
            drawing: AtomicBool::new(false),
            ended: AtomicBool::new(false),
        });
        let reading = stream.try_clone()?;
        let thread_shared = shared.clone();
        let render_node = target.render_node;
        std::thread::Builder::new()
            .name("browser-local".into())
            .spawn(move || {
                let why = read(reading, &thread_shared, render_node, clock, &ready);
                thread_shared.ended.store(true, Ordering::SeqCst);
                *thread_shared
                    .newest
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = None;
                ended(why);
            })?;
        Ok(Self { shared, stream })
    }

    /// The newest picture, once.
    pub(super) fn take(&self) -> Option<LocalPicture> {
        self.shared
            .newest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// The window draws these pictures: video is not needed.
    pub(super) fn drawing(&self) -> bool {
        self.shared.drawing.load(Ordering::SeqCst) && !self.shared.ended.load(Ordering::SeqCst)
    }
}

impl Drop for LocalFrames {
    fn drop(&mut self) {
        self.shared.ended.store(true, Ordering::SeqCst);
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

fn hello(target: &LocalTarget) -> Vec<u8> {
    let modifiers = &target.modifiers[..target.modifiers.len().min(256)];
    let mut message = Vec::new();
    message.extend((1 + 4 + 4 + 2 + 8 * modifiers.len() as u32).to_le_bytes());
    message.push(b'H');
    message.extend(target.render_node.0.to_le_bytes());
    message.extend(target.render_node.1.to_le_bytes());
    message.extend((modifiers.len() as u16).to_le_bytes());
    for modifier in modifiers {
        message.extend(modifier.to_le_bytes());
    }
    message
}

/// Bytes read from the engine, with the descriptors that came along.
fn receive(
    stream: &UnixStream,
    buffer: &mut [u8],
    fds: &mut VecDeque<OwnedFd>,
) -> std::io::Result<usize> {
    let mut iov = libc::iovec {
        iov_base: buffer.as_mut_ptr().cast(),
        iov_len: buffer.len(),
    };
    // SAFETY: CMSG_SPACE only computes a size.
    let space = unsafe { libc::CMSG_SPACE(4 * std::mem::size_of::<libc::c_int>() as u32) };
    let mut control = vec![0u8; space as usize];
    // SAFETY: msghdr is plain data; the pointers set below outlive the call.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = control.len() as _;
    // SAFETY: a connected socket and the message above.
    let count = unsafe { libc::recvmsg(stream.as_raw_fd(), &mut message, libc::MSG_CMSG_CLOEXEC) };
    if count < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the kernel filled the control buffer; each header is walked as it says.
    unsafe {
        let mut header = libc::CMSG_FIRSTHDR(&message);
        while !header.is_null() {
            if (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(header).cast::<libc::c_int>();
                let length = (*header).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                for index in 0..length / std::mem::size_of::<libc::c_int>() {
                    fds.push_back(OwnedFd::from_raw_fd(std::ptr::read_unaligned(
                        data.add(index),
                    )));
                }
            }
            header = libc::CMSG_NXTHDR(&message, header);
        }
    }
    Ok(count as usize)
}

/// Reads the engine's messages until the connection ends; returns why it ended.
fn read(
    stream: UnixStream,
    shared: &Arc<Shared>,
    render_node: (u32, u32),
    clock: fn() -> u64,
    ready: &dyn Fn(),
) -> String {
    static KEYS: AtomicU64 = AtomicU64::new(1 << 48);
    let drawing = shared.clone();
    let drawn: Arc<dyn Fn() + Send + Sync> = Arc::new(move || drawing.drew());
    let mut buffers: [Option<Buffer>; 8] = Default::default();
    let mut fds = VecDeque::new();
    let mut input = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let count = match receive(&stream, &mut chunk, &mut fds) {
            Ok(0) => return "the engine closed the connection".into(),
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return format!("reading the engine's pictures: {error}"),
        };
        input.extend_from_slice(&chunk[..count]);
        let mut used = 0;
        while input.len() - used >= 5 {
            let length = u32_at(&input, used) as usize;
            if length == 0 || length > 1 << 16 {
                return "the engine sent something else".into();
            }
            if input.len() - used - 4 < length {
                break;
            }
            let body = &input[used + 4..used + 4 + length];
            used += 4 + length;
            match body[0] {
                b'B' if body.len() == 1 + 4 + 1 + 2 + 2 + 4 + 8 + 4 + 4 => {
                    let Some(fd) = fds.pop_front() else {
                        return "a dmabuf came without its descriptor".into();
                    };
                    let slot = usize::from(body[5]);
                    let fourcc = u32_at(body, 10);
                    if slot >= buffers.len() || fourcc != u32::from_le_bytes(*b"XR24") {
                        return "the engine shares pictures this window does not take".into();
                    }
                    buffers[slot] = Some(Buffer {
                        fd: Arc::new(fd),
                        generation: u32_at(body, 1),
                        width: u16_at(body, 6),
                        height: u16_at(body, 8),
                        modifier: u64_at(body, 14),
                        offset: u32_at(body, 22),
                        pitch: u32_at(body, 26),
                        key: KEYS.fetch_add(1, Ordering::Relaxed),
                    });
                }
                b'F' if body.len() >= 1 + 4 + 1 + 8 + 8 => {
                    let generation = u32_at(body, 1);
                    let slot = usize::from(body[5]);
                    let Some(buffer) = buffers
                        .get(slot)
                        .and_then(Option::as_ref)
                        .filter(|buffer| buffer.generation == generation)
                    else {
                        continue;
                    };
                    let plane = gpui::DmabufPlane {
                        fd: buffer.fd.as_raw_fd(),
                        offset: buffer.offset,
                        pitch: buffer.pitch,
                        modifier: buffer.modifier,
                        width: buffer.width,
                        height: buffer.height,
                    };
                    let release = Release {
                        shared: shared.clone(),
                        generation,
                        slot: slot as u8,
                        _fd: buffer.fd.clone(),
                    };
                    let picture = LocalPicture {
                        surface: gpui::DmabufSurface {
                            key: buffer.key,
                            render_node,
                            width: buffer.width,
                            height: buffer.height,
                            planes: [plane, plane],
                            format: gpui::DmabufFormat::Xrgb8888,
                            range: gpui::YuvRange::Full,
                            keep_alive: Arc::new(release),
                            drawn: Some(drawn.clone()),
                        },
                        timing: BrowserVideoTiming {
                            captured: u64_at(body, 6),
                            encoded: u64_at(body, 14),
                            relayed: 0,
                        },
                        scroll: scroll(&body[22..], (buffer.width, buffer.height)),
                        received: clock(),
                    };
                    // Newest wins: one nobody took goes back to the engine as it drops.
                    let replaced = shared
                        .newest
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .replace(picture);
                    if replaced.is_none() {
                        ready();
                    }
                }
                b'N' => {
                    return format!("the engine cannot: {}", String::from_utf8_lossy(&body[1..]));
                }
                _ => return "the engine sent something else".into(),
            }
        }
        input.drain(..used);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;

    #[test]
    fn the_nonce_is_32_hex_digits() {
        let nonce = parse_nonce("000102030405060708090a0b0c0d0e0f").unwrap();
        assert_eq!(nonce[15], 15);
        assert!(parse_nonce("00").is_none());
        assert!(parse_nonce("zz0102030405060708090a0b0c0d0e0f").is_none());
    }

    #[test]
    fn the_hello_names_the_render_node_and_layouts() {
        let message = hello(&LocalTarget {
            render_node: (226, 128),
            modifiers: vec![0, 7],
        });
        assert_eq!(u32_at(&message, 0) as usize, message.len() - 4);
        assert_eq!(message[4], b'H');
        assert_eq!((u32_at(&message, 5), u32_at(&message, 9)), (226, 128));
        assert_eq!(u16_at(&message, 13), 2);
        assert_eq!(u64_at(&message, 23), 7);
    }

    #[test]
    fn a_failed_release_ends_local_delivery_even_when_the_engine_stays_open() {
        let (mut ours, engine) = UnixStream::pair().unwrap();
        ours.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let shared = Arc::new(Shared {
            newest: Mutex::new(None),
            writer: Mutex::new(ours.try_clone().unwrap()),
            drawing: AtomicBool::new(true),
            ended: AtomicBool::new(false),
        });
        engine.shutdown(std::net::Shutdown::Read).unwrap();
        drop(Release {
            shared,
            generation: 1,
            slot: 0,
            _fd: Arc::new(std::fs::File::open("/dev/null").unwrap().into()),
        });
        assert_eq!(ours.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn pictures_and_their_dmabufs_arrive_and_go_back_once_dropped() {
        let (ours, mut engine) = UnixStream::pair().unwrap();
        engine
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let shared = Arc::new(Shared {
            newest: Mutex::new(None),
            writer: Mutex::new(ours.try_clone().unwrap()),
            drawing: AtomicBool::new(false),
            ended: AtomicBool::new(false),
        });
        let thread_shared = shared.clone();
        let reader =
            std::thread::spawn(move || read(ours, &thread_shared, (226, 128), || 7, &|| {}));
        // A dmabuf (any fd does here) in slot 2 of generation 5, then a picture in it.
        let file = std::fs::File::open("/dev/null").unwrap();
        let mut buffer = vec![0u8; 4];
        buffer.push(b'B');
        buffer.extend(5u32.to_le_bytes());
        buffer.push(2);
        buffer.extend(1280u16.to_le_bytes());
        buffer.extend(981u16.to_le_bytes());
        buffer.extend(u32::from_le_bytes(*b"XR24").to_le_bytes());
        buffer.extend(0u64.to_le_bytes());
        buffer.extend(0u32.to_le_bytes());
        buffer.extend(5120u32.to_le_bytes());
        let length = (buffer.len() - 4) as u32;
        buffer[..4].copy_from_slice(&length.to_le_bytes());
        send_with_fd(&engine, &buffer, file.as_raw_fd());
        let mut frame = vec![0u8; 4];
        frame.push(b'F');
        frame.extend(5u32.to_le_bytes());
        frame.push(2);
        frame.extend(100u64.to_le_bytes());
        frame.extend(110u64.to_le_bytes());
        frame.extend((SCROLL_BLOCK as u16).to_le_bytes());
        frame.push(1 | 2 | 4);
        for value in [1.0f32, 0.0, 300.0, 0.0, 357.0, 0.0, 0.0, 0.0, 4000.0] {
            frame.extend(value.to_le_bytes());
        }
        for value in [0i32, 0, 1280, 981, 85, 800] {
            frame.extend(value.to_le_bytes());
        }
        let length = (frame.len() - 4) as u32;
        frame[..4].copy_from_slice(&length.to_le_bytes());
        let take_picture = || {
            (0..200)
                .find_map(|_| {
                    std::thread::sleep(Duration::from_millis(5));
                    shared.newest.lock().unwrap().take()
                })
                .expect("picture arrived")
        };
        engine.write_all(&frame).unwrap();
        let picture = take_picture();
        assert_eq!((picture.surface.width, picture.surface.height), (1280, 981));
        assert_eq!(picture.surface.planes[0].pitch, 5120);
        assert_eq!(picture.timing.captured, 100);
        let scroll = picture.scroll.expect("same overscan as the H.264 picture");
        assert_eq!(
            (scroll.above, scroll.below, scroll.overscan),
            (85, 96, true)
        );
        let page = scroll.page.unwrap();
        assert_eq!((page.y, page.to_y, page.max_y), (300.0, 357.0, 4000.0));
        drop(picture);
        let mut release = [0u8; 10];
        engine.read_exact(&mut release).unwrap();
        assert_eq!(release[4], b'R');
        assert_eq!((u32_at(&release, 5), release[9]), (5, 2));
        assert!(!shared.drawing.load(Ordering::SeqCst));

        engine.write_all(&frame).unwrap();
        let picture = take_picture();
        let drawn = picture.surface.drawn.as_ref().unwrap();
        drawn();
        drawn();
        let mut confirm = [0u8; 5];
        engine.read_exact(&mut confirm).unwrap();
        assert_eq!(&confirm, b"\x01\0\0\0D");
        assert!(shared.drawing.load(Ordering::SeqCst));
        drop(picture);
        engine.read_exact(&mut release).unwrap();
        assert_eq!(release[4], b'R');
        drop(engine);
        assert_eq!(reader.join().unwrap(), "the engine closed the connection");
    }

    fn send_with_fd(stream: &UnixStream, bytes: &[u8], fd: i32) {
        let mut iov = libc::iovec {
            iov_base: bytes.as_ptr() as *mut libc::c_void,
            iov_len: bytes.len(),
        };
        let space = unsafe { libc::CMSG_SPACE(std::mem::size_of::<libc::c_int>() as u32) };
        let mut control = vec![0u8; space as usize];
        let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
        message.msg_iov = &mut iov;
        message.msg_iovlen = 1;
        message.msg_control = control.as_mut_ptr().cast();
        message.msg_controllen = control.len() as _;
        unsafe {
            let header = libc::CMSG_FIRSTHDR(&message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<libc::c_int>() as u32) as _;
            std::ptr::write_unaligned(libc::CMSG_DATA(header).cast::<libc::c_int>(), fd);
            assert!(libc::sendmsg(stream.as_raw_fd(), &message, 0) > 0);
        }
    }
}
