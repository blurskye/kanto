//! Native adapter fixtures in a private disposable directory, never an actual
//! device or canonical root.
use super::*;
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    sync::atomic::{AtomicU64, Ordering},
};

pub(in crate::platform::preferences) struct Fixture {
    pub(in crate::platform::preferences) path: PathBuf,
    pub(in crate::platform::preferences) root: Root,
}
impl Fixture {
    pub(in crate::platform::preferences) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = std::env::var_os("KANTO_DEVICE_RECORD_TEST_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                // Beside the test binary: under the cargo target directory, whose
                // ancestors are not world-writable (unlike /tmp).
                let base = std::env::current_exe()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .join("device-record-tests");
                std::fs::create_dir_all(&base).unwrap();
                std::fs::set_permissions(
                    &base,
                    <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700),
                )
                .unwrap();
                base
            });
        Root::capture(&base)
            .unwrap()
            .read(Path::new("missing-fixture-probe"), 4096)
            .unwrap();
        let path = base.join(format!(
            "preference-adapter-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        let root = Root::capture(&path).unwrap();
        Self { path, root }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn preferences_load_and_save_through_a_symlinked_config_directory() {
    let fixture = Fixture::new();
    let physical = fixture.path.join("physical");
    fs::DirBuilder::new().mode(0o700).create(&physical).unwrap();
    let configured = fixture.path.join("configured");
    std::os::unix::fs::symlink(&physical, &configured).unwrap();
    fs::write(physical.join("unrelated"), b"keep").unwrap();
    let linked = Root::capture(&configured.join("kanto")).unwrap();
    let record = Path::new("appearance.json");
    write_bounded(&linked, record, r#"{"theme":"dark"}"#, 4096).unwrap();
    assert_eq!(
        read_bounded(&linked, record, 4096).unwrap().as_deref(),
        Some(r#"{"theme":"dark"}"#)
    );
    write_bounded(&linked, record, r#"{"theme":"light"}"#, 4096).unwrap();
    assert_eq!(
        fs::read_to_string(physical.join("kanto/appearance.json")).unwrap(),
        r#"{"theme":"light"}"#
    );
    assert_eq!(fs::read(physical.join("unrelated")).unwrap(), b"keep");
}

#[test]
fn native_records_atomically_replace_complete_old_inode_and_refuse_invalid_write_targets() {
    use std::io::Read;
    let fixture = Fixture::new();
    let record = Path::new("appearance.json");
    assert_eq!(read_bounded(&fixture.root, record, 4096).unwrap(), None);
    let old = r#"{"theme":"dark","scale":125,"codeSize":13,"motion":"off"}"#;
    let new = r#"{"theme":"light","scale":80,"codeSize":18,"motion":"on"}"#;
    write_bounded(&fixture.root, record, old, 4096).unwrap();
    let mut reader = fs::File::open(fixture.path.join(record)).unwrap();
    write_bounded(&fixture.root, record, new, 4096).unwrap();
    let mut retained = String::new();
    reader.read_to_string(&mut retained).unwrap();
    assert_eq!(retained, old);
    assert_eq!(
        read_bounded(&fixture.root, record, 4096)
            .unwrap()
            .as_deref(),
        Some(new)
    );
    assert_eq!(
        fs::metadata(fixture.path.join(record))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    fs::DirBuilder::new()
        .mode(0o700)
        .create(fixture.path.join("blocked"))
        .unwrap();
    assert!(write_bounded(&fixture.root, Path::new("blocked"), old, 4096).is_err());
    assert_eq!(
        read_bounded(&fixture.root, record, 4096)
            .unwrap()
            .as_deref(),
        Some(new)
    );
    assert!(fs::read_dir(&fixture.path).unwrap().all(|entry| !entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".device-record-")));
}

#[test]
fn shortcut_appearance_developer_visibility_and_workspace_records_stay_independent() {
    let fixture = Fixture::new();
    let records = [
        (super::super::Preference::Appearance, r#"{"theme":"dark"}"#),
        (
            super::super::Preference::Shortcuts,
            r#"{"app.chat.new":[]}"#,
        ),
        (super::super::Preference::Developer, "true"),
        (
            super::super::Preference::TranscriptVisibility,
            r#"{"showStats":true,"showContextInjection":false}"#,
        ),
        (
            super::super::Preference::Workspace,
            "original workspace layout",
        ),
    ];
    for (record, _) in records {
        assert_eq!(
            read_bounded(&fixture.root, Path::new(record.file()), 4096).unwrap(),
            None
        );
    }
    for (record, saved) in records {
        write_bounded(&fixture.root, Path::new(record.file()), saved, 4096).unwrap();
    }
    for (record, saved) in records {
        assert_eq!(
            read_bounded(&fixture.root, Path::new(record.file()), 4096)
                .unwrap()
                .as_deref(),
            Some(saved)
        );
        assert!(write_bounded(
            &fixture.root,
            Path::new(record.file()),
            &"x".repeat(4097),
            4096
        )
        .is_err());
        assert_eq!(
            fs::read(fixture.path.join(record.file())).unwrap(),
            saved.as_bytes()
        );
    }
}

#[test]
fn native_reads_and_writes_never_replace_invalid_utf8_or_oversized_existing_bytes() {
    let fixture = Fixture::new();
    let record = Path::new("appearance.json");
    for bytes in [vec![b'x'; 4097], vec![0xff; 8]] {
        fs::write(fixture.path.join(record), &bytes).unwrap();
        fs::set_permissions(fixture.path.join(record), fs::Permissions::from_mode(0o600)).unwrap();
        assert!(read_bounded(&fixture.root, record, 4096).is_err());
        assert!(write_bounded(&fixture.root, record, "replacement", 4096).is_err());
        assert_eq!(fs::read(fixture.path.join(record)).unwrap(), bytes);
    }
    let exact = "x".repeat(4096);
    fs::write(fixture.path.join(record), &exact).unwrap();
    assert_eq!(
        read_bounded(&fixture.root, record, 4096).unwrap(),
        Some(exact)
    );
}
