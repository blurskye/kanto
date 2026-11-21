//! Manual native editor handoff; the existing TUI terminal owner suspends/restores.
use kanto_contracts::configuration::{effective_editor, EditorPreferences};
use kanto_frontend_shared::editor::Buffer;
use std::{
    path::Path,
    process::{Command, Stdio},
};

#[derive(Debug)]
pub(in super::super) struct HandoffUnknown {
    pub stopped: bool,
}
impl std::fmt::Display for HandoffUnknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Couldn't tell what the external editor did. Check the file.")
    }
}
impl std::error::Error for HandoffUnknown {}
pub(in super::super) struct HandoffExit {
    pub exit_code: Option<i32>,
    pub disk_changed: bool,
}
/// Parent resolves the absolute path only from a verified LOCAL runtime/project
/// mapping; never from a remote FileTarget's relative path or a display label.
/// After return, use the existing authorized backend read/revision comparison.
pub(in super::super) fn handoff(
    preferences: &EditorPreferences,
    path: &Path,
    selected_runtime: &str,
    installed_local_runtime: &str,
    buffer: &Buffer,
) -> anyhow::Result<HandoffExit> {
    anyhow::ensure!(
        !selected_runtime.is_empty() && selected_runtime == installed_local_runtime,
        "This file is on another machine. Open it there."
    );
    anyhow::ensure!(
        !buffer.dirty() && !buffer.composing(),
        "Save or discard your changes before opening an external editor."
    );
    anyhow::ensure!(
        path.is_absolute(),
        "The external editor needs a local file path."
    );
    let metadata = std::fs::symlink_metadata(path)?;
    anyhow::ensure!(
        metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.len() <= 16 * 1024 * 1024,
        "Only regular local files can be opened."
    );
    let before = read_disk(path)?;
    anyhow::ensure!(
        before == buffer.source().as_bytes(),
        "The file changed on disk. Reload it first."
    );
    let environment = std::env::var("KANTO_EDITOR").ok();
    let command = effective_editor(preferences, environment.as_deref())
        .map_err(anyhow::Error::msg)?
        .ok_or_else(|| {
            anyhow::anyhow!("Built-in editor selected. No external process was launched.")
        })?;
    let executable = Path::new(&command.executable)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    anyhow::ensure!(
        !matches!(executable, "code" | "code-insiders" | "codium" | "gedit")
            || command.arguments.iter().any(|a| a == "--wait"),
        "Add --wait to this editor's arguments."
    );
    let mut started = false;
    let mut stopped = false;
    let status = crate::tui::terminal::suspend_for_editor(|| {
        // argv/path are separate fields. No shell/eval or remote command API.
        let mut child = Command::new(&command.executable)
            .args(&command.arguments)
            .arg(path)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|_| anyhow::anyhow!("Couldn't start the external editor."))?;
        started = true;
        match child.wait() {
            Ok(status) => {
                stopped = true;
                Ok(status)
            }
            Err(_) => {
                let _ = child.kill();
                stopped = child.wait().is_ok();
                Err(HandoffUnknown { stopped }.into())
            }
        }
    });
    let status = match status {
        Ok(status) => status,
        Err(_) if started => return Err(HandoffUnknown { stopped }.into()),
        Err(error) => return Err(error),
    };
    let after =
        read_disk(path).map_err(|_| anyhow::Error::new(HandoffUnknown { stopped: true }))?;
    Ok(HandoffExit {
        exit_code: status.code(),
        disk_changed: before != after,
    })
}
fn read_disk(path: &Path) -> anyhow::Result<Vec<u8>> {
    use std::io::Read;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0x20000);
    } // Linux UAPI O_NOFOLLOW
    let file = options.open(path)?;
    anyhow::ensure!(
        file.metadata()?.is_file(),
        "Editor target is not a regular file."
    );
    let mut bytes = Vec::new();
    file.take(16 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() <= 16 * 1024 * 1024,
        "The file is too large to open in the editor (maximum 16 MiB)."
    );
    Ok(bytes)
}
#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::projects::editor::{FileRevision, FileSnapshot, FileTarget};
    #[test]
    fn remote_and_dirty_handoffs_reject_without_touching_terminal_or_disk() {
        let mut buffer = Buffer::open(FileSnapshot {
            target: FileTarget {
                project_directory_id: "p".into(),
                path: "a".into(),
            },
            revision: FileRevision("ab".repeat(32)),
            content: "日本\r\n".into(),
        })
        .unwrap();
        assert!(handoff(
            &Default::default(),
            Path::new("/nonexistent"),
            "remote",
            "local",
            &buffer
        )
        .is_err());
        buffer.insert(buffer.revision(), "new").unwrap();
        let revision = buffer.revision();
        assert!(handoff(
            &Default::default(),
            Path::new("/nonexistent"),
            "local",
            "local",
            &buffer
        )
        .is_err());
        assert_eq!(buffer.revision(), revision);
        buffer.undo(revision).unwrap();
        assert_eq!(buffer.source(), "日本\r\n");
    }
}
