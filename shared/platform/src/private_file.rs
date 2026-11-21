//! Protected file custody for secrets and identity-adjacent records.
//!
//! Callers pass an explicit path inside a root they own; this module never
//! resolves a fallback location. Unix files are owner-only (0600). Content is
//! written and synced to a private temporary file beside the destination and
//! only then renamed into place, so a crash or failed write leaves the previous
//! file (or none) instead of a partial secret. Concurrent writers each publish a
//! whole file and the last rename wins; a caller that reads, changes and
//! rewrites a file serializes that sequence itself, for example with
//! [`lock_private`].
//!
//! An error that says the file "was published" came after the destination
//! already held the new content: only the cleanup or the durability of the
//! directory entry is in doubt. It never means the previous file survived, and
//! it is never a reason to create the file again.

use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

/// Create or atomically replace `path` with exactly `bytes`, owner-only on Unix.
///
/// This reads no existing content and chooses no alternate path: an existing
/// identity file is only replaced by the caller that already decided to do so.
/// The old file stays whole until the new one is complete, and a symlink at
/// `path` is replaced rather than written through. An error that does not say
/// the file "was published" leaves the previous file (or none) in place.
pub fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    publish(
        path,
        |file| file.write_all(bytes),
        |from, to| std::fs::rename(from, to),
    )?;
    Ok(())
}

/// Create `path` with exactly `bytes` only if nothing exists there.
///
/// Like `OpenOptions::create_new`, an existing entry fails with `AlreadyExists`
/// and is left untouched. Unlike it, the file appears complete in one step, so a
/// racing reader or a crash never sees it empty or partial. `AlreadyExists` also
/// means this call left nothing behind: a collision whose temporary file could
/// not be removed is reported under another kind, and says so. An error that
/// says the file "was published" means this call created it, so the caller must
/// not create a replacement.
pub fn create_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    publish(path, |file| file.write_all(bytes), rename_new)
}

/// Lock `path` exclusively until the returned file is dropped, creating it
/// owner-only if needed. This blocks while any other handle, in this process or
/// another, holds the lock.
///
/// It serializes a read-modify-write of a file that [`write_private`] replaces.
/// Lock a stable companion file, never the replaced file itself: every
/// replacement is a new inode, so a lock on the old one excludes nobody. Leave
/// the lock file in place, because removing it would let two callers lock
/// different inodes.
pub fn lock_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    // std's `File::lock` reports Unsupported on Android, so ask for flock directly.
    #[cfg(unix)]
    rustix::fs::flock(&file, rustix::fs::FlockOperation::LockExclusive)?;
    #[cfg(not(unix))]
    file.lock()?;
    Ok(file)
}

/// Try to lock an already-opened companion file without reopening its path.
/// Use flock on Unix, including Android where std's file locks are unsupported.
pub fn try_lock(file: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        rustix::fs::flock(file, rustix::fs::FlockOperation::NonBlockingLockExclusive)?;
        Ok(())
    }
    #[cfg(not(unix))]
    file.try_lock().map_err(io::Error::from)
}

/// Write `fill`'s content to a new private file beside `path`, sync it, and let
/// `install` give it the final name. The temporary name is then removed: a rename
/// already consumed it, a link left it beside the final name and a failure left
/// it untouched. Once `install` succeeds the destination is published for good,
/// so later failures are reported as such and never undone.
fn publish(
    path: &Path,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
    install: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let (file, temporary) = create_temporary(path)?;
    let installed = stage(file, fill).and_then(|()| install(&temporary, path));
    let removed = match std::fs::remove_file(&temporary) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    };
    if let Err(error) = installed {
        // Nothing was published: the install error stays the answer. A temporary
        // file that could not be removed is added to it under another kind,
        // because a kind like `AlreadyExists` tells callers nothing was left
        // behind, and this secret-bearing file was.
        return Err(match removed {
            Ok(()) => error,
            Err(left) => io::Error::other(format!(
                "{error}; the temporary file {} was not removed: {left}",
                temporary.display()
            )),
        });
    }
    // The extra name of a link is gone before the sync, which then covers both.
    let removed = removed.map_err(|error| {
        let detail = format!("its temporary file {} was not removed", temporary.display());
        published(path, detail, error)
    });
    let synced = sync_parent(path).map_err(|error| {
        let detail = "its directory could not be synced, so it may not survive a crash";
        published(path, detail, error)
    });
    removed.and(synced)
}

/// Fill and sync a new temporary file, closing it so its name can change.
fn stage(mut file: File, fill: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Owner-only whatever the umask, before any secret byte is written.
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    fill(&mut file)?;
    file.sync_all()
}

/// An error after `path` was published, worded so it is never read as "unchanged".
fn published(path: &Path, detail: impl std::fmt::Display, error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("{} was published, but {detail}: {error}", path.display()),
    )
}

/// Give `from` the name `to`, failing with `AlreadyExists` instead of replacing.
///
/// Linux and Android refuse inside the rename itself, so no second name ever
/// exists. Where the kernel or filesystem cannot, and on other platforms, a hard
/// link refuses just as atomically but leaves `from` for the caller to remove.
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use rustix::{
            fs::{renameat_with, RenameFlags, CWD},
            io::Errno,
        };
        match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
            Err(Errno::INVAL | Errno::NOSYS) => {}
            result => return result.map_err(io::Error::from),
        }
    }
    std::fs::hard_link(from, to)
}

/// Exclusively create an owner-only file beside `path` under a hidden unique name.
fn create_temporary(path: &Path) -> io::Result<(File, PathBuf)> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "a private file needs a file name",
        )
    })?;
    loop {
        let mut hidden = OsString::from(".");
        hidden.push(name);
        hidden.push(format!(
            ".{}.{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let temporary = path.with_file_name(hidden);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&temporary) {
            Ok(file) => return Ok((file, temporary)),
            // Left behind by a crashed process that had this pid: take the next name.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

/// Make the new directory entry durable, not just the file contents.
#[cfg(unix)]
fn sync_parent(path: &Path) -> io::Result<()> {
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    File::open(parent)?.sync_all()
}

#[cfg(not(unix))]
fn sync_parent(_: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "kanto-private-file-{}-{name}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn writes_exact_bytes_and_restricts_permissions() {
        let dir = scratch("write");
        let path = dir.join("record");
        write_private(&path, b"contents").expect("write");
        assert_eq!(std::fs::read(&path).expect("read"), b"contents");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(mode(&path), 0o600);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            write_private(&path, b"new").expect("replace");
            assert_eq!(std::fs::read(&path).expect("read"), b"new");
            assert_eq!(mode(&path), 0o600, "a replacement tightens loose modes");
        }
        assert_eq!(names(&dir), ["record"], "no temporary file survives");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn interrupted_write_keeps_the_previous_content() {
        let dir = scratch("interrupted");
        let path = dir.join("record");
        write_private(&path, b"old content").unwrap();
        let error = publish(
            &path,
            |file| {
                file.write_all(b"new con")?;
                Err(io::Error::other("interrupted"))
            },
            |from, to| std::fs::rename(from, to),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "interrupted");
        assert_eq!(std::fs::read(&path).unwrap(), b"old content");
        assert_eq!(names(&dir), ["record"], "the partial file is removed");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn failed_publish_keeps_the_destination_and_removes_the_temporary() {
        let dir = scratch("publish");
        let path = dir.join("record");
        // Renaming a file over a directory fails deterministically, even as root.
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("kept"), b"existing").unwrap();
        assert!(write_private(&path, b"new").is_err());
        assert_eq!(std::fs::read(path.join("kept")).unwrap(), b"existing");
        assert_eq!(names(&dir), ["record"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn create_never_replaces_an_existing_file() {
        let dir = scratch("create");
        let path = dir.join("key");
        create_private(&path, b"first").unwrap();
        let error = create_private(&path, b"second").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        assert_eq!(names(&dir), ["key"], "the losing creator leaves nothing");
        #[cfg(unix)]
        assert_eq!(mode(&path), 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn create_refuses_a_dangling_link_without_writing_through_it() {
        let dir = scratch("dangling");
        let (target, path) = (dir.join("target"), dir.join("key"));
        std::os::unix::fs::symlink(&target, &path).unwrap();
        let error = create_private(&path, b"secret").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert!(!target.exists(), "nothing is written through the link");
        assert_eq!(names(&dir), ["key"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn interrupted_creation_leaves_no_file() {
        let dir = scratch("interrupted-create");
        let path = dir.join("key");
        publish(
            &path,
            |file| {
                file.write_all(b"half")?;
                Err(io::Error::other("interrupted"))
            },
            rename_new,
        )
        .unwrap_err();
        assert!(names(&dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn linked_install_leaves_no_second_name() {
        use std::os::unix::fs::MetadataExt;
        let dir = scratch("linked");
        let path = dir.join("key");
        // The fallback where the filesystem cannot rename without replacing.
        publish(
            &path,
            |file| file.write_all(b"secret"),
            |from, to| std::fs::hard_link(from, to),
        )
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"secret");
        assert_eq!(std::fs::metadata(&path).unwrap().nlink(), 1);
        assert_eq!(names(&dir), ["key"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unremovable_temporary_is_reported_without_undoing_the_publication() {
        let dir = scratch("unremovable");
        let path = dir.join("key");
        let error = publish(
            &path,
            |file| file.write_all(b"secret"),
            |from, to| {
                std::fs::rename(from, to)?;
                // A directory under the temporary name cannot be unlinked as a file.
                std::fs::create_dir(from)
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("was published"), "{error}");
        assert_eq!(std::fs::read(&path).unwrap(), b"secret");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn collision_with_an_unremovable_temporary_is_not_reported_as_already_exists() {
        let dir = scratch("unremovable-collision");
        let path = dir.join("key");
        create_private(&path, b"winner").unwrap();
        let mut collision = String::new();
        let error = publish(
            &path,
            |file| file.write_all(b"secret"),
            |from, to| {
                let taken = rename_new(from, to).unwrap_err();
                assert_eq!(taken.kind(), io::ErrorKind::AlreadyExists);
                collision = taken.to_string();
                // A directory under the temporary name cannot be unlinked as a file.
                std::fs::remove_file(from)?;
                std::fs::create_dir(from)?;
                Err(taken)
            },
        )
        .unwrap_err();
        assert_ne!(error.kind(), io::ErrorKind::AlreadyExists, "{error}");
        assert!(error.to_string().contains(&collision), "{error}");
        assert!(error.to_string().contains("was not removed"), "{error}");
        assert_eq!(std::fs::read(&path).unwrap(), b"winner");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn unsynced_directory_is_reported_as_published() {
        let dir = scratch("unsynced");
        let moved = dir.with_extension("moved");
        let path = dir.join("key");
        let error = publish(
            &path,
            |file| file.write_all(b"secret"),
            |from, to| {
                std::fs::rename(from, to)?;
                // The directory vanishes before it can be synced.
                std::fs::rename(&dir, &moved)
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("was published"), "{error}");
        assert!(error.to_string().contains("synced"), "{error}");
        assert_eq!(std::fs::read(moved.join("key")).unwrap(), b"secret");
        std::fs::remove_dir_all(&moved).unwrap();
    }

    #[test]
    fn lock_serializes_a_read_modify_write() {
        const WRITERS: usize = 8;
        let dir = scratch("lock");
        let (record, lock) = (dir.join("counter"), dir.join("counter.lock"));
        write_private(&record, b"0").unwrap();
        let start = Barrier::new(WRITERS);
        std::thread::scope(|scope| {
            for _ in 0..WRITERS {
                scope.spawn(|| {
                    start.wait();
                    let _lock = lock_private(&lock).unwrap();
                    let count: usize = std::fs::read_to_string(&record).unwrap().parse().unwrap();
                    write_private(&record, (count + 1).to_string().as_bytes()).unwrap();
                });
            }
        });
        assert_eq!(
            std::fs::read_to_string(&record).unwrap(),
            WRITERS.to_string(),
            "no writer overwrote another's update"
        );
        assert_eq!(names(&dir), ["counter", "counter.lock"]);
        #[cfg(unix)]
        assert_eq!(mode(&lock), 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn racing_creators_publish_exactly_one_complete_file() {
        const CREATORS: usize = 8;
        let dir = scratch("race");
        let path = dir.join("key");
        let start = Barrier::new(CREATORS);
        let outcomes: Vec<io::Result<()>> = std::thread::scope(|scope| {
            let mut creators = Vec::new();
            for creator in 0..CREATORS {
                let (path, start) = (&path, &start);
                creators.push(scope.spawn(move || {
                    start.wait();
                    create_private(path, &vec![creator as u8; 64 * 1024])
                }));
            }
            creators
                .into_iter()
                .map(|creator| creator.join().unwrap())
                .collect()
        });
        let winners: Vec<usize> = (0..CREATORS)
            .filter(|&creator| outcomes[creator].is_ok())
            .collect();
        assert_eq!(winners.len(), 1, "exactly one creator wins");
        for error in outcomes.iter().filter_map(|outcome| outcome.as_ref().err()) {
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        }
        assert_eq!(
            std::fs::read(&path).unwrap(),
            vec![winners[0] as u8; 64 * 1024],
            "the file holds the winner's complete content"
        );
        assert_eq!(names(&dir), ["key"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
