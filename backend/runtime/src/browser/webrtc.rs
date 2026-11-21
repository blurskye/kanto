//! The daemon's input-only WebRTC peer. Every event needs the current input lease;
//! held buttons and keys are released when that lease or the connection ends.
use super::live::Viewer;
use crate::{execution::browser::helper::Caller, projects::effect::LiveAuthority};
use anyhow::{Context as _, Result};
use kanto_contracts::browser::{
    BrowserInput, BrowserInputEvent, BrowserInputLease, MAX_INPUT_MESSAGE, MAX_SCROLL,
};
use serde_json::json;
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use str0m::{
    change::SdpOffer,
    net::{Protocol, Receive},
    Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig,
};
use tokio::{net::UdpSocket, sync::mpsc, task::JoinSet};

const CONNECT_WAIT: Duration = Duration::from_secs(20);
const AUTHORITY_CHECK: Duration = Duration::from_secs(1);
const DATAGRAM: usize = 2000;
const MAX_ADDRESSES: usize = 6;
const INPUT_WAIT: Duration = Duration::from_secs(3);
const INPUT_QUEUE: usize = 256;
pub(crate) type InputCheck = Arc<dyn Fn(BrowserInputLease, bool) -> bool + Send + Sync>;

pub(crate) async fn answer(
    offer: &str,
    helper: Caller,
    authority: LiveAuthority,
    may_input: InputCheck,
) -> Result<(String, Viewer)> {
    let offer = SdpOffer::from_sdp_string(offer).context("The input offer is not valid SDP.")?;
    let mut rtc = RtcConfig::new()
        .set_ice_lite(true)
        .clear_codecs()
        .build(Instant::now());
    let mut sockets = Vec::new();
    for address in local_addresses() {
        let Ok(socket) = UdpSocket::bind(SocketAddr::new(address, 0)).await else {
            continue;
        };
        if let Ok(candidate) = Candidate::host(socket.local_addr()?, "udp") {
            rtc.add_local_candidate(candidate);
            sockets.push(Arc::new(socket));
        }
    }
    anyhow::ensure!(
        !sockets.is_empty(),
        "No network address is available for browser input."
    );
    let answer = rtc
        .sdp_api()
        .accept_offer(offer)
        .context("The input offer could not be accepted.")?;
    let peer = Peer {
        rtc,
        sockets,
        helper,
        authority,
        may_input,
        lease: None,
        viewer: format!("input-{:032x}", rand::random::<u128>()),
    };
    Ok((answer.to_sdp_string(), Box::pin(peer.run())))
}
struct Peer {
    rtc: Rtc,
    sockets: Vec<Arc<UdpSocket>>,
    helper: Caller,
    authority: LiveAuthority,
    may_input: InputCheck,
    viewer: String,
    lease: Option<BrowserInputLease>,
}
impl Peer {
    async fn run(mut self) {
        if let Err(error) = self.serve().await {
            tracing::debug!("browser input viewer ended: {error:#}");
        }
        self.release_all().await;
    }
    async fn serve(&mut self) -> Result<()> {
        let (input, mut events) = mpsc::channel(INPUT_QUEUE);
        let (helper, viewer) = (self.helper.clone(), self.viewer.clone());
        let authority = self.authority.clone();
        let may_input = self.may_input.clone();
        let mut worker = JoinSet::new();
        worker.spawn(async move {
            while let Some(event) = events.recv().await {
                let mut queued = vec![event];
                while let Ok(event) = events.try_recv() {
                    queued.push(event);
                }
                // Check the project once for this batch, and the cheap lease check
                // immediately before each effect (including events already queued).
                authority().await?;
                for event in coalesce(queued) {
                    let release = matches!(event, QueuedInput::Release);
                    let event = match event {
                        QueuedInput::Event(BrowserInput { lease, event }) => {
                            if !may_input(lease, false) {
                                json!({"kind": "release"})
                            } else {
                                json!(event)
                            }
                        }
                        QueuedInput::Release => json!({"kind": "release"}),
                    };
                    let result = helper
                        .input(json!({"viewer": viewer, "event": event}))
                        .await;
                    if !release {
                        result?;
                    }
                }
            }
            Ok(())
        });
        let result = self.serve_rtc(&input, &mut worker).await;
        worker.shutdown().await;
        result
    }
    async fn serve_rtc(
        &mut self,
        input: &mpsc::Sender<QueuedInput>,
        worker: &mut JoinSet<Result<()>>,
    ) -> Result<()> {
        let (inbound, mut received) = mpsc::channel::<(SocketAddr, SocketAddr, Vec<u8>)>(256);
        let mut readers = JoinSet::new();
        for socket in &self.sockets {
            let (socket, inbound) = (socket.clone(), inbound.clone());
            readers.spawn(async move {
                let local = socket.local_addr()?;
                let mut buffer = vec![0u8; DATAGRAM];
                loop {
                    let (read, source) = socket.recv_from(&mut buffer).await?;
                    if inbound
                        .send((local, source, buffer[..read].to_vec()))
                        .await
                        .is_err()
                    {
                        return Ok::<_, std::io::Error>(());
                    }
                }
            });
        }
        let mut check = tokio::time::interval(AUTHORITY_CHECK);
        let started = Instant::now();
        let mut connected = false;
        loop {
            let timeout = loop {
                match self.rtc.poll_output()? {
                    Output::Timeout(at) => break at,
                    Output::Transmit(transmit) => {
                        if let Some(socket) = self
                            .sockets
                            .iter()
                            .find(|s| s.local_addr().ok() == Some(transmit.source))
                        {
                            let _ = socket.try_send_to(&transmit.contents, transmit.destination);
                        }
                    }
                    Output::Event(event) => match event {
                        Event::Connected => connected = true,
                        Event::ChannelData(data) => self.input(&data.data, input).await?,
                        Event::IceConnectionStateChange(IceConnectionState::Disconnected)
                        | Event::Closed => return Ok(()),
                        _ => {}
                    },
                }
            };
            if !self.rtc.is_alive() || (!connected && started.elapsed() > CONNECT_WAIT) {
                return Ok(());
            }
            tokio::select! {
                result = worker.join_next() => {
                    return result.context("The browser input task stopped.")?
                        .context("The browser input task failed.")?;
                }
                datagram = received.recv() => {
                    let Some((local, source, contents)) = datagram else { return Ok(()) };
                    let Ok(receive) = Receive::new(Protocol::Udp, source, local, &contents) else { continue };
                    self.rtc.handle_input(Input::Receive(Instant::now(), receive))?;
                }
                _ = tokio::time::sleep(timeout.saturating_duration_since(Instant::now())) => {
                    self.rtc.handle_input(Input::Timeout(Instant::now()))?;
                }
                _ = check.tick() => {
                    if (self.authority)().await.is_err() { return Ok(()); }
                    if self.lease.is_some_and(|lease| !(self.may_input)(lease, false)) {
                        input.send(QueuedInput::Release).await
                            .context("The browser input task stopped.")?;
                        self.lease = None;
                    }
                },
            }
        }
    }
    async fn input(&mut self, message: &[u8], input: &mpsc::Sender<QueuedInput>) -> Result<()> {
        if message.len() > MAX_INPUT_MESSAGE {
            return Ok(());
        }
        let Ok(BrowserInput { lease, event }) = serde_json::from_slice::<BrowserInput>(message)
        else {
            return Ok(());
        };
        if event.validate().is_err() {
            return Ok(());
        }
        if !(self.may_input)(lease, true) {
            input
                .send(QueuedInput::Release)
                .await
                .context("The browser input task stopped.")?;
            return Ok(());
        }
        self.lease = Some(lease);
        if matches!(
            event,
            BrowserInputEvent::Move { .. } | BrowserInputEvent::Wheel { .. }
        ) {
            match input.try_send(QueuedInput::Event(BrowserInput { lease, event })) {
                Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => Ok(()),
                Err(error) => Err(error).context("The browser input task stopped."),
            }
        } else {
            input
                .send(QueuedInput::Event(BrowserInput { lease, event }))
                .await
                .context("The browser input task stopped.")
        }
    }
    async fn release_all(&self) {
        let _ = self
            .helper
            .call(
                "input",
                json!({"viewer": self.viewer, "event": {"kind": "release"}}),
                INPUT_WAIT,
            )
            .await;
    }
}

#[derive(Debug, PartialEq)]
enum QueuedInput {
    Event(BrowserInput),
    Release,
}

fn coalesce(events: Vec<QueuedInput>) -> Vec<QueuedInput> {
    use BrowserInputEvent::{Move, Wheel};
    use QueuedInput::Event;

    let mut merged = Vec::new();
    for event in events {
        match (merged.last_mut(), &event) {
            (
                Some(Event(BrowserInput {
                    lease,
                    event: Move { x, y },
                })),
                Event(BrowserInput {
                    lease: next_lease,
                    event:
                        Move {
                            x: next_x,
                            y: next_y,
                        },
                }),
            ) if lease == next_lease => {
                *x = *next_x;
                *y = *next_y;
            }
            (
                Some(Event(BrowserInput {
                    lease,
                    event: Wheel { x, y, dx, dy },
                })),
                Event(BrowserInput {
                    lease: next_lease,
                    event:
                        Wheel {
                            x: next_x,
                            y: next_y,
                            dx: next_dx,
                            dy: next_dy,
                        },
                }),
            ) if lease == next_lease => {
                *x = *next_x;
                *y = *next_y;
                *dx += next_dx;
                *dy += next_dy;
            }
            _ => merged.push(event),
        }
    }
    for event in &mut merged {
        if let Event(BrowserInput {
            event: Wheel { dx, dy, .. },
            ..
        }) = event
        {
            *dx = dx.clamp(-(MAX_SCROLL as f64), MAX_SCROLL as f64);
            *dy = dy.clamp(-(MAX_SCROLL as f64), MAX_SCROLL as f64);
        }
    }
    merged
}

/// Loopback and this computer's IPv4 addresses, as candidates. The viewer reaches one
/// of them directly; reaching a runtime across the internet needs a relay, which is
/// not part of this connection.
fn local_addresses() -> Vec<IpAddr> {
    let mut addresses = vec![IpAddr::V4(Ipv4Addr::LOCALHOST)];
    let mut interfaces: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills a list this function frees with freeifaddrs below, and
    // each entry is read only while that list is alive.
    unsafe {
        if libc::getifaddrs(&mut interfaces) != 0 {
            return addresses;
        }
        let mut entry = interfaces;
        while !entry.is_null() {
            let interface = &*entry;
            let up = interface.ifa_flags & libc::IFF_UP as u32 != 0;
            let loopback = interface.ifa_flags & libc::IFF_LOOPBACK as u32 != 0;
            if up
                && !loopback
                && !interface.ifa_addr.is_null()
                && i32::from((*interface.ifa_addr).sa_family) == libc::AF_INET
            {
                let address = &*(interface.ifa_addr as *const libc::sockaddr_in);
                let ip = IpAddr::V4(Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr)));
                if !addresses.contains(&ip) {
                    addresses.push(ip);
                }
            }
            entry = interface.ifa_next;
        }
        libc::freeifaddrs(interfaces);
    }
    addresses.truncate(MAX_ADDRESSES);
    addresses
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(event: BrowserInputEvent) -> QueuedInput {
        QueuedInput::Event(BrowserInput {
            lease: BrowserInputLease([1; 16]),
            event,
        })
    }
    #[test]
    fn wheels_sum_and_clamp_at_the_latest_position() {
        let wheel = |x, y, dx, dy| event(BrowserInputEvent::Wheel { x, y, dx, dy });
        assert_eq!(
            coalesce(vec![wheel(0.1, 0.2, 3.0, -4.0), wheel(0.8, 0.9, 5.0, -6.0)]),
            vec![wheel(0.8, 0.9, 8.0, -10.0)]
        );
        let limit = MAX_SCROLL as f64;
        assert_eq!(
            coalesce(vec![
                wheel(0.1, 0.2, limit, -limit),
                wheel(0.8, 0.9, limit, -limit)
            ]),
            vec![wheel(0.8, 0.9, limit, -limit)]
        );
        assert_eq!(
            coalesce(vec![
                wheel(0.1, 0.2, limit, -limit),
                wheel(0.3, 0.4, limit, -limit),
                wheel(0.8, 0.9, -limit, limit),
            ]),
            vec![wheel(0.8, 0.9, limit, -limit)]
        );
    }

    #[test]
    fn moves_keep_only_the_latest_position() {
        let first = event(BrowserInputEvent::Move { x: 0.1, y: 0.2 });
        let last = event(BrowserInputEvent::Move { x: 0.8, y: 0.9 });
        assert_eq!(
            coalesce(vec![first, last]),
            vec![event(BrowserInputEvent::Move { x: 0.8, y: 0.9 })]
        );
        assert!(coalesce(Vec::new()).is_empty());
    }

    #[test]
    fn buttons_keys_and_releases_keep_order_and_split_runs() {
        use BrowserInputEvent::{Button, Key, Move, Wheel};
        let wheel = || {
            event(Wheel {
                x: 0.5,
                y: 0.5,
                dx: 1.0,
                dy: 2.0,
            })
        };
        let movement = || event(Move { x: 0.2, y: 0.3 });
        let button = |down| {
            event(Button {
                x: 0.5,
                y: 0.5,
                button: 0,
                down,
            })
        };
        let key = |down| {
            event(Key {
                code: "KeyA".into(),
                key: "a".into(),
                down,
            })
        };
        let events = || {
            vec![
                wheel(),
                button(true),
                wheel(),
                button(false),
                wheel(),
                key(true),
                wheel(),
                key(false),
                wheel(),
                QueuedInput::Release,
                wheel(),
                movement(),
                wheel(),
                movement(),
                button(true),
                movement(),
                button(false),
                movement(),
                key(true),
                movement(),
                key(false),
                movement(),
                QueuedInput::Release,
                movement(),
            ]
        };
        assert_eq!(coalesce(events()), events());
    }

    #[test]
    fn loopback_is_always_a_candidate() {
        let addresses = local_addresses();
        assert_eq!(addresses[0], IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert!(addresses.len() <= MAX_ADDRESSES);
    }
}
