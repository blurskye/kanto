use anyhow::{ensure, Result};
use std::{
    io::{Cursor, Read},
    os::fd::OwnedFd,
};
use tokio::sync::mpsc;

pub(super) struct Plane {
    pub fd: OwnedFd,
    pub stride: u32,
    pub offset: u64,
    pub size: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Feedback {
    Release(u64),
    SharedMemory(u64),
}

pub(super) struct Frame {
    pub generation: u32,
    pub lease: u64,
    pub captured: u64,
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub modifier: u64,
    pub planes: Vec<Plane>,
    pub release: Option<mpsc::Sender<Feedback>>,
}

// The viewer and encoder both keep an Arc until they finish reading. Returning
// an FD is insufficient: Viz can recycle its backing store on the next draw.
impl Drop for Frame {
    fn drop(&mut self) {
        if let Some(queue) = self.release.take() {
            // The receiver reserves one entry per outstanding lease.
            let _ = queue.try_send(Feedback::Release(self.lease));
        }
    }
}

impl Frame {
    pub(super) fn parse(bytes: &[u8], files: Vec<OwnedFd>) -> Result<Self> {
        fn take<const N: usize>(reader: &mut Cursor<&[u8]>) -> std::io::Result<[u8; N]> {
            let mut field = [0; N];
            reader.read_exact(&mut field)?;
            Ok(field)
        }
        let mut r = Cursor::new(bytes);
        ensure!(take::<1>(&mut r)? == *b"F", "Unknown surface packet");
        let generation = u32::from_le_bytes(take(&mut r)?);
        let lease = u64::from_le_bytes(take(&mut r)?);
        let captured = u64::from_le_bytes(take(&mut r)?);
        let width = u32::from_le_bytes(take(&mut r)?);
        let height = u32::from_le_bytes(take(&mut r)?);
        let fourcc = u32::from_le_bytes(take(&mut r)?);
        let modifier = u64::from_le_bytes(take(&mut r)?);
        let [count] = take(&mut r)?;
        ensure!(
            (1..=4096).contains(&width) && (1..=4096).contains(&height),
            "Invalid surface size"
        );
        ensure!(
            (1..=4).contains(&count) && files.len() == usize::from(count),
            "Invalid plane count"
        );
        let mut planes = Vec::with_capacity(files.len());
        for fd in files {
            let stride = u32::from_le_bytes(take(&mut r)?);
            let offset = u64::from_le_bytes(take(&mut r)?);
            let size = u64::from_le_bytes(take(&mut r)?);
            ensure!(
                (1..=65536).contains(&stride)
                    && size > 0
                    && offset.checked_add(size).is_some_and(|n| n <= 512 << 20),
                "Invalid surface plane layout"
            );
            planes.push(Plane {
                fd,
                stride,
                offset,
                size,
            });
        }
        ensure!(r.position() == bytes.len() as u64, "Trailing surface data");
        Ok(Self {
            generation,
            lease,
            captured,
            width,
            height,
            fourcc,
            modifier,
            planes,
            release: None,
        })
    }
}
