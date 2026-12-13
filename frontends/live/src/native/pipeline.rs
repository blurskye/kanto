//! Decodes the live picture on its own thread, so reading the stream never waits on
//! decoding or drawing. Parts decode in order, since later pictures refer to earlier ones,
//! and only the newest picture is handed out and kept: a viewer that draws less often than
//! pictures arrive skips straight to the latest.
//!
//! A decoder slower than the stream never stops the picture: whenever the viewer is ready
//! for a picture (it took the last one) the next decoded one goes to it, however many
//! parts wait behind it. Parts never wait behind a newer key picture: once one is queued,
//! the parts before it are dropped undecoded. And when parts wait longer to decode than a
//! new key picture takes to arrive and decode, the viewer asks for one, so the backlog is
//! skipped instead of worked through.

use crate::{
    stats::Stats,
    stream::{KeyArrival, Stream},
};
use kanto_contracts::browser::{
    BrowserStreamEvent, BrowserVideoPart, BrowserVideoScroll, BrowserVideoTiming,
};
use kanto_video::{Decoder, DecoderKind, Output, Picture};
use std::sync::{
    atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering},
    mpsc, Arc, Mutex, MutexGuard, PoisonError,
};

pub use crate::stream::MAX_BACKLOG;
/// Shown pictures kept for the decoder to reuse.
const SPARE_PICTURES: usize = 3;

/// One picture ready to show, with what the stream said about it.
pub struct LiveFrame {
    pub picture: Picture,
    pub scroll: Option<BrowserVideoScroll>,
    pub timing: Option<BrowserVideoTiming>,
    /// On the pipeline's clock: when its part arrived, started decoding and was decoded.
    pub received: u64,
    pub decode_started: u64,
    pub decoded: u64,
    /// Pictures decoded since the last one taken that will never be shown.
    pub skipped: u32,
}

enum Job {
    Part {
        /// The part's place in the stream, counted from 0 by [`Pipeline::push`].
        number: u64,
        part: BrowserVideoPart,
        data: String,
        show: bool,
        scroll: Option<BrowserVideoScroll>,
        timing: Option<BrowserVideoTiming>,
        received: u64,
    },
    Gap,
    /// Decode on the best decoder for this output from the next key picture.
    Reopen(Output),
}

type NativeStream = Stream<dyn Decoder<Picture = Picture> + Send>;

#[derive(Default)]
struct Slot {
    /// The newest decoded picture nobody has taken yet.
    frame: Mutex<Option<LiveFrame>>,
    /// Shown pictures given back, for the decoding thread to hand to its decoder.
    spare: Mutex<Vec<Picture>>,
    /// Jobs sent and not yet decoded, and how many of them are shown pictures.
    queued: AtomicUsize,
    queued_shown: AtomicUsize,
    /// Parts pushed so far: the next part's number.
    pushed: AtomicU64,
    /// Start of the latest independently decodable run, even while older jobs drain.
    latest_key: AtomicU64,
    /// Pictures numbered below this are not decoded: a key picture is queued after them,
    /// or the backlog overflowed.
    stale_before: AtomicU64,
    /// Pictures decoded but not handed out, as a newer one waited and the viewer had not
    /// taken the last; handed out but replaced before the viewer took them; and dropped
    /// undecoded.
    withheld: AtomicU64,
    replaced: AtomicU64,
    stale: AtomicU64,
    /// Pictures skipped since the last one taken.
    skipped: AtomicU32,
    /// Pictures skipped and taken since the start.
    dropped: AtomicU64,
    shown: AtomicU64,
    /// The stream's own counts after its latest part.
    stats: Mutex<Stats>,
}

impl Slot {
    fn recycle(&self, picture: Picture) {
        // A picture still on the GPU only holds one of the decoder's surfaces: letting it
        // go hands that back at once.
        if !picture.reusable() {
            return;
        }
        let mut spare = lock(&self.spare);
        if spare.len() < SPARE_PICTURES {
            spare.push(picture);
        }
    }

    fn skip(&self) {
        self.skipped.fetch_add(1, Ordering::SeqCst);
        self.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

/// Decodes on its own thread with [`kanto_video::open`]; newest picture wins.
pub struct Pipeline {
    jobs: mpsc::Sender<Job>,
    slot: Arc<Slot>,
    clock: fn() -> u64,
}

impl Pipeline {
    /// Starts the decoding thread with the best decoder this system has for `output`.
    /// `ready` runs on that thread when a picture lands in an empty slot; the viewer then
    /// takes it with [`Pipeline::take`]. `want_key` runs there too, at most every 500 ms,
    /// when the decoder needs a key picture it won't get by itself (a fallback, a broken
    /// unit): ask the runtime for one. `clock` stamps arrivals and decodes in microseconds.
    /// None when no decoder starts.
    pub fn start(
        output: Output,
        clock: fn() -> u64,
        ready: impl Fn() + Send + 'static,
        want_key: impl Fn() + Send + 'static,
    ) -> Option<Pipeline> {
        let (started, confirm) = mpsc::channel();
        let pipeline = Self::launch(output, clock, ready, want_key, Some(started))?;
        confirm.recv().ok()?;
        Some(pipeline)
    }

    /// Desktop may draw the engine's surfaces directly. Return without waiting
    /// for GPU initialization and open a decoder only if a video picture arrives.
    /// `None` here means the worker itself could not start.
    pub fn on_demand(
        output: Output,
        clock: fn() -> u64,
        ready: impl Fn() + Send + 'static,
        want_key: impl Fn() + Send + 'static,
    ) -> Option<Pipeline> {
        Self::launch(output, clock, ready, want_key, None)
    }

    fn launch(
        mut output: Output,
        clock: fn() -> u64,
        ready: impl Fn() + Send + 'static,
        want_key: impl Fn() + Send + 'static,
        started: Option<mpsc::Sender<()>>,
    ) -> Option<Pipeline> {
        let (jobs, inbox) = mpsc::channel::<Job>();
        let slot = Arc::new(Slot::default());
        let shared = slot.clone();
        std::thread::Builder::new()
            .name("browser-video".into())
            .spawn(move || {
                let first = if started.is_some() {
                    [None, None]
                } else {
                    let Some(first) = wait_for_video(&inbox, &shared, &mut output) else {
                        return;
                    };
                    first
                };
                let Some(decoder) = kanto_video::open(output) else {
                    tracing::warn!("no decoder available for the live browser picture");
                    return;
                };
                let mut stream: NativeStream = Stream::new(decoder);
                *lock(&shared.stats) = stream.stats();
                if let Some(started) = started {
                    let _ = started.send(());
                }
                let jobs = first.into_iter().flatten().chain(inbox);
                decode_loop(&mut stream, jobs, &shared, clock, &ready, &want_key);
            })
            .ok()?;
        Some(Self { jobs, slot, clock })
    }

    /// Queues a video part or a gap; other events return false. Never waits: base64
    /// decodes on the decoding thread.
    pub fn push(&self, event: BrowserStreamEvent) -> bool {
        match event {
            BrowserStreamEvent::Video {
                part,
                hidden,
                data,
                scroll,
                timing,
                ..
            } => {
                let number = self.slot.pushed.fetch_add(1, Ordering::SeqCst);
                if part == BrowserVideoPart::Key {
                    // Nothing before a key picture is needed to decode it or what follows.
                    self.slot.latest_key.store(number, Ordering::SeqCst);
                    self.slot.stale_before.fetch_max(number, Ordering::SeqCst);
                } else if self.slot.queued.load(Ordering::SeqCst) >= MAX_BACKLOG
                    && number.saturating_sub(self.slot.latest_key.load(Ordering::SeqCst))
                        >= MAX_BACKLOG as u64
                {
                    // Jobs before the latest key still occupy the channel, but cannot
                    // make its first few deltas overflow the new run.
                    self.slot.stale_before.fetch_max(number, Ordering::SeqCst);
                }
                // A configuration is never a picture to show.
                let show = !hidden && part != BrowserVideoPart::Config;
                let job = Job::Part {
                    number,
                    part,
                    data,
                    show,
                    scroll,
                    timing,
                    received: (self.clock)(),
                };
                self.send(job, show);
                true
            }
            // Parts were lost on the way: later pictures wait for the next key picture.
            BrowserStreamEvent::Gap { .. } => {
                self.send(Job::Gap, false);
                true
            }
            _ => false,
        }
    }

    fn send(&self, job: Job, show: bool) {
        self.slot.queued.fetch_add(1, Ordering::SeqCst);
        if show {
            self.slot.queued_shown.fetch_add(1, Ordering::SeqCst);
        }
        if self.jobs.send(job).is_err() {
            self.slot.queued.fetch_sub(1, Ordering::SeqCst);
            if show {
                self.slot.queued_shown.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }

    /// The newest picture, once.
    pub fn take(&self) -> Option<LiveFrame> {
        let mut frame = lock(&self.slot.frame).take()?;
        frame.skipped += self.slot.skipped.swap(0, Ordering::SeqCst);
        self.slot.shown.fetch_add(1, Ordering::SeqCst);
        Some(frame)
    }

    /// Gives a shown picture back, so its memory can hold a later one.
    pub fn recycle(&self, picture: Picture) {
        self.slot.recycle(picture);
    }

    /// Restarts decoding on the best decoder for `output`, from the next key picture (asked
    /// for through `want_key`), as when the window failed to draw pictures the way they
    /// come now; `why` is logged. The old decoder stays when no decoder starts for `output`.
    pub fn reopen(&self, output: Output, why: &str) {
        tracing::info!("the live picture's decoder restarts: {why}");
        self.send(Job::Reopen(output), false);
    }

    /// Parts queued and not yet decoded.
    pub fn backlog(&self) -> usize {
        self.slot.queued.load(Ordering::SeqCst)
    }

    /// The decoder running now.
    pub fn decoder(&self) -> Option<DecoderKind> {
        lock(&self.slot.stats).decoder
    }

    pub fn stats(&self) -> Stats {
        let mut stats = *lock(&self.slot.stats);
        stats.shown = self.slot.shown.load(Ordering::SeqCst);
        stats.skipped += self.slot.dropped.load(Ordering::SeqCst);
        stats.withheld = self.slot.withheld.load(Ordering::SeqCst);
        stats.replaced = self.slot.replaced.load(Ordering::SeqCst);
        stats.stale = self.slot.stale.load(Ordering::SeqCst);
        stats
    }
}

/// A local viewer can receive configuration updates indefinitely while other
/// viewers watch video. Keep only the last one and the actual window target.
/// No references exist yet, so gaps before the first picture need no recovery.
fn wait_for_video(
    inbox: &mpsc::Receiver<Job>,
    slot: &Slot,
    output: &mut Output,
) -> Option<[Option<Job>; 2]> {
    let mut config = None;
    for job in inbox {
        match job {
            Job::Reopen(next) => *output = next,
            Job::Gap => {}
            Job::Part {
                part: BrowserVideoPart::Config,
                ..
            } => {
                if config.replace(job).is_none() {
                    continue;
                }
            }
            Job::Part { .. } => return Some([config, Some(job)]),
        }
        slot.queued.fetch_sub(1, Ordering::SeqCst);
    }
    None
}

fn decode_loop(
    stream: &mut NativeStream,
    inbox: impl IntoIterator<Item = Job>,
    slot: &Slot,
    clock: fn() -> u64,
    ready: &dyn Fn(),
    want_key: &dyn Fn(),
) {
    let mut resync = KeyArrival::default();
    for job in inbox {
        let spare = std::mem::take(&mut *lock(&slot.spare));
        for picture in spare {
            stream.recycle(picture);
        }
        let (number, part, data, show, scroll, timing, received) = match job {
            Job::Part {
                number,
                part,
                data,
                show,
                scroll,
                timing,
                received,
            } => (number, part, data, show, scroll, timing, received),
            Job::Gap => {
                stream.gap();
                slot.queued.fetch_sub(1, Ordering::SeqCst);
                continue;
            }
            Job::Reopen(output) => {
                slot.queued.fetch_sub(1, Ordering::SeqCst);
                match kanto_video::open(output) {
                    Some(decoder) => {
                        let now = clock();
                        let ask = stream.replace_decoder(decoder, now);
                        *lock(&slot.stats) = stream.stats();
                        if ask {
                            resync.asked(now);
                            want_key();
                        }
                    }
                    None => tracing::warn!(
                        "no decoder starts for the live picture's next way to the window; the current one stays"
                    ),
                }
                continue;
            }
        };
        let newer = show && slot.queued_shown.fetch_sub(1, Ordering::SeqCst) > 1;
        // Skip pictures superseded by a key or discarded on overflow.
        if part != BrowserVideoPart::Config && number < slot.stale_before.load(Ordering::SeqCst) {
            drop(data);
            slot.queued.fetch_sub(1, Ordering::SeqCst);
            slot.stale.fetch_add(1, Ordering::SeqCst);
            if show {
                slot.skip();
            }
            // Losing a reference in the latest run requires a new key. Older runs
            // already have a replacement queued. Stream rate-limits repeat requests.
            if number >= slot.latest_key.load(Ordering::SeqCst) {
                let now = clock();
                if stream.lost(now) {
                    resync.asked(now);
                    want_key();
                }
            }
            continue;
        }
        let started = clock();
        if part != BrowserVideoPart::Config && resync.worth_it(started.saturating_sub(received)) {
            // Decoding goes on meanwhile; the key picture, once queued, drops the rest.
            if stream.ask_key(started) {
                resync.asked(started);
                want_key();
            }
        }
        // A shown picture with a newer one already waiting behind it is decoded, for the
        // pictures that refer to it, and handed out only when the viewer took the last one:
        // a decoder that cannot keep up still hands the viewer every picture it can show.
        let viewer_waits = lock(&slot.frame).is_none();
        let hand_out = show && (!newer || viewer_waits);
        let step = stream.part(part, &data, hand_out, started);
        drop(data);
        slot.queued.fetch_sub(1, Ordering::SeqCst);
        let decoded = clock();
        if step.decoded && part == BrowserVideoPart::Key {
            resync.keyed(decoded);
        }
        if show && !hand_out && step.decoded {
            slot.withheld.fetch_add(1, Ordering::SeqCst);
            slot.skip();
        }
        *lock(&slot.stats) = stream.stats();
        if step.want_key {
            resync.asked(started);
            want_key();
        }
        let Some(picture) = step.picture else {
            continue;
        };
        let frame = LiveFrame {
            picture,
            scroll,
            timing,
            received,
            decode_started: started,
            decoded,
            skipped: 0,
        };
        let replaced = lock(&slot.frame).replace(frame);
        match replaced {
            // Nobody took it in time: the newer picture replaces it unseen.
            Some(old) => {
                slot.replaced.fetch_add(1, Ordering::SeqCst);
                slot.skip();
                stream.recycle(old.picture);
            }
            None => ready(),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use kanto_video::{AccessUnit, Copies, DecodeError, StreamConfig};
    use std::sync::atomic::AtomicU64;

    /// A decoder that takes 20 ms of the test clock per picture and notes each unit.
    struct Slow {
        clock: &'static AtomicU64,
        units: Arc<Mutex<Vec<bool>>>,
    }

    impl Decoder for Slow {
        type Picture = Picture;

        fn kind(&self) -> DecoderKind {
            DecoderKind::new("slow", false, Copies::PLANES)
        }

        fn configure(&mut self, _: &StreamConfig) -> Result<(), DecodeError> {
            Ok(())
        }

        fn decode(
            &mut self,
            unit: &AccessUnit<'_>,
            want: bool,
        ) -> Result<Option<Picture>, DecodeError> {
            self.clock.fetch_add(20_000, Ordering::SeqCst);
            lock(&self.units).push(unit.key);
            Ok(want.then(|| bgra(1)))
        }
    }

    /// One SPS and one PPS, four-byte lengths, as base64.
    const RECORD: &str = "AWQAH//hAAJnZAEAAWg=";
    const UNIT: &str = "AAAAAWU=";

    /// A pipeline whose jobs queue without a thread, decoded later by `decode_loop` on
    /// `clock`, so the whole backlog is there before decoding starts.
    fn queued(clock: fn() -> u64) -> (Pipeline, mpsc::Receiver<Job>) {
        let (jobs, inbox) = mpsc::channel();
        let pipeline = Pipeline {
            jobs,
            slot: Arc::default(),
            clock,
        };
        (pipeline, inbox)
    }

    #[test]
    fn a_decoder_slower_than_the_stream_hands_the_viewer_a_picture_each_time_it_is_ready() {
        static CLOCK: AtomicU64 = AtomicU64::new(0);
        fn clock() -> u64 {
            CLOCK.load(Ordering::SeqCst)
        }
        let (pipeline, inbox) = queued(clock);
        pipeline.push(video(BrowserVideoPart::Config, RECORD));
        pipeline.push(video(BrowserVideoPart::Key, UNIT));
        for _ in 0..10 {
            pipeline.push(video(BrowserVideoPart::Delta, UNIT));
        }
        let slot = pipeline.slot.clone();
        drop(pipeline);
        let units = Arc::default();
        let mut stream: NativeStream = Stream::new(Box::new(Slow {
            clock: &CLOCK,
            units: Arc::clone(&units),
        }));
        // The viewer takes each picture as soon as it is told one is there.
        let shown = std::cell::RefCell::new(Vec::new());
        decode_loop(
            &mut stream,
            &inbox,
            &slot,
            clock,
            &|| {
                shown
                    .borrow_mut()
                    .push(lock(&slot.frame).take().unwrap().decoded)
            },
            &|| panic!("nothing here needs a new key picture"),
        );
        // Every picture shows while the rest still wait: none is held back for the queue
        // to empty.
        let expected: Vec<u64> = (1..=11).map(|n| n * 20_000).collect();
        assert_eq!(shown.into_inner(), expected);
        assert_eq!(slot.withheld.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_viewer_still_drawing_gets_only_the_newest_picture() {
        static CLOCK: AtomicU64 = AtomicU64::new(0);
        fn clock() -> u64 {
            CLOCK.load(Ordering::SeqCst)
        }
        let (pipeline, inbox) = queued(clock);
        pipeline.push(video(BrowserVideoPart::Config, RECORD));
        pipeline.push(video(BrowserVideoPart::Key, UNIT));
        for _ in 0..4 {
            pipeline.push(video(BrowserVideoPart::Delta, UNIT));
        }
        let slot = pipeline.slot.clone();
        drop(pipeline);
        let mut stream: NativeStream = Stream::new(Box::new(Slow {
            clock: &CLOCK,
            units: Arc::default(),
        }));
        // The viewer takes nothing: the first picture waits in the slot, the middle ones
        // decode without being handed out, and the newest replaces the first.
        decode_loop(&mut stream, &inbox, &slot, clock, &|| {}, &|| {});
        assert_eq!(
            lock(&slot.frame).as_ref().map(|frame| frame.decoded),
            Some(100_000)
        );
        assert_eq!(slot.withheld.load(Ordering::SeqCst), 3);
        assert_eq!(slot.replaced.load(Ordering::SeqCst), 1);
        assert_eq!(stream.stats().decoded, 5);
    }

    #[test]
    fn parts_queued_before_a_key_picture_are_dropped_undecoded() {
        static CLOCK: AtomicU64 = AtomicU64::new(0);
        fn clock() -> u64 {
            CLOCK.load(Ordering::SeqCst)
        }
        let (pipeline, inbox) = queued(clock);
        pipeline.push(video(BrowserVideoPart::Config, RECORD));
        pipeline.push(video(BrowserVideoPart::Key, UNIT));
        for _ in 0..3 {
            pipeline.push(video(BrowserVideoPart::Delta, UNIT));
        }
        pipeline.push(video(BrowserVideoPart::Key, UNIT));
        pipeline.push(video(BrowserVideoPart::Delta, UNIT));
        let slot = pipeline.slot.clone();
        drop(pipeline);
        let units = Arc::default();
        let mut stream: NativeStream = Stream::new(Box::new(Slow {
            clock: &CLOCK,
            units: Arc::clone(&units),
        }));
        decode_loop(&mut stream, &inbox, &slot, clock, &|| {}, &|| {
            panic!("the queued key picture is the new start")
        });
        assert_eq!(*lock(&units), [true, false]);
        assert_eq!(slot.stale.load(Ordering::SeqCst), 4);
        assert_eq!(slot.queued.load(Ordering::SeqCst), 0);
        assert_eq!(slot.queued_shown.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn an_overflowing_backlog_is_dropped_and_a_key_picture_asked_for_without_holding_back() {
        static CLOCK: AtomicU64 = AtomicU64::new(0);
        fn clock() -> u64 {
            CLOCK.load(Ordering::SeqCst)
        }
        let (pipeline, inbox) = queued(clock);
        pipeline.push(video(BrowserVideoPart::Config, RECORD));
        pipeline.push(video(BrowserVideoPart::Key, UNIT));
        for _ in 0..MAX_BACKLOG + 5 {
            pipeline.push(video(BrowserVideoPart::Delta, UNIT));
        }
        let slot = pipeline.slot.clone();
        drop(pipeline);
        let units = Arc::default();
        let mut stream: NativeStream = Stream::new(Box::new(Slow {
            clock: &CLOCK,
            units: Arc::clone(&units),
        }));
        let asked = std::cell::Cell::new(0);
        decode_loop(&mut stream, &inbox, &slot, clock, &|| {}, &|| {
            asked.set(asked.get() + 1)
        });
        // Each part pushed onto a full backlog drops the ones before it; what follows
        // waits for the key picture asked for once.
        assert!(lock(&units).is_empty());
        assert_eq!(asked.get(), 1);
        assert_eq!(slot.stale.load(Ordering::SeqCst), MAX_BACKLOG as u64 + 5);
        assert_eq!(slot.queued.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_key_and_its_deltas_survive_while_an_overflowed_backlog_drains() {
        static CLOCK: AtomicU64 = AtomicU64::new(0);
        let (pipeline, inbox) = queued(|| CLOCK.load(Ordering::SeqCst));
        pipeline.push(video(BrowserVideoPart::Config, RECORD));
        pipeline.push(video(BrowserVideoPart::Key, UNIT));
        for _ in 0..MAX_BACKLOG {
            pipeline.push(video(BrowserVideoPart::Delta, UNIT));
        }
        // Recovery arrives before the decoder has drained even one obsolete job.
        pipeline.push(video(BrowserVideoPart::Key, UNIT));
        pipeline.push(video(BrowserVideoPart::Delta, UNIT));
        pipeline.push(video(BrowserVideoPart::Delta, UNIT));
        let slot = pipeline.slot.clone();
        drop(pipeline);

        let units = Arc::default();
        let mut stream: NativeStream = Stream::new(Box::new(Slow {
            clock: &CLOCK,
            units: Arc::clone(&units),
        }));
        decode_loop(
            &mut stream,
            &inbox,
            &slot,
            || CLOCK.load(Ordering::SeqCst),
            &|| {},
            &|| panic!("a recovery key is already queued"),
        );
        assert_eq!(*lock(&units), [true, false, false]);
        assert_eq!(lock(&slot.frame).as_ref().unwrap().decoded, 60_000);
        assert_eq!(slot.stale.load(Ordering::SeqCst), MAX_BACKLOG as u64 + 1);
        assert_eq!(slot.queued.load(Ordering::SeqCst), 0);
        assert_eq!(slot.queued_shown.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_key_picture_is_worth_asking_for_once_parts_wait_longer_than_one_takes_to_come() {
        let mut resync = KeyArrival::default();
        // Unmeasured: never asked on a guess.
        assert!(!resync.worth_it(10_000_000));
        resync.asked(1_000);
        resync.asked(2_000);
        resync.keyed(81_000);
        assert!(!resync.worth_it(80_000));
        assert!(resync.worth_it(80_001));
        // A key picture nobody asked for measures nothing.
        resync.keyed(500_000);
        assert!(resync.worth_it(80_001));
    }

    fn bgra(width: u32) -> Picture {
        Picture::Bgra {
            width,
            height: 1,
            pixels: vec![0; 4 * width as usize],
        }
    }

    fn frame(width: u32) -> LiveFrame {
        LiveFrame {
            picture: bgra(width),
            scroll: None,
            timing: None,
            received: 0,
            decode_started: 0,
            decoded: 0,
            skipped: 0,
        }
    }

    #[test]
    fn the_slot_keeps_only_the_newest_picture_and_counts_the_rest() {
        let slot = Slot::default();
        assert!(lock(&slot.frame).replace(frame(1)).is_none());
        let old = lock(&slot.frame).replace(frame(2));
        assert_eq!(old.map(|old| old.picture.size().0), Some(1));
        assert_eq!(
            lock(&slot.frame).take().map(|frame| frame.picture.size().0),
            Some(2)
        );
        for width in 0..5 {
            slot.recycle(bgra(width + 1));
        }
        assert_eq!(lock(&slot.spare).len(), SPARE_PICTURES);
        slot.skip();
        slot.skip();
        assert_eq!(slot.skipped.load(Ordering::SeqCst), 2);
        assert_eq!(slot.dropped.load(Ordering::SeqCst), 2);
    }

    fn clock() -> u64 {
        static START: std::sync::LazyLock<std::time::Instant> =
            std::sync::LazyLock::new(std::time::Instant::now);
        u64::try_from(START.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    fn video(part: BrowserVideoPart, data: &str) -> BrowserStreamEvent {
        BrowserStreamEvent::Video {
            width: 64,
            height: 64,
            part,
            hidden: false,
            data: data.into(),
            scroll: None,
            timing: None,
            encoder: None,
        }
    }

    #[test]
    fn local_viewer_keeps_the_latest_config_for_the_first_video_picture() {
        static CLOCK: AtomicU64 = AtomicU64::new(0);
        let (pipeline, inbox) = queued(clock);
        pipeline.push(video(BrowserVideoPart::Config, "obsolete"));
        pipeline.push(BrowserStreamEvent::Gap { missed: 5 });
        pipeline.reopen(Output::Bgra, "window appeared");
        pipeline.push(video(BrowserVideoPart::Config, RECORD));
        pipeline.push(video(BrowserVideoPart::Key, UNIT));
        pipeline.push(video(BrowserVideoPart::Delta, UNIT));
        let mut output = Output::Native(Default::default());
        let first = wait_for_video(&inbox, &pipeline.slot, &mut output).unwrap();
        assert!(matches!(output, Output::Bgra));
        assert_eq!(pipeline.backlog(), 3);
        let slot = pipeline.slot.clone();
        drop(pipeline);
        let units = Arc::default();
        let mut stream: NativeStream = Stream::new(Box::new(Slow {
            clock: &CLOCK,
            units: Arc::clone(&units),
        }));
        decode_loop(
            &mut stream,
            first.into_iter().flatten().chain(inbox),
            &slot,
            clock,
            &|| {},
            &|| panic!("the first fallback key must be usable"),
        );
        assert_eq!(*lock(&units), [true, false]);
        assert_eq!(slot.queued.load(Ordering::SeqCst), 0);
        assert_eq!(slot.queued_shown.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_stream_the_decoder_cannot_start_asks_for_a_key_picture_on_the_decoding_thread() {
        let (asked, wanted) = mpsc::channel();
        let pipeline = Pipeline::start(
            Output::Bgra,
            clock,
            || {},
            move || {
                let _ = asked.send(std::thread::current().name().map(str::to_owned));
            },
        )
        .expect("the software decoder starts");
        assert!(pipeline.decoder().is_some());
        // Not an avcC record: nothing can decode until the runtime starts the stream again.
        assert!(pipeline.push(video(BrowserVideoPart::Config, "AQID")));
        assert!(pipeline.push(video(BrowserVideoPart::Delta, "AAAAAQ==")));
        assert!(pipeline.push(BrowserStreamEvent::Gap { missed: 1 }));
        let thread = wanted.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(thread.as_deref(), Some("browser-video"));
        assert!(!pipeline.push(BrowserStreamEvent::Sound {
            data: String::new()
        }));
        // The parts drain without a picture; the request is not repeated within 500 ms.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while pipeline.backlog() > 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(pipeline.backlog(), 0);
        assert!(pipeline.take().is_none());
        let stats = pipeline.stats();
        assert_eq!((stats.received, stats.decoded, stats.shown), (2, 0, 0));
        assert_eq!((stats.skipped, stats.key_requests), (1, 1));
        assert!(wanted.try_recv().is_err());
    }
}
