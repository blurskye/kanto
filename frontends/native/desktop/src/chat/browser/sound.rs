//! Core Audio and WASAPI output. Convert on the speaker thread; the real-time
//! callback only pops preallocated stereo frames and writes the device buffer.
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SampleFormat, SizedSample,
};
use crossbeam_queue::ArrayQueue;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError},
        Arc,
    },
    time::{Duration, Instant},
};

const SOURCE_HZ: u32 = 48_000;
const BUFFER_MS: u32 = 80;
type Stereo = [f32; 2];

struct Playback {
    _stream: cpal::Stream,
    failed: Arc<AtomicBool>,
    frames: Arc<ArrayQueue<Stereo>>,
    converter: Converter,
}

pub(super) fn play_sound(parts: Receiver<Vec<u8>>) {
    let mut output: Option<Playback> = None;
    let mut retry = Instant::now();
    loop {
        let part = match parts.recv_timeout(Duration::from_secs(2)) {
            Ok(part) => part,
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                // A silent page should not keep the audio device awake.
                output = None;
                continue;
            }
        };
        if output
            .as_ref()
            .is_some_and(|o| o.failed.load(Ordering::Acquire))
        {
            output = None;
        }
        if output.is_none() && Instant::now() >= retry {
            output = Playback::open();
            if output.is_none() {
                retry = Instant::now() + Duration::from_secs(1);
            }
        }
        if let Some(output) = &mut output {
            output.converter.push(&part, &output.frames);
        }
    }
}

impl Playback {
    fn open() -> Option<Self> {
        let device = cpal::default_host().default_output_device()?;
        let format = device.default_output_config().ok()?;
        let config = format.config();
        let rate = config.sample_rate;
        if config.channels == 0 || !(8_000..=768_000).contains(&rate) {
            return None;
        }
        let frames = Arc::new(ArrayQueue::new((rate * BUFFER_MS / 1000) as usize));
        let failed = Arc::new(AtomicBool::new(false));
        let stream = match format.sample_format() {
            SampleFormat::F32 => stream::<f32>,
            SampleFormat::F64 => stream::<f64>,
            SampleFormat::I16 => stream::<i16>,
            SampleFormat::I24 => stream::<cpal::I24>,
            SampleFormat::I32 => stream::<i32>,
            SampleFormat::U16 => stream::<u16>,
            SampleFormat::U8 => stream::<u8>,
            _ => return None,
        }(&device, config, frames.clone(), failed.clone())?;
        stream.play().ok()?;
        Some(Self {
            _stream: stream,
            failed,
            frames,
            converter: Converter::new(rate),
        })
    }
}

fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    frames: Arc<ArrayQueue<Stereo>>,
    failed: Arc<AtomicBool>,
) -> Option<cpal::Stream> {
    device
        .build_output_stream(
            config,
            move |buffer: &mut [T], _| render(buffer, usize::from(config.channels), &frames),
            move |_| failed.store(true, Ordering::Release),
            Some(Duration::from_secs(1)),
        )
        .ok()
}

fn render<T: SizedSample + FromSample<f32>>(
    buffer: &mut [T],
    channels: usize,
    frames: &ArrayQueue<Stereo>,
) {
    buffer.fill(T::EQUILIBRIUM);
    for frame in buffer.chunks_exact_mut(channels) {
        let Some([left, right]) = frames.pop() else {
            break;
        };
        if channels == 1 {
            frame[0] = T::from_sample((left + right) * 0.5);
        } else {
            frame[0] = T::from_sample(left);
            frame[1] = T::from_sample(right);
        }
    }
}

/// Phase is integer so a non-48 kHz speaker keeps time across packet boundaries.
struct Converter {
    rate: u32,
    phase: u32,
    last: Option<Stereo>,
}

impl Converter {
    fn new(rate: u32) -> Self {
        Self {
            rate,
            phase: 0,
            last: None,
        }
    }

    fn push(&mut self, part: &[u8], frames: &ArrayQueue<Stereo>) {
        for sample in part.chunks_exact(4) {
            let current = [
                f32::from(i16::from_le_bytes([sample[0], sample[1]])) / 32768.,
                f32::from(i16::from_le_bytes([sample[2], sample[3]])) / 32768.,
            ];
            if self.rate == SOURCE_HZ {
                frames.force_push(current);
                continue;
            }
            let last = self.last.replace(current).unwrap_or(current);
            self.phase += self.rate;
            while self.phase >= SOURCE_HZ {
                self.phase -= SOURCE_HZ;
                let mix = self.phase as f32 / self.rate as f32;
                // Keep the latest audio after a stall rather than playing a backlog.
                frames.force_push(std::array::from_fn(|i| {
                    current[i] + (last[i] - current[i]) * mix
                }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_rates_keep_time_across_split_packets() {
        for rate in [44_100, 48_000, 96_000] {
            let frames = ArrayQueue::new(rate as usize + 1);
            let mut converter = Converter::new(rate);
            let audio = [0, 64, 0, 128].repeat(48_000);
            for packet in audio.chunks(977 * 4) {
                converter.push(packet, &frames);
            }
            assert_eq!(frames.len(), rate as usize);
            let mut stereo = [0i16; 4];
            render(&mut stereo, 2, &frames);
            assert_eq!(stereo, [16384, -32768, 16384, -32768]);
        }
    }

    #[test]
    fn delayed_output_skips_oldest_sound_and_silences_unused_channels() {
        let frames = ArrayQueue::new(2);
        Converter::new(48_000).push(&[0, 0, 0, 0, 0, 64, 0, 128, 0, 32, 0, 64], &frames);
        let mut surround = [1f32; 6];
        render(&mut surround, 6, &frames);
        assert_eq!(surround, [0.5, -1., 0., 0., 0., 0.]);
        let mut mono = [1f32; 2];
        render(&mut mono, 1, &frames);
        assert_eq!(mono, [0.375, 0.]);
    }
}
