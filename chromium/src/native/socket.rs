//! Descriptor transport. Viz sends exactly one datagram per surface. The daemon
//! uses a byte stream and attaches its already-authorized viewer to the Q byte.
use anyhow::{ensure, Context, Result};
use rustix::net::{
    self, sockopt::socket_peercred, AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage,
    RecvFlags, ReturnFlags, SendFlags, SocketAddrUnix, SocketFlags, SocketType,
};
use std::{
    ffi::OsString,
    io::{self, IoSliceMut},
    mem::MaybeUninit,
    os::{
        fd::OwnedFd,
        unix::fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};
use tokio::{
    io::{unix::AsyncFd, Interest},
    net::UnixStream,
};

type Socket = AsyncFd<OwnedFd>;
const FLAGS: SocketFlags = SocketFlags::NONBLOCK.union(SocketFlags::CLOEXEC);

pub(super) struct Listener {
    fd: Socket,
    path: PathBuf,
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Listener {
    pub(super) fn bind(video: &Path, args: &mut Vec<OsString>) -> Result<Self> {
        ensure!(video.is_absolute(), "Expected an absolute display socket");
        let directory = video.parent().context("Missing display directory")?;
        let meta = directory.symlink_metadata()?;
        ensure!(
            meta.is_dir()
                && meta.mode() & 0o077 == 0
                && meta.uid() == rustix::process::geteuid().as_raw(),
            "Chromium needs a private display directory"
        );
        let fd = net::socket_with(AddressFamily::UNIX, SocketType::SEQPACKET, FLAGS, None)?;
        let path = directory.join("v.sock");
        net::bind(&fd, &SocketAddrUnix::new(&path)?)?;
        // Register only a listening socket. An unconnected SEQPACKET fd
        // reports EPOLLHUP, which Tokio remembers as permanent read closure;
        // accept would keep retrying EAGAIN and starve the control reader.
        if let Err(error) = net::listen(&fd, 4) {
            let _ = std::fs::remove_file(&path);
            return Err(error.into());
        }
        let listener = Self {
            fd: Socket::new(fd)?,
            path,
        };
        std::fs::set_permissions(&listener.path, std::fs::Permissions::from_mode(0o600))?;
        let mut flag = OsString::from("--kanto-frame-socket=");
        flag.push(&listener.path);
        args.push(flag);
        Ok(listener)
    }

    pub(super) async fn accept(&self, pid: u32) -> Result<Socket> {
        loop {
            let peer = self
                .fd
                .async_io(Interest::READABLE, |fd| {
                    net::accept_with(fd, FLAGS).map_err(Into::into)
                })
                .await?;
            let creds = socket_peercred(&peer)?;
            if creds.pid.as_raw_pid() == pid as i32 && creds.uid == rustix::process::geteuid() {
                return Ok(Socket::new(peer)?);
            }
        }
    }
}

fn receive(fd: &OwnedFd, bytes: &mut [u8]) -> io::Result<(usize, Vec<OwnedFd>)> {
    let mut storage = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(4))];
    let mut ancillary = RecvAncillaryBuffer::new(&mut storage);
    let msg = net::recvmsg(
        fd,
        &mut [IoSliceMut::new(bytes)],
        &mut ancillary,
        RecvFlags::CMSG_CLOEXEC,
    )?;
    if msg.bytes == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    if msg
        .flags
        .intersects(ReturnFlags::TRUNC | ReturnFlags::CTRUNC)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut files = Vec::new();
    for data in ancillary.drain() {
        if let RecvAncillaryMessage::ScmRights(fds) = data {
            files.extend(fds);
        }
    }
    Ok((msg.bytes, files))
}

pub(super) async fn packet(socket: &Socket, bytes: &mut [u8]) -> io::Result<(usize, Vec<OwnedFd>)> {
    socket
        .async_io(Interest::READABLE, |fd| receive(fd, bytes))
        .await
}

pub(super) async fn feedback(socket: &Socket, tag: u8, lease: u64) -> Result<()> {
    let mut data = [tag; 9];
    data[1..].copy_from_slice(&lease.to_le_bytes());
    let n = socket
        .async_io(Interest::WRITABLE, |fd| {
            net::send(fd, &data, SendFlags::NOSIGNAL).map_err(Into::into)
        })
        .await?;
    ensure!(n == data.len(), "Short frame feedback");
    Ok(())
}

pub(super) fn reader(stream: UnixStream) -> Result<(Socket, UnixStream)> {
    let stream = stream.into_std()?;
    let fd = Socket::new(stream.try_clone()?.into())?;
    Ok((fd, UnixStream::from_std(stream)?))
}

/// Read one complete command at a time. Never read past the tag: recvmsg on a
/// stream may coalesce earlier writes with the byte bearing a descriptor.
pub(super) async fn command(socket: &Socket) -> Result<([u8; 25], Option<OwnedFd>)> {
    let mut bytes = [0; 25];
    let (_, mut files) = packet(socket, &mut bytes[..1]).await?;
    let len = match bytes[0] {
        b'S' => 7,
        b'Q' => 9,
        b'O' => 2,
        b'P' | b'K' => 1,
        b'C' => 25,
        _ => anyhow::bail!("Unknown display command"),
    };
    ensure!(
        files.len() == usize::from(bytes[0] == b'Q'),
        "Invalid viewer descriptor count"
    );
    let mut offset = 1;
    while offset < len {
        let (n, extra) = packet(socket, &mut bytes[offset..len]).await?;
        ensure!(extra.is_empty(), "Unexpected display descriptor");
        offset += n;
    }
    Ok((bytes, files.pop()))
}
