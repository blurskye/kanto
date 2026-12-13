//! The only side of the broker that handles Chromium's challenge.
use super::{hex_token, unique_fields};
use anyhow::{bail, ensure, Context, Result};
use rustix::{
    io::Errno,
    net::{
        self, sockopt::socket_peercred, AddressFamily, RecvAncillaryBuffer, RecvFlags, ReturnFlags,
        SendFlags, SocketAddrUnix, SocketFlags, SocketType,
    },
    process::{geteuid, waitid, WaitId, WaitIdOptions},
};
use serde_json::Value;
use std::{
    io::IoSliceMut,
    os::fd::{AsRawFd, OwnedFd},
    time::Duration,
};

const FLAGS: SocketFlags = SocketFlags::NONBLOCK.union(SocketFlags::CLOEXEC);
const MAX_PACKET: usize = 65_536;

enum Phase {
    Listening,
    Waiting,
    Prompt,
    Shown(Duration),
    Enabled(String),
    Sent,
}

pub(super) struct Channel {
    fd: OwnedFd,
    phase: Phase,
    prompt: Option<Value>,
    // A queued packet is not evidence the UI saw that state.
    reported: bool,
}

impl Channel {
    pub(super) fn listen(name: &str) -> Result<Self> {
        ensure!(hex_token(name), "Invalid Store endpoint");
        let fd = net::socket_with(AddressFamily::UNIX, SocketType::SEQPACKET, FLAGS, None)?;
        net::bind(&fd, &SocketAddrUnix::new_abstract_name(name.as_bytes())?)?;
        net::listen(&fd, 1)?;
        Ok(Self {
            fd,
            phase: Phase::Listening,
            prompt: None,
            reported: false,
        })
    }

    pub(super) fn listening(&self) -> bool {
        matches!(self.phase, Phase::Listening)
    }

    pub(super) fn modal(&self) -> bool {
        self.prompt.is_some()
    }

    pub(super) fn advance(
        &mut self,
        pid: u32,
        target: &str,
        extension: &str,
        now: Duration,
    ) -> Result<()> {
        if self.listening() {
            let peer = match net::accept_with(&self.fd, FLAGS) {
                Ok(peer) => peer,
                Err(Errno::AGAIN) => return Ok(()),
                Err(error) => return Err(error.into()),
            };
            // Reject a second queued connection. Drop the listener immediately.
            quiet(&self.fd)?;
            self.fd = peer;
            let creds = socket_peercred(&self.fd)?;
            ensure!(
                matches_child(creds.pid.as_raw_pid(), creds.uid.as_raw(), pid),
                "Wrong Store peer"
            );
            // Observe without reaping: Browser remains the sole child owner.
            let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
            ensure!(
                waitid(WaitId::Pid(creds.pid), options)?.is_none(),
                "Browser exited"
            );
            self.phase = Phase::Waiting;
        }
        if !readable(&self.fd)? {
            return Ok(());
        }
        let bytes = receive(&self.fd)?;
        quiet(&self.fd)?;
        match self.phase {
            Phase::Waiting => {
                self.prompt = Some(prompt(&bytes, target, extension)?);
                self.phase = Phase::Prompt;
            }
            Phase::Shown(at) if now >= at + Duration::from_millis(500) => {
                let token = bytes
                    .strip_prefix(b"enable ")
                    .context("Expected Store enable")?;
                ensure!(
                    token.len() == 32
                        && token.iter().all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'F')),
                    "Invalid Store enable"
                );
                self.phase = Phase::Enabled(std::str::from_utf8(token)?.to_owned());
            }
            _ => bail!("Unexpected Store packet"),
        }
        self.reported = false;
        Ok(())
    }

    pub(super) fn act(
        &mut self,
        action: &str,
        target: &str,
        extension: &str,
        now: Duration,
    ) -> Result<()> {
        match (&self.phase, action) {
            (_, "poll") | (Phase::Sent, _) => return Ok(()),
            (_, "cancel") if self.modal() => send(&self.fd, "cancel")?,
            (Phase::Prompt, "shown") if self.reported => {
                send(&self.fd, &format!("shown {target} {extension}"))?;
                self.phase = Phase::Shown(now);
                return Ok(());
            }
            (Phase::Enabled(token), choice) if self.reported => {
                let sites = self
                    .prompt
                    .as_ref()
                    .is_some_and(|p| p.get("sites").is_some());
                let choice = match (sites, choice) {
                    (true, "accept_on_click") => "on_click",
                    (true, "accept_all_sites") => "all_sites",
                    (false, "accept_no_choice") => "no_choice",
                    _ => bail!("Invalid Store choice"),
                };
                send(&self.fd, &format!("accept {token} {choice}"))?;
            }
            _ => bail!("Store request closed"),
        }
        // Chromium checks for extra packets and hangup before consuming accept.
        // Report closure to the client but retain a quiet socket until EOF.
        self.phase = Phase::Sent;
        self.prompt = None;
        Ok(())
    }

    pub(super) fn report(&mut self, reply: &mut Value) {
        let state = match self.phase {
            Phase::Listening | Phase::Waiting => "armed",
            Phase::Prompt | Phase::Shown(_) => "prompt",
            Phase::Enabled(_) => "enabled",
            Phase::Sent => return,
        };
        reply["state"] = Value::from(state);
        if let Some(prompt) = &self.prompt {
            reply["prompt"] = prompt.clone();
        }
        self.reported = true;
    }
}

fn matches_child(pid: i32, uid: u32, child: u32) -> bool {
    pid > 1 && pid as u32 == child && uid == geteuid().as_raw()
}

fn readable(fd: &OwnedFd) -> Result<bool> {
    let mut poll = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN | libc::POLLRDHUP,
        revents: 0,
    };
    // SAFETY: one live pollfd, no retained pointers, zero timeout.
    let n = unsafe { libc::poll(&mut poll, 1, 0) };
    ensure!(
        n == 0 || (n == 1 && poll.revents == libc::POLLIN),
        "Store peer disconnected"
    );
    Ok(n == 1)
}

fn quiet(fd: &OwnedFd) -> Result<()> {
    ensure!(!readable(fd)?, "Unexpected Store data");
    Ok(())
}

fn receive(fd: &OwnedFd) -> Result<Vec<u8>> {
    let mut bytes = vec![0; MAX_PACKET];
    let packet = net::recvmsg(
        fd,
        &mut [IoSliceMut::new(&mut bytes)],
        &mut RecvAncillaryBuffer::new(&mut []),
        RecvFlags::CMSG_CLOEXEC,
    )?;
    ensure!(
        packet.bytes > 0
            && !packet
                .flags
                .intersects(ReturnFlags::TRUNC | ReturnFlags::CTRUNC),
        "Invalid Store record"
    );
    bytes.truncate(packet.bytes);
    Ok(bytes)
}

fn send(fd: &OwnedFd, packet: &str) -> Result<()> {
    quiet(fd)?;
    ensure!(
        packet.len() <= 96
            && net::send(fd, packet.as_bytes(), SendFlags::NOSIGNAL)? == packet.len(),
        "Store send failed"
    );
    Ok(())
}

fn prompt(bytes: &[u8], target: &str, extension: &str) -> Result<Value> {
    ensure!(
        bytes.first() == Some(&b'{') && bytes.last() == Some(&b'}'),
        "Invalid Store framing"
    );
    let mut value: Value = serde_json::from_slice(bytes)?;
    let warnings = value["warnings"].as_array().context("Missing warnings")?;
    let heading = !warnings.is_empty();
    let sites = value.get("sites");
    let strings = |v: &Value, keys: &[&str]| keys.iter().all(|key| v[*key].is_string());
    let exact = |v: &Value, keys: &[&str]| {
        v.as_object().is_some_and(|o| o.len() == keys.len()) && strings(v, keys)
    };
    ensure!(
        unique_fields(bytes, &value)
            && value
                .as_object()
                .is_some_and(|o| o.len() == 8 + usize::from(heading) + usize::from(sites.is_some()))
            && value["v"].as_u64() == Some(1)
            && value["target"] == target
            && value["id"] == extension
            && strings(&value, &["version", "title", "accept", "cancel"])
            && value.get("heading").is_some() == heading
            && (!heading || value["heading"].is_string())
            && warnings.iter().all(|w| exact(w, &["message", "details"]))
            && sites.is_none_or(|s| exact(s, &["heading", "on_click", "all_sites"])),
        "Invalid Store prompt"
    );
    let object = value.as_object_mut().context("Missing Store data")?;
    object.remove("target");
    object.remove("v");
    Ok(value)
}

#[cfg(test)]
mod tests;
