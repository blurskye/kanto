//! ALSA 1.2.14 PCM API, Rust-owned native handles. Requires libasound at link.
//! Capture/playback are bounded nonblocking PCM16 mono operations, no processes.
use super::{
    next_chunk, read_turn, wav_pcm, AudioLease, Device, PcmJitterQueue, FRAME_BYTES,
    STREAM_CHANNELS, STREAM_RATE, TURN_BYTES_PER_SECOND, TURN_RATE,
};
use kanto_client::connection::ClientError;
use std::{
    ffi::{c_char, c_int, c_long, c_ulong, c_void, CStr, CString},
    ptr,
    sync::{atomic::AtomicBool, Arc, Mutex},
};
#[link(name = "asound")]
extern "C" {
    fn snd_pcm_open(
        pcm: *mut *mut c_void,
        name: *const c_char,
        stream: c_int,
        mode: c_int,
    ) -> c_int;
    fn snd_pcm_close(pcm: *mut c_void) -> c_int;
    fn snd_pcm_drop(pcm: *mut c_void) -> c_int;
    fn snd_pcm_set_params(
        pcm: *mut c_void,
        format: c_int,
        access: c_int,
        channels: u32,
        rate: u32,
        resample: c_int,
        latency: u32,
    ) -> c_int;
    fn snd_pcm_readi(pcm: *mut c_void, buffer: *mut c_void, frames: c_ulong) -> c_long;
    fn snd_pcm_writei(pcm: *mut c_void, buffer: *const c_void, frames: c_ulong) -> c_long;
    fn snd_pcm_recover(pcm: *mut c_void, error: c_int, silent: c_int) -> c_int;
    fn snd_pcm_prepare(pcm: *mut c_void) -> c_int;
    fn snd_pcm_delay(pcm: *mut c_void, frames: *mut c_long) -> c_int;
    fn snd_device_name_hint(
        card: c_int,
        interface: *const c_char,
        hints: *mut *mut *mut c_void,
    ) -> c_int;
    fn snd_device_name_get_hint(hint: *const c_void, id: *const c_char) -> *mut c_char;
    fn snd_device_name_free_hint(hints: *mut *mut c_void) -> c_int;
}
extern "C" {
    fn free(pointer: *mut c_void);
}
struct Pcm(*mut c_void);
impl Drop for Pcm {
    fn drop(&mut self) {
        unsafe {
            snd_pcm_drop(self.0);
            snd_pcm_close(self.0);
        }
    }
}
fn open(
    device: Option<String>,
    capture: bool,
    rate: u32,
    channels: u32,
) -> Result<Pcm, ClientError> {
    let device = device.unwrap_or_else(|| "default".into());
    if device.is_empty() || device.len() > 512 || device.chars().any(char::is_control) {
        return Err(ClientError::InvalidRequest);
    }
    // Only names advertised by ALSA's PCM device hint list can be selected.
    if !devices(capture)?.iter().any(|d| d.id == device) {
        return Err(ClientError::InvalidRequest);
    }
    let name = CString::new(device).map_err(|_| ClientError::InvalidRequest)?;
    let mut pointer = ptr::null_mut();
    // ABI constants verified in alsa-lib v1.2.14 pcm.h: S16_LE=2,
    // RW_INTERLEAVED=3, capture=1, playback=0, NONBLOCK=1.
    if unsafe { snd_pcm_open(&mut pointer, name.as_ptr(), if capture { 1 } else { 0 }, 1) } < 0
        || pointer.is_null()
    {
        return Err(ClientError::Incompatible);
    }
    let pcm = Pcm(pointer);
    if unsafe { snd_pcm_set_params(pcm.0, 2, 3, channels, rate, 1, 100000) } < 0 {
        return Err(ClientError::Incompatible);
    }
    Ok(pcm)
}
struct Hints(*mut *mut c_void);
impl Drop for Hints {
    fn drop(&mut self) {
        unsafe {
            snd_device_name_free_hint(self.0);
        }
    }
}
unsafe fn hint(hint: *mut c_void, id: &[u8]) -> Option<String> {
    let value = snd_device_name_get_hint(hint, id.as_ptr().cast());
    if value.is_null() {
        return None;
    }
    let string = CStr::from_ptr(value).to_string_lossy().into_owned();
    free(value.cast());
    Some(string)
}
pub(super) fn devices(capture: bool) -> Result<Vec<Device>, ClientError> {
    let mut pointer = ptr::null_mut();
    if unsafe { snd_device_name_hint(-1, b"pcm\0".as_ptr().cast(), &mut pointer) } < 0
        || pointer.is_null()
    {
        return Err(ClientError::Incompatible);
    }
    let hints = Hints(pointer);
    let mut devices = Vec::new();
    for index in 0..4096 {
        let pointer = unsafe { *hints.0.add(index) };
        if pointer.is_null() {
            break;
        }
        let direction = unsafe { hint(pointer, b"IOID\0") };
        if direction
            .as_deref()
            .is_some_and(|direction| direction != if capture { "Input" } else { "Output" })
        {
            continue;
        }
        let Some(id) = (unsafe { hint(pointer, b"NAME\0") }) else {
            continue;
        };
        if id == "null" || id.len() > 512 || id.chars().any(char::is_control) {
            continue;
        }
        let label = unsafe { hint(pointer, b"DESC\0") }
            .unwrap_or_else(|| id.clone())
            .replace('\n', " — ");
        if !devices.iter().any(|d: &Device| d.id == id) {
            devices.push(Device { id, label });
        }
    }
    if devices.is_empty() {
        return Err(ClientError::Incompatible);
    }
    Ok(devices)
}
/// One push-to-talk clip at 24 kHz. ALSA resamples inside its plug layer when the device
/// cannot run at that rate. The lease and the handle close together, and the device closes
/// before the lease is released.
pub(super) fn capture_turn(
    lease: AudioLease,
    device: Option<String>,
    max_seconds: u16,
    release: Arc<AtomicBool>,
) -> Result<Vec<u8>, ClientError> {
    let pcm = open(device, true, TURN_RATE, 1)?;
    let budget = usize::from(max_seconds) * TURN_BYTES_PER_SECOND;
    read_turn(&lease, &release, budget, |buffer| {
        let frames = buffer.len() / 2;
        let count = unsafe { snd_pcm_readi(pcm.0, buffer.as_mut_ptr().cast(), frames as c_ulong) };
        if count == -11 || count == 0 {
            return Ok(0);
        }
        if count < 0 {
            if unsafe { snd_pcm_recover(pcm.0, count as c_int, 1) } < 0 {
                return Err(ClientError::Incompatible);
            }
            return Ok(0);
        }
        if count as usize > frames {
            return Err(ClientError::InvalidResponse);
        }
        Ok(count as usize * 2)
    })
}
pub(super) fn play(
    lease: AudioLease,
    device: Option<String>,
    bytes: Vec<u8>,
) -> Result<(), ClientError> {
    if !lease.active() {
        return Err(ClientError::StaleContext);
    }
    let (rate, data) = wav_pcm(&bytes)?;
    let pcm = open(device, false, rate, 1)?;
    let mut offset = 0usize;
    let deadline = std::time::Instant::now()
        + std::time::Duration::from_secs(data.len() as u64 / (u64::from(rate) * 2) + 5);
    while offset < data.len() && lease.active() && std::time::Instant::now() < deadline {
        let frames = ((data.len() - offset) / 2).min(1024);
        let count =
            unsafe { snd_pcm_writei(pcm.0, data[offset..].as_ptr().cast(), frames as c_ulong) };
        if count == -11 || count == 0 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            continue;
        }
        if count < 0 {
            if unsafe { snd_pcm_recover(pcm.0, count as c_int, 1) } < 0 {
                return Err(ClientError::Incompatible);
            }
            continue;
        }
        if count as usize > frames {
            return Err(ClientError::InvalidResponse);
        }
        offset += count as usize * 2;
    }
    if !lease.active() {
        return Err(ClientError::StaleContext);
    }
    if offset != data.len() {
        return Err(ClientError::Incompatible);
    }
    loop {
        let mut frames = 0;
        if unsafe { snd_pcm_delay(pcm.0, &mut frames) } < 0 {
            return Err(ClientError::Incompatible);
        }
        if frames <= 0 {
            return Ok(());
        }
        if !lease.active() {
            return Err(ClientError::StaleContext);
        }
        if std::time::Instant::now() >= deadline {
            return Err(ClientError::Incompatible);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
/// Continuous stereo output. One worker owns the ALSA handle and the lease, so the
/// device is closed before the owner can hand playback to anyone else.
pub(super) async fn stream(
    lease: AudioLease,
    device: Option<String>,
    queue: Arc<Mutex<PcmJitterQueue>>,
) -> Result<(), ClientError> {
    if !lease.active() {
        return Err(ClientError::StaleContext);
    }
    let (ready, opened) = futures_channel::oneshot::channel();
    std::thread::Builder::new()
        .name("kanto-audio-stream".into())
        .spawn(move || run_stream(lease, device, queue, ready))
        .map_err(|_| ClientError::Incompatible)?;
    opened.await.map_err(|_| ClientError::Offline)?
}
fn run_stream(
    lease: AudioLease,
    device: Option<String>,
    queue: Arc<Mutex<PcmJitterQueue>>,
    ready: futures_channel::oneshot::Sender<Result<(), ClientError>>,
) {
    let pcm = match open(device, false, STREAM_RATE, u32::from(STREAM_CHANNELS)) {
        Ok(pcm) => pcm,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    // The caller may have stopped waiting while the device opened; then nothing plays.
    if ready.send(Ok(())).is_err() {
        return;
    }
    let mut epoch = 0;
    while lease.active() {
        let Some((current, chunk)) = next_chunk(&queue) else {
            lease.stop();
            break;
        };
        if current != epoch {
            // Discard what the device already buffered so audio from before a flush cannot play.
            unsafe {
                snd_pcm_drop(pcm.0);
                snd_pcm_prepare(pcm.0);
            }
            epoch = current;
        }
        if chunk.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        } else if !write_frames(&pcm, &lease, &chunk) {
            lease.stop();
            break;
        }
    }
}
/// Writes all of `bytes` in order, waiting while the device buffer is full. Returns false
/// only for a device failure that recovery cannot repair; a stopped lease ends it quietly.
fn write_frames(pcm: &Pcm, lease: &AudioLease, mut bytes: &[u8]) -> bool {
    while !bytes.is_empty() {
        if !lease.active() {
            return true;
        }
        let frames = bytes.len() / FRAME_BYTES;
        let count = unsafe { snd_pcm_writei(pcm.0, bytes.as_ptr().cast(), frames as c_ulong) };
        if count == -11 || count == 0 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            continue;
        }
        if count < 0 {
            if unsafe { snd_pcm_recover(pcm.0, count as c_int, 1) } < 0 {
                return false;
            }
            continue;
        }
        if count as usize > frames {
            return false;
        }
        bytes = &bytes[count as usize * FRAME_BYTES..];
    }
    true
}
