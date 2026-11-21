use super::*;
use std::sync::Arc;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!(
            "kanto-installation-{:032x}",
            rand::random::<u128>()
        )))
    }
    fn directory(&self) -> Directory {
        Directory::open(&self.0).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn concurrent_identity_creation_is_stable_and_preserves_existing_records() {
    let fixture = Fixture::new();
    let directory = Arc::new(fixture.directory());
    directory
        .write("native-session.json", b"existing protected session")
        .unwrap();
    let threads = (0..4)
        .map(|_| {
            let directory = Arc::clone(&directory);
            std::thread::spawn(move || directory.identity().unwrap())
        })
        .collect::<Vec<_>>();
    let ids = threads
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect::<Vec<_>>();
    assert!(ids.iter().all(|id| id == &ids[0]));
    assert_eq!(fixture.directory().identity().unwrap(), ids[0]);
    assert_eq!(
        directory
            .read("native-session.json")
            .unwrap()
            .unwrap()
            .as_slice(),
        b"existing protected session"
    );
    assert_eq!(
        std::fs::metadata(fixture.0.join("installation-id"))
            .unwrap()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn invalid_identity_is_not_replaced_and_metadata_is_bounded() {
    let fixture = Fixture::new();
    let directory = fixture.directory();
    directory
        .write("installation-id", b"invalid existing identity")
        .unwrap();
    assert!(directory.identity().is_err());
    assert_eq!(
        directory
            .read("installation-id")
            .unwrap()
            .unwrap()
            .as_slice(),
        b"invalid existing identity"
    );
    assert!(directory
        .write("oversized", &vec![0; MAX_FILE + 1])
        .is_err());
    assert!(directory.read("oversized").unwrap().is_none());
    for name in ["", ".", "..", "../outside", "nested/file"] {
        assert!(directory.write(name, b"data").is_err());
    }
}

#[test]
fn symlinks_and_multiply_linked_records_are_rejected() {
    let fixture = Fixture::new();
    let directory = fixture.directory();
    directory.write("private", b"preserve").unwrap();
    std::os::unix::fs::symlink(fixture.0.join("private"), fixture.0.join("alias")).unwrap();
    assert!(directory.read("alias").is_err());
    std::fs::hard_link(fixture.0.join("private"), fixture.0.join("second-link")).unwrap();
    assert!(directory.read("private").is_err());
    assert!(directory.read("second-link").is_err());
    assert!(Directory::open(&fixture.0.join("alias/child")).is_err());
    assert_eq!(
        std::fs::read(fixture.0.join("private")).unwrap().as_slice(),
        b"preserve"
    );
}

#[test]
fn pairing_first_root_is_protected_without_replacing_records() {
    let fixture = Fixture::new();
    std::fs::create_dir(&fixture.0).unwrap();
    std::fs::set_permissions(&fixture.0, std::fs::Permissions::from_mode(0o755)).unwrap();
    let records = [
        ("client-secret", b"saved key".as_slice()),
        ("client-profiles.json", b"saved pairing".as_slice()),
    ];
    for (name, bytes) in records {
        std::fs::write(fixture.0.join(name), bytes).unwrap();
    }
    Directory::open(&fixture.0).unwrap();
    assert_eq!(std::fs::metadata(&fixture.0).unwrap().mode() & 0o777, 0o700);
    for (name, bytes) in records {
        assert_eq!(std::fs::read(fixture.0.join(name)).unwrap(), bytes);
    }
    std::fs::set_permissions(&fixture.0, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(Directory::open(&fixture.0).is_err());
}
