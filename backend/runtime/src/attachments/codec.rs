/// Validate text incrementally without loading a large document into memory.
pub(super) fn validate_text(file: &std::fs::File) -> anyhow::Result<bool> {
    use std::os::unix::fs::FileExt;
    let mut buffer = [0u8; 64 * 1024 + 4];
    let mut offset = 0;
    let mut carry = 0;
    loop {
        let n = file.read_at(&mut buffer[carry..], offset)?;
        if n == 0 {
            return Ok(carry == 0);
        }
        offset += n as u64;
        let end = carry + n;
        match std::str::from_utf8(&buffer[..end]) {
            Ok(_) => carry = 0,
            Err(error) if error.error_len().is_none() => {
                let start = error.valid_up_to();
                buffer.copy_within(start..end, 0);
                carry = end - start;
            }
            Err(_) => return Ok(false),
        }
    }
}

pub(super) fn clean_name(name: &str) -> String {
    let name = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("attachment")
        .trim()
        .chars()
        .take(255)
        .collect::<String>();
    if name.is_empty() {
        "attachment".to_owned()
    } else {
        name
    }
}

pub(super) fn clean_content_type(content_type: &str, name: &str) -> String {
    let value = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !value.is_empty() && value != "application/octet-stream" {
        return value;
    }
    let extension = name.rsplit('.').next().unwrap_or_default().to_lowercase();
    if let Some(kind) = match extension.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "pdf" => Some("application/pdf"),
        "mp3" => Some("audio/mpeg"),
        "wav" => Some("audio/wav"),
        "m4a" => Some("audio/mp4"),
        "ogg" | "oga" => Some("audio/ogg"),
        "flac" => Some("audio/flac"),
        "mp4" | "m4v" => Some("video/mp4"),
        "webm" => Some("video/webm"),
        "mov" => Some("video/quicktime"),
        "zip" => Some("application/zip"),
        _ => None,
    } {
        return kind.into();
    }
    if matches!(
        extension.as_str(),
        "txt"
            | "md"
            | "rs"
            | "js"
            | "jsx"
            | "ts"
            | "tsx"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "html"
            | "css"
            | "py"
            | "go"
            | "c"
            | "cc"
            | "cpp"
            | "h"
            | "sh"
            | "sql"
            | "csv"
            | "log"
            | "srt"
            | "vtt"
    ) {
        "text/plain".to_owned()
    } else {
        "application/octet-stream".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_client_paths_from_attachment_names() {
        assert_eq!(clean_name(r"C:\\fakepath\\notes.txt"), "notes.txt");
        assert_eq!(clean_name("../../notes.txt"), "notes.txt");
    }

    #[test]
    fn infers_text_for_source_files() {
        assert_eq!(
            clean_content_type("application/octet-stream", "main.rs"),
            "text/plain"
        );
    }

    #[test]
    fn validates_utf8_across_read_windows() {
        use std::io::Write;
        let root = std::env::temp_dir().join(format!("kanto-text-{}", uuid::Uuid::new_v4()));
        let mut file = super::super::blob_store::files::temporary(&root).unwrap();
        assert!(validate_text(&file).unwrap());
        file.write_all(&vec![b'a'; 64 * 1024 + 2]).unwrap();
        file.write_all("🙂".as_bytes()).unwrap();
        assert!(validate_text(&file).unwrap());
        file.set_len(64 * 1024 + 4).unwrap();
        assert!(!validate_text(&file).unwrap());
        drop(file);
        std::fs::remove_dir(root).unwrap();
    }
}
