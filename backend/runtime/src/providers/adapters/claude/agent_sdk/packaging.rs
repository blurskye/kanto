//! Installation paths and real readiness, independent of account credentials.
use anyhow::{ensure, Context, Result};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SDK_VERSION: &str = "0.2.168";
pub const CLI_VERSION: &str = "2.1.301";
pub(crate) const BRIDGE: &str = include_str!("bridge.py");
pub fn helper_root(data_dir: &Path) -> PathBuf {
    data_dir.join("providers/claude-agent-sdk").join(SDK_VERSION)
}
pub(crate) fn interpreter(root: &Path) -> Result<PathBuf> {
    ensure!(root.is_absolute(), "SDK helper location must be absolute.");
    let python = root.join("venv/bin/python");
    ensure!(python.is_file() && root.join("bridge.py").is_file(),
        "Claude Agent SDK helper is not installed. Install this release's providers/adapters/claude/agent_sdk/install.py into the runtime data directory before selecting the SDK provider.");
    ensure!(std::fs::read(root.join("bridge.py"))? == BRIDGE.as_bytes(),
        "Installed SDK bridge belongs to a different Kanto release. Reinstall the matching helper; no provider process was started.");
    Ok(python)
}
/// Runs the pinned helper's offline probe, including bundled runtime version.
/// A setup script or a discovered account is never proof of installation.
#[cfg(unix)]
pub async fn readiness(data_dir: &Path) -> Result<()> {
    let root = helper_root(data_dir);
    let python = interpreter(&root)?;
    let mut process = crate::execution::json_process::Process::start(
        &python, &[root.join("bridge.py").to_string_lossy().into_owned(), "--probe".into()],
        &root, &[("PATH", "/usr/bin:/bin".into()), ("PYTHONNOUSERSITE", "1".into()), ("PYTHONDONTWRITEBYTECODE", "1".into())],
    )?;
    let result = tokio::time::timeout(Duration::from_secs(15), process.next_frame()).await;
    process.shutdown(Duration::from_secs(1)).await;
    let frame = result.context("SDK readiness probe timed out; reinstall the matching helper.")?.context("SDK readiness probe exited without a result.")??;
    ensure!(frame["type"] == "ready" && frame["sdk_version"] == SDK_VERSION && frame["cli_version"] == CLI_VERSION && frame["protocol"] == 1,
        "SDK readiness failed. Install official SDK 0.2.168 with its bundled CLI 2.1.301; host Claude executables are not used.");
    Ok(())
}
#[cfg(not(unix))]
pub async fn readiness(_data_dir: &Path) -> Result<()> {
    anyhow::bail!("Claude Agent SDK supervision requires the supported Linux runtime.")
}
