//! Descriptor-based exclusions for sealed whole-directory file grants. This is
//! not cwd sandboxing. The physical Directory owner must install these checks
//! on every opened directory/file, including retained descriptors after rename.
use rustix::fs::{self, Mode, OFlags};
use std::{
    collections::BTreeSet,
    fs::File,
    os::unix::fs::MetadataExt,
    path::{Component, Path},
    sync::Arc,
};

/// No Debug: these descriptors identify private runtime storage, not public paths.
pub struct ProtectedFiles {
    roots: Vec<File>,
    captured_ids: BTreeSet<(u64, u64)>,
}
impl ProtectedFiles {
    /// Installation composition supplies explicit private roots, not client selections.
    pub fn capture(roots: &[std::path::PathBuf]) -> anyhow::Result<Arc<Self>> {
        Self::from_roots(roots).map(Arc::new)
    }
    fn from_roots(paths: &[std::path::PathBuf]) -> anyhow::Result<Self> {
        anyhow::ensure!(
            !paths.is_empty(),
            "Protected canonical/custody/blob/history roots are required."
        );
        let mut roots = Vec::new();
        let mut seen = BTreeSet::new();
        for path in paths {
            let root = open_root(path)?;
            if seen.insert(identity(&root)?) {
                roots.push(root);
            }
        }
        let mut captured_ids = BTreeSet::new();
        let mut count = 0;
        for root in &roots {
            // A large or temporarily unreadable private tree must not prevent
            // ordinary runtime startup. Keep identities collected so far; every
            // delegated operation still requires a complete, bounded rescan.
            let _ = collect_identities(root, 0, &mut count, &mut captured_ids);
        }
        Ok(Self {
            roots,
            captured_ids,
        })
    }
    /// Whole-directory grants cannot include a protected descendant, even if
    /// a caller later selects a benign filename. No protected content is read.
    pub fn validate_project(&self, project: &File) -> anyhow::Result<()> {
        let root = project.try_clone()?;
        self.check_directory(&root)?;
        let id = identity(&root)?;
        for protected in &self.roots {
            anyhow::ensure!(
                !has_ancestor(protected, id)?,
                "Delegated project contains a protected runtime root."
            );
        }
        let protected = self.protected_identities()?;
        let mut count = 0usize;
        self.inspect_tree(&root, 0, &mut count, &protected)
    }
    fn inspect_tree(
        &self,
        directory: &File,
        depth: usize,
        count: &mut usize,
        protected: &BTreeSet<(u64, u64)>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            depth < 64,
            "Delegated project protection inspection exceeds its depth bound."
        );
        self.check_directory_with(directory, protected)?;
        for entry in fs::Dir::read_from(directory)? {
            let entry = entry?;
            let name = entry.file_name();
            if name.to_bytes() == b"." || name.to_bytes() == b".." {
                continue;
            }
            *count += 1;
            anyhow::ensure!(
                *count <= 100_000,
                "Delegated project protection inspection exceeds its entry bound."
            );
            let meta = fs::statat(directory, name, fs::AtFlags::SYMLINK_NOFOLLOW)?;
            match fs::FileType::from_raw_mode(meta.st_mode) {
                fs::FileType::Directory => {
                    let next = File::from(fs::openat(
                        directory,
                        name,
                        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                        Mode::empty(),
                    )?);
                    self.inspect_tree(&next, depth + 1, count, protected)?;
                }
                fs::FileType::RegularFile => {
                    // Hardlinks can alias private files outside this project;
                    // without a global inode inventory they are never granted.
                    anyhow::ensure!(meta.st_nlink == 1 && !protected.contains(&(meta.st_dev as u64, meta.st_ino as u64)), "Delegated file may alias protected custody through a hardlink or bind alias.");
                }
                fs::FileType::Symlink => {} // Directory owner never follows these.
                _ => anyhow::bail!("Delegated project contains an unsupported physical file type."),
            }
        }
        Ok(())
    }
    /// Called on the actual opened directory immediately before each operation,
    /// including read/list/grep/glob, create, preview and final publication.
    pub fn check_directory(&self, directory: &File) -> anyhow::Result<()> {
        // Bind aliases of a protected descendant need not have the original
        // namespace parent. Compare physical identities as well as ancestry.
        self.check_directory_with(directory, &self.protected_identities()?)
    }
    fn check_directory_with(
        &self,
        directory: &File,
        protected: &BTreeSet<(u64, u64)>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !protected.contains(&identity(directory)?),
            "Delegated directory physically aliases protected runtime custody."
        );
        for root in &self.roots {
            anyhow::ensure!(!has_ancestor(directory, identity(root)?)? && !has_ancestor(root, identity(directory)?)?,
                "Delegated file operation reaches or contains a protected runtime/custody/blob/history root.");
        }
        Ok(())
    }
    /// Physical owner calls after NOFOLLOW open and before reading any bytes.
    pub fn check_regular_file(&self, file: &File) -> anyhow::Result<()> {
        let m = file.metadata()?;
        anyhow::ensure!(
            m.is_file() && m.nlink() == 1,
            "Delegated file is not a unique regular file; protected aliases are denied."
        );
        anyhow::ensure!(
            !self.protected_identities()?.contains(&(m.dev(), m.ino())),
            "Delegated file physically aliases protected runtime custody."
        );
        Ok(())
    }
    /// Entry disclosure is guarded as well as content reads. No private bytes
    /// are opened/read; stat identities detect late hardlinks/bind aliases.
    pub fn check_entry(&self, directory: &File, name: &std::ffi::OsStr) -> anyhow::Result<()> {
        self.check_directory(directory)?;
        let m = fs::statat(directory, name, fs::AtFlags::SYMLINK_NOFOLLOW)?;
        let protected = self.protected_identities()?;
        anyhow::ensure!(
            !protected.contains(&(m.st_dev as u64, m.st_ino as u64)),
            "Delegated entry physically aliases protected custody."
        );
        match fs::FileType::from_raw_mode(m.st_mode) {
            fs::FileType::RegularFile => anyhow::ensure!(
                m.st_nlink == 1,
                "Delegated entry may alias custody through a hardlink."
            ),
            fs::FileType::Directory => {
                let child = File::from(fs::openat(
                    directory,
                    name,
                    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                    Mode::empty(),
                )?);
                self.check_directory_with(&child, &protected)?;
            }
            fs::FileType::Symlink => {} // Names only; never followed by Directory.
            _ => anyhow::bail!("Delegated entry has an unsupported physical file type."),
        }
        Ok(())
    }
    fn protected_identities(&self) -> anyhow::Result<BTreeSet<(u64, u64)>> {
        let mut ids = self.captured_ids.clone();
        let mut current = BTreeSet::new();
        let mut count = 0;
        for root in &self.roots {
            collect_identities(root, 0, &mut count, &mut current)?;
        }
        ids.extend(current);
        Ok(ids)
    }
}
fn collect_identities(
    directory: &File,
    depth: usize,
    count: &mut usize,
    ids: &mut BTreeSet<(u64, u64)>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        depth < 64,
        "Protected custody identity inspection exceeds its depth bound."
    );
    if !ids.insert(identity(directory)?) {
        return Ok(());
    }
    for entry in fs::Dir::read_from(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        if name.to_bytes() == b"." || name.to_bytes() == b".." {
            continue;
        }
        *count += 1;
        anyhow::ensure!(
            *count <= 100_000,
            "Protected custody identity inspection exceeds its entry bound."
        );
        let m = fs::statat(directory, name, fs::AtFlags::SYMLINK_NOFOLLOW)?;
        if fs::FileType::from_raw_mode(m.st_mode) == fs::FileType::Directory {
            let child = File::from(fs::openat(
                directory,
                name,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?);
            collect_identities(&child, depth + 1, count, ids)?;
        } else {
            ids.insert((m.st_dev as u64, m.st_ino as u64));
        }
    }
    Ok(())
}
fn identity(file: &File) -> anyhow::Result<(u64, u64)> {
    let m = file.metadata()?;
    Ok((m.dev(), m.ino()))
}
fn has_ancestor(file: &File, wanted: (u64, u64)) -> anyhow::Result<bool> {
    let mut current = file.try_clone()?;
    let mut seen = BTreeSet::new();
    for _ in 0..1024 {
        let id = identity(&current)?;
        if id == wanted {
            return Ok(true);
        }
        if !seen.insert(id) {
            return Ok(false);
        }
        current = File::from(fs::openat(
            &current,
            "..",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
    }
    anyhow::bail!("Physical directory ancestry could not be bounded.")
}
fn open_root(path: &Path) -> anyhow::Result<File> {
    anyhow::ensure!(
        path.is_absolute(),
        "Protected roots must be explicit absolute directories."
    );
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
                )?)
            }
            _ => anyhow::bail!("Protected root is not canonical."),
        }
    }
    Ok(dir)
}
#[cfg(test)]
mod tests;
