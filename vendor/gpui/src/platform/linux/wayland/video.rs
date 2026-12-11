//! Independent Wayland presentation of a decoded NV12 picture.

use super::client::{Globals, PresentationFeedback};
use crate::{Bounds, DmabufFormat, DmabufSurface, ScaledPixels, YuvRange};
use std::{
    collections::HashSet,
    os::fd::BorrowedFd,
    sync::{Arc, Mutex, Weak, atomic::AtomicBool, atomic::Ordering},
};
use wayland_backend::client::ObjectId;
use wayland_client::{
    Proxy,
    protocol::{wl_buffer, wl_subsurface, wl_surface},
};
use wayland_protocols::wp::{
    color_representation::v1::client::wp_color_representation_surface_v1 as color_surface,
    linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1, viewporter::client::wp_viewport,
};

pub(super) const NV12: u32 = u32::from_le_bytes(*b"NV12");

/// The buffers come from a decoder pool. The compositor can retain one after
/// presenting it, including when it has promoted it to a display plane.
#[derive(Default)]
pub(super) struct BufferLease(pub(super) Mutex<Option<DmabufSurface>>);

pub(super) type Nv12Modifiers = Arc<Mutex<HashSet<u64>>>;
pub(super) type VideoColorSupport = Arc<AtomicBool>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Placement {
    origin: [i32; 2],
    size: [i32; 2],
    source: [f64; 4],
}

impl Placement {
    pub(super) fn new(
        bounds: &Bounds<ScaledPixels>,
        clip: &Bounds<ScaledPixels>,
        scale: f32,
        picture_size: (u32, u32),
    ) -> Option<Self> {
        let clipped = bounds.intersect(clip);
        if clipped.is_empty() || !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let scale = f64::from(scale);
        let axis = |start: f32, length: f32, left: f32, right: f32, samples: u32| {
            let left = (f64::from(left) / scale).ceil();
            let right = (f64::from(right) / scale).floor();
            let length = f64::from(length);
            let samples = f64::from(samples);
            let coordinate = |edge: f64| {
                ((edge * scale - f64::from(start)) * samples / length).clamp(0.0, samples)
            };
            // Round inward to wl_fixed precision, including at the buffer edge.
            let src_start = (coordinate(left) * 256.0).ceil() / 256.0;
            let src_end = (coordinate(right) * 256.0).floor() / 256.0;
            (left >= 0.0 && right <= f64::from(i32::MAX) && right > left && src_end > src_start)
                .then_some((
                    left as i32,
                    (right - left) as i32,
                    src_start,
                    src_end - src_start,
                ))
        };
        let (x, width, src_x, src_width) = axis(
            bounds.origin.x.0,
            bounds.size.width.0,
            clipped.origin.x.0,
            clipped.right().0,
            picture_size.0,
        )?;
        let (y, height, src_y, src_height) = axis(
            bounds.origin.y.0,
            bounds.size.height.0,
            clipped.origin.y.0,
            clipped.bottom().0,
            picture_size.1,
        )?;
        Some(Self {
            origin: [x, y],
            size: [width, height],
            source: [src_x, src_y, src_width, src_height],
        })
    }
}

pub(super) struct VideoFrame {
    pub(super) picture: DmabufSurface,
    /// Indicates whether a buffer was submitted, or needs the canvas fallback.
    pub(super) submitted: Box<dyn FnOnce(Option<u64>)>,
    pub(super) presented: Option<Box<dyn FnOnce(u64) + Send>>,
}

struct PictureId {
    key: u64,
    lease: Weak<dyn std::any::Any + Send + Sync>,
}

impl PictureId {
    fn new(picture: &DmabufSurface) -> Self {
        Self {
            key: picture.key,
            lease: Arc::downgrade(&picture.keep_alive),
        }
    }

    fn matches(&self, picture: &DmabufSurface) -> bool {
        self.key == picture.key && self.lease.ptr_eq(&Arc::downgrade(&picture.keep_alive))
    }
}

pub(super) struct VideoSurface {
    surface: wl_surface::WlSurface,
    subsurface: wl_subsurface::WlSubsurface,
    viewport: wp_viewport::WpViewport,
    color: color_surface::WpColorRepresentationSurfaceV1,
    placement: Placement,
    pub(super) picture_size: (u32, u32),
    pub(super) stream: u64,
    pub(super) ready: bool,
    importing: Option<(
        zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
        VideoFrame,
    )>,
    pending: Option<ObjectId>,
    next: Option<VideoFrame>,
    scene_picture: PictureId,
    latest_picture: Option<PictureId>,
}

impl VideoSurface {
    pub(super) fn new(
        globals: &Globals,
        parent: &wl_surface::WlSurface,
        stream: u64,
        placement: Placement,
        picture: &DmabufSurface,
    ) -> Option<Self> {
        globals.video_dmabuf.as_ref()?;
        globals.presentation.as_ref()?;
        let subcompositor = globals.subcompositor.as_ref()?;
        let viewporter = globals.viewporter.as_ref()?;
        let color_manager = globals.video_color.as_ref()?;
        let surface = globals.compositor.create_surface(&globals.qh, ());
        let color = color_manager.get_surface(&surface, &globals.qh, ());
        color.set_coefficients_and_range(
            color_surface::Coefficients::Bt601,
            color_surface::Range::Limited,
        );
        let subsurface = subcompositor.get_subsurface(&surface, parent, &globals.qh, ());
        // The child occupies only a rectangle known to be unobscured in the
        // parent scene. The parent continues to receive input in that rectangle.
        subsurface.place_above(parent);
        subsurface.set_desync();
        let region = globals.compositor.create_region(&globals.qh, ());
        surface.set_input_region(Some(&region));
        region.destroy();
        let mut video = Self {
            viewport: viewporter.get_viewport(&surface, &globals.qh, ()),
            surface,
            subsurface,
            color,
            placement,
            picture_size: (picture.width, picture.height),
            stream,
            ready: false,
            importing: None,
            pending: None,
            next: None,
            scene_picture: PictureId::new(picture),
            latest_picture: None,
        };
        video.position(placement);
        Some(video)
    }

    pub(super) fn placement(&self) -> Placement {
        self.placement
    }

    pub(super) fn accepts_scene_picture(&mut self, picture: &DmabufSurface) -> bool {
        if self.scene_picture.matches(picture) {
            // An unchanged parent present can still use its cached scene.
            return true;
        }
        if self
            .latest_picture
            .as_ref()
            .is_some_and(|latest| latest.matches(picture))
        {
            self.scene_picture = PictureId::new(picture);
            return true;
        }
        false
    }

    fn position(&mut self, placement: Placement) {
        self.placement = placement;
        let [x, y] = placement.origin;
        let [width, height] = placement.size;
        let [src_x, src_y, src_width, src_height] = placement.source;
        self.subsurface.set_position(x, y);
        self.viewport.set_destination(width, height);
        self.viewport
            .set_source(src_x, src_y, src_width, src_height);
    }

    pub(super) fn supports(globals: &Globals, picture: &DmabufSurface) -> bool {
        let [y, uv] = picture.planes;
        picture.format == DmabufFormat::Nv12
            && picture.range == YuvRange::Limited
            && globals.video_color_support.load(Ordering::Relaxed)
            && picture.width > 0
            && picture.height > 0
            && picture.width % 2 == 0
            && picture.height % 2 == 0
            && picture.width < (1 << 23)
            && picture.height < (1 << 23)
            && y.modifier == uv.modifier
            && y.pitch >= picture.width
            && uv.pitch >= picture.width
            && [y.fd, uv.fd].iter().all(|fd| *fd >= 0)
            && globals
                .video_modifiers
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .contains(&y.modifier)
    }

    pub(super) fn offer(
        &mut self,
        globals: &Globals,
        parent: &ObjectId,
        frame: VideoFrame,
    ) -> Result<(), VideoFrame> {
        if self.next.is_some() || !Self::supports(globals, &frame.picture) {
            return Err(frame);
        }
        self.latest_picture = Some(PictureId::new(&frame.picture));
        self.next = Some(frame);
        self.import_next(globals, parent);
        Ok(())
    }

    fn import_next(&mut self, globals: &Globals, parent: &ObjectId) {
        if self.importing.is_some() || self.pending.is_some() {
            return;
        }
        let Some(frame) = self.next.take() else {
            return;
        };
        let dmabuf = globals
            .video_dmabuf
            .as_ref()
            .expect("video surface without DMA-BUF");
        let params = dmabuf.create_params(&globals.qh, parent.clone());
        for (index, plane) in frame.picture.planes.iter().enumerate() {
            // The picture's lease owns these fds throughout the request.
            let fd = unsafe { BorrowedFd::borrow_raw(plane.fd) };
            params.add(
                fd,
                index as u32,
                plane.offset,
                plane.pitch,
                (plane.modifier >> 32) as u32,
                plane.modifier as u32,
            );
        }
        // Use the asynchronous request: a compositor can reject an advertised
        // format/layout at import time. create_immed may terminate the connection.
        params.create(
            frame.picture.width as i32,
            frame.picture.height as i32,
            NV12,
            zwp_linux_buffer_params_v1::Flags::empty(),
        );
        self.importing = Some((params, frame));
    }

    pub(super) fn imported(
        &mut self,
        globals: &Globals,
        parent: &ObjectId,
        params: &ObjectId,
        buffer: Option<wl_buffer::WlBuffer>,
    ) -> bool {
        if self
            .importing
            .as_ref()
            .is_none_or(|(import, _)| &import.id() != params)
        {
            if let Some(buffer) = buffer {
                buffer.destroy();
            }
            return true;
        }
        let (_, frame) = self.importing.take().expect("matching import");
        let Some(buffer) = buffer else {
            report_submission(globals, frame.submitted, None);
            return false;
        };
        let lease = buffer
            .data::<BufferLease>()
            .expect("imported buffer without lease");
        *lease.0.lock().unwrap_or_else(|error| error.into_inner()) = Some(frame.picture);

        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        let presentation = globals
            .presentation
            .as_ref()
            .expect("video surface without feedback");
        let clock = globals.presentation_clock.load(Ordering::Relaxed);
        let feedback = presentation.feedback(
            &self.surface,
            &globals.qh,
            PresentationFeedback::Video(parent.clone(), clock, Mutex::new(frame.presented)),
        );
        self.pending = Some(feedback.id());
        self.surface.commit();
        report_submission(
            globals,
            frame.submitted,
            Some(clock_micros(libc::CLOCK_MONOTONIC).unwrap_or_default()),
        );
        true
    }

    pub(super) fn presentation_done(
        &mut self,
        globals: &Globals,
        parent: &ObjectId,
        feedback: &ObjectId,
    ) {
        if self.pending.as_ref() == Some(feedback) {
            self.pending = None;
            self.import_next(globals, parent);
        }
    }

    pub(super) fn hide_on_parent_commit(&self) {
        self.subsurface.set_sync();
        self.surface.attach(None, 0, 0);
        self.surface.commit();
    }

    pub(super) fn close(self, globals: &Globals) {
        if let Some((_, frame)) = self.importing {
            report_submission(globals, frame.submitted, None);
        }
        if let Some(frame) = self.next {
            report_submission(globals, frame.submitted, None);
        }
        // Do not destroy attached wl_buffers here. Their release events own the
        // leases, including after the surfaces have been destroyed.
        self.viewport.destroy();
        self.color.destroy();
        self.subsurface.destroy();
        self.surface.destroy();
    }
}

fn report_submission(
    globals: &Globals,
    callback: Box<dyn FnOnce(Option<u64>)>,
    submitted: Option<u64>,
) {
    globals
        .executor
        .spawn(async move { callback(submitted) })
        .detach();
}

fn clock_micros(id: libc::clockid_t) -> Option<u64> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    (unsafe { libc::clock_gettime(id, &mut time) } == 0)
        .then(|| (time.tv_sec as u64) * 1_000_000 + (time.tv_nsec as u64) / 1_000)
}

pub(super) fn presentation_micros(clock: u32, timestamp: u64) -> Option<u64> {
    let clock = libc::clockid_t::try_from(clock).ok()?;
    if clock == libc::CLOCK_MONOTONIC {
        return Some(timestamp);
    }
    // The compositor can choose another clock (Weston uses MONOTONIC_RAW).
    // Use the midpoint of two monotonic samples to bound the conversion.
    let before = clock_micros(libc::CLOCK_MONOTONIC)?;
    let compositor_now = clock_micros(clock)?;
    let after = clock_micros(libc::CLOCK_MONOTONIC)?;
    let monotonic_now = before + (after - before) / 2;
    u64::try_from(i128::from(timestamp) + i128::from(monotonic_now) - i128::from(compositor_now))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{point, size};

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(y)),
            size: size(ScaledPixels(width), ScaledPixels(height)),
        }
    }

    #[test]
    fn cropped_video_keeps_its_position_and_source_at_fractional_scale() {
        let placement = Placement::new(
            &rect(150.0, 75.0, 300.0, 180.0),
            &rect(150.0, 90.0, 300.0, 150.0),
            1.5,
            (1200, 720),
        )
        .unwrap();
        assert_eq!(placement.origin, [100, 60]);
        assert_eq!(placement.size, [200, 100]);
        assert_eq!(placement.source, [0.0, 60.0, 1200.0, 600.0]);
    }

    #[test]
    fn rounds_inside_the_clip_and_skips_an_invisible_video() {
        let bounds = rect(5.25, 8.1, 16.0, 16.0);
        let placement = Placement::new(&bounds, &bounds, 1.0, (64, 64)).unwrap();
        assert_eq!(placement.origin, [6, 9]);
        assert_eq!(placement.size, [15, 15]);
        assert_eq!(placement.source[0], 3.0);
        assert!(placement.source[2] + placement.source[0] <= 64.0);
        assert!(Placement::new(&bounds, &rect(100.0, 100.0, 30.0, 30.0), 1.0, (64, 64)).is_none());
    }
}
