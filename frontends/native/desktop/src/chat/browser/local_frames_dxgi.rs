use super::super::local_frame_wire::{u32_at, u64_at};
use gpui::{D3d11Format, D3d11Surface, SurfaceSource, YuvRange};
use kanto_platform::private_file::{owner_process, pipe_server_is_owner};
use std::{
    any::Any,
    io,
    os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle},
    path::Path,
    sync::Arc,
};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use windows_sys::Win32::{
    Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS},
    System::Threading::{GetCurrentProcess, PROCESS_DUP_HANDLE},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::chat::browser) struct LocalTarget(pub u64);

impl LocalTarget {
    pub(super) fn hello(&self) -> Vec<u8> {
        let mut hello = vec![b'H'];
        hello.extend(self.0.to_le_bytes());
        hello
    }
}

pub(super) async fn connect(path: &Path) -> io::Result<NamedPipeClient> {
    if !path
        .to_string_lossy()
        .starts_with(r"\\.\pipe\kanto-frames-")
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let pipe = ClientOptions::new().open(path)?;
    if !pipe_server_is_owner(pipe.as_raw_handle())? {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(pipe)
}

pub(super) struct Shares {
    engine: OwnedHandle,
    target: LocalTarget,
}

impl Shares {
    pub(super) async fn negotiate(welcome: Vec<u8>, target: LocalTarget) -> io::Result<Self> {
        if welcome.len() != 5 || welcome[0] != b'J' {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let engine = owner_process(u32_at(&welcome, 1), PROCESS_DUP_HANDLE)?
            .ok_or(io::ErrorKind::PermissionDenied)?;
        Ok(Self { engine, target })
    }

    pub(super) async fn import(
        &mut self,
        _: u32,
        _: u8,
        size: (u32, u32),
        key: u64,
        metadata: &[u8],
    ) -> io::Result<Buffer> {
        if metadata.len() != 8 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let source =
            usize::try_from(u64_at(metadata, 0)).map_err(|_| io::ErrorKind::InvalidData)?;
        if source == 0 || source >= isize::MAX as usize {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut handle = std::ptr::null_mut();
        // SAFETY: the engine process is pinned and verified same-user, the resource
        // handle belongs to that process, and the output pointer is writable.
        let copied = unsafe {
            DuplicateHandle(
                self.engine.as_raw_handle(),
                source as _,
                GetCurrentProcess(),
                &mut handle,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        };
        if copied == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: DuplicateHandle created one handle in this process.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        Ok(Buffer {
            handle,
            size,
            key,
            adapter: self.target.0,
        })
    }
}

pub(super) struct Buffer {
    handle: OwnedHandle,
    pub(super) size: (u32, u32),
    key: u64,
    adapter: u64,
}

impl Buffer {
    pub(super) fn surface(
        &self,
        lease: Arc<dyn Any + Send + Sync>,
        drawn: Arc<dyn Fn(bool) + Send + Sync>,
    ) -> io::Result<SurfaceSource> {
        Ok(SurfaceSource::D3d11(D3d11Surface {
            key: self.key,
            handle: self.handle.as_raw_handle() as isize,
            adapter: self.adapter,
            width: self.size.0,
            height: self.size.1,
            texture_width: self.size.0,
            texture_height: self.size.1,
            format: D3d11Format::Bgra,
            range: YuvRange::Full,
            keep_alive: lease,
            drawn: Some(drawn),
        }))
    }
}
