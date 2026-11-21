//! Linux file-manager clipboard payloads. Plain clipboard text is never treated as a path.
use super::attachments::PickedFile;

#[cfg(target_os = "linux")]
fn command() -> Option<(std::path::PathBuf, &'static [&'static str])> {
    use std::os::unix::fs::PermissionsExt;
    let (binary, args): (_, &'static [&'static str]) =
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            ("wl-paste", &["--no-newline", "--type", "text/uri-list"])
        } else if std::env::var_os("DISPLAY").is_some() {
            (
                "xclip",
                &[
                    "-selection",
                    "clipboard",
                    "-out",
                    "-target",
                    "text/uri-list",
                ],
            )
        } else {
            return None;
        };
    let executable = std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(binary))
        .find(|path| {
            path.metadata()
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })?;
    Some((executable, args))
}

pub(crate) fn available() -> bool {
    #[cfg(target_os = "linux")]
    return command().is_some();
    #[cfg(not(target_os = "linux"))]
    false
}

/// None means there is no file-list target; Some(empty) means the list was refused.
pub(crate) async fn acquire() -> Option<Vec<PickedFile>> {
    #[cfg(target_os = "linux")]
    {
        let (program, args) = command()?;
        use tokio::io::AsyncReadExt;
        let mut child = tokio::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .ok()?;
        let mut reader = child.stdout.take()?.take(65_537);
        let bytes = tokio::time::timeout(std::time::Duration::from_secs(1), async {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).await.ok()?;
            if bytes.len() > 65_536 {
                return Some(Vec::new());
            }
            child.wait().await.ok()?.success().then_some(bytes)
        })
        .await
        .ok()??;
        if bytes.is_empty() {
            return Some(vec![]);
        }
        let paths = parse(&bytes).unwrap_or_default();
        return tokio::task::spawn_blocking(move || {
            let mut remaining = 20 * 1024 * 1024;
            paths
                .into_iter()
                .map(|path| {
                    let file = PickedFile::open_clipboard(&path, remaining)?;
                    remaining -= file.size;
                    Ok(file)
                })
                .collect::<std::io::Result<Vec<_>>>()
                .unwrap_or_default()
        })
        .await
        .ok();
    }
    #[cfg(not(target_os = "linux"))]
    None
}

#[cfg(target_os = "linux")]
fn parse(bytes: &[u8]) -> Option<Vec<std::path::PathBuf>> {
    let mut paths = Vec::new();
    for line in std::str::from_utf8(bytes).ok()?.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let url = url::Url::parse(line).ok()?;
        if url.scheme() != "file"
            || url.query().is_some()
            || url.fragment().is_some()
            || url.host_str().is_some_and(|host| host != "localhost")
        {
            return None;
        }
        let path = url.to_file_path().ok()?;
        if !path.is_absolute() || path.file_name().is_none() {
            return None;
        }
        if !paths.contains(&path) {
            if paths.len() >= 8 {
                return None;
            }
            paths.push(path);
        }
    }
    Some(paths)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn uri_list_accepts_only_local_files_and_deduplicates_them() {
        let paths =
            parse(b"# files\r\nfile:///tmp/a%20b.txt\r\nfile:///tmp/a%20b.txt\r\n").unwrap();
        assert_eq!(paths, [std::path::PathBuf::from("/tmp/a b.txt")]);
        for source in [
            "/tmp/a.txt",
            "https://example.org/a.txt",
            "file://host/tmp/a.txt",
        ] {
            assert!(parse(source.as_bytes()).is_none());
        }
    }
}
