use super::*;
use rustix::net::{
    self, AddressFamily, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketFlags,
    SocketType,
};
use std::{io::IoSlice, mem::MaybeUninit, os::fd::AsFd};

fn pair(kind: SocketType) -> (OwnedFd, AsyncFd<OwnedFd>) {
    let (source, reader) = net::socketpair(
        AddressFamily::UNIX,
        kind,
        SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
        None,
    )
    .unwrap();
    (source, AsyncFd::new(reader).unwrap())
}

fn with_fd(socket: &OwnedFd, bytes: &[u8], file: &OwnedFd) {
    let mut storage = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut anc = SendAncillaryBuffer::new(&mut storage);
    let fds = [file.as_fd()];
    assert!(anc.push(SendAncillaryMessage::ScmRights(&fds)));
    assert_eq!(
        net::sendmsg(
            socket,
            &[IoSlice::new(bytes)],
            &mut anc,
            SendFlags::NOSIGNAL
        )
        .unwrap(),
        bytes.len()
    );
}

fn picture(lease: u64) -> Vec<u8> {
    let mut bytes = vec![b'F'];
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(lease.to_le_bytes());
    bytes.extend(1234u64.to_le_bytes());
    bytes.extend(800u32.to_le_bytes());
    bytes.extend(600u32.to_le_bytes());
    bytes.extend(b"XR24");
    bytes.extend(0u64.to_le_bytes());
    bytes.push(1);
    bytes.extend(3200u32.to_le_bytes());
    bytes.extend(0u64.to_le_bytes());
    bytes.extend(1_920_000u64.to_le_bytes());
    bytes
}

async fn released(peer: &AsyncFd<OwnedFd>) -> u64 {
    let mut bytes = [0; 9];
    let (n, fds) = timeout(Duration::from_secs(1), socket::packet(peer, &mut bytes))
        .await
        .unwrap()
        .unwrap();
    assert!(fds.is_empty());
    assert_eq!(n, 9);
    assert_eq!(bytes[0], b'D');
    u64::from_le_bytes(bytes[1..].try_into().unwrap())
}

#[tokio::test]
async fn descriptor_belongs_only_to_admitted_viewer_even_with_coalesced_commands() {
    let (daemon, helper) = pair(SocketType::STREAM);
    let (viewer, peer) = pair(SocketType::STREAM);
    net::send(&daemon, b"SKLMNOPK", SendFlags::NOSIGNAL).unwrap();
    with_fd(&daemon, b"Q", &viewer);
    net::send(&daemon, b"12345678O\0", SendFlags::NOSIGNAL).unwrap();
    let (start, fd) = socket::command(&helper).await.unwrap();
    assert_eq!(&start[..7], b"SKLMNOP");
    assert!(fd.is_none());
    assert_eq!(socket::command(&helper).await.unwrap().0[0], b'K');
    let (q, fd) = socket::command(&helper).await.unwrap();
    assert_eq!(&q[..9], b"Q12345678");
    net::send(fd.unwrap(), b"x", SendFlags::NOSIGNAL).unwrap();
    let mut bytes = [0];
    socket::packet(&peer, &mut bytes).await.unwrap();
    assert_eq!(&bytes, b"x");
    assert_eq!(&socket::command(&helper).await.unwrap().0[..2], b"O\0");
}

#[tokio::test]
async fn viz_reuses_a_surface_only_after_both_readers_finish_and_stale_frames_never_publish() {
    let (viz, helper) = pair(SocketType::SEQPACKET);
    let viz = AsyncFd::new(viz).unwrap();
    let (pictures, mut frames) = watch::channel(None);
    let (seen, _) = watch::channel(0);
    let (active, gate) = watch::channel(Active {
        generation: 1,
        capture_epoch: 1,
    });
    let view = View {
        session: "front".into(),
        width: 800,
        height: 600,
    };
    let worker = tokio::spawn(surfaces(helper, 1, view, pictures.clone(), seen, gate));
    let file: OwnedFd = std::fs::File::open("/dev/null").unwrap().into();
    with_fd(viz.get_ref(), &picture(1), &file);
    timeout(Duration::from_secs(1), frames.changed())
        .await
        .unwrap()
        .unwrap();
    let desktop = frames.borrow_and_update().clone().unwrap();
    let encoder = desktop.clone();
    active.send_replace(Active {
        generation: 2,
        capture_epoch: 1,
    });
    pictures.send_replace(None);
    drop(desktop);
    with_fd(viz.get_ref(), &picture(2), &file);
    assert_eq!(released(&viz).await, 2);
    assert!(frames.borrow().is_none());
    drop(encoder);
    assert_eq!(released(&viz).await, 1);
    drop(viz);
    assert!(worker.await.unwrap().1.is_err());
}

#[test]
fn truncated_metadata_and_wrong_plane_count_are_rejected() {
    let bytes = picture(3);
    assert!(Frame::parse(&bytes, vec![]).is_err());
    for n in 0..bytes.len() {
        let fd = std::fs::File::open("/dev/null").unwrap();
        assert!(Frame::parse(&bytes[..n], vec![fd.into()]).is_err());
    }
}

#[tokio::test]
async fn queued_packets_cannot_follow_the_viewer_into_a_different_tab_or_resume() {
    use tokio::io::AsyncReadExt;
    let (writer, mut daemon) = UnixStream::pair().unwrap();
    let (reports, feedback) = mpsc::channel(2);
    let (video, packets) = mpsc::channel(8);
    let (pcm, audio) = mpsc::channel(2);
    let (_active, gate) = watch::channel(Active {
        generation: 2,
        capture_epoch: 1,
    });
    let (_updates, demand) = watch::channel(Demand {
        capture: true,
        capture_epoch: 1,
        video: Encoding {
            enabled: true,
            epoch: 3,
            ..Default::default()
        },
    });
    // Pretend the socket stopped draining while we switched tabs and
    // went local-only. Feed a complete obsolete GOP ahead of the new IDR.
    for tag in b"HCF" {
        video.try_send((1, 3, vec![*tag, 1])).unwrap();
        video.try_send((2, 2, vec![*tag, 2])).unwrap();
    }
    pcm.try_send((1, vec![b'U', 1])).unwrap();
    pcm.try_send((2, vec![b'U', 3])).unwrap();
    reports.try_send(vec![b'Q', 3]).unwrap();
    video.try_send((2, 3, vec![b'F', 3])).unwrap();
    let task = tokio::spawn(write(writer, feedback, packets, audio, gate, demand));
    timeout(Duration::from_secs(2), async {
        let mut tags = Vec::new();
        for _ in 0..3 {
            assert_eq!(daemon.read_u32_le().await.unwrap(), 2);
            tags.push(daemon.read_u8().await.unwrap());
            assert_eq!(daemon.read_u8().await.unwrap(), 3);
        }
        tags.sort_unstable();
        assert_eq!(tags, b"FQU");
    })
    .await
    .unwrap();
    drop(reports);
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_coalesced_stop_and_restart_retires_pcm_but_local_only_does_not() {
    let (daemon, reader) = pair(SocketType::STREAM);
    let (updates, demand) = watch::channel(Demand::default());
    let (_pictures, frames) = watch::channel(None);
    let (reports, _feedback) = mpsc::channel(1);
    let task = tokio::spawn(commands(reader, updates, frames, reports));
    let start = b"S\x1e\0\x40\x42\x0f\0";
    let send = |data: &[u8]| {
        assert_eq!(
            net::send(&daemon, data, SendFlags::NOSIGNAL).unwrap(),
            data.len()
        )
    };
    let until = async |epoch: u64| {
        timeout(Duration::from_secs(2), async {
            let mut rx = demand.clone();
            let next = rx.wait_for(|d| d.video.epoch == epoch).await.unwrap();
            *next
        })
        .await
        .unwrap()
    };
    send(start);
    let first = until(1).await;
    let live = Active {
        generation: 7,
        capture_epoch: first.capture_epoch,
    };
    send(b"O\0O\x01");
    assert!(live.accepts(7, until(2).await));
    send(start);
    assert!(live.accepts(7, until(3).await));
    send(&[&b"P"[..], start].concat());
    let restarted = until(4).await;
    assert!(restarted.capture);
    assert!(!live.accepts(7, restarted));
    drop(daemon);
    assert!(task.await.unwrap().is_err());
}
