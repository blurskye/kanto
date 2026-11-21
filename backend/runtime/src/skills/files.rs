//! The one way skills, agent files, instruction files and install sources are
//! read from disk. A `Root` is a folder that was resolved once, as the person
//! configured it (their own `~/.claude/skills` may be a link). Everything below
//! a root is walked and opened without following symbolic links: a link is
//! skipped, never read.
use crate::projects::Directory;
use rustix::fs::FileType;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The plain note shown where a link was left out.
pub const LINK_NOTE: &str = "skipped a linked file";

/// A folder held open by descriptor. Every name below it is opened relative to
/// that descriptor with no link followed, so swapping a folder for a link
/// after the root was resolved changes nothing.
#[derive(Clone)]
pub struct Root {
    path: PathBuf,
    dir: Arc<Directory>,
}

impl std::fmt::Debug for Root {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Root").field(&self.path).finish()
    }
}

impl PartialEq for Root {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

/// What a name below a root is, without following it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Missing,
    File,
    Dir,
    Link,
    Other,
}

impl Entry {
    fn of(kind: FileType) -> Self {
        match kind {
            FileType::RegularFile => Self::File,
            FileType::Directory => Self::Dir,
            FileType::Symlink => Self::Link,
            _ => Self::Other,
        }
    }
}

/// The names directly inside a folder. Links are counted, not listed.
#[derive(Debug, Default)]
pub struct Listing {
    pub dirs: Vec<String>,
    pub files: Vec<String>,
    pub skipped_links: usize,
}

/// A name or relative path as the descriptor walk wants it.
fn relative(rel: &Path) -> Option<&str> {
    rel.to_str()
}

impl Root {
    /// The folder as configured; a link at this level is the person's choice.
    pub fn new(path: &Path) -> Option<Self> {
        let real = path.canonicalize().ok()?;
        let dir = Directory::at(&real).ok()?;
        Some(Self {
            path: real,
            dir: Arc::new(dir),
        })
    }

    /// A folder that must still be exactly this path, with no link anywhere in
    /// it. Used to read folders that were frozen when a run started.
    pub fn exact(path: &Path) -> Option<Self> {
        let root = Self::new(path)?;
        (root.path == path).then_some(root)
    }

    pub(super) fn from_directory(path: PathBuf, dir: Directory) -> Self {
        Self {
            path,
            dir: Arc::new(dir),
        }
    }

    pub(super) fn directory(&self) -> anyhow::Result<File> {
        self.dir.listing_directory("")
    }

    pub(super) fn dir_entries(&self) -> anyhow::Result<Vec<(String, FileType)>> {
        self.dir.entries("", usize::MAX)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn state(&self, rel: impl AsRef<Path>) -> Entry {
        relative(rel.as_ref())
            .and_then(|rel| self.dir.kind(rel))
            .map_or(Entry::Missing, Entry::of)
    }

    pub fn is_file(&self, rel: impl AsRef<Path>) -> bool {
        self.state(rel) == Entry::File
    }

    /// A real folder below this one.
    pub fn child(&self, rel: impl AsRef<Path>) -> Option<Root> {
        let rel = rel.as_ref();
        let dir = self.dir.subdirectory(relative(rel)?, false).ok()?;
        Some(Self {
            path: self.path.join(rel),
            dir: Arc::new(dir),
        })
    }

    pub fn list(&self) -> Listing {
        self.list_limited(usize::MAX)
    }

    pub(super) fn list_limited(&self, limit: usize) -> Listing {
        let mut listing = Listing::default();
        let Ok(entries) = self.dir.entries("", limit) else {
            return listing;
        };
        if entries.len() > limit {
            tracing::warn!(limit, path = %self.path.display(), "Skill discovery limited; additional entries were not inspected");
        }
        for (name, kind) in entries.into_iter().take(limit) {
            match Entry::of(kind) {
                Entry::Link => listing.skipped_links += 1,
                Entry::Dir => listing.dirs.push(name),
                Entry::File => listing.files.push(name),
                _ => {}
            }
        }
        listing.dirs.sort();
        listing.files.sort();
        listing
    }

    /// Opens a regular file below this folder. `authorize` runs immediately
    /// before the open, so a read an agent asks for is checked at the effect.
    pub fn open_after(
        &self,
        rel: impl AsRef<Path>,
        authorize: impl FnOnce() -> anyhow::Result<()>,
    ) -> anyhow::Result<File> {
        authorize()?;
        let rel = relative(rel.as_ref())
            .ok_or_else(|| anyhow::anyhow!("That is not a file inside the folder."))?;
        self.dir.open_file(rel)
    }

    pub fn open(&self, rel: impl AsRef<Path>) -> anyhow::Result<File> {
        self.open_after(rel, || Ok(()))
    }

    /// The start of a file, at most `limit` bytes, and its full size.
    pub fn read_limited(&self, rel: impl AsRef<Path>, limit: usize) -> Option<(Vec<u8>, u64)> {
        read_start(self.open(rel).ok()?, limit)
    }

    /// A real folder below this one, created when missing. Refuses a link.
    pub fn ensure_child(&self, rel: impl AsRef<Path>) -> anyhow::Result<Root> {
        let rel = rel.as_ref();
        let name = relative(rel)
            .ok_or_else(|| anyhow::anyhow!("That is not a folder inside this one."))?;
        let dir = self.dir.subdirectory(name, true).map_err(|error| {
            anyhow::anyhow!(
                "{} is a link or not a folder, so Kanto will not write there ({error}).",
                self.path.join(rel).display()
            )
        })?;
        Ok(Self {
            path: self.path.join(rel),
            dir: Arc::new(dir),
        })
    }
}

/// A personal file the person configured (it may be a link to their own
/// dotfiles): resolved once, then read if it is a regular file.
pub fn read_configured(path: &Path, limit: usize) -> Option<(Vec<u8>, u64)> {
    let file = File::from(
        rustix::fs::open(
            path.canonicalize().ok()?,
            rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )
        .ok()?,
    );
    file.metadata().ok()?.is_file().then_some(())?;
    read_start(file, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_fifo_and_link_are_rejected_without_a_writer() {
        let path =
            std::env::temp_dir().join(format!("kanto-instructions-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        let fifo = path.join("fifo");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo,
            FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
        let link = path.join("AGENTS.md");
        std::os::unix::fs::symlink(&fifo, &link).unwrap();
        assert!(read_configured(&fifo, 0).is_none());
        assert!(read_configured(&link, 1024).is_none());
        std::fs::remove_dir_all(path).unwrap();
    }
}

fn read_start(file: File, limit: usize) -> Option<(Vec<u8>, u64)> {
    let total = file.metadata().ok()?.len();
    let mut bytes = Vec::new();
    file.take(limit as u64).read_to_end(&mut bytes).ok()?;
    Some((bytes, total))
}
