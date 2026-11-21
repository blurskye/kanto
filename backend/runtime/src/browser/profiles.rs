//! Private directories for an owner's browser profiles. The owner is named by a hash, so
//! no account identifier appears in a path. Browser state lives only here: nothing is
//! read from a host Chrome or Firefox profile.
use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

/// The directories one browser session uses, all private to the runtime user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dirs {
    /// The persistent profile: cookies and site storage.
    pub profile: PathBuf,
    /// HOME and the XDG roots of the browser process, so no host home is visible.
    pub home: PathBuf,
    /// Files the browser downloaded. `incoming/` holds files still being written by the
    /// browser; every other entry is a download's file, named by its download id.
    pub downloads: PathBuf,
}

fn owner_root(data_dir: &Path, owner: &str) -> PathBuf {
    let owner_key: String = Sha256::digest(owner.as_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    data_dir.join("browser").join("profiles").join(owner_key)
}

pub fn dirs(data_dir: &Path, owner: &str, profile: &str) -> Dirs {
    let root = owner_root(data_dir, owner).join(profile);
    Dirs {
        profile: root.join("chromium"),
        home: root.join("home"),
        downloads: root.join("downloads"),
    }
}

pub(crate) fn existing(data_dir: &Path, owner: &str) -> Result<Vec<String>> {
    let entries = match std::fs::read_dir(owner_root(data_dir, owner)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut ids = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            if let Some(id) = entry
                .file_name()
                .to_str()
                .filter(|id| kanto_contracts::browser::valid_profile(id))
            {
                ids.push(id.to_owned());
            }
        }
    }
    Ok(ids)
}

pub(crate) fn erase_storage(data_dir: &Path, owner: &str, profile: &str) -> Result<()> {
    let dirs = dirs(data_dir, owner, profile);
    for directory in [dirs.profile, dirs.home] {
        match std::fs::remove_dir_all(directory) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// A short, private directory for one session's display and audio sockets.
pub fn display_directory() -> Result<PathBuf> {
    // Unix socket and Pulse address limits must not depend on the persistent root
    // (or TMPDIR, which can itself be long or contain spaces).
    let path = Path::new("/tmp").join(format!("kanto-browser-{:032x}", rand::random::<u128>()));
    std::fs::DirBuilder::new().mode(0o700).create(&path)?;
    Ok(path)
}

/// Temporary files for one browser session, separate from its persistent profile.
pub fn session_directory(data_dir: &Path) -> PathBuf {
    data_dir
        .join("browser")
        .join("sessions")
        .join(format!("{:032x}", rand::random::<u128>()))
}

/// Creates `path` and its parents, owner-only. Existing directories are kept.
pub fn ensure_private(path: &Path) -> Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .with_context(|| "A browser directory could not be created.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners_and_profiles_get_separate_private_roots() {
        let data = Path::new("/var/lib/kanto");
        let first = dirs(data, "user-a", "sandbox");
        let second = dirs(data, "user-b", "sandbox");
        let other_profile = dirs(data, "user-a", "work");
        assert_ne!(first.profile, second.profile);
        assert_ne!(first.profile, other_profile.profile);
        assert!(first.profile.starts_with(data.join("browser")));
        assert!(!first.profile.to_string_lossy().contains("user-a"));
        assert!(first.downloads.starts_with(first.profile.parent().unwrap()));
    }

    #[test]
    fn audio_sockets_have_short_private_paths() {
        use std::os::unix::fs::PermissionsExt;
        let path = display_directory().unwrap();
        assert!(path.join("native").as_os_str().len() < 100);
        assert!(!path.to_string_lossy().contains(char::is_whitespace));
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o700
        );
        std::fs::remove_dir(path).unwrap();
    }

    #[test]
    fn private_directories_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let root =
            std::env::temp_dir().join(format!("kanto-browser-profile-{:x}", rand::random::<u64>()));
        let target = root.join("a").join("b");
        ensure_private(&target).unwrap();
        let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
