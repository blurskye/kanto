//! Client-side machine pairing and registry for native clients.
//!
//! Compiled without the `server` feature so native shells (Android, desktop)
//! can pair with a host directly and remember the machines they trust. All
//! Iroh work — ticket parsing, endpoint identity, dialing, device credentials —
//! stays behind this module; callers only see opaque profiles.
//!
//! Machine records live in `client-profiles.json` under [`data_dir`], written
//! 0600. Every change to them is read, modified and rewritten while holding
//! `client-profiles.lock`, so concurrent writers never lose each other's update.
//! The device profile ([`profile`]) does the same under `device-profile.lock`;
//! the two locks are never held together.
//! The device secret is transport-only and never leaves this module.

pub mod profile;

use std::{path::PathBuf, sync::OnceLock, time::Duration};

use base64::Engine;
use kanto_contracts::machines::{
    ClaimRemoteOwnerRequest, IrohTicketInspection, RemoteServerProfile, SavedMachine,
};
use kanto_iroh_transport::{
    identity::{encode, load_or_create_secret, random_id},
    inspection::{fingerprint, parse_live_ticket, response_error, UNREACHABLE},
    BootstrapClient, BootstrapRequest, BootstrapResponse, ControlRequest, ControlResponse,
    KantoTicket, NetworkMode, PROTOCOL_VERSION,
};
use kanto_platform::clock::unix_timestamp;
use kanto_platform::private_file::{lock_private, write_private};
use rand::Rng;

use crate::iroh::IrohConnection;

/// Machine records file. The name predates the registry DTO and stays stable so
/// existing daemon-side pairings are never lost.
pub(crate) const CLIENT_PROFILES_FILE: &str = "client-profiles.json";
/// Stable companion that carries the registry lock: every write replaces the
/// registry file, so a lock on its own inode would exclude nobody.
const CLIENT_PROFILES_LOCK_FILE: &str = "client-profiles.lock";
const CLIENT_SECRET_FILE: &str = "iroh-client-secret";
const PROTOCOL_CALL_TIMEOUT: Duration = Duration::from_secs(30);
const PROTOCOL_CLAIM_TIMEOUT: Duration = Duration::from_secs(45);

static CLIENT_DIR: OnceLock<PathBuf> = OnceLock::new();
// One endpoint for this native installation, shared across independent peer
// credentials. Rebinding the same key for background delivery would compete
// with the foreground connection at the relay. Owned for the process lifetime.
static CLIENT: tokio::sync::OnceCell<BootstrapClient> = tokio::sync::OnceCell::const_new();

/// The shell sets the writable client directory once at startup (Android passes
/// its app data dir). Later calls are ignored; tests use `KANTO_CLIENT_DIR`.
pub fn set_data_dir(path: PathBuf) {
    let _ = CLIENT_DIR.set(path);
}

/// Actual shell-initialized custody only; never environment/HOME fallback.
pub fn initialized_data_dir() -> Option<PathBuf> {
    CLIENT_DIR.get().cloned()
}

/// Confirm actual Activity custody once. An earlier different root is never
/// replaced, and initialization failure cannot silently select another directory.
pub fn set_verified_data_dir(path: PathBuf) -> anyhow::Result<()> {
    anyhow::ensure!(
        path.is_absolute(),
        "The native app files directory must be absolute."
    );
    match CLIENT_DIR.set(path.clone()) {
        Ok(()) => Ok(()),
        Err(_) => {
            anyhow::ensure!(
                CLIENT_DIR.get() == Some(&path),
                "The captured native files directory differs; no replacement was selected."
            );
            Ok(())
        }
    }
}

/// Resolve the client directory: explicit shell path, then desktop environment
/// overrides/home. Android requires its actual initialized app files directory.
pub fn data_dir() -> anyhow::Result<PathBuf> {
    if let Some(path) = CLIENT_DIR.get() {
        return Ok(path.clone());
    }
    #[cfg(target_os = "android")]
    anyhow::bail!(
        "Android app files custody is not initialized; no fallback directory was selected."
    );
    #[cfg(not(target_os = "android"))]
    {
        if let Some(path) = std::env::var_os("KANTO_CLIENT_DIR") {
            return Ok(path.into());
        }
        kanto_platform::paths::default_data_dir()
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct StoredProfile {
    pub(crate) profile: RemoteServerProfile,
    pub(crate) endpoint_ticket: String,
    #[serde(default)]
    pub(crate) device_secret: String,
    #[serde(default)]
    pub(crate) pending: bool,
    #[serde(default)]
    pub(crate) default: bool,
}

/// Every paired machine, newest record last, with its default marker.
pub fn list_machines() -> anyhow::Result<Vec<SavedMachine>> {
    Ok(read_profiles()?
        .into_iter()
        .filter(|stored| !stored.pending)
        .map(|stored| SavedMachine {
            profile: stored.profile,
            is_default: stored.default,
        })
        .collect())
}

/// The machine the shell should connect to on launch, when one is marked.
pub fn default_machine() -> anyhow::Result<Option<SavedMachine>> {
    Ok(list_machines()?
        .into_iter()
        .find(|machine| machine.is_default))
}

/// Mark one machine as the launch default.
pub fn set_default(id: &str) -> anyhow::Result<()> {
    let _lock = lock_profiles()?;
    let stored = read_profiles()?;
    anyhow::ensure!(
        stored
            .iter()
            .any(|saved| saved.profile.id == id && !saved.pending),
        "That machine is not paired."
    );
    let mut stored = stored;
    for saved in &mut stored {
        saved.default = !saved.pending && saved.profile.id == id;
    }
    write_profiles(&stored)
}

/// Open the app with the machine picker instead of an automatic connection.
pub fn clear_default() -> anyhow::Result<()> {
    let _lock = lock_profiles()?;
    let mut stored = read_profiles()?;
    for saved in &mut stored {
        saved.default = false;
    }
    write_profiles(&stored)
}

/// Forget a machine and its device credential on this device.
pub fn forget(id: &str) -> anyhow::Result<()> {
    let _lock = lock_profiles()?;
    let mut stored = read_profiles()?;
    let before = stored.len();
    stored.retain(|saved| saved.profile.id != id);
    anyhow::ensure!(stored.len() != before, "That machine is not paired.");
    write_profiles(&stored)
}

fn parse_ticket(value: &str) -> anyhow::Result<KantoTicket> {
    let ticket = value.parse::<KantoTicket>().map_err(|_| {
        anyhow::anyhow!("That isn't a pairing ticket; copy it again from the other machine.")
    })?;
    anyhow::ensure!(
        ticket.supports_current_protocol(),
        "This pairing ticket is from a different Kanto Bot version; update both machines."
    );
    Ok(ticket)
}

/// Verify a one-time ticket and show the server identity it belongs to.
pub async fn inspect_ticket(ticket: &str) -> anyhow::Result<IrohTicketInspection> {
    let parsed = parse_ticket(ticket)?;
    let client = native_client().await?;
    if let Some(profile) = finish_interrupted_pairing(&client, &parsed).await? {
        return Ok(IrohTicketInspection {
            server_name: profile.label,
            endpoint_id: profile.endpoint_id,
            endpoint_fingerprint: profile.endpoint_fingerprint,
            purpose: "pair_device".into(),
            expires_at: parsed.expires_at(),
            owner_configured: true,
        });
    }
    let ticket = parse_live_ticket(ticket, unix_timestamp())?;
    kanto_iroh_transport::inspection::inspect_ticket(&client, &ticket).await
}

/// Claim ownership of a fresh server and pair this device as its administrator.
pub async fn claim_owner(request: ClaimRemoteOwnerRequest) -> anyhow::Result<RemoteServerProfile> {
    let ticket = parse_ticket(&request.ticket)?;
    let device_name = profile::for_pairing(request.device_name)?;
    let client = native_client().await?;
    if let Some(profile) = finish_interrupted_pairing(&client, &ticket).await? {
        return Ok(profile);
    }
    let ticket = parse_live_ticket(&request.ticket, unix_timestamp())?;
    let (profile_id, requested_device_id, device_secret) = prepare_pending_profile(&ticket)?;
    let response = BootstrapRequest::claim_owner(
        &ticket,
        request.username,
        request.password,
        requested_device_id.clone(),
        device_name,
        device_secret,
    );
    let response = tokio::time::timeout(PROTOCOL_CLAIM_TIMEOUT, client.request(&ticket, response))
        .await
        .map_err(|_| anyhow::anyhow!(UNREACHABLE))??;

    let BootstrapResponse::Claimed {
        server_name,
        endpoint_id,
        device_id,
        user_id,
        role,
    } = response
    else {
        return Err(response_error(response));
    };
    anyhow::ensure!(
        endpoint_id == ticket.endpoint_id().to_string(),
        "the connected server identity does not match the ticket"
    );
    anyhow::ensure!(
        device_id == requested_device_id,
        "The server returned a different device identity."
    );
    let control = tokio::time::timeout(
        PROTOCOL_CALL_TIMEOUT,
        client.authenticate(&ticket, device_id.clone(), device_secret),
    )
    .await
    .map_err(|_| anyhow::anyhow!(UNREACHABLE))??;
    match control {
        ControlResponse::Authenticated {
            endpoint_id: authenticated_endpoint,
            user_id: authenticated_user,
            role: authenticated_role,
            ..
        } if authenticated_endpoint == endpoint_id
            && authenticated_user == user_id
            && authenticated_role == role => {}
        ControlResponse::Error { message, .. } => anyhow::bail!(message),
        _ => anyhow::bail!("The authenticated server identity did not match the invitation."),
    }
    let profile = RemoteServerProfile {
        id: profile_id,
        label: server_name,
        endpoint_fingerprint: fingerprint(&endpoint_id),
        endpoint_id,
        device_id,
        user_id,
        role,
    };
    finish_profile(&profile, &ticket.endpoint_routing_ticket(), &device_secret)?;
    Ok(profile)
}

/// Join an already-initialized server as an additional device.
pub async fn pair_device(ticket: &str, device_name: String) -> anyhow::Result<RemoteServerProfile> {
    let raw_ticket = ticket;
    let ticket = parse_ticket(ticket)?;
    let device_name = profile::for_pairing(device_name)?;
    let client = native_client().await?;
    if let Some(profile) = finish_interrupted_pairing(&client, &ticket).await? {
        return Ok(profile);
    }
    let ticket = parse_live_ticket(raw_ticket, unix_timestamp())?;
    let (profile_id, requested_device_id, device_secret) = prepare_pending_profile(&ticket)?;
    let response = BootstrapRequest::PairDevice {
        invitation_id: ticket.invitation_id(),
        invitation_secret: ticket.invitation_secret(),
        device_id: requested_device_id.clone(),
        device_name,
        device_secret,
    };
    let response = tokio::time::timeout(PROTOCOL_CLAIM_TIMEOUT, client.request(&ticket, response))
        .await
        .map_err(|_| anyhow::anyhow!(UNREACHABLE))??;
    let BootstrapResponse::Claimed {
        server_name,
        endpoint_id,
        device_id,
        user_id,
        role,
    } = response
    else {
        return Err(response_error(response));
    };
    anyhow::ensure!(
        endpoint_id == ticket.endpoint_id().to_string(),
        "the connected server identity does not match the ticket"
    );
    anyhow::ensure!(
        device_id == requested_device_id,
        "The server returned a different device identity."
    );
    let control = tokio::time::timeout(
        PROTOCOL_CALL_TIMEOUT,
        client.authenticate(&ticket, device_id.clone(), device_secret),
    )
    .await
    .map_err(|_| anyhow::anyhow!(UNREACHABLE))??;
    match control {
        ControlResponse::Authenticated {
            endpoint_id: authenticated_endpoint,
            user_id: authenticated_user,
            role: authenticated_role,
            ..
        } if authenticated_endpoint == endpoint_id
            && authenticated_user == user_id
            && authenticated_role == role => {}
        ControlResponse::Error { message, .. } => anyhow::bail!(message),
        _ => anyhow::bail!("The authenticated server identity did not match the invitation."),
    }
    let profile = RemoteServerProfile {
        id: profile_id,
        label: server_name,
        endpoint_fingerprint: fingerprint(&endpoint_id),
        endpoint_id,
        device_id,
        user_id,
        role,
    };
    finish_profile(&profile, &ticket.endpoint_routing_ticket(), &device_secret)?;
    Ok(profile)
}

/// The persisted principal expectation for a paired machine. The device
/// credential is only trusted for this identity; labels and fingerprints are
/// display data, not proof.
pub fn paired_principal(id: &str) -> anyhow::Result<String> {
    let stored = read_profiles()?
        .into_iter()
        .find(|saved| saved.profile.id == id && !saved.pending)
        .ok_or_else(|| anyhow::anyhow!("That machine is not paired."))?;
    anyhow::ensure!(
        !stored.profile.user_id.is_empty(),
        "the paired machine has no authenticated principal yet"
    );
    Ok(stored.profile.user_id)
}

/// Open a connection to a saved machine using its stored device credential.
pub async fn connect(id: &str) -> anyhow::Result<IrohConnection> {
    let connection = saved_connection(id)?;
    native_client().await?;
    Ok(connection)
}

/// Local pairing lookup only. The first authenticated request binds the shared
/// endpoint, so opening the cached application never waits for network startup.
pub fn saved_connection(id: &str) -> anyhow::Result<IrohConnection> {
    let stored = read_profiles()?
        .into_iter()
        .find(|saved| saved.profile.id == id && !saved.pending)
        .ok_or_else(|| anyhow::anyhow!("That machine is not paired."))?;
    let address = kanto_iroh_transport::parse_endpoint(&stored.endpoint_ticket)?;
    let decoded =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(stored.device_secret.trim())?;
    let device_secret: [u8; 32] = decoded
        .try_into()
        .map_err(|_| anyhow::anyhow!("the stored device credential is invalid"))?;
    Ok(IrohConnection::saved(
        address,
        ControlRequest {
            protocol_version: PROTOCOL_VERSION,
            device_id: stored.profile.device_id,
            device_secret,
        },
    ))
}

/// Record a finished pairing, replacing the machine's pending or older record.
/// The first machine becomes the default.
fn finish_profile(
    profile: &RemoteServerProfile,
    endpoint_ticket: &str,
    device_secret: &[u8; 32],
) -> anyhow::Result<()> {
    let lock = lock_profiles()?;
    let mut stored = read_profiles()?;
    let mark_default = stored.iter().all(|saved| saved.pending || !saved.default);
    stored.retain(|saved| saved.profile.endpoint_id != profile.endpoint_id);
    for saved in stored.iter_mut() {
        if mark_default {
            saved.default = false;
        }
    }
    stored.push(StoredProfile {
        profile: profile.clone(),
        endpoint_ticket: endpoint_ticket.to_owned(),
        device_secret: encode(device_secret),
        pending: false,
        default: mark_default || stored.iter().all(|saved| !saved.default),
    });
    write_profiles(&stored)?;
    // The device profile has its own lock; never take it while holding this one.
    drop(lock);
    profile::paired(&profile.id)
}

pub(crate) async fn native_client() -> anyhow::Result<BootstrapClient> {
    CLIENT
        .get_or_try_init(|| async {
            let directory = data_dir()?;
            protect_client_directory(&directory)?;
            let secret = load_or_create_secret(&directory.join(CLIENT_SECRET_FILE))?;
            BootstrapClient::bind(secret, NetworkMode::N0).await
        })
        .await
        .cloned()
}

/// An interrupted pairing can leave its device already enrolled while the
/// pending record survives. Finish that record from its saved device proof;
/// sending the invitation again would be rejected as already used. A device
/// that is not enrolled yet returns `None`, and the ordinary enrollment runs
/// with the same device identity.
async fn finish_interrupted_pairing(
    client: &BootstrapClient,
    ticket: &KantoTicket,
) -> anyhow::Result<Option<RemoteServerProfile>> {
    let endpoint_id = ticket.endpoint_id().to_string();
    let pending = read_profiles()?
        .into_iter()
        .find(|saved| saved.profile.endpoint_id == endpoint_id);
    let Some(pending) = pending else {
        return Ok(None);
    };
    let device_secret = decode_device_secret(&pending.device_secret)?;
    let control = tokio::time::timeout(
        PROTOCOL_CALL_TIMEOUT,
        client.authenticate(ticket, pending.profile.device_id.clone(), device_secret),
    )
    .await;
    let Ok(Ok(ControlResponse::Authenticated {
        server_name,
        endpoint_id: authenticated_endpoint,
        user_id,
        role,
    })) = control
    else {
        return Ok(None);
    };
    anyhow::ensure!(
        authenticated_endpoint == endpoint_id,
        "the connected server identity does not match the saved machine"
    );
    let profile = RemoteServerProfile {
        id: pending.profile.id,
        label: server_name,
        endpoint_fingerprint: fingerprint(&endpoint_id),
        endpoint_id,
        device_id: pending.profile.device_id,
        user_id,
        role,
    };
    finish_profile(&profile, &pending.endpoint_ticket, &device_secret)?;
    Ok(Some(profile))
}

fn decode_device_secret(encoded: &str) -> anyhow::Result<[u8; 32]> {
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(encoded.trim())?;
    decoded
        .try_into()
        .map_err(|_| anyhow::anyhow!("the pending device credential is invalid"))
}

fn prepare_pending_profile(ticket: &KantoTicket) -> anyhow::Result<(String, String, [u8; 32])> {
    let endpoint_id = ticket.endpoint_id().to_string();
    let _lock = lock_profiles()?;
    let mut stored = read_profiles()?;
    for saved in &stored {
        if saved.pending && saved.profile.endpoint_id == endpoint_id {
            let secret = decode_device_secret(&saved.device_secret)?;
            return Ok((
                saved.profile.id.clone(),
                saved.profile.device_id.clone(),
                secret,
            ));
        }
    }

    let profile_id = random_id("srv");
    let device_id = random_id("dev");
    let mut device_secret = [0_u8; 32];
    rand::rng().fill_bytes(&mut device_secret);
    let pending = RemoteServerProfile {
        id: profile_id.clone(),
        label: "Pending server".into(),
        endpoint_fingerprint: fingerprint(&endpoint_id),
        endpoint_id,
        device_id: device_id.clone(),
        user_id: String::new(),
        role: String::new(),
    };
    stored.push(StoredProfile {
        profile: pending,
        endpoint_ticket: ticket.endpoint_routing_ticket(),
        device_secret: encode(&device_secret),
        pending: true,
        default: false,
    });
    write_profiles(&stored)?;
    Ok((profile_id, device_id, device_secret))
}

pub(crate) fn read_profiles() -> anyhow::Result<Vec<StoredProfile>> {
    let path = data_dir()?.join(CLIENT_PROFILES_FILE);
    if !path.exists() {
        return Ok(Vec::new());
    }
    Ok(serde_json::from_slice::<Vec<StoredProfile>>(
        &std::fs::read(path)?,
    )?)
}

/// Hold this from the read a registry change builds on until its
/// [`write_profiles`] returns, so concurrent writers (threads or processes)
/// apply their changes one after another. Readers need no lock: every write
/// replaces the file whole.
fn protect_client_directory(path: &std::path::Path) -> anyhow::Result<()> {
    #[cfg(target_os = "linux")]
    kanto_platform::installation::Directory::open(path)?;
    #[cfg(not(target_os = "linux"))]
    std::fs::create_dir_all(path)?;
    Ok(())
}

fn lock_profiles() -> anyhow::Result<std::fs::File> {
    let data_dir = data_dir()?;
    protect_client_directory(&data_dir)?;
    Ok(lock_private(&data_dir.join(CLIENT_PROFILES_LOCK_FILE))?)
}

fn write_profiles(profiles: &[StoredProfile]) -> anyhow::Result<()> {
    let data_dir = data_dir()?;
    protect_client_directory(&data_dir)?;
    write_private(
        &data_dir.join(CLIENT_PROFILES_FILE),
        &serde_json::to_vec_pretty(profiles)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Barrier, Mutex, MutexGuard};

    fn profile(id: &str) -> RemoteServerProfile {
        RemoteServerProfile {
            id: id.into(),
            label: id.into(),
            endpoint_id: format!("ep-{id}"),
            endpoint_fingerprint: "ep…".into(),
            device_id: format!("dev-{id}"),
            user_id: "usr".into(),
            role: "admin".into(),
        }
    }

    fn pair(id: &str) {
        finish_profile(&profile(id), &format!("ticket-{id}"), &[1_u8; 32]).expect("pair");
    }

    /// A fresh client directory selected through the process-wide environment, so
    /// the tests that use one take turns.
    struct ClientDir {
        path: PathBuf,
        _turn: MutexGuard<'static, ()>,
    }
    impl ClientDir {
        fn new(name: &str) -> Self {
            static TURNS: Mutex<()> = Mutex::new(());
            let turn = TURNS.lock().unwrap_or_else(|held| held.into_inner());
            let path = std::env::temp_dir().join(format!("kanto-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("temp dir");
            std::env::set_var("KANTO_CLIENT_DIR", &path);
            let client_dir = Self { path, _turn: turn };
            // Both production pairing paths persist the local device profile
            // before recording a machine; `finish_profile` requires it.
            profile::for_pairing("test-device".into()).expect("device profile");
            client_dir
        }
    }
    impl Drop for ClientDir {
        fn drop(&mut self) {
            std::env::remove_var("KANTO_CLIENT_DIR");
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn registry_tracks_the_default_and_forgets_machines() {
        let _client_dir = ClientDir::new("registry");

        finish_profile(&profile("one"), "ticket-one", &[1_u8; 32]).expect("first machine");
        finish_profile(&profile("two"), "ticket-two", &[2_u8; 32]).expect("second machine");

        let machines = list_machines().expect("machines");
        assert_eq!(machines.len(), 2);
        assert!(machines
            .iter()
            .any(|m| m.profile.id == "one" && m.is_default));
        assert!(machines
            .iter()
            .any(|m| m.profile.id == "two" && !m.is_default));

        clear_default().expect("clear default");
        assert!(default_machine().expect("default").is_none());

        set_default("two").expect("set default");
        assert_eq!(
            default_machine().expect("default").unwrap().profile.id,
            "two"
        );
        assert_eq!(paired_principal("two").expect("principal"), "usr");
        assert!(paired_principal("missing").is_err());

        forget("two").expect("forget");
        assert_eq!(list_machines().expect("machines").len(), 1);
        assert!(forget("two").is_err());
    }

    #[test]
    fn concurrent_registry_changes_all_survive() {
        const WRITERS: usize = 8;
        let _client_dir = ClientDir::new("registry-race");
        let start = Barrier::new(WRITERS);
        std::thread::scope(|scope| {
            for writer in 0..WRITERS {
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    pair(&format!("machine-{writer}"));
                });
            }
        });
        let machines = list_machines().expect("machines");
        assert_eq!(machines.len(), WRITERS, "every pairing is kept");
        assert_eq!(
            machines.iter().filter(|machine| machine.is_default).count(),
            1,
            "exactly one machine is the default"
        );

        // Different kinds of change interleave too: half the machines are
        // forgotten while as many new ones pair.
        let start = Barrier::new(WRITERS);
        std::thread::scope(|scope| {
            for writer in 0..WRITERS / 2 {
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    forget(&format!("machine-{writer}")).expect("forget");
                });
                scope.spawn(move || {
                    start.wait();
                    pair(&format!("new-{writer}"));
                });
            }
        });
        let mut ids: Vec<String> = list_machines()
            .expect("machines")
            .into_iter()
            .map(|machine| machine.profile.id)
            .collect();
        ids.sort();
        let mut expected: Vec<String> = (WRITERS / 2..WRITERS)
            .map(|writer| format!("machine-{writer}"))
            .chain((0..WRITERS / 2).map(|writer| format!("new-{writer}")))
            .collect();
        expected.sort();
        assert_eq!(ids, expected, "no change overwrote another");
    }
}
