//! Physical browser processes: Chromium, the Playwright protocol helper and a private
//! cage compositor and PulseAudio null sink. `screen` records the display; CDP owns input.
pub(crate) mod audio;
pub(crate) mod display;
pub(crate) mod helper;
pub(crate) mod screen;

use anyhow::{Context, Result};
use std::{os::unix::fs::PermissionsExt, path::PathBuf};

/// cage owns the hidden display; `screen` records it.
pub(crate) struct DisplayTools {
    pub(crate) cage: PathBuf,
}
impl DisplayTools {
    pub(crate) fn find() -> Result<Self> {
        let cage = match packaged_root() {
            Some(root) => root.join("bin/cage"),
            None => {
                find_executable("cage").context("Browser sessions need cage on this runtime.")?
            }
        };
        anyhow::ensure!(
            cage.is_file(),
            "The installed browser display tool is missing."
        );
        Ok(Self { cage })
    }
}

fn find_executable(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|directory| directory.join(name))
        .find(|candidate| {
            candidate
                .metadata()
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
}

/// The installed browser toolchain. Every path is explicit: a missing variable leaves
/// browser sessions unavailable rather than searching the host for a browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BrowserRuntime {
    /// Interpreter with the pinned requirements installed (`requirements.txt`).
    pub(crate) python: PathBuf,
    /// The protocol helper shipped beside the runtime.
    pub(crate) helper: PathBuf,
    /// The pinned Chromium build the helper launches.
    pub(crate) chromium: PathBuf,
}

impl BrowserRuntime {
    /// A complete development override, or the immutable toolchain shipped with
    /// this executable. Neither path downloads software during runtime startup.
    pub(crate) fn from_installation() -> Option<Self> {
        if [
            "KANTO_BROWSER_PYTHON",
            "KANTO_BROWSER_HELPER",
            "KANTO_CHROMIUM_EXECUTABLE",
        ]
        .iter()
        .any(|key| std::env::var_os(key).is_some())
        {
            return Self::from_environment();
        }
        Self::from_packaged_root(&packaged_root()?)
    }

    fn from_packaged_root(root: &std::path::Path) -> Option<Self> {
        Self::from_paths(
            root.join("python/bin/python3.11"),
            root.join("share/kanto-browser/kanto_browser_helper.py"),
            root.join("bin/chromium"),
        )
    }

    /// Read once at installation composition from `KANTO_BROWSER_PYTHON`,
    /// `KANTO_BROWSER_HELPER` and `KANTO_CHROMIUM_EXECUTABLE`.
    pub(crate) fn from_environment() -> Option<Self> {
        Self::from_paths(
            std::env::var_os("KANTO_BROWSER_PYTHON").map(PathBuf::from)?,
            std::env::var_os("KANTO_BROWSER_HELPER").map(PathBuf::from)?,
            std::env::var_os("KANTO_CHROMIUM_EXECUTABLE").map(PathBuf::from)?,
        )
    }

    /// Every packaged input must exist. Without one, browser automation stays
    /// unavailable rather than letting Chromium search its cache or download a build.
    fn from_paths(python: PathBuf, helper: PathBuf, chromium: PathBuf) -> Option<Self> {
        let runtime = Self {
            python,
            helper,
            chromium,
        };
        [&runtime.python, &runtime.helper, &runtime.chromium]
            .iter()
            .all(|path| path.is_file())
            .then_some(runtime)
    }
}

/// The package descriptor is shipped and integrity checked alongside the daemon.
/// Nix's immutable store owns the toolchain and its transitive native libraries.
pub(super) fn packaged_root() -> Option<PathBuf> {
    packaged_root_at(&std::env::current_exe().ok()?)
}

fn packaged_root_at(executable: &std::path::Path) -> Option<PathBuf> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Package {
        version: u32,
        root: PathBuf,
    }
    use std::io::Read as _;
    let descriptor = executable.parent()?.join("browser/toolchain.json");
    let mut bytes = Vec::new();
    std::fs::File::open(descriptor)
        .ok()?
        .take(4097)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 4096 {
        return None;
    }
    let package: Package = serde_json::from_slice(&bytes).ok()?;
    (package.version == 1
        && package.root.parent() == Some(std::path::Path::new("/nix/store"))
        && package.root.is_dir())
    .then_some(package.root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_packaged_input_leaves_browser_automation_unavailable() {
        let root =
            std::env::temp_dir().join(format!("kanto-browser-runtime-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&root).unwrap();
        let python = root.join("python");
        let helper = root.join("helper.py");
        let chromium = root.join("chromium");
        std::fs::write(&python, b"").unwrap();
        std::fs::write(&helper, b"").unwrap();
        assert!(
            BrowserRuntime::from_paths(python.clone(), helper.clone(), chromium.clone()).is_none()
        );
        std::fs::write(&chromium, b"").unwrap();
        assert!(BrowserRuntime::from_paths(python, helper, chromium).is_some());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
