//! The `kanto://editor` link: a file in a project, as chat messages carry it.
//!
//! `kanto://editor?project=<id>&path=<relative path>` names a file by its project directory and
//! its path inside it, percent-encoded. Without `path` the link names the project's editor only.

use kanto_contracts::projects::editor::FileTarget;

/// What a `kanto://editor` link opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorLink {
    pub project: String,
    pub path: Option<String>,
}

impl EditorLink {
    /// The link's target, or `None` for any other address and for a project or path the editor
    /// cannot open. A repeated key is refused rather than guessed at. Unknown keys are ignored.
    pub fn parse(url: &str) -> Option<Self> {
        let query = url.strip_prefix("kanto://editor?")?;
        let mut project = None;
        let mut path = None;
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let slot = match key {
                "project" => &mut project,
                "path" => &mut path,
                _ => continue,
            };
            if slot.is_some() {
                return None;
            }
            *slot = Some(percent_decode(value)?);
        }
        let project = project?;
        let path = path.filter(|path| !path.is_empty());
        // The project is checked the way a file target's is, and the path on its own.
        let project_ok = FileTarget {
            project_directory_id: project.clone(),
            path: "a".to_owned(),
        }
        .valid();
        let path_ok = path.as_ref().is_none_or(|path| {
            FileTarget {
                project_directory_id: project.clone(),
                path: path.clone(),
            }
            .valid()
        });
        (project_ok && path_ok).then_some(Self { project, path })
    }
}

/// Decodes `%XX` escapes as UTF-8. A `+` stays a `+`, as the web's encoder writes it.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let digits = std::str::from_utf8(bytes.get(index + 1..index + 3)?).ok()?;
            decoded.push(u8::from_str_radix(digits, 16).ok()?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_link_names_its_project_and_path() {
        let link = EditorLink::parse("kanto://editor?project=proj-1&path=src%2Flib.rs").unwrap();
        assert_eq!(link.project, "proj-1");
        assert_eq!(link.path.as_deref(), Some("src/lib.rs"));
    }

    #[test]
    fn a_link_without_a_path_names_the_project_editor() {
        let link = EditorLink::parse("kanto://editor?project=proj-1").unwrap();
        assert_eq!(link.path, None);
        let empty = EditorLink::parse("kanto://editor?project=proj-1&path=").unwrap();
        assert_eq!(empty.path, None);
    }

    #[test]
    fn escapes_decode_as_utf8_and_plus_is_kept() {
        let link =
            EditorLink::parse("kanto://editor?project=p&path=notes%20%E6%97%A5%E6%9C%AC+x.md")
                .unwrap();
        assert_eq!(link.path.as_deref(), Some("notes 日本+x.md"));
    }

    #[test]
    fn other_addresses_and_hosts_are_not_editor_links() {
        for url in [
            "https://example.com/?project=a",
            "kanto://settings?project=a",
            "kanto://editor/x?project=a",
            "kanto://editor",
            "kanto://editor?path=a.rs",
        ] {
            assert_eq!(EditorLink::parse(url), None, "{url}");
        }
    }

    #[test]
    fn paths_that_leave_the_project_are_refused() {
        for path in ["/etc/passwd", "../x", "a/../x", "./a", "a//x", "a%00b"] {
            let url = format!("kanto://editor?project=p&path={path}");
            assert_eq!(EditorLink::parse(&url), None, "{path}");
        }
    }

    #[test]
    fn repeated_keys_and_broken_escapes_are_refused() {
        assert_eq!(
            EditorLink::parse("kanto://editor?project=a&project=b"),
            None
        );
        assert_eq!(
            EditorLink::parse("kanto://editor?project=a&path=a&path=b"),
            None
        );
        assert_eq!(EditorLink::parse("kanto://editor?project=a%zz"), None);
        assert_eq!(EditorLink::parse("kanto://editor?project=a%FF"), None);
        assert_eq!(EditorLink::parse("kanto://editor?project=%"), None);
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let link = EditorLink::parse("kanto://editor?project=p&line=4").unwrap();
        assert_eq!(link.project, "p");
        assert_eq!(link.path, None);
    }
}
