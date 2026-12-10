//! Shows a runtime browser's live picture and sound and sends its input. The session
//! stream carries H.264 pictures, decoded with WebCodecs into a canvas under kanto-live's
//! stream rules, and raw sound, scheduled on an AudioContext; input goes over a WebRTC
//! data channel to the daemon, which also takes the decoder's requests for key pictures.
//! The web build has a receiver; other builds keep the picture stream. Dropping the
//! value closes the input connection.
use dioxus::prelude::MountedData;
use kanto_client::connection::ClientError;
use kanto_contracts::browser::{
    BrowserInput, BrowserVideoAnswer, BrowserVideoPart, BrowserVideoScroll, BrowserVideoTiming,
};

#[cfg(target_arch = "wasm32")]
pub(crate) use web::LiveVideo;

/// Whether this build can receive live video.
pub(crate) fn supported() -> bool {
    cfg!(target_arch = "wasm32")
}

pub(crate) fn device_scale_factor() -> f64 {
    #[cfg(target_arch = "wasm32")]
    if let Some(window) = web_sys::window() {
        return window.device_pixel_ratio().clamp(1.0, 4.0);
    }
    1.0
}

/// What a live connection reports to its viewer run.
pub(crate) enum VideoEvent {
    /// The first picture was drawn.
    Shown,
    WaitingForPicture,
    InputOpened,
    Closed,
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct LiveVideo(());

#[cfg(not(target_arch = "wasm32"))]
impl LiveVideo {
    pub(crate) async fn offer() -> Result<(Self, String), ClientError> {
        Err(ClientError::Incompatible)
    }
    pub(crate) async fn accept(&self, _answer: &BrowserVideoAnswer) -> Result<(), ClientError> {
        Err(ClientError::Incompatible)
    }
    pub(crate) fn attach(&self, _element: &MountedData) {}
    pub(crate) fn picture(
        &self,
        _part: BrowserVideoPart,
        _hidden: bool,
        _data: String,
        _scroll: Option<BrowserVideoScroll>,
        _timing: Option<BrowserVideoTiming>,
    ) {
    }
    pub(crate) fn layer(&self, _hidden: bool, _data: &str) {}
    pub(crate) fn sound(&self, _data: &str) {}
    pub(crate) fn gap(&self) {}
    pub(crate) fn reset_picture(&self) {}
    pub(crate) fn picture_shown(&self) -> bool {
        false
    }
    pub(crate) fn snapshot(&self) -> Option<String> {
        None
    }
    pub(crate) fn set_muted(&self, _muted: bool) {}
    pub(crate) fn resume_sound(&self) {}
    pub(crate) fn set_visible(&self, _visible: bool) {}
    pub(crate) fn input_open(&self) -> bool {
        false
    }
    pub(crate) fn send(&self, _input: BrowserInput) -> bool {
        false
    }
    pub(crate) fn point(&self, _client: (f64, f64), _clamp: bool) -> Option<(f64, f64)> {
        None
    }
    pub(crate) fn capture_pointer(&self, _pointer: i32) {}
    pub(crate) async fn next_event(&self) -> Option<VideoEvent> {
        None
    }
}

#[cfg(target_arch = "wasm32")]
mod layers;
#[cfg(any(target_arch = "wasm32", test))]
mod queue;

#[cfg(target_arch = "wasm32")]
mod web {
    use super::{
        queue::{Backlog, Latest},
        *,
    };
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use futures_channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
    use futures_util::StreamExt;
    use js_sys::{Array, Object, Reflect, Uint8Array};
    use kanto_client::browser_scroll::Scrolling;
    use kanto_contracts::browser::BrowserInputEvent;
    use kanto_live::{
        channel::{key_picture_message, send_input, InputTransport},
        input::{picture_point, Fit},
        stream::{KeyArrival, Stream},
        AccessUnit, Copies, DecodeError, Decoder, DecoderKind, StreamConfig,
    };
    use std::{
        cell::{Cell, RefCell},
        collections::HashMap,
        rc::{Rc, Weak},
    };
    use wasm_bindgen::{closure::Closure, prelude::wasm_bindgen, JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{
        AudioContext, AudioContextState, Event, GainNode, HtmlCanvasElement, RtcConfiguration,
        RtcDataChannel, RtcDataChannelState, RtcIceGatheringState, RtcPeerConnection,
        RtcPeerConnectionState, RtcSdpType, RtcSessionDescriptionInit,
    };

    /// Sound starts this far ahead of the audio clock, and audio scheduled further ahead
    /// than the limit is dropped, so sound never drifts behind the picture.
    const SOUND_LEAD: f64 = 0.04;
    const SOUND_LIMIT: f64 = 0.15;
    const SOUND_RATE: f32 = 48_000.0;
    // Keep enough units submitted to feed the codec, but hold the rest where a
    // new key can discard them without spending decoding time.
    const DECODE_IN_FLIGHT: usize = 8;
    const DECODE_RETRY_MS: i32 = 20;

    // WebCodecs, which web-sys offers only behind its unstable flag.
    #[wasm_bindgen]
    extern "C" {
        type VideoDecoder;
        #[wasm_bindgen(constructor, catch)]
        fn new(init: &Object) -> Result<VideoDecoder, JsValue>;
        #[wasm_bindgen(method, catch)]
        fn configure(this: &VideoDecoder, config: &Object) -> Result<(), JsValue>;
        #[wasm_bindgen(method, catch)]
        fn decode(this: &VideoDecoder, chunk: &EncodedVideoChunk) -> Result<(), JsValue>;
        #[wasm_bindgen(method, catch)]
        fn close(this: &VideoDecoder) -> Result<(), JsValue>;
        #[wasm_bindgen(method, getter)]
        fn state(this: &VideoDecoder) -> String;
    }

    #[wasm_bindgen]
    extern "C" {
        type EncodedVideoChunk;
        #[wasm_bindgen(constructor, catch)]
        fn new(init: &Object) -> Result<EncodedVideoChunk, JsValue>;
    }

    #[wasm_bindgen]
    extern "C" {
        type VideoFrame;
        #[wasm_bindgen(method, getter)]
        fn timestamp(this: &VideoFrame) -> f64;
        #[wasm_bindgen(method, getter, js_name = displayWidth)]
        fn display_width(this: &VideoFrame) -> u32;
        #[wasm_bindgen(method, getter, js_name = displayHeight)]
        fn display_height(this: &VideoFrame) -> u32;
        #[wasm_bindgen(method)]
        fn close(this: &VideoFrame);

        /// A canvas 2D context, for the `drawImage` overload that takes a VideoFrame.
        type Context2d;
        /// Draws a whole canvas at (dx, dy).
        #[wasm_bindgen(method, catch, js_name = drawImage)]
        fn draw_canvas(
            this: &Context2d,
            canvas: &HtmlCanvasElement,
            dx: f64,
            dy: f64,
        ) -> Result<(), JsValue>;
        #[wasm_bindgen(method, js_name = clearRect)]
        fn clear_rect(this: &Context2d, x: f64, y: f64, width: f64, height: f64);
        /// Draws the frame's rectangle at (sx, sy), sw x sh, into the one at (dx, dy).
        #[wasm_bindgen(method, catch, js_name = drawImage)]
        fn draw_frame_part(
            this: &Context2d,
            frame: &VideoFrame,
            sx: f64,
            sy: f64,
            sw: f64,
            sh: f64,
            dx: f64,
            dy: f64,
            dw: f64,
            dh: f64,
        ) -> Result<(), JsValue>;
    }

    fn now() -> f64 {
        web_sys::window()
            .and_then(|window| window.performance())
            .map_or(0.0, |performance| performance.now())
    }

    /// The page's clock in microseconds, for the live stream's key requests.
    fn clock() -> u64 {
        (now() * 1000.0) as u64
    }

    /// Latency checks only: the list a check puts at `globalThis.__kantoLiveTrace` before
    /// the page loads. The viewer notes there when each input left and when each live
    /// picture arrived, was decoded and drawn, in wall-clock microseconds.
    fn live_trace() -> Option<Array> {
        Reflect::get(&js_sys::global(), &JsValue::from_str("__kantoLiveTrace"))
            .ok()?
            .dyn_into::<Array>()
            .ok()
    }

    /// Wall-clock microseconds, the only clock the page shares with the machine.
    fn wall() -> u64 {
        web_sys::window()
            .and_then(|window| window.performance())
            .map_or(0, |performance| {
                ((performance.time_origin() + performance.now()) * 1000.0).round() as u64
            })
    }

    fn note(trace: &Array, entry: &serde_json::Value) {
        if let Ok(value) = js_sys::JSON::parse(&entry.to_string()) {
            trace.push(&value);
        }
    }

    /// The kind of a live input event, as the latency checks name it.
    fn input_kind(event: &BrowserInputEvent) -> &'static str {
        match event {
            BrowserInputEvent::Move { .. } => "move",
            BrowserInputEvent::Button { down: true, .. } => "press",
            BrowserInputEvent::Button { down: false, .. } => "release",
            BrowserInputEvent::Wheel { .. } => "wheel",
            BrowserInputEvent::Key { down: true, .. } => "key",
            BrowserInputEvent::Key { down: false, .. } => "key_up",
            BrowserInputEvent::Text { .. } => "text",
        }
    }

    /// A traced picture on its way to the canvas: the runtime's times and when it arrived.
    #[derive(Clone, Copy)]
    struct Traced {
        timing: BrowserVideoTiming,
        received: u64,
    }

    /// The input data channel, as the live core sends on it.
    struct InputLine<'a>(&'a RtcDataChannel);

    impl InputTransport for InputLine<'_> {
        fn is_open(&self) -> bool {
            self.0.ready_state() == RtcDataChannelState::Open
        }

        /// Messages go as text, as input always has.
        fn send_message(&self, message: &[u8]) -> bool {
            self.is_open()
                && std::str::from_utf8(message).is_ok_and(|text| self.0.send_with_str(text).is_ok())
        }
    }

    /// Asks the runtime for a key picture on the input channel.
    fn ask_key(input: &RtcDataChannel) -> bool {
        InputLine(input).send_message(&key_picture_message())
    }

    pub(crate) struct LiveVideo {
        input_peer: RtcPeerConnection,
        input: RtcDataChannel,
        events: RefCell<UnboundedReceiver<VideoEvent>>,
        _on_state: Closure<dyn FnMut(Event)>,
        _on_open: Closure<dyn FnMut(Event)>,
        _on_close: Closure<dyn FnMut(Event)>,
        screen: Rc<Screen>,
        receiver: Rc<VideoReceiver>,
        speaker: Speaker,
    }

    /// The canvas pictures are drawn in, shared with the decoder's output callback.
    struct Screen {
        canvas: RefCell<Option<(HtmlCanvasElement, Context2d)>>,
        ready: RefCell<Latest<ReadyPicture>>,
        /// The newest picture shown, kept open so a predicted wheel can draw it moved.
        frame: RefCell<Option<CanvasFrame>>,
        /// Wheel prediction: the canvas shows the page's rows from wherever the
        /// prediction has the page, and the real pictures take over without a jump.
        scroll: RefCell<Scrolling>,
        ticking: Cell<bool>,
        /// Itself, for the display-frame callback, which must not keep it alive.
        this: RefCell<std::rc::Weak<Screen>>,
        visible: Cell<bool>,
        shown: Cell<bool>,
        events: UnboundedSender<VideoEvent>,
        /// The canvas size and offset last set, so the style changes only when it must.
        placed: RefCell<[String; 4]>,
        /// The page as layers, when the runtime streams those instead of video, and
        /// whether the canvas shows them now.
        layers: RefCell<Option<super::layers::GlLayers>>,
        layered: Cell<bool>,
    }

    /// Dropping an unseen picture promptly returns the surface to the browser.
    struct CanvasFrame(VideoFrame);

    impl Drop for CanvasFrame {
        fn drop(&mut self) {
            self.0.close();
        }
    }

    struct ReadyPicture {
        frame: CanvasFrame,
        scroll: Option<BrowserVideoScroll>,
        traced: Option<Traced>,
        decoded: u64,
    }

    #[derive(Default)]
    struct Submission {
        hidden: bool,
        key: bool,
        scroll: Option<BrowserVideoScroll>,
        traced: Option<Traced>,
    }

    struct EncodedPart {
        data: String,
        received: u64,
        submission: Submission,
    }

    struct VideoReceiver {
        stream: RefCell<Stream<WebCodecs>>,
        backlog: RefCell<Backlog<EncodedPart>>,
        key_arrival: RefCell<KeyArrival>,
        scheduled: Cell<bool>,
        input: RtcDataChannel,
        screen: Rc<Screen>,
    }

    impl VideoReceiver {
        fn schedule(self: &Rc<Self>, delay_ms: i32) {
            if self.scheduled.replace(true) {
                return;
            }
            let receiver = Rc::downgrade(self);
            let run = Closure::once_into_js(move || {
                if let Some(receiver) = receiver.upgrade() {
                    receiver.scheduled.set(false);
                    receiver.pump();
                }
            });
            // A browser task lets decoder callbacks and animation frames run even if
            // the HTTP stream has another chunk ready on every microtask.
            if !web_sys::window().is_some_and(|window| {
                window
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        run.unchecked_ref(),
                        delay_ms,
                    )
                    .is_ok()
            }) {
                self.scheduled.set(false);
            }
        }

        fn pump(self: &Rc<Self>) {
            let mut backlog = self.backlog.borrow_mut();
            let mut stream = self.stream.borrow_mut();
            // A key already in hand can also unblock WebCodecs when every
            // submitted unit is still waiting for an output.
            let key_waits = matches!(backlog.first_picture(), Some((BrowserVideoPart::Key, _)));
            if backlog.take_restart()
                || (key_waits && stream.decoder_mut().pending.len() >= DECODE_IN_FLIGHT)
            {
                stream.gap();
                stream.decoder_mut().reset();
            }
            let now = clock();
            if backlog.needs_key() && stream.lost(now) {
                self.request_key(now);
            }
            while !backlog.is_empty() {
                let now = clock();
                if backlog.first_picture().is_some_and(|(kind, part)| {
                    kind == BrowserVideoPart::Delta
                        && self
                            .key_arrival
                            .borrow()
                            .worth_it(now.saturating_sub(part.received))
                }) && stream.ask_key(now)
                {
                    self.request_key(now);
                }
                if stream.decoder_mut().pending.len() >= DECODE_IN_FLIGHT {
                    // On a quiet page the in-flight decoder may not call back; still
                    // reevaluate a waiting unit's age without blocking the reader.
                    self.schedule(DECODE_RETRY_MS);
                    return;
                }
                let Some((part, encoded)) = backlog.pop() else {
                    return;
                };
                let show = !encoded.submission.hidden;
                stream.decoder_mut().next = encoded.submission;
                let step = stream.part(part, &encoded.data, show, now);
                if step.want_key {
                    self.request_key(now);
                }
                if part != BrowserVideoPart::Config && !step.decoded {
                    backlog.lose();
                }
            }
        }

        fn decoded(self: &Rc<Self>, frame: CanvasFrame) {
            let timestamp = frame.0.timestamp() as u64;
            let submission = self
                .stream
                .borrow_mut()
                .decoder_mut()
                .pending
                .remove(&timestamp);
            let Some(submission) = submission else {
                return;
            };
            if submission.key {
                self.key_arrival.borrow_mut().keyed(clock());
            }
            if !submission.hidden {
                let decoded = submission.traced.map_or(0, |_| wall());
                self.screen.ready.borrow_mut().offer(ReadyPicture {
                    frame,
                    scroll: submission.scroll,
                    traced: submission.traced,
                    decoded,
                });
                if self.screen.paint(now()) {
                    self.screen.next_tick();
                }
            }
            if !self.backlog.borrow().is_empty() {
                // The decoder just freed a slot. Its callback is already a browser
                // task, so refill now even if a full-queue retry timer is pending.
                self.pump();
            }
        }

        fn request_key(&self, now: u64) {
            if ask_key(&self.input) {
                self.key_arrival.borrow_mut().asked(now);
            }
        }

        fn failed(self: &Rc<Self>) {
            self.backlog.borrow_mut().lose();
            let now = clock();
            let mut stream = self.stream.borrow_mut();
            stream.decoder_mut().reset();
            if stream.lost(now) {
                self.request_key(now);
            }
        }

        fn reset(&self) {
            self.backlog.borrow_mut().reset();
            let mut stream = self.stream.borrow_mut();
            stream.gap();
            stream.decoder_mut().reset();
        }
    }

    /// WebCodecs as the live core's decoder. It hands each picture to the screen through
    /// its output callback, so `decode` never returns one.
    struct WebCodecs {
        decoder: Option<VideoDecoder>,
        /// The codec string and avcC record of the latest configuration.
        config: Option<(String, Uint8Array)>,
        timestamp: u64,
        next: Submission,
        /// Metadata for units that have been submitted but have not produced a picture.
        pending: HashMap<u64, Submission>,
        on_picture: Closure<dyn FnMut(VideoFrame)>,
        on_error: Closure<dyn FnMut(JsValue)>,
    }

    impl WebCodecs {
        fn close(&mut self) {
            if let Some(decoder) = self.decoder.take() {
                if decoder.state() != "closed" {
                    let _ = decoder.close();
                }
            }
        }

        /// Closes the decoder; the pictures it still owes are never drawn. The next key
        /// picture starts a new one.
        fn reset(&mut self) {
            self.close();
            self.pending.clear();
        }

        fn start(&self) -> Option<VideoDecoder> {
            let (codec, description) = self.config.as_ref()?;
            let decoder = VideoDecoder::new(&object(&[
                ("output", self.on_picture.as_ref()),
                ("error", self.on_error.as_ref()),
            ]))
            .ok()?;
            decoder
                .configure(&object(&[
                    ("codec", &JsValue::from_str(codec)),
                    ("description", description),
                    ("optimizeForLatency", &JsValue::TRUE),
                ]))
                .ok()?;
            Some(decoder)
        }
    }

    impl Decoder for WebCodecs {
        type Picture = ();

        fn kind(&self) -> DecoderKind {
            // The browser picks its hardware or software path and does not say which.
            DecoderKind {
                name: "webcodecs",
                hardware: false,
                zero_copy: false,
                copies: Copies::new("canvas", 1, 0, false),
            }
        }

        fn configure(&mut self, config: &StreamConfig) -> Result<(), DecodeError> {
            // An avcC record holds at least seven bytes.
            let record = &config.avcc;
            let codec = format!("avc1.{:02x}{:02x}{:02x}", record[1], record[2], record[3]);
            self.config = Some((codec, Uint8Array::from(record.as_slice())));
            self.reset();
            Ok(())
        }

        fn decode(&mut self, unit: &AccessUnit<'_>, want: bool) -> Result<Option<()>, DecodeError> {
            if self
                .decoder
                .as_ref()
                .is_some_and(|decoder| decoder.state() != "configured")
            {
                self.reset();
            }
            if self.decoder.is_none() {
                if !unit.key {
                    return Err(DecodeError::NeedKey);
                }
                let decoder = self.start().ok_or_else(|| {
                    DecodeError::Broken("WebCodecs refused the stream's configuration".into())
                })?;
                self.decoder = Some(decoder);
            }
            self.timestamp += 1;
            let timestamp = self.timestamp;
            let chunk = EncodedVideoChunk::new(&object(&[
                (
                    "type",
                    &JsValue::from_str(if unit.key { "key" } else { "delta" }),
                ),
                ("timestamp", &JsValue::from_f64(timestamp as f64)),
                ("data", &Uint8Array::from(unit.data)),
            ]));
            let decoded = match (chunk, self.decoder.as_ref()) {
                (Ok(chunk), Some(decoder)) => decoder.decode(&chunk).is_ok(),
                _ => false,
            };
            if !decoded {
                self.reset();
                return Err(DecodeError::NeedKey);
            }
            let mut submission = std::mem::take(&mut self.next);
            submission.hidden = !want;
            submission.key = unit.key;
            self.pending.insert(timestamp, submission);
            Ok(None)
        }
    }

    impl Drop for WebCodecs {
        fn drop(&mut self) {
            self.close();
        }
    }

    #[derive(Default)]
    struct Speaker {
        context: RefCell<Option<(AudioContext, GainNode)>>,
        next: Cell<f64>,
        muted: Cell<bool>,
    }

    fn failed(_: JsValue) -> ClientError {
        ClientError::Incompatible
    }

    fn object(fields: &[(&str, &JsValue)]) -> Object {
        let object = Object::new();
        for (name, value) in fields {
            let _ = Reflect::set(&object, &JsValue::from_str(name), value);
        }
        object
    }

    impl LiveVideo {
        /// The input peer and its complete ICE-gathered offer.
        pub(crate) async fn offer() -> Result<(Self, String), ClientError> {
            if !Reflect::has(&js_sys::global(), &JsValue::from_str("VideoDecoder")).unwrap_or(false)
            {
                return Err(ClientError::Incompatible);
            }
            let input_peer = RtcPeerConnection::new_with_configuration(&RtcConfiguration::new())
                .map_err(failed)?;
            let input = input_peer.create_data_channel("input");
            let (events_tx, events) = mpsc::unbounded();
            let watched = input_peer.clone();
            let closed = events_tx.clone();
            let on_state = Closure::<dyn FnMut(Event)>::new(move |_: Event| {
                if matches!(
                    watched.connection_state(),
                    RtcPeerConnectionState::Failed
                        | RtcPeerConnectionState::Disconnected
                        | RtcPeerConnectionState::Closed
                ) {
                    let _ = closed.unbounded_send(VideoEvent::Closed);
                }
            });
            input_peer.set_onconnectionstatechange(Some(on_state.as_ref().unchecked_ref()));
            let opened = events_tx.clone();
            let on_open = Closure::<dyn FnMut(Event)>::new(move |_: Event| {
                let _ = opened.unbounded_send(VideoEvent::InputOpened);
            });
            let closed = events_tx.clone();
            let on_close = Closure::<dyn FnMut(Event)>::new(move |_: Event| {
                let _ = closed.unbounded_send(VideoEvent::Closed);
            });
            input.set_onopen(Some(on_open.as_ref().unchecked_ref()));
            input.set_onclose(Some(on_close.as_ref().unchecked_ref()));
            let screen = Rc::new(Screen {
                canvas: RefCell::new(None),
                ready: RefCell::default(),
                frame: RefCell::new(None),
                scroll: RefCell::default(),
                ticking: Cell::new(false),
                this: RefCell::default(),
                visible: Cell::new(true),
                shown: Cell::new(false),
                events: events_tx,
                placed: RefCell::default(),
                layers: RefCell::new(None),
                layered: Cell::new(false),
            });
            *screen.this.borrow_mut() = Rc::downgrade(&screen);
            let receiver = Rc::new_cyclic(|receiver: &Weak<VideoReceiver>| {
                let ready = receiver.clone();
                let on_picture = Closure::<dyn FnMut(VideoFrame)>::new(move |frame: VideoFrame| {
                    let frame = CanvasFrame(frame);
                    if let Some(receiver) = ready.upgrade() {
                        receiver.decoded(frame);
                    }
                });
                let failed = receiver.clone();
                let on_error = Closure::<dyn FnMut(JsValue)>::new(move |_: JsValue| {
                    if let Some(receiver) = failed.upgrade() {
                        receiver.failed();
                    }
                });
                VideoReceiver {
                    stream: RefCell::new(Stream::new(Box::new(WebCodecs {
                        decoder: None,
                        config: None,
                        timestamp: 0,
                        next: Submission::default(),
                        pending: HashMap::new(),
                        on_picture,
                        on_error,
                    }))),
                    backlog: RefCell::default(),
                    key_arrival: RefCell::default(),
                    scheduled: Cell::new(false),
                    input: input.clone(),
                    screen: screen.clone(),
                }
            });
            let video = Self {
                input_peer,
                input,
                events: RefCell::new(events),
                _on_state: on_state,
                _on_open: on_open,
                _on_close: on_close,
                screen,
                receiver,
                speaker: Speaker::default(),
            };
            let input_offer = complete_offer(&video.input_peer).await?;
            Ok((video, input_offer))
        }

        pub(crate) async fn accept(&self, answer: &BrowserVideoAnswer) -> Result<(), ClientError> {
            let description = RtcSessionDescriptionInit::new(RtcSdpType::Answer);
            description.set_sdp(&answer.input_answer);
            JsFuture::from(self.input_peer.set_remote_description(&description))
                .await
                .map_err(failed)?;
            Ok(())
        }

        /// Draws pictures in `element`, a `canvas` element, and readies sound.
        pub(crate) fn attach(&self, element: &MountedData) {
            let Some(canvas) = element
                .downcast::<web_sys::Element>()
                .and_then(|element| element.dyn_ref::<HtmlCanvasElement>())
                .cloned()
            else {
                return;
            };
            let Some(context) = canvas.get_context("2d").ok().flatten() else {
                return;
            };
            *self.screen.canvas.borrow_mut() = Some((canvas, context.unchecked_into()));
            *self.screen.placed.borrow_mut() = Default::default();
            self.screen.next_tick();
            self.speaker.start();
        }

        /// Queues one part of the H.264 stream for the decoder. Hidden pictures
        /// still update its references but never go to the canvas.
        pub(crate) fn picture(
            &self,
            part: BrowserVideoPart,
            hidden: bool,
            data: String,
            scroll: Option<BrowserVideoScroll>,
            timing: Option<BrowserVideoTiming>,
        ) {
            let traced = timing
                .filter(|_| live_trace().is_some())
                .map(|timing| Traced {
                    timing,
                    received: wall(),
                });
            self.receiver.backlog.borrow_mut().push(
                part,
                EncodedPart {
                    data,
                    received: clock(),
                    submission: Submission {
                        hidden,
                        scroll,
                        traced,
                        key: false,
                    },
                },
            );
            self.receiver.schedule(0);
        }

        /// Pictures wait for the next key picture, which starts a new decoder.
        fn restart(&self) {
            self.receiver.reset();
            self.screen.abandon_pictures();
        }

        /// A missed event may have been a picture, so decoding waits for a key picture
        /// and layers wait for the engine's next full copy.
        pub(crate) fn gap(&self) {
            self.restart();
            if let Some(layers) = self.screen.layers.borrow_mut().as_mut() {
                layers.lost();
            }
        }

        /// One message of the page as layers. Hidden frames update the tiles; a shown
        /// one replaces the picture.
        pub(crate) fn layer(&self, hidden: bool, data: &str) {
            let screen = &self.screen;
            let mut slot = screen.layers.borrow_mut();
            if slot.is_none() {
                *slot = super::layers::GlLayers::new();
            }
            let Some(layers) = slot.as_mut() else {
                return;
            };
            let Ok(bytes) = STANDARD.decode(data) else {
                layers.lost();
                return;
            };
            if !layers.apply(&bytes, !hidden) {
                return;
            }
            let (scroll, width, height) = layers.root_scroll();
            let sticky = layers.sticky();
            drop(slot);
            screen
                .scroll
                .borrow_mut()
                .layer_picture(scroll, width, height, sticky);
            screen.layered.set(true);
            screen.frame.borrow_mut().take();
            *screen.ready.borrow_mut() = Latest::default();
            if screen.visible.get() && screen.render(now()) {
                screen.next_tick();
            }
            if !screen.shown.replace(true) {
                let _ = screen.events.unbounded_send(VideoEvent::Shown);
            }
        }

        /// Return to JPEG while the recorder is stopped. Discard queued pictures
        /// and let the next decoded live picture show the canvas again.
        pub(crate) fn reset_picture(&self) {
            self.restart();
            if let Some(layers) = self.screen.layers.borrow_mut().as_mut() {
                layers.reset();
            }
            self.screen.layered.set(false);
            self.screen.scroll.borrow_mut().clear();
            self.screen.frame.borrow_mut().take();
        }

        pub(crate) fn picture_shown(&self) -> bool {
            self.screen.shown.get()
        }

        /// The canvas as a picture, kept for when its page is shown again.
        pub(crate) fn snapshot(&self) -> Option<String> {
            let canvas = self.screen.canvas.borrow();
            let (canvas, _) = canvas.as_ref()?;
            if canvas.width() == 0 || canvas.height() == 0 {
                return None;
            }
            canvas.to_data_url_with_type("image/jpeg").ok()
        }

        pub(crate) fn sound(&self, data: &str) {
            if let Ok(pcm) = STANDARD.decode(data) {
                self.speaker.play(&pcm);
            }
        }

        pub(crate) fn set_muted(&self, muted: bool) {
            self.speaker.muted.set(muted);
            if let Some((_, gain)) = self.speaker.context.borrow().as_ref() {
                gain.gain().set_value(if muted { 0.0 } else { 1.0 });
            }
        }

        /// Starts sound the browser refused before a press or key on the page.
        pub(crate) fn resume_sound(&self) {
            self.speaker.start();
        }

        /// A hidden panel keeps decoding, so it shows the current page as soon as it is visible.
        pub(crate) fn set_visible(&self, visible: bool) {
            if !self.screen.visible.replace(visible) && visible {
                self.screen.next_tick();
            }
        }

        pub(crate) fn input_open(&self) -> bool {
            InputLine(&self.input).is_open()
        }

        /// Input goes to the display's own pointer and keyboard; the page scrolls
        /// itself and the next picture shows it.
        pub(crate) fn send(&self, mut input: BrowserInput) -> bool {
            let trace = live_trace();
            if let Some(trace) = &trace {
                let sent = wall();
                input.trace = Some(sent);
                let kind = input_kind(&input.event);
                note(
                    trace,
                    &serde_json::json!({ "input": { "kind": kind, "sent": sent } }),
                );
            }
            send_input(&InputLine(&self.input), &input)
        }

        /// A client point as fractions of the drawn picture.
        pub(crate) fn point(&self, client: (f64, f64), clamp: bool) -> Option<(f64, f64)> {
            let canvas = self.screen.canvas.borrow();
            let rect = canvas.as_ref()?.0.get_bounding_client_rect();
            let element = (rect.left(), rect.top(), rect.width(), rect.height());
            let picture = (rect.width(), rect.height());
            picture_point(client, element, picture, Fit::ScaleDownTopLeft, clamp)
        }

        /// Keeps a drag going to the picture when the pointer leaves it.
        pub(crate) fn capture_pointer(&self, pointer: i32) {
            if let Some((canvas, _)) = self.screen.canvas.borrow().as_ref() {
                let _ = canvas.set_pointer_capture(pointer);
            }
        }

        pub(crate) async fn next_event(&self) -> Option<VideoEvent> {
            let mut events = self.events.borrow_mut();
            events.next().await
        }
    }

    impl Screen {
        fn abandon_pictures(&self) {
            *self.ready.borrow_mut() = Latest::default();
            if self.shown.replace(false) {
                let _ = self.events.unbounded_send(VideoEvent::WaitingForPicture);
            }
        }

        fn paint(&self, time: f64) -> bool {
            if !self.visible.get() || self.canvas.borrow().is_none() {
                return false;
            }
            let taken = self.ready.borrow_mut().take();
            let Some((picture, skipped)) = taken else {
                return self.render(time);
            };
            let taken = picture.traced.map_or(0, |_| wall());
            let (width, height) = (
                picture.frame.0.display_width(),
                picture.frame.0.display_height(),
            );
            self.layered.set(false);
            {
                let mut scrolling = self.scroll.borrow_mut();
                scrolling.layers(false);
                scrolling.picture(picture.scroll, width, height);
            }
            // Take and draw synchronously, so another decoder output cannot replace it in between.
            self.frame.borrow_mut().replace(picture.frame);
            let Some(active) = self.render_picture(time) else {
                return false;
            };
            if let (Some(traced), Some(trace)) = (picture.traced, live_trace()) {
                let timing = traced.timing;
                note(
                    &trace,
                    &serde_json::json!({ "picture": {
                        "captured": timing.captured,
                        "encoded": timing.encoded,
                        "relayed": timing.relayed,
                        "received": traced.received,
                        "decoded": picture.decoded,
                        "taken": taken,
                        "drawn": wall(),
                        "skipped": skipped,
                        "width": width,
                        "height": height,
                    } }),
                );
            }
            if !self.shown.replace(true) {
                let _ = self.events.unbounded_send(VideoEvent::Shown);
            }
            active
        }

        /// Draws the page's rows of the newest picture, from wherever the wheel
        /// prediction has the page, and the boxes that stay put where they are. True
        /// while the picture still moves on its own.
        fn render(&self, time: f64) -> bool {
            if self.layered.get() {
                return self.render_layers(time);
            }
            self.render_picture(time).unwrap_or(false)
        }

        fn render_picture(&self, time: f64) -> Option<bool> {
            let frame = self.frame.borrow();
            let canvas = self.canvas.borrow();
            let frame = &frame.as_ref()?.0;
            let (canvas, context) = canvas.as_ref()?;
            let (rows, view) = {
                let mut scroll = self.scroll.borrow_mut();
                (scroll.rows(), scroll.view(time))
            };
            let width = frame.display_width();
            if canvas.width() != width || canvas.height() != rows.rows {
                canvas.set_width(width);
                canvas.set_height(rows.rows);
            }
            let (page_width, page_rows) = (f64::from(width), f64::from(rows.rows));
            let top = f64::from(rows.above);
            let drawn = context.draw_frame_part(
                frame,
                0.0,
                top + view.offset,
                page_width,
                page_rows,
                0.0,
                0.0,
                page_width,
                page_rows,
            );
            drawn.ok()?;
            for still in &view.still {
                let (x, y) = (f64::from(still.x), f64::from(still.y));
                let (w, h) = (f64::from(still.width), f64::from(still.height));
                let _ = context.draw_frame_part(frame, x, top + y, w, h, x, y, w, h);
            }
            self.place(canvas);
            Some(self.scroll.borrow().active())
        }

        /// Draws the page's layers with the root page's own scroll layers where the
        /// wheel prediction has the page. True while the picture still moves on its own.
        fn render_layers(&self, time: f64) -> bool {
            let canvas = self.canvas.borrow();
            let layers = self.layers.borrow();
            let (Some((canvas, context)), Some(layers)) = (canvas.as_ref(), layers.as_ref()) else {
                return false;
            };
            let view = self.scroll.borrow_mut().view(time);
            let (width, rows) = layers.size();
            let Some(drawn) = layers.render(view.offset as f32, &view.still) else {
                return false;
            };
            if canvas.width() != width || canvas.height() != rows {
                canvas.set_width(width);
                canvas.set_height(rows);
            }
            context.clear_rect(0.0, 0.0, f64::from(width), f64::from(rows));
            if context.draw_canvas(drawn, 0.0, 0.0).is_err() {
                return false;
            }
            self.place(canvas);
            self.scroll.borrow().active()
        }

        /// Draws the moving picture again on the next display frame.
        fn next_tick(&self) {
            if self.ticking.replace(true) {
                return;
            }
            let this = self.this.borrow().clone();
            // A one-shot callback frees itself when it runs, even after the video is gone.
            let tick = Closure::once_into_js(move |time: f64| {
                if let Some(screen) = this.upgrade() {
                    screen.ticking.set(false);
                    if screen.paint(time) {
                        screen.next_tick();
                    }
                }
            });
            let scheduled = web_sys::window()
                .is_some_and(|window| window.request_animation_frame(tick.unchecked_ref()).is_ok());
            if !scheduled {
                self.ticking.set(false);
            }
        }

        /// A picture at the panel's device size is shown 1:1. The wide browser
        /// keeps its proportions while the fitted frame is on its way.
        fn place(&self, canvas: &HtmlCanvasElement) {
            let Some(panel) = canvas.parent_element() else {
                return;
            };
            let rect = panel.get_bounding_client_rect();
            let scale = device_scale_factor();
            let (width, height) = (
                f64::from(canvas.width()) / scale,
                f64::from(canvas.height()) / scale,
            );
            // The display rounds to even device pixels at its whole-number scale.
            let slack = 2.0 * scale.ceil() / scale;
            let exact =
                (rect.width() - width).abs() <= slack && (rect.height() - height).abs() <= slack;
            // A panel can start between screen pixels; drawn there, every picture pixel is
            // split across two and thin lines fade. Shifting by under half a pixel keeps it sharp.
            let snap = |edge: f64| (edge * scale).round() / scale - edge;
            let size = if exact {
                [
                    format!("{width}px"),
                    format!("{height}px"),
                    format!("{}px", snap(rect.left())),
                    format!("{}px", snap(rect.top())),
                ]
            } else if canvas.has_attribute("data-fit-aspect") {
                let fit = (rect.width() / width).min(rect.height() / height);
                let (width, height) = (width * fit, height * fit);
                [
                    format!("{width}px"),
                    format!("{height}px"),
                    format!("{}px", (rect.width() - width) / 2.0),
                    format!("{}px", (rect.height() - height) / 2.0),
                ]
            } else {
                ["100%", "100%", "0px", "0px"].map(str::to_owned)
            };
            let mut placed = self.placed.borrow_mut();
            if *placed != size {
                let style = canvas.style();
                for (property, value) in ["width", "height", "left", "top"].into_iter().zip(&size) {
                    let _ = style.set_property(property, value);
                }
                *placed = size;
            }
        }
    }

    impl Speaker {
        /// Browsers start sound only after a press or key, so this is retried from those.
        fn start(&self) {
            let mut context = self.context.borrow_mut();
            if context.is_none() {
                let Ok(audio) = AudioContext::new() else {
                    return;
                };
                let gain = audio.create_gain().and_then(|gain| {
                    gain.connect_with_audio_node(&audio.destination())?;
                    Ok(gain)
                });
                let Ok(gain) = gain else {
                    let _ = audio.close();
                    return;
                };
                gain.gain()
                    .set_value(if self.muted.get() { 0.0 } else { 1.0 });
                *context = Some((audio, gain));
            }
            if let Some((context, _)) = context.as_ref() {
                if context.state() != AudioContextState::Running {
                    if let Ok(resumed) = context.resume() {
                        wasm_bindgen_futures::spawn_local(async move {
                            let _ = JsFuture::from(resumed).await;
                        });
                    }
                }
            }
        }

        /// Schedules 20 ms of interleaved s16le stereo right after the previous piece.
        fn play(&self, pcm: &[u8]) {
            let context = self.context.borrow();
            let Some((context, gain)) = context.as_ref() else {
                return;
            };
            if self.muted.get() || context.state() != AudioContextState::Running {
                return;
            }
            let now = context.current_time();
            let mut at = self.next.get();
            if at - now > SOUND_LIMIT {
                return;
            }
            if at < now {
                at = now + SOUND_LEAD;
            }
            let frames = pcm.len() / 4;
            let Ok(buffer) = context.create_buffer(2, frames as u32, SOUND_RATE) else {
                return;
            };
            let mut left = Vec::with_capacity(frames);
            let mut right = Vec::with_capacity(frames);
            for frame in pcm.chunks_exact(4) {
                left.push(f32::from(i16::from_le_bytes([frame[0], frame[1]])) / 32768.0);
                right.push(f32::from(i16::from_le_bytes([frame[2], frame[3]])) / 32768.0);
            }
            let scheduled = (|| {
                buffer.copy_to_channel(&left, 0)?;
                buffer.copy_to_channel(&right, 1)?;
                let source = context.create_buffer_source()?;
                source.set_buffer(Some(&buffer));
                source.connect_with_audio_node(gain)?;
                source.start_with_when(at)
            })();
            if scheduled.is_ok() {
                self.next.set(at + frames as f64 / f64::from(SOUND_RATE));
            }
        }
    }

    async fn complete_offer(peer: &RtcPeerConnection) -> Result<String, ClientError> {
        let offer: RtcSessionDescriptionInit = JsFuture::from(peer.create_offer())
            .await
            .map_err(failed)?
            .unchecked_into();
        JsFuture::from(peer.set_local_description(&offer))
            .await
            .map_err(failed)?;
        for _ in 0..200 {
            if peer.ice_gathering_state() == RtcIceGatheringState::Complete {
                return peer
                    .local_description()
                    .map(|description| description.sdp())
                    .ok_or(ClientError::Incompatible);
            }
            futures_timer::Delay::new(std::time::Duration::from_millis(50)).await;
        }
        Err(ClientError::Incompatible)
    }

    impl Drop for LiveVideo {
        fn drop(&mut self) {
            self.input_peer.set_onconnectionstatechange(None);
            self.input.set_onmessage(None);
            self.input.set_onopen(None);
            self.input.set_onclose(None);
            self.input_peer.close();
            if let Ok(mut stream) = self.receiver.stream.try_borrow_mut() {
                stream.decoder_mut().close();
            }
            self.screen.frame.borrow_mut().take();
            if let Some((context, _)) = self.speaker.context.get_mut().take() {
                let _ = context.close();
            }
        }
    }
}
