//! File-mode memory: one markdown file per user, loaded into every chat of that
//! user and edited with exact-match operations. Memory records and their tables
//! are never used here. The file sits under the machine's data directory, in a
//! folder per user, so two chats can edit it without a lock: every edit names the
//! exact text it changes and fails when that text is missing or repeated.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// Serializes every edit of a memory file in this runtime. Each edit reads the
/// file, checks the exact text and writes the result; without the lock, two chats
/// editing at once could each write a result built from the same old text, and the
/// later rename would silently drop the earlier edit. Edits are short and do not
/// wait on anything while holding it.
static EDIT_LOCK: Mutex<()> = Mutex::new(());

fn edit_lock() -> std::sync::MutexGuard<'static, ()> {
    EDIT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

const FILE_NAME: &str = "MEMORY.md";
/// Longest single line a memory edit adds or names, in bytes.
const MAX_LINE_BYTES: usize = 2_000;
/// Largest file memory edits may grow to.
use kanto_contracts::memory::MAX_FILE_BYTES;

#[derive(Debug)]
pub struct FileChanged;
impl std::fmt::Display for FileChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The memory file changed since it was loaded; reload it before saving.")
    }
}
impl std::error::Error for FileChanged {}
/// Added to a prompt whose file does not fit the budget.
const OVER_BUDGET_NOTICE: &str = "Note: this memory file is over its budget and was cut short. Tighten it by updating or forgetting lines.\n";

/// The file of one user under the machine's data directory.
pub fn path(data_dir: &Path, user_id: &str) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(
        !user_id.is_empty()
            && user_id.len() <= 128
            && user_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'),
        "Memory file owner is not a valid user identity."
    );
    Ok(data_dir.join("memory").join(user_id).join(FILE_NAME))
}

/// The current text. A file that was never saved is empty.
pub fn read(path: &Path) -> anyhow::Result<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.into()),
    }
}

/// Read at most the prompt budget plus one character to detect truncation.
pub fn read_for_prompt(path: &Path, room: usize) -> anyhow::Result<String> {
    use std::io::Read;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take(room.saturating_add(4) as u64)
        .read_to_end(&mut bytes)?;
    // The final read may end inside a UTF-8 character.
    let end = match std::str::from_utf8(&bytes) {
        Ok(_) => bytes.len(),
        Err(error) if error.error_len().is_none() => error.valid_up_to(),
        Err(error) => return Err(error.into()),
    };
    bytes.truncate(end);
    Ok(String::from_utf8(bytes)?)
}

/// The text a prompt receives within `room` bytes. A file that fits goes in
/// whole; a longer one keeps its whole lines that fit and gains a notice that it
/// must be tightened. An empty file gives nothing.
pub fn prompt_body(text: &str, room: usize) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    if text.len() <= room {
        return Some(text.to_owned());
    }
    let mut end = room
        .saturating_sub(OVER_BUDGET_NOTICE.len())
        .min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    // Without a whole line in reach, the start of the line still goes in.
    let kept = match text[..end].rfind('\n') {
        Some(newline) => &text[..=newline],
        None => &text[..end],
    };
    Some(format!("{kept}{OVER_BUDGET_NOTICE}"))
}

/// Appends one `- ` bullet line, creating the file on first save.
pub fn save(
    path: &Path,
    text: &str,
    check: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let trimmed = text.trim();
    let line = exact_line(trimmed.strip_prefix("- ").unwrap_or(trimmed), "text")?;
    let _edit = edit_lock();
    check()?;
    let mut content = read(path)?;
    let previous_size = content.len();
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str("- ");
    content.push_str(line);
    content.push('\n');
    check_growth(previous_size, content.len())?;
    write_atomically(path, &content)
}

/// Replaces the one occurrence of `old_text` with `new_text`.
pub fn update(
    path: &Path,
    old_text: &str,
    new_text: &str,
    check: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let old = exact_line(old_text, "old_text")?;
    let new = exact_line(new_text, "new_text")?;
    let _edit = edit_lock();
    check()?;
    let content = read(path)?;
    match content.matches(old).count() {
        0 => anyhow::bail!("No memory line contains that exact text; nothing was changed."),
        1 => {
            let updated = content.replacen(old, new, 1);
            check_growth(content.len(), updated.len())?;
            write_atomically(path, &updated)
        }
        count => anyhow::bail!(
            "That text appears {count} times in the memory file; quote more of one line so it matches once."
        ),
    }
}

/// Removes the one line that contains `text`.
pub fn forget(
    path: &Path,
    text: &str,
    check: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let needle = exact_line(text, "text")?;
    let _edit = edit_lock();
    check()?;
    let content = read(path)?;
    match content.matches(needle).count() {
        0 => anyhow::bail!("No memory line contains that exact text; nothing was changed."),
        1 => {}
        count => anyhow::bail!(
            "That text appears {count} times in the memory file; quote more of one line so it matches once."
        ),
    }
    let remaining = content
        .split_inclusive('\n')
        .filter(|line| !line.contains(needle))
        .collect::<String>();
    write_atomically(path, &remaining)
}

/// Replaces the whole file, but only while it still holds the text the editor
/// loaded, so a save never overwrites an edit the editor has not seen.
pub fn replace_if_unchanged(
    path: &Path,
    expected: &str,
    text: &str,
    check: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !text.contains('\0'),
        "Memory file is too large or contains NUL."
    );
    let _edit = edit_lock();
    check()?;
    if read(path)? != expected {
        return Err(FileChanged.into());
    }
    check_growth(expected.len(), text.len())?;
    write_atomically(path, text)
}

fn check_growth(previous: usize, next: usize) -> anyhow::Result<()> {
    anyhow::ensure!(
        next <= MAX_FILE_BYTES || next <= previous,
        "Memory file exceeds {MAX_FILE_BYTES} bytes; shorten or forget existing lines first."
    );
    Ok(())
}

/// One line that an edit names or adds: non-empty, a single line, and bounded.
fn exact_line<'a>(text: &'a str, label: &str) -> anyhow::Result<&'a str> {
    anyhow::ensure!(
        !text.is_empty() && text.len() <= MAX_LINE_BYTES && !text.contains(['\n', '\r', '\0']),
        "Memory {label} must be one non-empty line of at most {MAX_LINE_BYTES} bytes."
    );
    Ok(text)
}

/// Writes through a temporary sibling and renames it over the file, so a reader
/// sees either the old text or the new text, never a partial write.
fn write_atomically(path: &Path, text: &str) -> anyhow::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let folder = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Memory file has no folder."))?;
    std::fs::create_dir_all(folder)?;
    let temporary = folder.join(format!(
        ".{FILE_NAME}.{}.{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let written = write_then_rename(&temporary, path, text);
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

fn write_then_rename(temporary: &Path, path: &Path, text: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let mut file = std::fs::File::create(temporary)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(temporary, path)?;
    Ok(())
}

#[cfg(test)]
mod tests;
