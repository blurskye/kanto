//! Shows a runtime browser's live picture and sound and sends its input. The session
//! stream carries H.264 pictures, decoded with WebCodecs into a canvas, and raw sound,
//! scheduled on an AudioContext; input goes over a WebRTC data channel to the daemon.
//! The web build has a receiver; other builds keep the picture stream. Dropping the
//! value closes the input connection.
use dioxus::prelude::MountedData;
use kanto_client::connection::ClientError;
use kanto_contracts::browser::{BrowserInput, BrowserVideoAnswer, BrowserVideoPart};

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
    #[cfg(not(target_arch = "wasm32"))]
    {
        #[cfg(target_os = "android")]
        use dioxus::mobile as native;
        #[cfg(all(not(target_os = "android"), feature = "webview"))]
        use dioxus_desktop as native;

        #[cfg(any(target_os = "android", feature = "webview"))]
        let scale = dioxus::prelude::try_consume_context::<native::DesktopContext>()
            .map(|window| window.window.scale_factor());
        #[cfg(not(any(target_os = "android", feature = "webview")))]
        let scale = None;
        return native_device_scale_factor(scale);
    }
    #[cfg(target_arch = "wasm32")]
    1.0
}

#[cfg(not(target_arch = "wasm32"))]
fn native_device_scale_factor(window_scale: Option<f64>) -> f64 {
    window_scale.unwrap_or(1.0).clamp(1.0, 4.0)
}

/// Maps a point in the element's client box to fractions of the picture it shows,
/// which is letterboxed (`contain`). Outside the picture is None, unless `clamp`.
pub(crate) fn picture_fraction(
    point: (f64, f64),
    element: (f64, f64, f64, f64),
    picture: (f64, f64),
    clamp: bool,
) -> Option<(f64, f64)> {
    let (left, top, width, height) = element;
    let (picture_w, picture_h) = picture;
    if [width, height, picture_w, picture_h]
        .iter()
        .any(|value| !value.is_finite() || *value <= 0.0)
    {
        return None;
    }
    // Drawn like `object-fit: scale-down` at the top left: a picture that fits is never resampled.
    let scale = (width / picture_w).min(height / picture_h).min(1.0);
    let (drawn_w, drawn_h) = (picture_w * scale, picture_h * scale);
    let x = (point.0 - left) / drawn_w;
    let y = (point.1 - top) / drawn_h;
    if clamp {
        return Some((x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)));
    }
    ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some((x, y))
}

/// What a live connection reports to its viewer run.
pub(crate) enum VideoEvent {
    /// The first picture was drawn, so it can replace the picture stream.
    Shown,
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
    pub(crate) fn picture(&self, _part: BrowserVideoPart, _hidden: bool, _data: &str) {}
    pub(crate) fn sound(&self, _data: &str) {}
    pub(crate) fn gap(&self) {}
    pub(crate) fn set_muted(&self, _muted: bool) {}
    pub(crate) fn resume_sound(&self) {}
    pub(crate) fn set_visible(&self, _visible: bool) {}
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
mod web {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use futures_channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
    use futures_util::StreamExt;
    use js_sys::{Object, Reflect, Uint8Array};
    use std::{
        cell::{Cell, RefCell},
        collections::HashSet,
        rc::Rc,
    };
    use wasm_bindgen::{closure::Closure, prelude::wasm_bindgen, JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{
        AudioContext, AudioContextState, Event, HtmlCanvasElement, RtcConfiguration,
        RtcDataChannel, RtcDataChannelState, RtcIceGatheringState, RtcPeerConnection,
        RtcPeerConnectionState, RtcSdpType, RtcSessionDescriptionInit,
    };

    /// Sound starts this far ahead of the audio clock, and audio scheduled further ahead
    /// than the limit is dropped, so sound never drifts behind the picture.
    const SOUND_LEAD: f64 = 0.04;
    const SOUND_LIMIT: f64 = 0.15;
    const SOUND_RATE: f32 = 48_000.0;
    /// Hidden pictures the decoder has not returned yet; more means it lost some.
    const HIDDEN_LIMIT: usize = 512;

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
        #[wasm_bindgen(method, catch, js_name = drawImage)]
        fn draw_frame(this: &Context2d, frame: &VideoFrame, x: f64, y: f64) -> Result<(), JsValue>;
    }

    pub(crate) struct LiveVideo {
        input_peer: RtcPeerConnection,
        input: RtcDataChannel,
        events: RefCell<UnboundedReceiver<VideoEvent>>,
        _on_state: Closure<dyn FnMut(Event)>,
        screen: Rc<Screen>,
        decoding: RefCell<Decoding>,
        on_picture: Closure<dyn FnMut(VideoFrame)>,
        on_error: Closure<dyn FnMut(JsValue)>,
        speaker: Speaker,
    }

    /// The canvas pictures are drawn in, shared with the decoder's output callback.
    struct Screen {
        canvas: RefCell<Option<(HtmlCanvasElement, Context2d)>>,
        /// Decoder timestamps of pictures that are decoded but not shown.
        hidden: RefCell<HashSet<u64>>,
        visible: Cell<bool>,
        shown: Cell<bool>,
        events: UnboundedSender<VideoEvent>,
        /// The canvas size and offset last set, so the style changes only when it must.
        placed: RefCell<[String; 4]>,
    }

    #[derive(Default)]
    struct Decoding {
        decoder: Option<VideoDecoder>,
        codec: String,
        description: Option<Uint8Array>,
        /// Nothing decodes until the next key picture.
        need_key: bool,
        timestamp: u64,
    }

    #[derive(Default)]
    struct Speaker {
        context: RefCell<Option<AudioContext>>,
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
            let screen = Rc::new(Screen {
                canvas: RefCell::new(None),
                hidden: RefCell::new(HashSet::new()),
                visible: Cell::new(true),
                shown: Cell::new(false),
                events: events_tx,
                placed: RefCell::default(),
            });
            let drawn = screen.clone();
            let on_picture = Closure::<dyn FnMut(VideoFrame)>::new(move |frame: VideoFrame| {
                drawn.draw(&frame);
                frame.close();
            });
            // A failed decoder closes itself; the next key picture starts a new one.
            let on_error = Closure::<dyn FnMut(JsValue)>::new(|_: JsValue| {});
            let video = Self {
                input_peer,
                input,
                events: RefCell::new(events),
                _on_state: on_state,
                screen,
                decoding: RefCell::default(),
                on_picture,
                on_error,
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
            self.speaker.start();
        }

        /// Decodes one part of the H.264 stream. Pictures decode in order from a key
        /// picture; hidden ones keep the decoder's references but are never drawn.
        pub(crate) fn picture(&self, part: BrowserVideoPart, hidden: bool, data: &str) {
            let Ok(bytes) = STANDARD.decode(data) else {
                return;
            };
            let mut decoding = self.decoding.borrow_mut();
            let key = match part {
                BrowserVideoPart::Config => {
                    if bytes.len() < 4 {
                        return;
                    }
                    decoding.codec =
                        format!("avc1.{:02x}{:02x}{:02x}", bytes[1], bytes[2], bytes[3]);
                    decoding.description = Some(Uint8Array::from(bytes.as_slice()));
                    if let Some(old) = decoding.decoder.take() {
                        if old.state() != "closed" {
                            let _ = old.close();
                        }
                    }
                    decoding.need_key = true;
                    return;
                }
                BrowserVideoPart::Key => true,
                BrowserVideoPart::Delta => false,
            };
            if decoding.need_key && !key {
                return;
            }
            let usable = decoding
                .decoder
                .as_ref()
                .is_some_and(|decoder| decoder.state() == "configured");
            if !usable {
                decoding.decoder = None;
                if !key {
                    decoding.need_key = true;
                    return;
                }
                let Some(decoder) = self.new_decoder(&decoding) else {
                    return;
                };
                decoding.decoder = Some(decoder);
            }
            decoding.need_key = false;
            decoding.timestamp += 1;
            let timestamp = decoding.timestamp;
            if hidden {
                let mut pending = self.screen.hidden.borrow_mut();
                if pending.len() >= HIDDEN_LIMIT {
                    pending.clear();
                }
                pending.insert(timestamp);
            }
            let chunk = EncodedVideoChunk::new(&object(&[
                (
                    "type",
                    &JsValue::from_str(if key { "key" } else { "delta" }),
                ),
                ("timestamp", &JsValue::from_f64(timestamp as f64)),
                ("data", &Uint8Array::from(bytes.as_slice())),
            ]));
            let decoded = match (chunk, decoding.decoder.as_ref()) {
                (Ok(chunk), Some(decoder)) => decoder.decode(&chunk).is_ok(),
                _ => false,
            };
            if !decoded {
                decoding.need_key = true;
            }
        }

        fn new_decoder(&self, decoding: &Decoding) -> Option<VideoDecoder> {
            let description = decoding.description.as_ref()?;
            let decoder = VideoDecoder::new(&object(&[
                ("output", self.on_picture.as_ref()),
                ("error", self.on_error.as_ref()),
            ]))
            .ok()?;
            decoder
                .configure(&object(&[
                    ("codec", &JsValue::from_str(&decoding.codec)),
                    ("description", description),
                    ("optimizeForLatency", &JsValue::TRUE),
                ]))
                .ok()?;
            Some(decoder)
        }

        /// A missed event may have been a picture, so decoding waits for a key picture.
        pub(crate) fn gap(&self) {
            self.decoding.borrow_mut().need_key = true;
        }

        pub(crate) fn sound(&self, data: &str) {
            if let Ok(pcm) = STANDARD.decode(data) {
                self.speaker.play(&pcm);
            }
        }

        pub(crate) fn set_muted(&self, muted: bool) {
            self.speaker.muted.set(muted);
        }

        /// Starts sound the browser refused before a press or key on the page.
        pub(crate) fn resume_sound(&self) {
            self.speaker.start();
        }

        /// A hidden panel keeps decoding, so it shows the current page as soon as it is visible.
        pub(crate) fn set_visible(&self, visible: bool) {
            self.screen.visible.set(visible);
        }

        /// Input goes straight to Chromium; the helper glides mouse-wheel notches.
        pub(crate) fn send(&self, input: BrowserInput) -> bool {
            self.input.ready_state() == RtcDataChannelState::Open
                && serde_json::to_string(&input)
                    .is_ok_and(|message| self.input.send_with_str(&message).is_ok())
        }

        /// A client point as fractions of the drawn picture.
        pub(crate) fn point(&self, client: (f64, f64), clamp: bool) -> Option<(f64, f64)> {
            let canvas = self.screen.canvas.borrow();
            let rect = canvas.as_ref()?.0.get_bounding_client_rect();
            let element = (rect.left(), rect.top(), rect.width(), rect.height());
            picture_fraction(client, element, (rect.width(), rect.height()), clamp)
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
        fn draw(&self, frame: &VideoFrame) {
            let hidden = self.hidden.borrow_mut().remove(&(frame.timestamp() as u64));
            if hidden || !self.visible.get() {
                return;
            }
            let canvas = self.canvas.borrow();
            let Some((canvas, context)) = canvas.as_ref() else {
                return;
            };
            let (width, height) = (frame.display_width(), frame.display_height());
            if canvas.width() != width || canvas.height() != height {
                canvas.set_width(width);
                canvas.set_height(height);
            }
            if context.draw_frame(frame, 0.0, 0.0).is_err() {
                return;
            }
            self.place(canvas);
            if !self.shown.replace(true) {
                let _ = self.events.unbounded_send(VideoEvent::Shown);
            }
        }

        /// A picture at the panel's device size is shown 1:1. While a new size is on its
        /// way, the last picture is stretched over the panel, never cropped or bordered.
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
                *context = AudioContext::new().ok();
            }
            if let Some(context) = context.as_ref() {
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
            let Some(context) = context.as_ref() else {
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
                source.connect_with_audio_node(&context.destination())?;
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
            self.input_peer.close();
            if let Some(decoder) = self.decoding.get_mut().decoder.take() {
                if decoder.state() != "closed" {
                    let _ = decoder.close();
                }
            }
            if let Some(context) = self.speaker.context.get_mut().take() {
                let _ = context.close();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn native_browser_scale_preserves_high_dpi_and_clamps_to_resize_limits() {
        assert_eq!(native_device_scale_factor(Some(2.0)), 2.0);
        assert_eq!(native_device_scale_factor(Some(1.5)), 1.5);
        assert_eq!(native_device_scale_factor(Some(0.75)), 1.0);
        assert_eq!(native_device_scale_factor(Some(5.0)), 4.0);
        assert_eq!(native_device_scale_factor(None), 1.0);
    }

    #[test]
    fn points_map_into_the_picture_drawn_at_the_top_left() {
        // A 1280x800 picture in an 800x400 box is drawn 640x400 at the left.
        let element = (100.0, 50.0, 800.0, 400.0);
        let picture = (1280.0, 800.0);
        assert_eq!(
            picture_fraction((420.0, 250.0), element, picture, false),
            Some((0.5, 0.5))
        );
        assert_eq!(
            picture_fraction((100.0, 250.0), element, picture, false),
            Some((0.0, 0.5))
        );
        assert_eq!(
            picture_fraction((760.0, 250.0), element, picture, false),
            None
        );
        assert_eq!(
            picture_fraction((760.0, 250.0), element, picture, true),
            Some((1.0, 0.5))
        );
        // A picture one pixel smaller than its box is shown 1:1, not stretched.
        assert_eq!(
            picture_fraction(
                (161.0, 50.0),
                (0.0, 0.0, 623.0, 771.0),
                (622.0, 770.0),
                false
            ),
            Some((161.0 / 622.0, 50.0 / 770.0))
        );
        assert_eq!(
            picture_fraction((1.0, 1.0), element, (0.0, 800.0), false),
            None
        );
    }
}
