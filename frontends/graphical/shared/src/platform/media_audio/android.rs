//! Rust JNI AudioRecord/AudioTrack. Android API23+ nonblocking PCM16 only.
//! OS callback transport is thin Kotlin; Rust owns resource/focus policy. No
//! WebView getUserMedia or permission on mount.
use super::{
    next_chunk, read_turn, wav_pcm, AudioLease, Device, PcmJitterQueue, FRAME_BYTES,
    STREAM_CHANNELS, STREAM_CHUNK_BYTES, STREAM_RATE, TURN_BYTES_PER_SECOND, TURN_RATE,
    TURN_READ_BYTES,
};
use dioxus::mobile::wry::{
    prelude::jni::{objects::GlobalRef, JavaVM},
    WebViewExtAndroid,
};
use kanto_client::connection::ClientError;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, Weak,
};
mod focus;
struct NativeAudio {
    audio: GlobalRef,
    activity: GlobalRef,
    focus: Option<focus::Focus>,
    vm: Arc<JavaVM>,
    capture: bool,
    // Retain the physical owner's token through AudioTrack and listener cleanup.
    alive: Arc<AtomicBool>,
}
impl Drop for NativeAudio {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        if let Ok(mut env) = self.vm.attach_current_thread() {
            let _ = env.exception_clear();
            let _ = env.call_method(
                self.audio.as_obj(),
                if self.capture { "stop" } else { "pause" },
                "()V",
                &[],
            );
            let _ = env.exception_clear();
            let _ = env.call_method(self.audio.as_obj(), "release", "()V", &[]);
            let _ = env.exception_clear();
        }
    }
}
async fn open(
    capture: bool,
    rate: u32,
    channels: u16,
    device: Option<String>,
    alive: Weak<AtomicBool>,
) -> Result<NativeAudio, ClientError> {
    // This implementation selects Android's actual default input/output only.
    // Arbitrary device IDs require AudioDeviceInfo + routing callbacks first.
    if device.as_deref().is_some_and(|d| d != "default") {
        return Err(ClientError::Incompatible);
    }
    let window = dioxus::prelude::try_consume_context::<dioxus::mobile::DesktopContext>()
        .ok_or(ClientError::Incompatible)?;
    let (send, receive) = futures_channel::oneshot::channel();
    window.webview.handle().exec(move |env, activity, _| {
        let result = (|| {
            let foreground = env
                .call_method(&activity, "hasWindowFocus", "()Z", &[])
                .and_then(|v| v.z())
                .map_err(|_| ClientError::Incompatible)?;
            let held = alive
                .upgrade()
                .filter(|v| v.load(Ordering::Acquire))
                .ok_or(ClientError::StaleContext)?;
            if !foreground {
                return Err(ClientError::StaleContext);
            }
            if capture {
                let permission = env
                    .new_string("android.permission.RECORD_AUDIO")
                    .map_err(|_| ClientError::Incompatible)?;
                if env
                    .call_method(
                        &activity,
                        "checkSelfPermission",
                        "(Ljava/lang/String;)I",
                        &[(&permission).into()],
                    )
                    .and_then(|v| v.i())
                    .map_err(|_| ClientError::Incompatible)?
                    != 0
                {
                    return Err(ClientError::Incompatible);
                }
            }
            let vm = Arc::new(env.get_java_vm().map_err(|_| ClientError::Incompatible)?);
            let activity_ref = env
                .new_global_ref(&activity)
                .map_err(|_| ClientError::Incompatible)?;
            let attributes = if capture {
                None
            } else {
                Some(focus::attributes(env)?)
            };
            let class = if capture {
                "android/media/AudioRecord"
            } else {
                "android/media/AudioTrack"
            };
            let channel: i32 = if capture {
                16
            } else if channels == 2 {
                12
            } else {
                4
            };
            let minimum = env
                .call_static_method(
                    class,
                    "getMinBufferSize",
                    "(III)I",
                    &[(rate as i32).into(), channel.into(), 2.into()],
                )
                .and_then(|v| v.i())
                .map_err(|_| ClientError::Incompatible)?;
            if minimum <= 0 {
                return Err(ClientError::Incompatible);
            }
            let buffer = minimum.max(rate as i32 / 5 * 2);
            let audio = if capture {
                env.new_object(
                    class,
                    "(IIIII)V",
                    &[
                        1.into(),
                        (rate as i32).into(),
                        channel.into(),
                        2.into(),
                        buffer.into(),
                    ],
                )
            } else {
                // The same speech/media attributes are used for the track and
                // its focus request, including pause-on-duck on API26+.
                let format = env
                    .new_object("android/media/AudioFormat$Builder", "()V", &[])
                    .and_then(|builder| {
                        env.call_method(
                            &builder,
                            "setEncoding",
                            "(I)Landroid/media/AudioFormat$Builder;",
                            &[2.into()],
                        )?;
                        env.call_method(
                            &builder,
                            "setSampleRate",
                            "(I)Landroid/media/AudioFormat$Builder;",
                            &[(rate as i32).into()],
                        )?;
                        env.call_method(
                            &builder,
                            "setChannelMask",
                            "(I)Landroid/media/AudioFormat$Builder;",
                            &[channel.into()],
                        )?;
                        env.call_method(&builder, "build", "()Landroid/media/AudioFormat;", &[])?
                            .l()
                    });
                format.and_then(|format| {
                    let builder = env.new_object("android/media/AudioTrack$Builder", "()V", &[])?;
                    env.call_method(
                        &builder,
                        "setAudioAttributes",
                        "(Landroid/media/AudioAttributes;)Landroid/media/AudioTrack$Builder;",
                        &[attributes
                            .as_ref()
                            .expect("playback attributes")
                            .as_obj()
                            .into()],
                    )?;
                    env.call_method(
                        &builder,
                        "setAudioFormat",
                        "(Landroid/media/AudioFormat;)Landroid/media/AudioTrack$Builder;",
                        &[(&format).into()],
                    )?;
                    env.call_method(
                        &builder,
                        "setBufferSizeInBytes",
                        "(I)Landroid/media/AudioTrack$Builder;",
                        &[buffer.into()],
                    )?;
                    env.call_method(
                        &builder,
                        "setTransferMode",
                        "(I)Landroid/media/AudioTrack$Builder;",
                        &[1.into()],
                    )?;
                    env.call_method(&builder, "build", "()Landroid/media/AudioTrack;", &[])?
                        .l()
                })
            }
            .map_err(|_| ClientError::Incompatible)?;
            let initialized = env
                .call_method(&audio, "getState", "()I", &[])
                .and_then(|v| v.i());
            if !matches!(initialized, Ok(1)) {
                let _ = env.exception_clear();
                let _ = env.call_method(&audio, "release", "()V", &[]);
                return Err(ClientError::Incompatible);
            }
            let audio = env.new_global_ref(&audio).map_err(|_| {
                let _ = env.exception_clear();
                let _ = env.call_method(&audio, "release", "()V", &[]);
                ClientError::Incompatible
            })?;
            let mut native = NativeAudio {
                audio,
                activity: activity_ref,
                vm: vm.clone(),
                capture,
                focus: None,
                alive: held,
            };
            if let Some(attributes) = attributes {
                native.focus = Some(focus::Focus::acquire(
                    env,
                    &activity,
                    &attributes,
                    vm,
                    alive,
                )?);
            }
            Ok(native)
        })();
        if result.is_err() {
            let _ = env.exception_clear();
        }
        let _ = send.send(result);
    });
    receive.await.map_err(|_| ClientError::Offline)?
}
pub(super) async fn devices(_capture: bool) -> Result<Vec<Device>, ClientError> {
    Ok(vec![Device {
        id: "default".into(),
        label: "System default".into(),
    }])
}
/// One push-to-talk clip at 24 kHz through the same AudioRecord owner dictation uses. A focus
/// loss during the clip is a cancellation, never a short clip to upload.
pub(super) async fn capture_turn(
    lease: AudioLease,
    device: Option<String>,
    max_seconds: u16,
    release: Arc<AtomicBool>,
) -> Result<Vec<u8>, ClientError> {
    if !lease.active() {
        return Err(ClientError::StaleContext);
    }
    let native = open(true, TURN_RATE, 1, device, Arc::downgrade(&lease.alive)).await?;
    let budget = usize::from(max_seconds) * TURN_BYTES_PER_SECOND;
    blocking::unblock(move || {
        let mut env = native
            .vm
            .attach_current_thread()
            .map_err(|_| ClientError::Incompatible)?;
        if !lease.active() {
            return Err(ClientError::StaleContext);
        }
        env.call_method(native.audio.as_obj(), "startRecording", "()V", &[])
            .map_err(|_| ClientError::Incompatible)?;
        let array = env
            .new_byte_array(TURN_READ_BYTES as i32)
            .map_err(|_| ClientError::Incompatible)?;
        read_turn(&lease, &release, budget, |buffer| {
            if !env
                .call_method(native.activity.as_obj(), "hasWindowFocus", "()Z", &[])
                .and_then(|v| v.z())
                .map_err(|_| ClientError::Incompatible)?
            {
                return Err(ClientError::StaleContext);
            }
            let count = env
                .call_method(
                    native.audio.as_obj(),
                    "read",
                    "([BIII)I",
                    &[
                        (&array).into(),
                        0.into(),
                        (buffer.len() as i32).into(),
                        1.into(),
                    ],
                )
                .and_then(|v| v.i())
                .map_err(|_| ClientError::Incompatible)?;
            let count = usize::try_from(count).map_err(|_| ClientError::Incompatible)?;
            if count > buffer.len() {
                return Err(ClientError::Incompatible);
            }
            if count == 0 {
                return Ok(0);
            }
            let mut chunk = vec![0i8; count];
            env.get_byte_array_region(&array, 0, &mut chunk)
                .map_err(|_| ClientError::Incompatible)?;
            for (target, source) in buffer.iter_mut().zip(chunk) {
                *target = source as u8;
            }
            Ok(count)
        })
    })
    .await
}

pub(super) async fn play(
    lease: AudioLease,
    device: Option<String>,
    bytes: Vec<u8>,
) -> Result<(), ClientError> {
    let (rate, _) = wav_pcm(&bytes)?;
    if !lease.active() {
        return Err(ClientError::StaleContext);
    }
    let native = open(false, rate, 1, device, Arc::downgrade(&lease.alive)).await?;
    blocking::unblock(move || {
        let (_, pcm) = wav_pcm(&bytes)?;
        let mut env = native
            .vm
            .attach_current_thread()
            .map_err(|_| ClientError::Incompatible)?;
        if !lease.active() {
            return Err(ClientError::StaleContext);
        }
        env.call_method(native.audio.as_obj(), "play", "()V", &[])
            .map_err(|_| ClientError::Incompatible)?;
        // One bounded JNI array for the entire nonblocking playback. Local
        // references otherwise accumulate until this attached thread detaches.
        let array = env
            .new_byte_array(2048)
            .map_err(|_| ClientError::Incompatible)?;
        let mut offset = 0usize;
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_secs(pcm.len() as u64 / (u64::from(rate) * 2) + 5);
        while offset < pcm.len() && lease.active() && std::time::Instant::now() < deadline {
            if !env
                .call_method(native.activity.as_obj(), "hasWindowFocus", "()Z", &[])
                .and_then(|v| v.z())
                .map_err(|_| ClientError::Incompatible)?
            {
                return Err(ClientError::StaleContext);
            }
            let end = (offset + 2048).min(pcm.len());
            let chunk: Vec<i8> = pcm[offset..end].iter().map(|byte| *byte as i8).collect();
            env.set_byte_array_region(&array, 0, &chunk)
                .map_err(|_| ClientError::Incompatible)?;
            let count = env
                .call_method(
                    native.audio.as_obj(),
                    "write",
                    "([BIII)I",
                    &[
                        (&array).into(),
                        0.into(),
                        ((end - offset) as i32).into(),
                        1.into(),
                    ],
                )
                .and_then(|v| v.i())
                .map_err(|_| ClientError::Incompatible)?;
            if count < 0 || count as usize > end - offset || count % 2 != 0 {
                return Err(ClientError::Incompatible);
            }
            offset += count as usize;
            if count == 0 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        if !lease.active() {
            return Err(ClientError::StaleContext);
        }
        if offset != pcm.len() {
            return Err(ClientError::Incompatible);
        }
        loop {
            let frames = env
                .call_method(native.audio.as_obj(), "getPlaybackHeadPosition", "()I", &[])
                .and_then(|v| v.i())
                .map_err(|_| ClientError::Incompatible)? as u32;
            if frames as usize >= pcm.len() / 2 {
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
    })
    .await
}
/// Continuous stereo output on one AudioTrack. The worker owns the track, its focus
/// listener and the lease; focus loss ends the lease and nothing resumes it.
pub(super) async fn stream(
    lease: AudioLease,
    device: Option<String>,
    queue: Arc<Mutex<PcmJitterQueue>>,
) -> Result<(), ClientError> {
    if !lease.active() {
        return Err(ClientError::StaleContext);
    }
    let native = open(
        false,
        STREAM_RATE,
        STREAM_CHANNELS,
        device,
        Arc::downgrade(&lease.alive),
    )
    .await?;
    std::thread::Builder::new()
        .name("kanto-audio-stream".into())
        .spawn(move || run_stream(native, lease, queue))
        .map(|_| ())
        .map_err(|_| ClientError::Incompatible)
}
fn run_stream(native: NativeAudio, lease: AudioLease, queue: Arc<Mutex<PcmJitterQueue>>) {
    // Any failure or focus loss ends the lease. The output is released before the lease,
    // so the owner cannot claim playback while the track is still open.
    let _ = write_queue(&native, &lease, &queue);
    lease.stop();
    drop(native);
}
fn write_queue(
    native: &NativeAudio,
    lease: &AudioLease,
    queue: &Mutex<PcmJitterQueue>,
) -> Result<(), ClientError> {
    let mut env = native
        .vm
        .attach_current_thread()
        .map_err(|_| ClientError::Incompatible)?;
    env.call_method(native.audio.as_obj(), "play", "()V", &[])
        .map_err(|_| ClientError::Incompatible)?;
    // One bounded JNI array serves every write on this long-lived attached thread.
    // Allocating per write would keep local references alive until the thread detaches.
    let array = env
        .new_byte_array(STREAM_CHUNK_BYTES as i32)
        .map_err(|_| ClientError::Incompatible)?;
    let mut epoch = 0;
    while lease.active() {
        if !env
            .call_method(native.activity.as_obj(), "hasWindowFocus", "()Z", &[])
            .and_then(|v| v.z())
            .map_err(|_| ClientError::Incompatible)?
        {
            return Err(ClientError::StaleContext);
        }
        let Some((current, chunk)) = next_chunk(queue) else {
            return Err(ClientError::Incompatible);
        };
        if current != epoch {
            // Audio already inside the track predates the flush; drop it before new audio.
            for method in ["pause", "flush", "play"] {
                env.call_method(native.audio.as_obj(), method, "()V", &[])
                    .map_err(|_| ClientError::Incompatible)?;
            }
            epoch = current;
        }
        if chunk.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            continue;
        }
        let mut offset = 0usize;
        while offset < chunk.len() && lease.active() {
            let part: Vec<i8> = chunk[offset..].iter().map(|byte| *byte as i8).collect();
            env.set_byte_array_region(&array, 0, &part)
                .map_err(|_| ClientError::Incompatible)?;
            let count = env
                .call_method(
                    native.audio.as_obj(),
                    "write",
                    "([BIII)I",
                    &[
                        (&array).into(),
                        0.into(),
                        (part.len() as i32).into(),
                        1.into(),
                    ],
                )
                .and_then(|v| v.i())
                .map_err(|_| ClientError::Incompatible)?;
            if count < 0 || count as usize > part.len() || count % (FRAME_BYTES as i32) != 0 {
                return Err(ClientError::Incompatible);
            }
            if count == 0 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            offset += count as usize;
        }
    }
    Ok(())
}
