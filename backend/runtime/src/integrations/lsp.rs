//! Trusted server registry and bounded project/document-scoped LSP sessions.
//! cwd is not a sandbox; configured executables retain daemon OS authority.
mod selection;
#[cfg(test)]
mod tests;
pub(crate) use selection::{document_language, path_language};
#[cfg(unix)]
mod completion;
#[cfg(unix)]
mod definitions;
#[cfg(unix)]
mod diagnostics;
#[cfg(unix)]
mod places;
#[cfg(unix)]
mod positions;
#[cfg(unix)]
mod project_root;
#[cfg(unix)]
mod protocol;
#[cfg(unix)]
mod rename;
#[cfg(unix)]
mod session;
use kanto_contracts::lsp::{KnownLspServer, LspResult, LspServerConfig};
#[cfg(unix)]
pub(crate) use positions::{line_column, offset_at};
#[cfg(unix)]
pub(crate) use project_root::ProjectRoot;
use serde_json::json;
#[cfg(unix)]
pub(crate) use session::DocumentServer;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn register_server(
    data_dir: &Path,
    principal: &crate::identity::Principal,
    config: LspServerConfig,
) -> anyhow::Result<LspResult> {
    anyhow::ensure!(principal.is_admin(), "LSP registration is not authorized.");
    validate_config(&config)?;
    // Serialize cooperating registration updates without exposing config secrets
    // or writing lock files into projects.
    #[cfg(unix)]
    let _lease = {
        fs::create_dir_all(data_dir)?;
        let file = fs::File::from(rustix::fs::open(
            data_dir,
            rustix::fs::OFlags::RDONLY
                | rustix::fs::OFlags::DIRECTORY
                | rustix::fs::OFlags::NOFOLLOW
                | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )?);
        rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)?;
        file
    };
    let mut registry = read_registry(data_dir)?;
    registry.retain(|existing| existing.id != config.id);
    anyhow::ensure!(registry.len() < 32, "LSP registry limit reached.");
    let id = config.id.clone();
    registry.push(config);
    registry.sort_by(|a, b| a.id.cmp(&b.id));
    write_registry(data_dir, &registry)?;
    Ok(LspResult {
        ok: true,
        output: json!({"message":format!("Registered LSP server `{id}`.")}),
    })
}
pub fn validate_config(config: &LspServerConfig) -> anyhow::Result<()> {
    anyhow::ensure!(
        !config.id.is_empty()
            && config.id.len() <= 80
            && config
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
        "Invalid LSP server id."
    );
    anyhow::ensure!(
        !config.language_id.is_empty() && config.language_id.len() <= 80,
        "Invalid LSP language id."
    );
    anyhow::ensure!(
        Path::new(&config.command).is_absolute()
            && config.command.len() <= 4096
            && !config.command.contains('\0'),
        "Configure a trusted absolute LSP executable path."
    );
    anyhow::ensure!(
        config.working_dir.is_none(),
        "LSP cwd must be the authorized project root; remove working_dir."
    );
    anyhow::ensure!(
        config.file_extensions.len() <= 64
            && config
                .file_extensions
                .iter()
                .all(|s| s.len() <= 32 && s.bytes().all(|b| b.is_ascii_alphanumeric())),
        "Invalid LSP file extensions."
    );
    anyhow::ensure!(
        config.args.len() <= 64
            && config
                .args
                .iter()
                .all(|s| s.len() <= 4096 && !s.contains('\0')),
        "LSP arguments exceed limits."
    );
    anyhow::ensure!(
        config.env.len() <= 32
            && config.env.iter().all(|(k, v)| !k.is_empty()
                && k.len() <= 80
                && !k.contains(['=', '\0'])
                && v.len() <= 4096
                && !v.contains('\0')),
        "LSP environment exceeds limits."
    );
    Ok(())
}
pub(crate) fn resolve_server(
    data_dir: &Path,
    id: &str,
    language: &str,
    path: &str,
) -> anyhow::Result<LspServerConfig> {
    let registry = read_registry(data_dir).map_err(|_| anyhow::anyhow!("Trusted LSP registry is unavailable or invalid; check protected backend configuration."))?;
    selection::select(registry, id, language, path)
}
pub fn find_server(data_dir: &Path, id: &str) -> anyhow::Result<LspServerConfig> {
    read_registry(data_dir)?
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| anyhow::anyhow!("LSP server is not registered."))
}
pub fn read_registry(data_dir: &Path) -> anyhow::Result<Vec<LspServerConfig>> {
    let path = registry_path(data_dir);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error.into()),
    };
    anyhow::ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() <= 256 * 1024,
        "Unsafe or oversized LSP registry."
    );
    // Bound the actual read too: metadata can change after inspection. Unix
    // opens reject symlinks atomically and NONBLOCK avoids a swapped FIFO.
    #[cfg(unix)]
    let file = fs::File::from(rustix::fs::open(
        &path,
        rustix::fs::OFlags::RDONLY
            | rustix::fs::OFlags::NOFOLLOW
            | rustix::fs::OFlags::NONBLOCK
            | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::empty(),
    )?);
    #[cfg(not(unix))]
    let file = fs::File::open(&path)?;
    anyhow::ensure!(
        file.metadata()?.is_file(),
        "LSP registry must be a regular file."
    );
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take(256 * 1024 + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() <= 256 * 1024,
        "LSP registry exceeds byte limit."
    );
    let registry: Vec<LspServerConfig> = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(registry.len() <= 32, "LSP registry exceeds limit.");
    Ok(registry)
}
pub fn write_registry(data_dir: &Path, registry: &[LspServerConfig]) -> anyhow::Result<()> {
    anyhow::ensure!(registry.len() <= 32, "LSP registry exceeds limit.");
    let bytes = serde_json::to_vec_pretty(registry)?;
    anyhow::ensure!(
        bytes.len() <= 256 * 1024,
        "LSP registry exceeds byte limit."
    );
    fs::create_dir_all(data_dir)?;
    let path = registry_path(data_dir);
    if let Ok(meta) = fs::symlink_metadata(&path) {
        anyhow::ensure!(
            meta.is_file() && !meta.file_type().is_symlink(),
            "Unsafe LSP registry path."
        );
    }
    let temp = data_dir.join(format!(".kanto-lsp-{}", uuid::Uuid::new_v4()));
    let result = (|| -> anyhow::Result<()> {
        use std::io::Write;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temp, &path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
pub fn registry_path(data_dir: &Path) -> PathBuf {
    data_dir.join("lsp_servers.json")
}

/// The servers the editor offers, each with the path it has on this machine when it is installed
/// here. The search path is this daemon's own, so every client sees the same answer.
pub fn known_servers() -> Vec<KnownLspServer> {
    let search_path = execution_path();
    selection::KNOWN_SERVERS
        .iter()
        .map(|known| KnownLspServer {
            id: known.id.to_owned(),
            language_id: known.language_id.to_owned(),
            command: known.command.to_owned(),
            args: known.args.iter().map(|arg| (*arg).to_owned()).collect(),
            file_extensions: known
                .file_extensions
                .iter()
                .map(|extension| (*extension).to_owned())
                .collect(),
            path: find_on_path(known.command, &search_path).map(|path| path.display().to_string()),
        })
        .collect()
}

/// Only absolute daemon PATH entries are trusted; never search the project directory.
fn execution_path() -> std::ffi::OsString {
    let path = std::env::var_os("PATH")
        .unwrap_or_else(|| "/run/current-system/sw/bin:/usr/bin:/bin".into());
    std::env::join_paths(std::env::split_paths(&path).filter(|dir| dir.is_absolute()))
        .unwrap_or_default()
}

fn execution_environment() -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let mut env = vec![("PATH".into(), execution_path())];
    for key in [
        "HOME",
        "XDG_CACHE_HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            if Path::new(&value).is_absolute() {
                env.push((key.into(), value));
            }
        }
    }
    env
}

/// The absolute path of `command` among the absolute directories of `search_path`. Links are not
/// resolved, because a rustup proxy must keep its own name to start the right tool.
fn find_on_path(command: &str, search_path: &std::ffi::OsStr) -> Option<PathBuf> {
    std::env::split_paths(search_path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(command))
        .find(|candidate| is_executable(candidate))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}
