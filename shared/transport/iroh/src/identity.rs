//! Endpoint identity custody shared by the host runtime and native peers.
//!
//! The on-disk form of an Iroh endpoint key is base64 URL-safe text without
//! padding in a 0600 file. Callers own the custody root and pass the explicit
//! path; loading never repairs, rotates or relocates a damaged identity.

use std::path::Path;

use base64::Engine;
use iroh::SecretKey;
use kanto_platform::private_file::create_private;

/// Read the existing endpoint key at `path`, or create one exactly there.
///
/// Existing bytes and permissions are preserved without rewriting. Invalid
/// content, wrong length and dangling links are errors, not a reason to
/// generate a different device identity. Creation never replaces a file: when
/// callers race, the first key published wins and every caller returns it,
/// unless the loser's own temporary key file could not be removed: that is
/// reported as an error, not hidden behind the winner's key. A failure reported
/// after this call published the key (its directory entry could not be synced)
/// is returned as an error and never answered with a new key: the next call
/// loads the published one.
pub fn load_or_create_secret(path: &Path) -> anyhow::Result<SecretKey> {
    if let Some(secret) = load_secret(path)? {
        return Ok(secret);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let secret = SecretKey::generate();
    match create_private(path, encode(&secret.to_bytes()).as_bytes()) {
        Ok(()) => Ok(secret),
        // Another creator published first: its key is this machine's identity.
        // `create_private` says `AlreadyExists` only when it left nothing behind.
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => load_secret(path)?
            .ok_or_else(|| anyhow::anyhow!("The stored Iroh identity disappeared while loading.")),
        Err(error) => Err(error.into()),
    }
}

/// The key stored at `path`, or `None` when nothing is stored there yet.
fn load_secret(path: &Path) -> anyhow::Result<Option<SecretKey>> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() && !path.exists() {
                anyhow::bail!("The stored Iroh identity links to a missing file.");
            }
            let encoded = std::fs::read_to_string(path)?;
            let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(encoded.trim())?;
            let bytes: [u8; 32] = bytes
                .try_into()
                .map_err(|_| anyhow::anyhow!("the stored Iroh identity is invalid"))?;
            Ok(Some(SecretKey::from_bytes(&bytes)))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// URL-safe base64 without padding: the encoding used for endpoint material.
pub fn encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Random identity suffix for server, device and principal ids.
pub fn random_id(prefix: &str) -> String {
    use rand::Rng;
    let mut random = [0_u8; 16];
    rand::rng().fill_bytes(&mut random);
    format!("{prefix}_{}", encode(&random))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "kanto-identity-{}-{name}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn created_secret_reloads_the_same_key_bytes() {
        let dir = scratch("reload");
        let path = dir.join("iroh-server-secret");
        let created = load_or_create_secret(&path).unwrap();
        let encoded = std::fs::read_to_string(&path).unwrap();
        let reloaded = load_or_create_secret(&path).unwrap();
        assert_eq!(created.to_bytes(), reloaded.to_bytes());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), encoded);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600,
                "a created identity file is owner-only"
            );
        }
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "creation leaves no temporary file beside the identity"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn racing_creators_all_return_the_one_published_key() {
        const CALLERS: usize = 8;
        let dir = scratch("race");
        for round in 0..10 {
            let path = dir.join(format!("iroh-server-secret-{round}"));
            let start = std::sync::Barrier::new(CALLERS);
            let keys: Vec<_> = std::thread::scope(|scope| {
                let mut callers = Vec::new();
                for _ in 0..CALLERS {
                    callers.push(scope.spawn(|| {
                        start.wait();
                        load_or_create_secret(&path).unwrap().to_bytes()
                    }));
                }
                callers
                    .into_iter()
                    .map(|caller| caller.join().unwrap())
                    .collect()
            });
            let stored = std::fs::read_to_string(&path).unwrap();
            for key in &keys {
                assert_eq!(
                    encode(key),
                    stored,
                    "every caller returns the key that was published"
                );
            }
        }
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            10,
            "racing creators leave only the ten identities, no temporary files"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn key_published_but_unsynced_is_an_error_not_a_new_key() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("unsynced");
        let path = dir.join("iroh-server-secret");
        // Writable but unreadable: the key can be published, its entry cannot be synced.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o300)).unwrap();
        let enforced = std::fs::File::open(&dir).is_err();
        let result = enforced.then(|| load_or_create_secret(&path));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        // Root ignores directory modes, so there the sync cannot be made to fail.
        if let Some(result) = result {
            let error = result.unwrap_err();
            assert!(error.to_string().contains("was published"), "{error}");
            let published = std::fs::read_to_string(&path).unwrap();
            let loaded = load_or_create_secret(&path).unwrap();
            assert_eq!(
                encode(&loaded.to_bytes()),
                published,
                "the next call loads the published key instead of making another"
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn broken_secret_is_reported_and_never_replaced() {
        let dir = scratch("broken");
        let path = dir.join("iroh-server-secret");
        for contents in ["not a key!", "AAAA"] {
            std::fs::write(&path, contents).unwrap();
            assert!(load_or_create_secret(&path).is_err());
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                contents,
                "the loader must leave the damaged identity untouched"
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn existing_secret_keeps_its_bytes_and_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("existing");
        let path = dir.join("iroh-server-secret");
        let key = SecretKey::generate();
        std::fs::write(&path, encode(&key.to_bytes())).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let loaded = load_or_create_secret(&path).unwrap();
        assert_eq!(loaded.to_bytes(), key.to_bytes());
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640,
            "reading an existing identity does not rewrite or chmod it"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn dangling_secret_link_fails_without_creating_its_target() {
        let dir = scratch("dangling");
        let target = dir.join("outside-secret");
        let path = dir.join("iroh-server-secret");
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert!(load_or_create_secret(&path).is_err());
        assert!(
            !target.exists(),
            "the loader must not write through a dangling link"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn linked_existing_secret_still_loads_its_key() {
        let dir = scratch("linked");
        let target = dir.join("iroh-server-secret-real");
        let path = dir.join("iroh-server-secret");
        let created = load_or_create_secret(&target).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        let loaded = load_or_create_secret(&path).unwrap();
        assert_eq!(created.to_bytes(), loaded.to_bytes());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn random_ids_are_prefixed_and_distinct() {
        let first = random_id("dev");
        let second = random_id("dev");
        assert!(first.starts_with("dev_"));
        assert_ne!(first, second);
        assert_eq!(encode(&[0_u8, 0xff]), "AP8");
    }
}
