//! Project title cleaning shared by project registration and the registry.

/// Trim and bound a user-supplied title, falling back when it is empty.
pub fn clean_title(value: &str, fallback: &str) -> String {
    let title = value.trim().chars().take(80).collect::<String>();
    if title.is_empty() {
        fallback.to_owned()
    } else {
        title
    }
}
