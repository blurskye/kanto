//! Owner-private descriptor-relative blob I/O. Never follow symlinks in roots,
//! hash directories, final objects or temporary files.
use anyhow::{ensure, Context};
use rustix::fs::{self, Mode, OFlags};
use std::{
    fs::File,
    io::{Read, Seek},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Component, Path},
};
fn directory(parent: &File, name: &std::ffi::OsStr, create: bool) -> anyhow::Result<File> {
    if create {
        match fs::mkdirat(parent, name, Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(File::from(fs::openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?))
}
pub(super) fn root(path: &Path) -> anyhow::Result<File> {
    ensure!(path.is_absolute(), "Blob directory must be absolute.");
    let mut dir = File::from(fs::open(
        "/",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    for p in path.components() {
        match p {
            Component::RootDir => {}
            Component::Normal(name) => dir = directory(&dir, name, true)?,
            _ => anyhow::bail!("Invalid blob directory."),
        }
    }
    ensure!(
        dir.metadata()?.uid() == rustix::process::geteuid().as_raw(),
        "Blob directory must be owned by this user."
    );
    dir.set_permissions(std::fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}
fn parent(root: &File, key: &str, create: bool) -> anyhow::Result<(File, String)> {
    let mut parts = Path::new(key)
        .components()
        .map(|p| match p {
            Component::Normal(name) => Ok(name),
            _ => anyhow::bail!("Invalid blob key."),
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let name = parts
        .pop()
        .context("Missing blob name.")?
        .to_str()
        .context("Invalid blob name.")?
        .to_owned();
    let mut dir = root.try_clone()?;
    for p in parts {
        dir = directory(&dir, p, create)?;
    }
    Ok((dir, name))
}
fn open_at(dir: &File, name: &str) -> anyhow::Result<File> {
    let f = File::from(fs::openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let m = f.metadata()?;
    ensure!(
        m.is_file() && m.nlink() == 1 && m.uid() == rustix::process::geteuid().as_raw(),
        "Invalid blob."
    );
    Ok(f)
}
pub(super) fn open(root: &File, key: &str) -> anyhow::Result<File> {
    let (dir, name) = parent(root, key, false)?;
    open_at(&dir, &name)
}
/// Anonymous, owner-private disk staging. Drop/restart removes partial data.
pub(crate) fn temporary(path: &Path) -> anyhow::Result<File> {
    let dir = root(path)?;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    match fs::openat(
        &dir,
        ".",
        OFlags::TMPFILE | OFlags::RDWR | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    ) {
        Ok(file) => return Ok(File::from(file)),
        Err(rustix::io::Errno::OPNOTSUPP | rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS) => {
        }
        Err(error) => return Err(error.into()),
    }
    let name = format!(".transfer-{:032x}", rand::random::<u128>());
    let file = File::from(fs::openat(
        &dir,
        name.as_str(),
        OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?);
    fs::unlinkat(&dir, name.as_str(), fs::AtFlags::empty())?;
    Ok(file)
}
fn read_at(dir: &File, name: &str, limit: usize) -> anyhow::Result<Vec<u8>> {
    let f = open_at(dir, name)?;
    ensure!(f.metadata()?.len() <= limit as u64, "Oversized blob.");
    let mut bytes = Vec::new();
    f.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "Oversized blob.");
    Ok(bytes)
}
pub(super) fn read(root: &File, key: &str, limit: usize) -> anyhow::Result<Vec<u8>> {
    let (dir, name) = parent(root, key, false)?;
    read_at(&dir, &name, limit)
}
fn identical(dir: &File, name: &str, input: &mut (impl Read + Seek)) -> anyhow::Result<bool> {
    let mut existing = open_at(dir, name)?;
    let length = input.seek(std::io::SeekFrom::End(0))?;
    input.rewind()?;
    if existing.metadata()?.len() != length {
        return Ok(false);
    }
    let mut expected = [0u8; 64 * 1024];
    let mut actual = [0u8; 64 * 1024];
    loop {
        let n = input.read(&mut expected)?;
        if n == 0 {
            input.rewind()?;
            return Ok(true);
        }
        existing.read_exact(&mut actual[..n])?;
        if expected[..n] != actual[..n] {
            input.rewind()?;
            return Ok(false);
        }
    }
}
pub(super) fn put(root: &File, key: &str, bytes: &[u8]) -> anyhow::Result<()> {
    put_reader(root, key, &mut std::io::Cursor::new(bytes))
}
pub(super) fn put_reader(
    root: &File,
    key: &str,
    input: &mut (impl Read + Seek),
) -> anyhow::Result<()> {
    let (dir, name) = parent(root, key, true)?;
    match identical(&dir, &name, input) {
        Ok(equal) => {
            ensure!(equal, "Immutable blob differs.");
            return Ok(());
        }
        Err(e) if e.downcast_ref::<rustix::io::Errno>() == Some(&rustix::io::Errno::NOENT) => {}
        Err(e) => return Err(e),
    }
    let temp = format!(".write-{:032x}", rand::random::<u128>());
    let result: anyhow::Result<()> = (|| {
        let mut f = File::from(fs::openat(
            &dir,
            temp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )?);
        input.rewind()?;
        std::io::copy(input, &mut f)?;
        f.sync_all()?;
        // Atomic no-replace publication; concurrent readers never see a partial
        // object or the temporary file's second link on Linux/Android.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let published = fs::renameat_with(
            &dir,
            temp.as_str(),
            &dir,
            name.as_str(),
            fs::RenameFlags::NOREPLACE,
        );
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let published = fs::linkat(
            &dir,
            temp.as_str(),
            &dir,
            name.as_str(),
            fs::AtFlags::empty(),
        );
        match published {
            Ok(()) => {}
            Err(rustix::io::Errno::EXIST) => {
                ensure!(identical(&dir, &name, input)?, "Immutable blob differs.");
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    })();
    let cleanup = fs::unlinkat(&dir, temp.as_str(), fs::AtFlags::empty());
    result?;
    match cleanup {
        Ok(()) | Err(rustix::io::Errno::NOENT) => {}
        Err(e) => return Err(e.into()),
    };
    dir.sync_all()?;
    Ok(())
}
pub(super) fn delete(root: &File, key: &str) -> anyhow::Result<()> {
    let (dir, name) = parent(root, key, false)?;
    match fs::unlinkat(&dir, name.as_str(), fs::AtFlags::empty()) {
        Ok(()) | Err(rustix::io::Errno::NOENT) => {}
        Err(e) => return Err(e.into()),
    };
    dir.sync_all()?;
    Ok(())
}
