//! Native GUI editor handoff. Never interpret a remote daemon path as local.
use kanto_contracts::configuration::{effective_editor, EditorPreferences};
use std::path::{Path, PathBuf};

/// Installed native composition supplies an authorized LOCAL target resolver.
/// Browser/remote roots do not install it; display names never prove locality.
#[derive(Clone)]
pub struct ExternalEditorBridge(
    pub  std::rc::Rc<
        dyn Fn(
            &kanto_contracts::projects::editor::RetainedDocumentCapture,
        ) -> Result<LocalEditorTarget, &'static str>,
    >,
);

pub struct LocalEditorTarget {
    path: PathBuf,
    /// Exact disk observation; this is NOT the unsaved buffer text.
    observed: Vec<u8>,
}
impl LocalEditorTarget {
    /// Caller establishes the authorized project path and installed local runtime
    /// identity. Both IDs derive from verified client session /
    /// local attach, never a Settings field or process-global machine selector.
    pub fn capture(
        path: &Path,
        selected_runtime: &str,
        installed_local_runtime: &str,
    ) -> Result<Self, &'static str> {
        if selected_runtime.is_empty() || selected_runtime != installed_local_runtime {
            return Err("This file is on another machine. Open it there.");
        }
        if !path.is_absolute() {
            return Err("The external editor needs a local file path.");
        }
        let metadata =
            std::fs::symlink_metadata(path).map_err(|_| "Local file cannot be inspected.")?;
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata.len() > 16 * 1024 * 1024
        {
            return Err("Only regular files can be opened, not links.");
        }
        let observed = read_disk(path)?;
        Ok(Self {
            path: path.into(),
            observed,
        })
    }
    pub fn matches_source(&self, source: &str) -> bool {
        self.observed == source.as_bytes()
    }
}
pub struct EditorExit {
    pub exit_code: Option<i32>,
    /// Changed disk bytes are returned for guarded comparison only. Never
    /// automatically replace a retained unsaved buffer/selection/Undo history.
    pub observed_before: Vec<u8>,
    pub observed_after: Vec<u8>,
}

pub fn preflight_gui(settings: &EditorPreferences) -> Result<(), &'static str> {
    if !cfg!(all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )) {
        return Err("External editors work in the Linux desktop app only.");
    }
    let environment = std::env::var("KANTO_EDITOR").ok();
    let command = effective_editor(settings, environment.as_deref())?
        .ok_or("Built-in editor selected; no external process needed.")?;
    let executable = Path::new(&command.executable)
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("");
    if matches!(executable, "vim" | "vi" | "nvim" | "nano" | "emacs-nox") {
        return Err("Terminal editors only work from the kanto terminal app.");
    }
    if matches!(executable, "code" | "code-insiders" | "codium" | "gedit")
        && !command.arguments.iter().any(|a| a == "--wait")
    {
        return Err("Add --wait to this editor's arguments.");
    }
    Ok(())
}
#[cfg(all(
    target_os = "linux",
    feature = "desktop-client",
    not(feature = "server")
))]
pub async fn launch_gui(
    target: LocalEditorTarget,
    settings: EditorPreferences,
) -> Result<EditorExit, &'static str> {
    preflight_gui(&settings)?;
    let environment = std::env::var("KANTO_EDITOR").ok();
    let command = effective_editor(&settings, environment.as_deref())?
        .ok_or("Built-in editor selected; no external program was launched.")?;
    let executable = Path::new(&command.executable)
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("");
    if matches!(executable, "vim" | "vi" | "nvim" | "nano" | "emacs-nox") {
        return Err("This editor needs a terminal. Open the file from the kanto terminal app.");
    }
    blocking::unblock(move || {
        if read_disk(&target.path)? != target.observed {
            return Err("The file changed on disk. Your text was kept.");
        }
        let mut child = std::process::Command::new(&command.executable)
            .args(&command.arguments)
            .arg(&target.path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|_| "Couldn't start the external editor.")?;
        let status = match child.wait() {
            Ok(status) => status,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Couldn't tell what the external editor did. Check the file.");
            }
        };
        let after = read_disk(&target.path)
            .map_err(|_| "The editor closed, but the file couldn't be read. Your text was kept.")?;
        if after.len() > 16 * 1024 * 1024 {
            return Err("The edited file is too large. Your text was kept.");
        }
        Ok(EditorExit {
            exit_code: status.code(),
            observed_before: target.observed,
            observed_after: after,
        })
    })
    .await
}
#[cfg(not(all(
    target_os = "linux",
    feature = "desktop-client",
    not(feature = "server")
)))]
pub async fn launch_gui(
    _: LocalEditorTarget,
    _: EditorPreferences,
) -> Result<EditorExit, &'static str> {
    Err("External editors work in the Linux desktop app only.")
}
fn read_disk(path: &Path) -> Result<Vec<u8>, &'static str> {
    use std::io::Read;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0x20000);
    } // Linux UAPI O_NOFOLLOW; no new dependency
    let file = options.open(path).map_err(|_| "Links can't be opened.")?;
    if !file
        .metadata()
        .map_err(|_| "Local file could not be verified.")?
        .is_file()
    {
        return Err("Editor target is not a regular file.");
    }
    let mut bytes = Vec::new();
    file.take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Local file cannot be read.")?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("This file is too large to open.");
    }
    Ok(bytes)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_ownership_rejects_before_any_filesystem_access() {
        assert!(
            LocalEditorTarget::capture(Path::new("/nonexistent/remote"), "remote", "local")
                .is_err()
        );
        assert!(LocalEditorTarget::capture(Path::new("relative"), "local", "local").is_err());
    }
}
