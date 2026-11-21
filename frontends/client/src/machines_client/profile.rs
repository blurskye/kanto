//! Installation-owned identity. Machines hold copies, never the source of truth.
use super::*;
use crate::machines::MachinesConnection;
use futures_util::{stream, StreamExt};
use std::{io::Read, path::Path};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeviceProfile {
    pub name: String,
    pub pending: Vec<String>,
    /// Device-local raster projection. Never propagated with the peer name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    // Name delivery and local image edits have independent revisions: an image
    // change must not invalidate an in-flight name acknowledgement.
    #[serde(default)]
    revision: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    avatar_revision: String,
}

// Validation is available before any UI mounts, including native startup,
// pairing and non-graphical clients. The platform leaf never projects images.
fn validate_avatar(avatar: Option<&str>) -> anyhow::Result<()> {
    if let Some(value) = avatar {
        kanto_platform::avatar::validate_saved(value).map_err(|_| {
            anyhow::anyhow!("Invalid saved avatar. The device profile has not been replaced.")
        })?;
    }
    Ok(())
}
static SYNC: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
static CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub fn load() -> anyhow::Result<Option<DeviceProfile>> {
    read(&data_dir()?.join("device-profile.json"))
}
/// Metadata snapshot for repairing a rejected saved picture. Keep this snapshot
/// for revision checks, and use `display_avatar` rather than its raw image.
pub fn load_for_edit() -> anyhow::Result<Option<DeviceProfile>> {
    read_metadata(&data_dir()?.join("device-profile.json"))
}
impl DeviceProfile {
    pub fn display_avatar(&self) -> Option<&str> {
        self.avatar
            .as_deref()
            .filter(|value| validate_avatar(Some(value)).is_ok())
    }
}
/// A name-only fallback for presentation when the saved image cannot decode.
/// This is not a writable profile and cannot bypass validation at any edit.
pub fn saved_name() -> anyhow::Result<Option<String>> {
    read_name(&data_dir()?.join("device-profile.json"))
}
fn read_name(path: &Path) -> anyhow::Result<Option<String>> {
    Ok(read_metadata(path)?.map(|profile| profile.name))
}
fn read(path: &Path) -> anyhow::Result<Option<DeviceProfile>> {
    let profile = read_metadata(path)?;
    if let Some(profile) = &profile {
        validate_avatar(profile.avatar.as_deref())?;
    }
    Ok(profile)
}
fn read_metadata(path: &Path) -> anyhow::Result<Option<DeviceProfile>> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut bytes = Vec::new();
    file.take(65537).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= 65536, "Device profile is too large.");
    let profile: DeviceProfile = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        kanto_contracts::machines::valid_device_name(&profile.name),
        "Invalid saved device name."
    );
    Ok(Some(profile))
}
fn write(path: &Path, profile: &DeviceProfile) -> anyhow::Result<()> {
    validate_avatar(profile.avatar.as_deref())?;
    let bytes = serde_json::to_vec(profile)?;
    anyhow::ensure!(bytes.len() <= 65536, "Device profile is too large.");
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Device directory unavailable."))?;
    std::fs::create_dir_all(parent)?;
    write_private(path, &bytes)
}
/// Hold this from the read a profile change builds on until its [`write`]
/// returns, so changes from any thread or process apply one after another
/// instead of publishing whole-file snapshots over each other. It locks a stable
/// `device-profile.lock` beside the profile, because every write replaces the
/// profile with a new inode. Never hold it together with the registry lock
/// (`lock_profiles`), in either order.
fn lock(path: &Path) -> anyhow::Result<std::fs::File> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Device directory unavailable."))?;
    std::fs::create_dir_all(parent)?;
    Ok(lock_private(&path.with_extension("lock"))?)
}
fn new_profile(name: String, pending: Vec<String>) -> anyhow::Result<DeviceProfile> {
    anyhow::ensure!(
        kanto_contracts::machines::valid_device_name(&name),
        "Use 1–64 characters without control characters."
    );
    Ok(DeviceProfile {
        name,
        pending,
        revision: random_id("profile"),
        avatar: None,
        avatar_revision: String::new(),
    })
}
fn rename(profile: &mut DeviceProfile, name: String, pending: Vec<String>) -> anyhow::Result<()> {
    anyhow::ensure!(
        kanto_contracts::machines::valid_device_name(&name),
        "Use 1–64 characters without control characters."
    );
    let name = name.trim().to_owned();
    if profile.name != name {
        profile.name = name;
        profile.revision = random_id("profile");
        for id in pending {
            if !profile.pending.contains(&id) {
                profile.pending.push(id);
            }
        }
    }
    Ok(())
}
fn save_at(path: &Path, name: String, pending: Vec<String>) -> anyhow::Result<DeviceProfile> {
    let _guard = lock(path)?;
    // Read under the edit lock and modify only the name. Never replace a newer
    // image or erase an unacknowledged peer (including a newly paired one).
    let mut profile = match read(path)? {
        Some(profile) => profile,
        None => new_profile(name.clone(), pending.clone())?,
    };
    rename(&mut profile, name, pending)?;
    write(path, &profile)?;
    Ok(profile)
}

/// Save only edited fields against the opening profile. Disjoint name/image
/// edits merge; conflicts and oversized files leave every persisted fact intact.
/// `Some(None)` explicitly removes the image; `None` leaves it unchanged.
pub fn save_edits(
    expected: Option<&DeviceProfile>,
    name: Option<String>,
    avatar: Option<Option<String>>,
) -> anyhow::Result<DeviceProfile> {
    let pending = if name.is_some() {
        list_machines()?.into_iter().map(|m| m.profile.id).collect()
    } else {
        Vec::new()
    };
    let profile = edit_at(
        &data_dir()?.join("device-profile.json"),
        expected,
        name,
        avatar,
        pending,
    )?;
    CHANGED.notify_one();
    Ok(profile)
}
fn edit_at(
    path: &Path,
    expected: Option<&DeviceProfile>,
    name: Option<String>,
    avatar: Option<Option<String>>,
    pending: Vec<String>,
) -> anyhow::Result<DeviceProfile> {
    let _guard = lock(path)?;
    let current = if avatar.is_some() {
        read_metadata(path)?
    } else {
        read(path)?
    };
    match (&current, expected) {
        (Some(current), Some(expected)) => {
            anyhow::ensure!(
                name.is_none() || same_revision(current, expected),
                "The saved device name changed. Reopen the profile before saving."
            );
            anyhow::ensure!(
                avatar.is_none()
                    || (current.avatar_revision == expected.avatar_revision
                        && current.avatar == expected.avatar),
                "The saved avatar changed. Reopen the profile before saving."
            );
        }
        (None, None) => {}
        _ => anyhow::bail!("The saved device profile changed. Reopen it before saving."),
    }
    let mut profile = match current {
        Some(profile) => profile,
        None => new_profile(
            name.clone()
                .ok_or_else(|| anyhow::anyhow!("Choose a device name first."))?,
            pending.clone(),
        )?,
    };
    if let Some(name) = name {
        rename(&mut profile, name, pending)?;
    }
    profile.name = profile.name.trim().to_owned();
    if let Some(avatar) = avatar {
        validate_avatar(avatar.as_deref())?;
        if profile.avatar != avatar {
            profile.avatar = avatar;
            profile.avatar_revision = random_id("avatar");
        }
    }
    write(path, &profile)?;
    Ok(profile)
}

/// A save commits locally without waiting for any machine. Each peer is a durable
/// delivery target; edits remain available even with hundreds of offline peers.
pub fn save(name: String) -> anyhow::Result<DeviceProfile> {
    let pending = list_machines()?.into_iter().map(|m| m.profile.id).collect();
    let profile = save_at(&data_dir()?.join("device-profile.json"), name, pending)?;
    CHANGED.notify_one();
    Ok(profile)
}

/// Existing local identity always wins, including over stale pairing-form text.
/// First-ever pairing persists the user's choice *before* sending the invitation.
pub(crate) fn for_pairing(name: String) -> anyhow::Result<String> {
    pairing_name(
        &data_dir()?.join("device-profile.json"),
        name,
        !list_machines()?.is_empty(),
    )
}
fn pairing_name(path: &Path, name: String, has_machines: bool) -> anyhow::Result<String> {
    let _guard = lock(path)?;
    if let Some(profile) = read(path)? {
        return Ok(profile.name);
    }
    anyhow::ensure!(
        !has_machines,
        "Recover or save this device's profile before pairing another machine."
    );
    let mut profile = new_profile(name, Vec::new())?;
    profile.name = profile.name.trim().to_owned();
    write(path, &profile)?;
    CHANGED.notify_one();
    Ok(profile.name)
}

pub(crate) fn paired(id: &str) -> anyhow::Result<()> {
    paired_at(&data_dir()?.join("device-profile.json"), id)?;
    CHANGED.notify_one();
    Ok(())
}
fn paired_at(path: &Path, id: &str) -> anyhow::Result<()> {
    let _guard = lock(path)?;
    let mut profile = read(path)?.ok_or_else(|| anyhow::anyhow!("Device profile is missing."))?;
    if !profile.pending.iter().any(|p| p == id) {
        profile.pending.push(id.to_owned());
        write(path, &profile)?;
    }
    Ok(())
}

fn adopt(path: &Path, name: String, pending: Vec<String>) -> anyhow::Result<DeviceProfile> {
    let _guard = lock(path)?;
    // A user edit while migration was in flight takes precedence, permanently.
    if let Some(profile) = read(path)? {
        return Ok(profile);
    }
    let profile = new_profile(name, pending)?;
    write(path, &profile)?;
    Ok(profile)
}

/// One-time recovery for real installations whose old pairing flow discarded the
/// local name. Deterministic default/first pairing, NOT the currently selected PC.
/// Once the file exists no server response can initialize or replace it again.
pub async fn initialize() -> anyhow::Result<Option<DeviceProfile>> {
    initialize_at(&data_dir()?.join("device-profile.json"), &list_machines()?).await
}
async fn initialize_at(
    path: &Path,
    machines: &[SavedMachine],
) -> anyhow::Result<Option<DeviceProfile>> {
    if let Some(profile) = read(path)? {
        return Ok(Some(profile));
    }
    let Some(source) = machines
        .iter()
        .find(|m| m.is_default)
        .or_else(|| machines.first())
    else {
        return Ok(None);
    };
    let name = tokio::time::timeout(Duration::from_secs(10), async {
        let connection = connect(&source.profile.id).await?;
        let devices = connection.paired_devices().await?;
        devices
            .into_iter()
            .find(|d| d.id == source.profile.device_id)
            .map(|d| d.name)
            .ok_or_else(|| anyhow::anyhow!("The existing device name is unavailable."))
    })
    .await??;
    adopt(
        path,
        name,
        machines.iter().map(|m| m.profile.id.clone()).collect(),
    )
    .map(Some)
}

fn same_revision(current: &DeviceProfile, sent: &DeviceProfile) -> bool {
    current.revision == sent.revision && current.name == sent.name
}
fn acknowledge(path: &Path, sent: &DeviceProfile, id: &str) -> anyhow::Result<()> {
    let _guard = lock(path)?;
    if let Some(mut current) = read(path)? {
        if same_revision(&current, sent) && current.pending.iter().any(|p| p == id) {
            current.pending.retain(|p| p != id);
            write(path, &current)?;
        }
    }
    Ok(())
}
async fn synchronize(
    path: &Path,
    sent: &DeviceProfile,
    id: &str,
    connection: &impl MachinesConnection,
) -> anyhow::Result<()> {
    let remote = connection.device_name().await?;
    // No file lock crosses network I/O. Re-check after reads and before writes.
    if !read(path)?.is_some_and(|current| same_revision(&current, sent)) {
        return Ok(());
    }
    if remote != sent.name {
        anyhow::ensure!(
            connection
                .save_device_name(remote, sent.name.clone())
                .await?
                == sent.name,
            "Device name was not acknowledged."
        );
    }
    acknowledge(path, sent, id)
}

/// One bounded pass. Periodic readback also repairs divergent machine copies;
/// remote values are only CAS/readback inputs, never local identity updates.
pub async fn reconcile() -> anyhow::Result<()> {
    let Ok(_permit) = SYNC.try_acquire() else {
        return Ok(());
    };
    let path = data_dir()?.join("device-profile.json");
    let machines = list_machines()?;
    let Some(profile) = initialize_at(&path, &machines).await? else {
        return Ok(());
    };
    {
        let _guard = lock(&path)?;
        if let Some(mut current) = read(&path)? {
            let before = current.pending.len();
            let registered = list_machines()?;
            current
                .pending
                .retain(|id| registered.iter().any(|m| &m.profile.id == id));
            if current.pending.len() != before {
                write(&path, &current)?;
            }
        }
    }
    let results = stream::iter(machines)
        .map(|machine| {
            let path = &path;
            let profile = &profile;
            async move {
                if !read(path)?.is_some_and(|current| same_revision(&current, profile)) {
                    return Ok(());
                }
                let result = tokio::time::timeout(Duration::from_secs(10), async {
                    let connection = connect(&machine.profile.id).await?;
                    synchronize(path, profile, &machine.profile.id, &connection).await
                })
                .await;
                // Failure is unconfirmed, not permission to change the local name.
                if !matches!(result, Ok(Ok(()))) {
                    let _guard = lock(path)?;
                    if let Some(mut current) = read(path)? {
                        if same_revision(&current, profile)
                            && !current.pending.contains(&machine.profile.id)
                        {
                            current.pending.push(machine.profile.id);
                            write(path, &current)?;
                        }
                    }
                }
                Ok::<_, anyhow::Error>(())
            }
        })
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await;
    for result in results {
        result?;
    }
    Ok(())
}

/// The native app root owns the retry loop and cancellation. A rename/pair wakes
/// it immediately; app restart/resume also retries without opening Settings.
pub async fn wait_for_retry() {
    tokio::select! {
        _ = CHANGED.notified() => {},
        _ = tokio::time::sleep(Duration::from_secs(30)) => {},
    }
}

#[cfg(test)]
mod tests;
