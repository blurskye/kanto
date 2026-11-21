//! Native test custody only. Production load/save and their original writers are unchanged.
//! Callers capture the Lease before entering blocking IO.
#![cfg(all(
    test,
    target_os = "linux",
    any(feature = "webview", feature = "device-store"),
    not(feature = "server")
))]
use super::Record;
use dioxus::prelude::*;
use kanto_platform::device_records::Root;
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

/// No Debug/serialization: custody addresses are not public inspection data.
#[derive(Clone)]
pub(crate) struct Lease(Arc<Directory>);
struct Directory {
    root: Root,
    descriptor: File,
    created: PathBuf,
    identity: (u64, u64),
}
#[derive(Clone)]
pub(crate) struct DisposableRecords {
    lease: Lease,
}

fn directory(path: &Path) -> File {
    // Linux O_DIRECTORY | O_NOFOLLOW. Never follow a substituted fixture link.
    OpenOptions::new()
        .read(true)
        .custom_flags(0x10000 | 0x20000)
        .open(path)
        .expect("owned physical fixture directory")
}
fn identity(file: &File) -> (u64, u64) {
    let metadata = file.metadata().expect("captured directory metadata");
    assert!(metadata.is_dir());
    assert_eq!(
        metadata.permissions().mode() & 0o777,
        0o700,
        "fixture root must be private"
    );
    (metadata.dev(), metadata.ino())
}
impl DisposableRecords {
    pub(crate) fn new() -> Self {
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
        let checked = Root::capture(&base).expect("protected fixture base and physical ancestors");
        checked
            .read(Path::new("nonexistent-fixture-probe"), 4096)
            .expect("fixture base remains protected");
        let parent = directory(&base);
        identity(&parent);
        let name = format!(
            "webview-owners-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        // Create relative to the held parent so an absolute-path rebind cannot
        // allocate our fixture in a replacement directory.
        let physical = PathBuf::from(format!("/proc/self/fd/{}", parent.as_raw_fd())).join(&name);
        DirBuilder::new()
            .mode(0o700)
            .create(&physical)
            .expect("exclusive disposable fixture creation");
        let created = base.join(name);
        let root = Root::capture(&created).expect("protected fixture root");
        let descriptor = directory(&physical);
        let expected = identity(&descriptor);
        let reopened = directory(&created);
        assert_eq!(
            identity(&reopened),
            expected,
            "fixture absolute address changed during capture"
        );
        Self {
            lease: Lease(Arc::new(Directory {
                root,
                descriptor,
                created,
                identity: expected,
            })),
        }
    }
    pub(crate) fn lease(&self) -> Lease {
        self.lease.clone()
    }
}
impl Lease {
    /// Same descriptor-backed primitive used by the ordinary device preference records.
    /// Parent's existing reader/writer receives this reference inside its closure.
    pub(crate) fn root(&self) -> &Root {
        &self.0.root
    }
    /// SAME device-preferences native::read/write, but descriptor-relative to the
    /// physical directory held at original capture, including rename/cleanup.
    pub(crate) fn record_path(&self, record: Record) -> Result<PathBuf, String> {
        self.0
            .root
            .read(Path::new("nonexistent-fixture-probe"), 4096)
            .map_err(|e| e.to_string())?;
        Ok(self.physical_path().join(record.name()))
    }
    /// Parent cache adapter joins its ORIGINAL bounded, sanitized record name.
    pub(crate) fn physical_path(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.0.descriptor.as_raw_fd()))
    }
}
/// One new directory per real mounted root, retained through every original IO.
pub(crate) fn provide() -> Lease {
    let records = use_hook(DisposableRecords::new);
    use_context_provider(|| records.lease())
}
pub(crate) fn capture() -> Option<Lease> {
    try_consume_context::<Lease>()
}

impl Drop for Directory {
    fn drop(&mut self) {
        // Only entries of OUR held directory. Never recursively clean the old
        // absolute pathname: it might now name somebody else's replacement.
        let physical = PathBuf::from(format!("/proc/self/fd/{}", self.descriptor.as_raw_fd()));
        if let Ok(entries) = fs::read_dir(&physical) {
            for entry in entries.flatten() {
                let path = physical.join(entry.file_name());
                match fs::symlink_metadata(&path) {
                    Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
                        let _ = fs::remove_dir_all(path);
                    }
                    Ok(_) => {
                        let _ = fs::remove_file(path);
                    }
                    Err(_) => (),
                }
            }
        }
        if fs::symlink_metadata(&self.created).is_ok_and(|m| {
            m.is_dir() && !m.file_type().is_symlink() && (m.dev(), m.ino()) == self.identity
        }) {
            let _ = fs::remove_dir(&self.created);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{native, LIMIT};
    use super::*;

    #[test]
    fn same_native_writer_cas_and_three_records_preserve_all_unrelated_bytes() {
        let records = DisposableRecords::new();
        let lease = records.lease();
        let original = "先頭 e\u{301} 👩🏽‍💻\r\nsecond\rlast\n▎";
        lease
            .root()
            .write(Path::new("unrelated-draft.json"), original.as_bytes(), 4096)
            .unwrap();
        for record in [
            Record::Preferences,
            Record::NotificationReceipts,
            Record::UpdateIntent,
        ] {
            let path = lease.record_path(record).unwrap();
            native::write(&path, None, original).unwrap();
            assert!(native::write(&path, None, "stale replacement").is_err());
            assert_eq!(native::read(&path).unwrap().as_deref(), Some(original));
            native::write(&path, Some(original), "next\r\n\n").unwrap();
            assert!(native::write(&path, Some("next\r\n\n"), &"x".repeat(LIMIT + 1)).is_err());
        }
        assert_eq!(
            lease
                .root()
                .read(Path::new("unrelated-draft.json"), 4096)
                .unwrap()
                .unwrap(),
            original.as_bytes()
        );
        assert_eq!(
            fs::metadata(lease.record_path(Record::Preferences).unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    #[test]
    fn captured_physical_record_cannot_write_or_clean_rebound_absolute_path() {
        let records = DisposableRecords::new();
        let lease = records.lease();
        let created = lease.0.created.clone();
        let moved = created.with_extension("original-held");
        native::write(
            &lease.record_path(Record::Preferences).unwrap(),
            None,
            "original\r\n",
        )
        .unwrap();
        fs::rename(&created, &moved).unwrap();
        DirBuilder::new().mode(0o700).create(&created).unwrap();
        let replacement = Root::capture(&created).unwrap();
        replacement
            .write(
                Path::new(Record::Preferences.name()),
                b"replacement must survive\r\n",
                4096,
            )
            .unwrap();
        native::write(
            &lease.record_path(Record::Preferences).unwrap(),
            Some("original\r\n"),
            "captured only\r\n",
        )
        .unwrap();
        assert_eq!(
            fs::read(moved.join(Record::Preferences.name())).unwrap(),
            b"captured only\r\n"
        );
        drop(records);
        drop(lease);
        assert_eq!(
            replacement
                .read(Path::new(Record::Preferences.name()), 4096)
                .unwrap()
                .unwrap(),
            b"replacement must survive\r\n"
        );
        assert_eq!(
            fs::read_dir(&moved).unwrap().count(),
            0,
            "cleanup followed the original descriptor, not replacement address"
        );
        fs::remove_dir(moved).unwrap();
        drop(replacement);
        fs::remove_dir_all(created).unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn original_blocking_io_keeps_lease_after_mounted_custody_is_dropped() {
        let records = DisposableRecords::new();
        let lease = records.lease();
        let path = lease.record_path(Record::UpdateIntent).unwrap();
        let created = lease.0.created.clone();
        let weak = Arc::downgrade(&lease.0);
        let (entered, entered_rx) = futures_channel::oneshot::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        let task = tokio::spawn(blocking::unblock(move || {
            entered.send(()).unwrap();
            release_rx.recv().unwrap();
            native::write(&path, None, "original Unknown\r\n\n").unwrap();
            assert_eq!(
                native::read(&path).unwrap().as_deref(),
                Some("original Unknown\r\n\n")
            );
            drop(lease);
        }));
        entered_rx.await.unwrap();
        drop(records);
        assert!(
            weak.upgrade().is_some(),
            "task retains physical custody, not a scoped path lookup"
        );
        assert!(created.exists());
        release.send(()).unwrap();
        task.await.unwrap();
        assert!(weak.upgrade().is_none());
        assert!(
            !created.exists(),
            "cleanup occurs only after original IO drops custody"
        );
    }

    #[test]
    fn missing_context_never_enables_real_home_and_root_contexts_are_independent() {
        fn root(saved: std::rc::Rc<std::cell::RefCell<Option<Lease>>>) -> Element {
            let lease = provide();
            use_hook(|| *saved.borrow_mut() = capture());
            assert!(Arc::ptr_eq(&lease.0, &capture().unwrap().0));
            rsx! {}
        }
        let a = std::rc::Rc::new(std::cell::RefCell::new(None));
        let b = std::rc::Rc::new(std::cell::RefCell::new(None));
        let mut first = VirtualDom::new_with_props(root, a.clone());
        first.rebuild_in_place();
        let mut second = VirtualDom::new_with_props(root, b.clone());
        second.rebuild_in_place();
        let one = a.borrow().clone().unwrap();
        let two = b.borrow().clone().unwrap();
        assert!(!Arc::ptr_eq(&one.0, &two.0));
        let mut absent = VirtualDom::new(|| {
            assert!(capture().is_none());
            rsx! {}
        });
        absent.rebuild_in_place();
        // Parent's native test load/save must return Err in this third root;
        // a context miss must not initialize the process-static home store.
        let rejected = absent.in_scope(ScopeId::APP, || {
            let mut result = Signal::new(None::<bool>);
            let result_copy = result;
            let notify = dioxus::core::schedule_update();
            spawn(async move {
                result.set(Some(super::super::load(Record::Preferences).await.is_err()));
                notify();
            });
            result_copy
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                while rejected.peek().is_none() {
                    absent.render_immediate_to_vec();
                    if rejected.peek().is_none() {
                        absent.wait_for_work().await;
                    }
                }
            })
            .await
            .unwrap();
        });
        assert_eq!(
            *rejected.peek(),
            Some(true),
            "unscoped native test read MUST refuse before consulting home"
        );
        native::write(
            &one.record_path(Record::NotificationReceipts).unwrap(),
            None,
            "one",
        )
        .unwrap();
        assert!(
            native::read(&two.record_path(Record::NotificationReceipts).unwrap())
                .unwrap()
                .is_none()
        );
    }
}
