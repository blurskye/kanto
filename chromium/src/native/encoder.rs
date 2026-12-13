//! One encoder per remote stream. Watch channels coalesce Viz frames while
//! the codec is busy or the daemon is still draining the previous picture.
#![cfg(target_os = "linux")]

use super::{Encoded, Encoding, Feedback, Frame};
use anyhow::{bail, ensure, Context, Result};
use std::{
    collections::VecDeque,
    ffi::{c_char, c_int, c_void, CStr},
    os::fd::AsRawFd,
    ptr,
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    time::{sleep_until, Instant},
};

const NV12: u32 = u32::from_le_bytes(*b"NV12");
const YU12: u32 = u32::from_le_bytes(*b"YU12");
// screen.rs: MAX_VIDEO_DATA, less base64 expansion.
const MAX_PICTURE: usize = 3 * 1024 * 1024 / 4 * 3;

pub(super) async fn serve(
    frames: watch::Receiver<Option<Arc<Frame>>>,
    control: watch::Receiver<Encoding>,
    output: mpsc::Sender<Encoded>,
) -> Result<()> {
    stream(frames, control, output, Backend::Vaapi).await
}

async fn stream(
    mut frames: watch::Receiver<Option<Arc<Frame>>>,
    mut control: watch::Receiver<Encoding>,
    output: mpsc::Sender<Encoded>,
    preferred: Backend,
) -> Result<()> {
    let mut encoder: Option<Encoder> = None;
    let mut pending = VecDeque::new();
    let mut next = Instant::now();
    let mut dirty = true;
    let mut rejected = None;
    let mut deadline = None;
    loop {
        if frames.has_changed().is_err() || control.has_changed().is_err() || output.is_closed() {
            return Ok(());
        }
        let settings = *control.borrow_and_update();
        let (generation, shared) = frames
            .borrow()
            .as_ref()
            .map_or((None, false), |f| (Some(f.generation), f.fourcc == YU12));
        if generation != rejected || shared {
            rejected = None;
        }
        // Once I is sent, only a replacement layout or generation can end
        // recovery. A local-only viewer has no need for an encoder deadline.
        // Key requests must not keep an unresponsive producer alive forever.
        let recovering = settings.enabled && rejected.is_some();
        let expires = if recovering {
            *deadline.get_or_insert_with(|| Instant::now() + Duration::from_secs(2))
        } else {
            deadline = None;
            next
        };
        if !settings.enabled
            || generation != encoder.as_ref().map(|e| e.format.generation)
            || encoder
                .as_ref()
                .is_some_and(|e| e.settings.epoch != settings.epoch)
        {
            // A different tab must never inherit buffered packets or references.
            pending.clear();
            encoder = None;
        }
        let ready = settings.enabled
            && !recovering
            && generation.is_some()
            && pending.is_empty()
            && (dirty || encoder.as_ref().is_none_or(|e| e.settings != settings));
        tokio::select! {
            _ = output.closed() => return Ok(()),
            _ = sleep_until(expires), if recovering => {
                if !frames.has_changed()? && !control.has_changed()? {
                    bail!("Viz did not switch to shared I420");
                }
            },
            changed = control.changed() => {
                if changed.is_err() { return Ok(()); }
            }
            changed = frames.changed() => {
                if changed.is_err() { return Ok(()); }
                dirty = true;
            }
            permit = output.reserve(), if !pending.is_empty() => {
                let Ok(permit) = permit else { return Ok(()) };
                let current = *control.borrow();
                if let Some(id) = generation {
                    if current.enabled && current.epoch == settings.epoch
                        && frames.borrow().as_ref().is_some_and(|f| f.generation == id)
                    {
                        permit.send((id, settings.epoch, pending.pop_front().unwrap()));
                    }
                }
            }
            _ = sleep_until(next), if ready => {
                let Some(frame) = frames.borrow_and_update().clone() else { continue };
                ensure!(settings.fps != 0 && settings.bitrate != 0, "Invalid encoder rate");
                next = Instant::now() + Duration::from_secs_f64(1.0 / f64::from(settings.fps));
                dirty = false;
                // One job including any hardware fallback. Never hold a watch
                // guard across an encode or wait for output capacity.
                let input = frame.clone();
                let job = tokio::task::spawn_blocking(move || {
                    encode(encoder, preferred, &input, settings)
                });
                encoder = None;
                match job.await? {
                    Ok((state, messages)) => {
                        encoder = Some(state);
                        pending = messages;
                    }
                    Err(error) => {
                        let now = *control.borrow();
                        if !now.enabled || now.epoch != settings.epoch
                            || frames.borrow().as_ref().is_none_or(|f| f.generation != frame.generation)
                        {
                            continue;
                        }
                        if frame.fourcc == YU12 {
                            return Err(error);
                        }
                        // Never map an unsupported tiled layout. Keep the
                        // failed lease live until I has been queued before D.
                        let queue = frame.release.as_ref().context("No Viz feedback")?;
                        queue.try_send(Feedback::SharedMemory(frame.lease))?;
                        rejected = Some(frame.generation);
                        eprintln!("Chromium GPU frame rejected ({error:#}); requesting shared I420");
                        dirty = true;
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Format {
    generation: u32,
    width: u32,
    height: u32,
    fourcc: u32,
    modifier: u64,
    fps: u16,
    bitrate: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
enum Backend {
    Vaapi,
    Nvenc,
    X264,
    NvencDma,
}

impl Backend {
    fn greeting(self, fourcc: u32) -> Vec<u8> {
        let rgb = !matches!(fourcc, NV12 | YU12);
        let (name, path, gpu, cpu, convert) = match self {
            Self::Vaapi if fourcc == NV12 => ("h264_vaapi", "dmabuf", 0, 0, false),
            Self::Vaapi if fourcc == YU12 => ("h264_vaapi", "shmem-upload", 0, 1, false),
            Self::Vaapi => ("h264_vaapi", "dmabuf-vpp", 1, 0, false),
            Self::NvencDma => ("h264_nvenc", "dmabuf-vulkan-cuda", 2, 0, false),
            Self::Nvenc => ("h264_nvenc", "mapped-upload", u8::from(rgb), 2, false),
            Self::X264 => ("libx264", "mapped", 0, 1, rgb),
        };
        let mut body = vec![b'H', 1, u8::from(self != Self::X264)];
        for field in [name, path] {
            body.push(field.len() as u8);
            body.extend_from_slice(field.as_bytes());
        }
        body.extend([gpu, cpu, u8::from(convert)]);
        body
    }
}

struct Encoder {
    raw: *mut c_void,
    backend: Backend,
    format: Format,
    settings: Encoding,
}

// SAFETY: The codec can change threads between calls. Each job takes sole
// ownership until submission, packet retrieval and packet copying finish.
unsafe impl Send for Encoder {}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: This is the unique owner. The destructor accepts null.
        unsafe { kanto_encoder_free(self.raw) }
    }
}

fn encode(
    mut encoder: Option<Encoder>,
    preferred: Backend,
    frame: &Arc<Frame>,
    settings: Encoding,
) -> Result<(Encoder, VecDeque<Vec<u8>>)> {
    ensure!(
        (2..=8192).contains(&frame.width)
            && (2..=8192).contains(&frame.height)
            && (1..=4).contains(&frame.planes.len()),
        "Invalid Viz dimensions or plane count"
    );
    let format = Format {
        generation: frame.generation,
        width: frame.width,
        height: frame.height,
        fourcc: frame.fourcc,
        modifier: frame.modifier,
        fps: settings.fps,
        bitrate: settings.bitrate,
    };
    encoder = encoder.filter(|e| e.format == format);
    let mut backend = encoder.as_ref().map_or(preferred, |e| e.backend);
    loop {
        let mut state = encoder.take().unwrap_or_else(|| Encoder {
            raw: ptr::null_mut(),
            backend,
            format,
            settings,
        });
        match state.picture(frame, settings) {
            Ok(messages) => {
                state.settings = settings;
                return Ok((state, messages));
            }
            Err(error) => {
                // Try the same frame as an IDR on the next codec. Never
                // reinterpret a tiled layout as a linear CPU picture.
                let next = match backend {
                    Backend::Vaapi if frame.fourcc == NV12 => Backend::NvencDma,
                    Backend::Vaapi | Backend::NvencDma if frame.modifier == 0 => Backend::Nvenc,
                    Backend::Nvenc if frame.modifier == 0 => Backend::X264,
                    _ => {
                        return Err(error).with_context(|| {
                            format!(
                                "{backend:?} encoding failed for {:#x}, modifier {:#x}",
                                frame.fourcc, frame.modifier
                            )
                        })
                    }
                };
                eprintln!("Chromium {backend:?} encoding failed ({error:#}); trying {next:?}");
                backend = next;
            }
        }
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Plane {
    fd: c_int,
    stride: u32,
    offset: u64,
    size: u64,
}

#[repr(C)]
struct Input {
    width: u32,
    height: u32,
    fourcc: u32,
    count: u32,
    modifier: u64,
    planes: [Plane; 4],
    lease: *const c_void,
    retain: unsafe extern "C" fn(*const c_void) -> *const c_void,
    release: unsafe extern "C" fn(*const c_void),
}

unsafe extern "C" fn retain(lease: *const c_void) -> *const c_void {
    // SAFETY: kanto_encode borrows the original Arc only during this call.
    let frame = unsafe { &*lease.cast::<Arc<Frame>>() };
    Arc::into_raw(frame.clone()).cast()
}

unsafe extern "C" fn release(lease: *const c_void) {
    // SAFETY: Called once per retain by the final VA surface reference.
    unsafe { drop(Arc::from_raw(lease.cast::<Frame>())) }
}

unsafe extern "C" {
    fn kanto_encode(
        state: *mut *mut c_void,
        input: *const Input,
        backend: c_int,
        fps: c_int,
        bitrate: u32,
        force: c_int,
        packet: *mut *const u8,
    ) -> c_int;
    fn kanto_encoder_free(state: *mut c_void);
    fn av_strerror(code: c_int, buffer: *mut c_char, size: usize) -> c_int;
}

impl Encoder {
    fn picture(&mut self, frame: &Arc<Frame>, settings: Encoding) -> Result<VecDeque<Vec<u8>>> {
        let mut input = Input {
            width: frame.width,
            height: frame.height,
            fourcc: frame.fourcc,
            count: frame.planes.len() as u32,
            modifier: frame.modifier,
            planes: [Plane::default(); 4],
            lease: ptr::from_ref(frame).cast(),
            retain,
            release,
        };
        for (dst, src) in input.planes.iter_mut().zip(&frame.planes) {
            *dst = Plane {
                fd: src.fd.as_raw_fd(),
                stride: src.stride,
                offset: src.offset,
                size: src.size,
            };
        }
        let first = self.raw.is_null();
        let force = first || self.settings.key != settings.key;
        let mut data = ptr::null();
        // SAFETY: The frame owns all descriptors through the call. Direct
        // imports retain their own Arc until FFmpeg releases the surface.
        let size = unsafe {
            kanto_encode(
                &mut self.raw,
                &input,
                self.backend as c_int,
                settings.fps.into(),
                settings.bitrate,
                force.into(),
                &mut data,
            )
        };
        if size <= 0 {
            let mut error = [0; 128];
            // SAFETY: av_strerror writes a terminated message, including on error.
            let message = unsafe {
                av_strerror(size, error.as_mut_ptr(), error.len());
                CStr::from_ptr(error.as_ptr())
            };
            bail!("FFmpeg: {} ({size})", message.to_string_lossy());
        }
        // SAFETY: A successful call lends the encoder's packet until the next
        // call or drop. The daemon messages own their copies.
        let packet = unsafe { std::slice::from_raw_parts(data, size as usize) };
        let mut messages = VecDeque::new();
        if first {
            messages.push_back(self.backend.greeting(frame.fourcc));
        }
        packetize(packet, frame, force, &mut messages)?;
        Ok(messages)
    }
}

fn monotonic_micros() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: Valid output pointer; zero means unknown in the daemon protocol.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1_000
}

// Version 1: little-endian engine headers, big-endian AVC lengths. Keep
// parameter sets in the access unit too: screen.rs recovers them on rejoin.
fn packetize(
    packet: &[u8],
    frame: &Frame,
    force: bool,
    messages: &mut VecDeque<Vec<u8>>,
) -> Result<()> {
    let mut dimensions = [0; 4];
    dimensions[..2].copy_from_slice(&(frame.width as u16 & !1).to_le_bytes());
    dimensions[2..].copy_from_slice(&(frame.height as u16 & !1).to_le_bytes());
    let mut picture = Vec::with_capacity(22 + packet.len());
    picture.extend([b'F', 0]);
    picture.extend(dimensions);
    picture.extend(frame.captured.to_le_bytes());
    picture.extend(monotonic_micros().to_le_bytes());

    let (mut sps, mut pps) = (None, None);
    let mut slice = false;
    let start = |bytes: &[u8]| bytes.windows(3).position(|b| b == [0, 0, 1]);
    let mut rest = &packet[start(packet).context("Expected Annex B H.264")? + 3..];
    while !rest.is_empty() {
        let end = start(rest).unwrap_or(rest.len());
        let mut unit = &rest[..end];
        // A four-byte start code leaves its leading zero on the preceding unit.
        while unit.last() == Some(&0) {
            unit = &unit[..unit.len() - 1];
        }
        let kind = unit.first().context("Empty H.264 unit")? & 31;
        match kind {
            7 => sps = Some(unit),
            8 => pps = Some(unit),
            5 => picture[1] = 1,
            _ => {}
        }
        slice |= matches!(kind, 1 | 5);
        picture.extend(u32::try_from(unit.len())?.to_be_bytes());
        picture.extend_from_slice(unit);
        rest = rest.get(end + 3..).unwrap_or_default();
    }
    ensure!(
        slice && (!force || picture[1] == 1),
        "Missing H.264 slice or requested IDR"
    );
    ensure!(picture.len() - 22 <= MAX_PICTURE, "Oversized H.264 picture");
    if picture[1] == 1 {
        let sps = sps.filter(|s| s.len() >= 4).context("Missing H.264 SPS")?;
        let pps = pps.context("Missing H.264 PPS")?;
        let mut config = vec![b'C'];
        config.extend(dimensions);
        config.extend([1, sps[1], sps[2], sps[3], 0xff, 0xe1]);
        config.extend(u16::try_from(sps.len())?.to_be_bytes());
        config.extend_from_slice(sps);
        config.push(1);
        config.extend(u16::try_from(pps.len())?.to_be_bytes());
        config.extend_from_slice(pps);
        messages.push_back(config);
    }
    messages.push_back(picture);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::Plane as VizPlane;
    use std::{fs::File, io::Write, os::fd::FromRawFd};
    use tokio::time::timeout;

    const AR24: u32 = u32::from_le_bytes(*b"AR24");
    const SETTINGS: Encoding = Encoding {
        enabled: true,
        epoch: 1,
        key: 1,
        fps: 30,
        bitrate: 500_000,
    };

    // Linear memfd with padding before, between and within planes. Multiple
    // descriptors for the same allocation are common for Chromium pixmaps.
    fn red(fourcc: u32) -> Frame {
        // SAFETY: A valid name and a fresh file descriptor on success.
        let fd = unsafe { libc::memfd_create(c"viz".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(fd >= 0);
        let mut file = unsafe { File::from_raw_fd(fd) };
        let mut planes = Vec::new();
        let mut bytes = Vec::new();
        let mut add = |pixel: &[u8], width: usize, height: usize| {
            bytes.extend([0; 16]);
            let offset = bytes.len();
            let stride = width * pixel.len() + 16;
            for _ in 0..height {
                bytes.extend(pixel.repeat(width));
                bytes.extend([0; 16]);
            }
            planes.push(VizPlane {
                fd: file.try_clone().unwrap().into(),
                stride: stride as u32,
                offset: offset as u64,
                size: (stride * height) as u64,
            });
        };
        match fourcc {
            AR24 => add(&[0, 0, 255, 255], 64, 48),
            NV12 => {
                add(&[82], 64, 48);
                add(&[90, 240], 32, 24);
            }
            YU12 => {
                add(&[82], 64, 48);
                add(&[90], 32, 24);
                add(&[240], 32, 24);
            }
            _ => unreachable!(),
        }
        file.write_all(&bytes).unwrap();
        Frame {
            generation: 1,
            lease: 2,
            captured: 1234,
            width: 64,
            height: 48,
            fourcc,
            modifier: 0,
            planes,
            release: None,
        }
    }

    fn units(picture: &[u8]) -> Vec<&[u8]> {
        assert_eq!(&picture[2..6], &[64, 0, 48, 0]);
        assert_eq!(&picture[6..14], &1234u64.to_le_bytes());
        assert!(u64::from_le_bytes(picture[14..22].try_into().unwrap()) > 0);
        let mut rest = &picture[22..];
        let mut units = Vec::new();
        while !rest.is_empty() {
            let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
            units.push(&rest[4..4 + len]);
            rest = &rest[4 + len..];
        }
        units
    }

    #[test]
    fn x264_reads_all_three_layouts_and_emits_matching_decoder_records() {
        let mut slices = Vec::new();
        for fourcc in [AR24, NV12, YU12] {
            let frame = Arc::new(red(fourcc));
            let (encoder, messages) = encode(None, Backend::X264, &frame, SETTINGS).unwrap();
            assert_eq!(messages.len(), 3);
            assert!(messages[0].starts_with(b"H\x01\x00\x07libx264"));
            assert_eq!(messages[0].last(), Some(&u8::from(fourcc == AR24)));
            let config = &messages[1];
            assert_eq!(&config[..6], &[b'C', 64, 0, 48, 0, 1]);
            assert_eq!(&messages[2][..2], &[b'F', 1]);
            let units = units(&messages[2]);
            let unit = |kind: u8| *units.iter().find(|n| n[0] & 31 == kind).unwrap();
            let (sps, pps) = (unit(7), unit(8));
            assert_eq!(&config[6..9], &sps[1..4]);
            assert_eq!(&config[9..11], &[0xff, 0xe1]);
            assert_eq!(&config[11..13], &(sps.len() as u16).to_be_bytes());
            assert_eq!(&config[13..13 + sps.len()], sps);
            let tail = &config[13 + sps.len()..];
            assert_eq!(tail[0], 1);
            assert_eq!(&tail[1..3], &(pps.len() as u16).to_be_bytes());
            assert_eq!(&tail[3..], pps);
            slices.push(unit(5).to_vec());

            let (_, delta) = encode(Some(encoder), Backend::X264, &frame, SETTINGS).unwrap();
            assert_eq!(delta.len(), 1);
            assert_eq!(&delta[0][..2], &[b'F', 0]);
        }
        // Equally coloured sources must encode the same pixels, independent
        // of channel order, stride, plane count or offset.
        assert_eq!(slices[0], slices[1]);
        assert_eq!(slices[1], slices[2]);
    }

    #[test]
    fn x264_rejects_tiled_and_truncated_buffers_before_reading_pixels() {
        let mut frame = red(NV12);
        frame.modifier = 1;
        assert!(encode(None, Backend::X264, &Arc::new(frame), SETTINGS).is_err());
        let mut frame = red(YU12);
        frame.planes[2].offset += 128;
        assert!(encode(None, Backend::X264, &Arc::new(frame), SETTINGS).is_err());
    }

    #[tokio::test]
    async fn layout_recovery_does_not_tear_down_local_only_viewing() {
        timeout(Duration::from_secs(6), async {
            let (feedback, mut changes) = mpsc::channel(4);
            let mut tiled = red(NV12);
            tiled.modifier = 7;
            tiled.release = Some(feedback);
            let (pictures, frames) = watch::channel(Some(Arc::new(tiled)));
            let (commands, control) = watch::channel(SETTINGS);
            let (output, mut messages) = mpsc::channel(1);
            let task = tokio::spawn(stream(frames, control, output, Backend::X264));
            assert_eq!(changes.recv().await, Some(Feedback::SharedMemory(2)));
            commands.send_modify(|s| s.enabled = false);
            // Stay local past the remote recovery budget. No second layout
            // request should be emitted on resumption, even with a key request.
            tokio::time::sleep(Duration::from_millis(2150)).await;
            assert!(!task.is_finished());
            commands.send_modify(|s| {
                s.enabled = true;
                s.epoch += 1;
                s.key += 1;
            });
            let mut replacement = red(YU12);
            replacement.lease = 3;
            pictures.send_replace(Some(Arc::new(replacement)));
            assert_eq!(changes.recv().await, Some(Feedback::Release(2)));
            for kind in b"HCF" {
                let (generation, epoch, body) = messages.recv().await.unwrap();
                assert_eq!((generation, epoch, body[0]), (1, SETTINGS.epoch + 1, *kind));
                if *kind == b'F' {
                    assert_eq!(body[1], 1);
                }
            }
            drop(pictures);
            task.await.unwrap().unwrap();
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn static_page_replays_an_idr_and_shutdown_interrupts_backpressure() {
        timeout(Duration::from_secs(5), async {
            let (pictures, frames) = watch::channel(Some(Arc::new(red(AR24))));
            let (commands, control) = watch::channel(SETTINGS);
            let (output, mut messages) = mpsc::channel(1);
            let task = tokio::spawn(stream(frames, control, output, Backend::X264));
            assert_eq!(messages.recv().await.unwrap().2[0], b'H');
            for key in 1..=2 {
                if key == 2 {
                    commands.send_modify(|s| s.key += 1);
                }
                assert_eq!(messages.recv().await.unwrap().2[0], b'C');
                let (generation, epoch, picture) = messages.recv().await.unwrap();
                assert_eq!((generation, epoch), (1, SETTINGS.epoch));
                assert_eq!(&picture[..2], &[b'F', 1]);
                assert!(units(&picture).iter().any(|n| n[0] & 31 == 5));
            }
            commands.send_modify(|s| s.key += 1);
            while messages.is_empty() {
                tokio::task::yield_now().await;
            }
            drop(pictures);
            task.await.unwrap().unwrap();
        })
        .await
        .unwrap();
    }
}
