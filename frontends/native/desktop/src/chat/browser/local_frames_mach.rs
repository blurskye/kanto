use super::super::local_frame_wire::u32_at;
use core_foundation::{
    base::{CFType, TCFType},
    boolean::CFBoolean,
    dictionary::CFDictionary,
    string::CFString,
};
use core_video::pixel_buffer::{
    kCVPixelFormatType_32BGRA, CVPixelBuffer, CVPixelBufferKeys, CVPixelBufferRef,
};
use gpui::{LeasedPixelBuffer, SurfaceSource};
use io_surface::{IOSurface, IOSurfaceRef};
use mach2::{
    mach_port::{mach_port_allocate, mach_port_deallocate, mach_port_mod_refs},
    message::*,
    port::{mach_port_t, MACH_PORT_DEAD, MACH_PORT_NULL, MACH_PORT_RIGHT_RECEIVE},
    traps::mach_task_self,
};
use std::{
    any::Any,
    ffi::{c_char, CString},
    io,
    path::Path,
    sync::Arc,
};
use tokio::net::UnixStream;

extern "C" {
    static bootstrap_port: mach_port_t;
    fn bootstrap_look_up(
        bootstrap: mach_port_t,
        name: *const c_char,
        port: *mut mach_port_t,
    ) -> i32;
}

#[link(name = "IOSurface", kind = "framework")]
extern "C" {
    fn IOSurfaceLookupFromMachPort(port: mach_port_t) -> IOSurfaceRef;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::chat::browser) struct LocalTarget;

impl LocalTarget {
    pub(super) fn hello(&self) -> Vec<u8> {
        vec![b'H']
    }
}

pub(super) async fn connect(path: &Path) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(path).await?;
    // SAFETY: geteuid takes no arguments and has no memory effects.
    if stream.peer_cred()?.uid() != unsafe { libc::geteuid() } {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(stream)
}

pub(super) struct Shares {
    receive: Arc<ReceivePort>,
    engine_pid: u32,
}

struct ReceivePort(mach_port_t);
impl Drop for ReceivePort {
    fn drop(&mut self) {
        // SAFETY: this owns a receive right in this process.
        unsafe { mach_port_mod_refs(mach_task_self(), self.0, MACH_PORT_RIGHT_RECEIVE, -1) };
    }
}

struct SendPort(mach_port_t);
impl Drop for SendPort {
    fn drop(&mut self) {
        // SAFETY: this owns a send right in this process.
        unsafe { mach_port_deallocate(mach_task_self(), self.0) };
    }
}

#[repr(C)]
struct Request {
    header: mach_msg_header_t,
    proof: [u8; 16],
}

#[repr(C)]
#[derive(Default)]
struct PictureRight {
    header: mach_msg_header_t,
    body: mach_msg_body_t,
    port: mach_msg_port_descriptor_t,
    generation: u32,
    slot: u32,
}

#[repr(C)]
#[derive(Default)]
struct PictureMessage {
    picture: PictureRight,
    audit: mach_msg_audit_trailer_t,
}

fn check(status: i32) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!("Mach status {status:#x}")))
    }
}

impl Shares {
    pub(super) async fn negotiate(welcome: Vec<u8>, _: LocalTarget) -> io::Result<Self> {
        tokio::task::spawn_blocking(move || Self::open(&welcome))
            .await
            .map_err(io::Error::other)?
    }

    fn open(welcome: &[u8]) -> io::Result<Self> {
        if welcome.len() <= 21 || welcome[0] != b'J' || welcome.len() > 145 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let engine_pid = u32_at(welcome, 1);
        let name = CString::new(&welcome[21..]).map_err(io::Error::other)?;
        let mut port = MACH_PORT_NULL;
        // SAFETY: bootstrap_look_up takes a NUL-terminated name and writes the acquired right.
        check(unsafe { bootstrap_look_up(bootstrap_port, name.as_ptr(), &mut port) })?;
        let server = SendPort(port);
        let mut receive = MACH_PORT_NULL;
        // SAFETY: the allocation writes a new receive right into the out pointer.
        check(unsafe {
            mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_RECEIVE, &mut receive)
        })?;
        let receive = Arc::new(ReceivePort(receive));
        let mut request = Request {
            header: mach_msg_header_t {
                msgh_bits: MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, MACH_MSG_TYPE_MAKE_SEND),
                msgh_size: size_of::<Request>() as u32,
                msgh_remote_port: server.0,
                msgh_local_port: receive.0,
                ..Default::default()
            },
            proof: welcome[5..21].try_into().unwrap(),
        };
        // SAFETY: the header bounds the initialized request and both ports stay live.
        check(unsafe {
            mach_msg(
                &mut request.header,
                MACH_SEND_MSG | MACH_SEND_TIMEOUT,
                size_of::<Request>() as u32,
                0,
                MACH_PORT_NULL,
                1000,
                MACH_PORT_NULL,
            )
        })?;
        Ok(Self {
            receive,
            engine_pid,
        })
    }

    pub(super) async fn import(
        &mut self,
        generation: u32,
        slot: u8,
        size: (u32, u32),
        _: u64,
        metadata: &[u8],
    ) -> io::Result<Buffer> {
        if !metadata.is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let receive = self.receive.clone();
        let engine_pid = self.engine_pid;
        tokio::task::spawn_blocking(move || {
            let mut message = PictureMessage::default();
            // SAFETY: the receive buffer includes room for the audit trailer.
            check(unsafe {
                mach_msg(
                    &mut message.picture.header,
                    MACH_RCV_MSG | MACH_RCV_TIMEOUT | ((MACH_RCV_TRAILER_AUDIT as i32) << 24),
                    0,
                    size_of::<PictureMessage>() as u32,
                    receive.0,
                    1000,
                    MACH_PORT_NULL,
                )
            })?;
            let picture = &mut message.picture;
            let identity = message.audit.msgh_audit.val;
            // Audit token words 1 and 5 are the effective uid and pid.
            if picture.header.msgh_size as usize != size_of::<PictureRight>()
                || message.audit.msgh_trailer_type != MACH_MSG_TRAILER_FORMAT_0
                || (message.audit.msgh_trailer_size as usize)
                    < size_of::<mach_msg_audit_trailer_t>()
                || picture.header.msgh_bits & MACH_MSGH_BITS_COMPLEX == 0
                || picture.body.msgh_descriptor_count != 1
                || picture.port.type_ != MACH_MSG_PORT_DESCRIPTOR as u8
                || picture.port.disposition != MACH_MSG_TYPE_MOVE_SEND as u8
                || [MACH_PORT_NULL, MACH_PORT_DEAD].contains(&picture.port.name)
                || identity[1] != unsafe { libc::geteuid() }
                || identity[5] != engine_pid
                || picture.generation != generation
                || picture.slot != u32::from(slot)
            {
                // SAFETY: mach_msg delivered a whole, kernel-validated message.
                unsafe { mach_msg_destroy(&mut picture.header) };
                return Err(io::ErrorKind::InvalidData.into());
            }
            let port = SendPort(picture.port.name);
            // SAFETY: the checked message supplied an owned right; Lookup retains the surface.
            let surface = unsafe { IOSurfaceLookupFromMachPort(port.0) };
            if surface.is_null() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let surface = unsafe { IOSurface::wrap_under_create_rule(surface) };
            let compatible = CFString::from(CVPixelBufferKeys::MetalCompatibility);
            let attrs = CFDictionary::<CFString, CFType>::from_CFType_pairs(&[(
                compatible,
                CFBoolean::true_value().as_CFType(),
            )]);
            let buffer = CVPixelBuffer::from_io_surface(&surface, Some(&attrs))
                .map_err(|status| io::Error::other(format!("IOSurface pixel buffer: {status}")))?;
            if buffer.get_pixel_format() != kCVPixelFormatType_32BGRA
                || (buffer.get_width(), buffer.get_height()) != (size.0 as usize, size.1 as usize)
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let retained = buffer.as_concrete_TypeRef();
            std::mem::forget(buffer);
            Ok(Buffer { retained, size })
        })
        .await
        .map_err(io::Error::other)?
    }
}

pub(super) struct Buffer {
    retained: CVPixelBufferRef,
    pub(super) size: (u32, u32),
}

// SAFETY: CF reference counts are thread-safe. The buffer's bytes are only sampled
// under the slot lease; this wrapper never changes its attachments or bytes.
unsafe impl Send for Buffer {}
unsafe impl Sync for Buffer {}

impl Buffer {
    pub(super) fn surface(
        &self,
        lease: Arc<dyn Any + Send + Sync>,
        drawn: Arc<dyn Fn(bool) + Send + Sync>,
    ) -> SurfaceSource {
        // SAFETY: self owns a reference to the live pixel buffer.
        let buffer = unsafe { CVPixelBuffer::wrap_under_get_rule(self.retained) };
        SurfaceSource::LeasedPixelBuffer(LeasedPixelBuffer {
            buffer,
            lease,
            drawn,
        })
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: drop the reference retained when importing the IOSurface.
        unsafe { core_foundation::base::CFRelease(self.retained.cast()) };
    }
}
