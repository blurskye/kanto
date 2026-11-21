//! Shared Unix private installation files, anchored at a verified directory descriptor.
//! Startup arbitration and canonical store ownership remain with the daemon.
#[cfg(test)]
mod tests;
use anyhow::{ensure, Context, Result};
use rustix::fs::{mkdirat, open, openat, renameat, unlinkat, AtFlags, Mode, OFlags};
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Component, Path, PathBuf},
};

/// Bound for private installation metadata and native session records.
pub const MAX_FILE: usize = 16 * 1024;
pub struct Directory {
    pub path: PathBuf,
    directory: File,
}
impl Directory {
    pub fn open(path: &Path) -> Result<Self> {
        ensure!(path.is_absolute(), "Installation path must be absolute.");
        let uid = rustix::process::geteuid().as_raw();
        let mut dir: File = open(
            "/",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?
        .into();
        let components = path.components().collect::<Vec<_>>();
        ensure!(
            components.len() > 1,
            "The filesystem root is not an installation directory."
        );
        for (index, part) in components.iter().enumerate().skip(1) {
            let Component::Normal(name) = part else {
                anyhow::bail!("Installation paths must not contain dot or parent components.")
            };
            // Errors name the folder being checked, so the user knows which one to fix.
            let folder = components[..=index]
                .iter()
                .collect::<PathBuf>()
                .display()
                .to_string();
            match mkdirat(&dir, *name, Mode::from_raw_mode(0o700)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
            let next: File = openat(
                &dir,
                *name,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?
            .into();
            let meta = next.metadata()?;
            ensure!(
                meta.uid() == uid || meta.uid() == 0,
                "The folder {folder} belongs to another user. Move Kanto's data folder to one you own."
            );
            // Sticky root-owned /tmp is safe against other users replacing our
            // entries; group/world-writable non-sticky ancestors are not.
            ensure!(
                meta.mode() & 0o022 == 0 || (meta.uid() == 0 && meta.mode() & 0o1000 != 0),
                "The folder {folder} is writable by other users. Run: chmod go-w {folder}"
            );
            if index == components.len() - 1 {
                ensure!(
                    meta.uid() == uid,
                    "Kanto's data folder {folder} belongs to another user. Move it to a folder you own."
                );
                // Older pairing clients created owner-controlled roots with 0755.
                // Tighten the verified descriptor without replacing any records.
                if meta.mode() & 0o077 != 0 {
                    next.set_permissions(std::fs::Permissions::from_mode(0o700))?;
                }
            }
            dir = next;
        }
        Ok(Self {
            path: path.to_owned(),
            directory: dir,
        })
    }
    fn name(name: &str) -> Result<()> {
        ensure!(
            !name.is_empty() && name != "." && name != ".." && !name.contains('/'),
            "Invalid installation filename."
        );
        Ok(())
    }
    pub fn file(&self, name: &str, create: bool) -> Result<File> {
        Self::name(name)?;
        let flags = OFlags::RDWR
            | OFlags::NOFOLLOW
            | OFlags::CLOEXEC
            | OFlags::NONBLOCK
            | if create {
                OFlags::CREATE
            } else {
                OFlags::empty()
            };
        let file: File = openat(&self.directory, name, flags, Mode::from_raw_mode(0o600))?.into();
        let meta = file.metadata()?;
        ensure!(
            meta.is_file()
                && meta.uid() == rustix::process::geteuid().as_raw()
                && meta.mode() & 0o077 == 0
                && meta.nlink() == 1,
            "Installation file must be a private, singly linked regular file owned by this user."
        );
        Ok(file)
    }
    pub fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        match self.file(name, false) {
            Ok(file) => {
                let mut bytes = Vec::new();
                file.take((MAX_FILE + 1) as u64).read_to_end(&mut bytes)?;
                ensure!(
                    bytes.len() <= MAX_FILE,
                    "Installation file exceeds its bound."
                );
                Ok(Some(bytes))
            }
            Err(e) if e.downcast_ref::<rustix::io::Errno>() == Some(&rustix::io::Errno::NOENT) => {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
    pub fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        Self::name(name)?;
        ensure!(
            bytes.len() <= MAX_FILE,
            "Installation file exceeds its bound."
        );
        let temporary = format!(".write-{:032x}", rand::random::<u128>());
        let mut file: File = openat(
            &self.directory,
            temporary.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )?
        .into();
        let result = (|| -> Result<()> {
            file.write_all(bytes)?;
            file.sync_all()?;
            renameat(&self.directory, temporary.as_str(), &self.directory, name)?;
            self.directory.sync_all()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = unlinkat(&self.directory, temporary.as_str(), AtFlags::empty());
        }
        result
    }
    pub fn identity(&self) -> Result<String> {
        // Shared by managed and standalone ingress. A separate bounded lock
        // also covers first identity creation before daemon startup arbitration.
        let lock = self.file("identity.lock", true)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
                Err(error) => {
                    return Err(anyhow::anyhow!(
                        "Installation identity lock unavailable: {error}"
                    ));
                }
            }
        }
        if let Some(bytes) = self.read("installation-id")? {
            let id = String::from_utf8(bytes)?;
            ensure!(
                id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
                "Invalid installation identity; refusing to replace it."
            );
            return Ok(id);
        }
        let id = format!("{:032x}", rand::random::<u128>());
        self.write("installation-id", id.as_bytes())?;
        Ok(id)
    }
    pub fn socket_path(&self) -> PathBuf {
        self.path.join("daemon.sock")
    }
    pub fn check_socket(&self) -> Result<()> {
        use std::os::unix::fs::FileTypeExt;
        let meta =
            std::fs::symlink_metadata(self.socket_path()).context("Daemon socket is not ready.")?;
        ensure!(
            meta.file_type().is_socket()
                && meta.uid() == rustix::process::geteuid().as_raw()
                && meta.permissions().mode() & 0o077 == 0,
            "Daemon socket must be private and owned by this user."
        );
        Ok(())
    }
    pub fn log(&self) -> Result<File> {
        let mut log = self.file("daemon.log", true)?;
        if log.metadata()?.len() > 1024 * 1024 {
            renameat(
                &self.directory,
                "daemon.log",
                &self.directory,
                "daemon.previous.log",
            )?;
            log = self.file("daemon.log", true)?;
        }
        use std::io::Seek;
        log.seek(std::io::SeekFrom::End(0))?;
        Ok(log)
    }
}
