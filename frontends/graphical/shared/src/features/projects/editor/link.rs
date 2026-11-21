//! `kanto://editor?project=<id>&path=<relative file>` links in chat messages.
//! Parsing only; opening the Editor tab is the editor feature's job.
use kanto_contracts::projects::editor::FileTarget;

const PREFIX: &str = "kanto://editor?";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EditorLink {
    /// The project directory id, exactly as the runtime names it.
    pub(crate) project: String,
    /// Relative to the project. Empty opens the project's Editor tab only.
    pub(crate) path: String,
}

/// `None` for anything that is not a well-formed editor link, so the message
/// shows plain text instead of a clickable link.
pub(crate) fn parse(href: &str) -> Option<EditorLink> {
    let href = href.trim();
    let query = href
        .get(..PREFIX.len())
        .filter(|head| head.eq_ignore_ascii_case(PREFIX))
        .map(|_| &href[PREFIX.len()..])?;
    let mut project = None;
    let mut path = None;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        match key {
            "project" if project.is_none() => project = Some(decode(value)?),
            "path" if path.is_none() => path = Some(decode(value)?),
            _ => {}
        }
    }
    let project = project
        .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))?;
    let path = path.unwrap_or_default();
    if !path.is_empty() {
        let target = FileTarget {
            project_directory_id: project.clone(),
            path: path.clone(),
        };
        if !target.valid() {
            return None;
        }
    }
    Some(EditorLink { project, path })
}

/// Percent-decodes one query value. `+` stays a plus sign, as in a path.
fn decode(value: &str) -> Option<String> {
    let mut bytes = value.bytes();
    let mut out = Vec::with_capacity(value.len());
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = hex(bytes.next()?)?;
            let low = hex(bytes.next()?)?;
            out.push((high << 4) | low);
        } else {
            out.push(byte);
        }
    }
    String::from_utf8(out).ok()
}

fn hex(byte: u8) -> Option<u8> {
    (byte as char).to_digit(16).map(|digit| digit as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_project_and_file() {
        assert_eq!(
            parse("kanto://editor?project=kanto&path=src/main.rs"),
            Some(EditorLink {
                project: "kanto".into(),
                path: "src/main.rs".into(),
            })
        );
    }

    #[test]
    fn project_only_link_has_no_file() {
        let link = parse("kanto://editor?project=kanto").unwrap();
        assert_eq!(link.project, "kanto");
        assert!(link.path.is_empty());
    }

    #[test]
    fn decodes_escapes_but_keeps_plus_and_unicode() {
        let link = parse("kanto://editor?project=p&path=docs/a%20b+c%E6%97%A5.md").unwrap();
        assert_eq!(link.path, "docs/a b+c日.md");
    }

    #[test]
    fn scheme_is_case_insensitive_and_unknown_keys_are_ignored() {
        let link = parse(" KANTO://Editor?extra=1&project=p ").unwrap();
        assert_eq!(link.project, "p");
    }

    #[test]
    fn rejects_other_targets_and_unsafe_paths() {
        for href in [
            "https://example.com/?project=p",
            "kanto://files?project=p",
            "kanto://editor?path=src/main.rs",
            "kanto://editor?project=",
            "kanto://editor?project=p&path=../secret",
            "kanto://editor?project=p&path=/etc/passwd",
            "kanto://editor?project=p&path=a%zz",
            "kanto://editor?project=p&path=%FF",
            "kanto://editor?project=p&path=a%00b",
        ] {
            assert_eq!(parse(href), None, "{href}");
        }
    }
}
