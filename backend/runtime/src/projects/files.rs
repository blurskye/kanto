//! Descriptor-relative filesystem access. Symlink components never acquire authority.
use anyhow::{ensure, Context, Result};

pub mod protection;
mod search;
use rustix::fs::{self, Mode, OFlags};
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Component, Path},
    sync::atomic::{AtomicU64, Ordering},
};

pub(crate) enum ExpectedFile<'a> {
    Any,
    Absent,
    Content(&'a str),
}

pub struct Directory(
    File,
    Option<std::sync::Arc<crate::projects::files::protection::ProtectedFiles>>,
);
impl Directory {
    fn root(path: impl AsRef<Path>) -> Result<File> {
        let path = path.as_ref();
        ensure!(path.is_absolute(), "Project root must be absolute.");
        let mut dir = File::from(fs::open(
            "/",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        for part in path.components() {
            match part {
                Component::RootDir => {}
                Component::Normal(name) => {
                    dir = File::from(fs::openat(
                        &dir,
                        name,
                        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                        Mode::empty(),
                    )?);
                }
                _ => anyhow::bail!("Project root is not canonical."),
            }
        }
        Ok(dir)
    }
    /// A canonical absolute folder, walked from `/` without following a link.
    pub(crate) fn at(path: &Path) -> Result<Self> {
        Ok(Self(Self::root(path)?, None))
    }
    pub fn identity(path: &str) -> Result<(String, String)> {
        let metadata = Self::root(path)?.metadata()?;
        Ok((metadata.dev().to_string(), metadata.ino().to_string()))
    }
    pub fn open(path: &str, device: &str, inode: &str) -> Result<Self> {
        let file = Self::root(path)?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.dev().to_string() == device && metadata.ino().to_string() == inode,
            "Project directory was replaced; register it explicitly again."
        );
        Ok(Self(file, None))
    }
    /// Retains the actual descriptor owner; no path reopen or identity callback.
    pub fn with_protection(
        mut self,
        protection: std::sync::Arc<crate::projects::files::protection::ProtectedFiles>,
    ) -> Result<Self> {
        ensure!(self.1.is_none(), "Project protection cannot be replaced.");
        protection.validate_project(&self.0)?;
        self.1 = Some(protection);
        Ok(self)
    }
    pub(crate) fn protection_root(&self) -> Result<File> {
        Ok(self.0.try_clone()?)
    }
    fn guard_directory(&self, dir: &File) -> Result<()> {
        if let Some(protection) = &self.1 {
            protection.check_directory(dir)?;
        }
        Ok(())
    }
    fn guard_file(&self, file: &File) -> Result<()> {
        if let Some(protection) = &self.1 {
            protection.check_regular_file(file)?;
        }
        Ok(())
    }
    pub(super) fn guard_entry(&self, dir: &File, name: &std::ffi::OsStr) -> Result<()> {
        self.guard_directory(dir)?;
        if let Some(protection) = &self.1 {
            protection.check_entry(dir, name)?;
        }
        Ok(())
    }
    pub(crate) fn parts(path: &str) -> Result<Vec<&std::ffi::OsStr>> {
        ensure!(path.len() <= 4096, "Project path exceeds 4096 bytes.");
        Path::new(path)
            .components()
            .filter(|c| *c != Component::CurDir)
            .map(|c| match c {
                Component::Normal(name) => Ok(name),
                _ => anyhow::bail!("Project paths must be relative, without parent traversal."),
            })
            .collect()
    }
    pub(crate) fn writable_parts(path: &str) -> Result<Vec<&std::ffi::OsStr>> {
        let parts = Self::parts(path)?;
        // Repository metadata can install commands executed by later git calls.
        // File tools edit working files; trusted git operations own metadata.
        ensure!(
            !parts
                .iter()
                .any(|part| part.as_encoded_bytes().eq_ignore_ascii_case(b".git")),
            "File tools cannot write .git metadata. Use an authorized git operation instead."
        );
        Ok(parts)
    }
    fn directory(&self, parts: &[&std::ffi::OsStr], create: bool) -> Result<File> {
        let mut dir = self.0.try_clone()?;
        self.guard_directory(&dir)?;
        for name in parts {
            self.guard_directory(&dir)?;
            if create {
                match fs::mkdirat(&dir, *name, Mode::from_raw_mode(0o700)) {
                    Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            dir = File::from(fs::openat(
                &dir,
                *name,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?);
            self.guard_directory(&dir)?;
        }
        Ok(dir)
    }
    pub fn read(&self, path: &str) -> Result<String> {
        let parts = Self::parts(path)?;
        let (name, parents) = parts.split_last().context("Choose a file.")?;
        let dir = self.directory(parents, false)?;
        let content = self.read_at(&dir, name)?;
        ensure!(
            content.len() <= 256 * 1024,
            "File exceeds the 256 KiB read limit."
        );
        Ok(content)
    }
    /// Unopened LSP rename targets have no document version. Refuse text
    /// changed during the request rather than applying old positions to it.
    pub(crate) fn read_unchanged_since(
        &self,
        path: &str,
        since: std::time::SystemTime,
    ) -> Result<String> {
        let mut file = self.open_file(path)?;
        let before = file.metadata()?;
        // Some filesystems round timestamps to whole seconds. Treat that
        // entire second as uncertain, rather than accept text written while
        // the server was answering. Retrying after a second is safe.
        let seconds = since.duration_since(std::time::UNIX_EPOCH)?.as_secs();
        let cutoff = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        ensure!(
            before.modified()? < cutoff && before.ctime() < i64::try_from(seconds)?,
            "{path} changed while the rename was prepared. Nothing was renamed; try again."
        );
        let mut bytes = Vec::new();
        (&mut file).take(256 * 1024 + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 256 * 1024,
            "File exceeds the 256 KiB read limit."
        );
        let after = file.metadata()?;
        ensure!(
            before.len() == after.len()
                && before.modified()? == after.modified()?
                && (before.ctime(), before.ctime_nsec()) == (after.ctime(), after.ctime_nsec()),
            "{path} changed while reading the rename target. Nothing was renamed; try again."
        );
        Ok(String::from_utf8(bytes)?)
    }
    pub fn read_page(
        &self,
        request: &kanto_contracts::tools::project::ReadFile,
    ) -> Result<super::read::Page> {
        super::read::validate(request)?;
        let parts = Self::parts(&request.path)?;
        let (name, parents) = parts.split_last().context("Choose a file.")?;
        let dir = self.directory(parents, false)?;
        let file = match self.open_read_at(&dir, name) {
            Ok(file) => file,
            Err(error)
                if error.downcast_ref::<rustix::io::Errno>() == Some(&rustix::io::Errno::NOENT) =>
            {
                // A read grant covers this path, not filenames in its parent directory.
                anyhow::bail!("File not found: {}.", request.path)
            }
            Err(error) => return Err(error),
        };
        super::read::page(file, request)
    }
    fn open_read_at(&self, dir: &File, name: &std::ffi::OsStr) -> Result<File> {
        self.guard_directory(dir)?;
        let file = File::from(fs::openat(
            dir,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        ensure!(
            file.metadata()?.is_file(),
            "Only regular files can be read."
        );
        self.guard_file(&file)?;
        Ok(file)
    }
    fn read_at(&self, dir: &File, name: &std::ffi::OsStr) -> Result<String> {
        let file = self.open_read_at(dir, name)?;
        let mut bytes = Vec::new();
        file.take(512 * 1024 + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 512 * 1024,
            "File exceeds the 512 KiB edit limit."
        );
        Ok(String::from_utf8(bytes)?)
    }
    /// Tests regular-file presence without applying the text reader's limits.
    pub fn file_exists(&self, path: &str) -> Result<bool> {
        match self.open_file(path) {
            Ok(_) => Ok(true),
            Err(error)
                if error.downcast_ref::<rustix::io::Errno>() == Some(&rustix::io::Errno::NOENT) =>
            {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }
    /// Absence is distinct from unreadable, binary, oversized or unsafe paths.
    pub fn read_optional(&self, path: &str) -> Result<Option<String>> {
        let parts = Self::parts(path)?;
        let (name, parents) = parts.split_last().context("Choose a file.")?;
        let read = self
            .directory(parents, false)
            .and_then(|dir| self.read_at(&dir, name));
        match read {
            Ok(content) => Ok(Some(content)),
            Err(error)
                if error.downcast_ref::<rustix::io::Errno>() == Some(&rustix::io::Errno::NOENT) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
    /// A fresh open-file description makes flock arbitrate even separate calls
    /// using this same frozen Directory. No lock files are written into projects.
    pub fn mutation_lease(&self) -> Result<File> {
        self.guard_directory(&self.0)?;
        let file = File::from(fs::openat(
            &self.0,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        fs::flock(&file, fs::FlockOperation::NonBlockingLockExclusive)
            .context("Project is busy with another mutation. No new operation started.")?;
        self.guard_directory(&file)?;
        Ok(file)
    }
    /// Overlapping grants must also serialize at the physical target's parent.
    /// The root lease already covers this directory when they are identical.
    fn publication_lease(&self, dir: &File) -> Result<Option<File>> {
        let root = self.0.metadata()?;
        let target = dir.metadata()?;
        if root.dev() == target.dev() && root.ino() == target.ino() {
            return Ok(None);
        }
        let file = File::from(fs::openat(
            dir,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        fs::flock(&file, fs::FlockOperation::NonBlockingLockExclusive)
            .context("File directory is busy with another mutation. No write started.")?;
        Ok(Some(file))
    }
    pub(crate) fn subdirectory(&self, path: &str, create: bool) -> Result<Self> {
        let directory = self.directory(&Self::parts(path)?, create)?;
        Ok(Self(directory, self.1.clone()))
    }
    pub fn same_directory(&self, other: &Self) -> Result<bool> {
        let a = self.0.metadata()?;
        let b = other.0.metadata()?;
        Ok(a.dev() == b.dev() && a.ino() == b.ino())
    }
    pub fn check_directory(&self, path: &str) -> Result<()> {
        self.directory(&Self::parts(path)?, false)?;
        Ok(())
    }
    /// Fresh descriptor-relative directory handle; no root/path/symlink fallback.
    pub(crate) fn listing_directory(&self, path: &str) -> Result<File> {
        let dir = self.directory(&Self::parts(path)?, false)?;
        let directory = File::from(fs::openat(
            &dir,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        self.guard_directory(&directory)?;
        Ok(directory)
    }
    pub fn write(&self, path: &str, content: &str) -> Result<()> {
        let _lease = self.mutation_lease()?;
        self.write_locked(path, content, ExpectedFile::Any)
    }
    pub fn write_with_preview(
        &self,
        path: &str,
        content: &str,
    ) -> Result<Option<kanto_contracts::tools::project::FileChange>> {
        let _lease = self.mutation_lease()?;
        self.write_with_preview_locked(path, content)
    }
    /// Called only by an effect already holding the exact directory lease.
    pub(crate) fn write_with_preview_locked(
        &self,
        path: &str,
        content: &str,
    ) -> Result<Option<kanto_contracts::tools::project::FileChange>> {
        // Binary/oversized/unreadable previous data is not fabricated as empty.
        let before = self.read_optional(path).ok();
        self.write_locked(path, content, ExpectedFile::Any)?;
        Ok(before
            .filter(|before| {
                before
                    .as_ref()
                    .map_or(0, String::len)
                    .saturating_add(content.len())
                    <= 256 * 1024
            })
            .map(|before| kanto_contracts::tools::project::FileChange {
                kind: if before.is_some() {
                    kanto_contracts::tools::project::FileChangeKind::Modified
                } else {
                    kanto_contracts::tools::project::FileChangeKind::Created
                },
                path: path.into(),
                before: before.unwrap_or_default(),
                after: content.into(),
            })
            .filter(|file| serde_json::to_vec(file).is_ok_and(|json| json.len() <= 256 * 1024)))
    }
    // Callers must hold the project lease. Exact revalidation also detects
    // non-cooperating editor changes observed before publication; it is not a
    // filesystem transaction against arbitrary concurrent host processes.
    pub(crate) fn write_locked(
        &self,
        path: &str,
        content: &str,
        expected: ExpectedFile<'_>,
    ) -> Result<()> {
        self.write_locked_with_permissions(path, content, expected, None)
    }

    pub(crate) fn write_locked_with_permissions(
        &self,
        path: &str,
        content: &str,
        expected: ExpectedFile<'_>,
        new_permissions: Option<u32>,
    ) -> Result<()> {
        ensure!(
            content.len() <= 512 * 1024,
            "Content exceeds the 512 KiB write limit."
        );
        let parts = Self::writable_parts(path)?;
        let (name, parents) = parts.split_last().context("Choose a file.")?;
        let dir = self.directory(parents, true)?;
        let _publication = self.publication_lease(&dir)?;
        let permissions = match fs::openat(
            &dir,
            *name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => {
                let target = File::from(fd);
                self.guard_file(&target)?;
                let meta = target.metadata()?;
                ensure!(meta.is_file(), "Only regular files can be replaced.");
                meta.permissions().mode() & 0o777
            }
            Err(rustix::io::Errno::NOENT) => new_permissions.unwrap_or(0o600),
            Err(error) => return Err(error.into()),
        };
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let temporary = format!(
            ".kanto-write-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        self.guard_directory(&dir)?;
        let mut file = File::from(fs::openat(
            &dir,
            temporary.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )?);
        let result = (|| -> Result<()> {
            self.guard_directory(&dir)?;
            self.guard_file(&file)?;
            file.write_all(content.as_bytes())?;
            file.set_permissions(std::fs::Permissions::from_mode(permissions))?;
            file.sync_all()?;
            if let ExpectedFile::Content(expected) = expected {
                ensure!(
                    self.read_at(&dir, name)? == expected,
                    "File changed before publication; inspect it before retrying."
                );
            }
            // Recheck after sync/preview waits inside the publication closure.
            self.guard_directory(&dir)?;
            match self.open_read_at(&dir, name) {
                Ok(target) => self.guard_file(&target)?,
                Err(error)
                    if error.downcast_ref::<rustix::io::Errno>()
                        == Some(&rustix::io::Errno::NOENT) => {}
                Err(error) => return Err(error),
            }
            self.guard_file(&file)?;
            if matches!(expected, ExpectedFile::Absent) {
                // Refuse replacement even if an external writer creates the
                // target after our last read.
                fs::renameat_with(
                    &dir,
                    temporary.as_str(),
                    &dir,
                    *name,
                    fs::RenameFlags::NOREPLACE,
                )
                .context("File changed before publication; inspect it before retrying.")?;
            } else {
                fs::renameat(&dir, temporary.as_str(), &dir, *name)?;
            }
            dir.sync_all()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::unlinkat(&dir, temporary.as_str(), fs::AtFlags::empty());
        }
        result
    }
    /// Callers must hold the project lease. Removes a regular file whose text
    /// is still `expected`, so a file changed since it was read is kept.
    pub(crate) fn remove_locked(&self, path: &str, expected: &str) -> Result<()> {
        let parts = Self::writable_parts(path)?;
        let (name, parents) = parts.split_last().context("Choose a file.")?;
        let dir = self.directory(parents, false)?;
        let _publication = self.publication_lease(&dir)?;
        ensure!(
            self.read_at(&dir, name)? == expected,
            "File changed before it was deleted; inspect it before retrying."
        );
        self.guard_entry(&dir, name)?;
        fs::unlinkat(&dir, *name, fs::AtFlags::empty())?;
        dir.sync_all()?;
        Ok(())
    }
    /// Opens a regular file below this directory; no link is followed.
    pub(crate) fn open_file(&self, path: &str) -> Result<File> {
        let parts = Self::parts(path)?;
        let (name, parents) = parts.split_last().context("Choose a file.")?;
        let dir = self.directory(parents, false)?;
        self.open_read_at(&dir, name)
    }
    /// What `path` is below this directory, without following a link. `None`
    /// when it is not there or a parent is a link.
    pub(crate) fn kind(&self, path: &str) -> Option<fs::FileType> {
        let parts = Self::parts(path).ok()?;
        let Some((name, parents)) = parts.split_last() else {
            return Some(fs::FileType::Directory);
        };
        let dir = self.directory(parents, false).ok()?;
        let stat = fs::statat(&dir, *name, fs::AtFlags::SYMLINK_NOFOLLOW).ok()?;
        Some(fs::FileType::from_raw_mode(stat.st_mode))
    }
    /// Every name directly inside `path` with what it is. A link is reported as
    /// `Symlink`, never resolved.
    pub(crate) fn entries(&self, path: &str, limit: usize) -> Result<Vec<(String, fs::FileType)>> {
        let dir = self.directory(&Self::parts(path)?, false)?;
        let mut entries = Vec::new();
        // Count even unreadable or non-UTF-8 entries against the scan budget.
        // Allow the dot entries and one lookahead entry.
        for entry in fs::Dir::read_from(&dir)?.take(limit.saturating_add(3)) {
            let entry = entry?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if name == "." || name == ".." {
                continue;
            }
            let Ok(stat) = fs::statat(&dir, entry.file_name(), fs::AtFlags::SYMLINK_NOFOLLOW)
            else {
                continue;
            };
            entries.push((name.to_owned(), fs::FileType::from_raw_mode(stat.st_mode)));
            if entries.len() > limit {
                break;
            }
        }
        Ok(entries)
    }
}
