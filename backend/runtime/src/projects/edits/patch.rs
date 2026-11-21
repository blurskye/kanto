//! The `file_patch` patch text: Codex's apply_patch format, parsed leniently.
//!
//! ```text
//! *** Begin Patch
//! *** Update File: src/app.py
//! @@ def main():
//! -    print("hi")
//! +    print("hello")
//! *** Add File: notes.txt
//! +first line
//! *** Delete File: old.txt
//! *** End Patch
//! ```
//!
//! Models trained on other tools get small things wrong, so the parser accepts
//! a missing Begin/End line, a shell heredoc around the patch, and new-file
//! lines without their `+`.

pub const MAX_BYTES: usize = 512 * 1024;
pub const MAX_FILES: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchOp {
    Add {
        path: String,
        content: String,
    },
    Delete {
        path: String,
    },
    Update {
        path: String,
        move_to: Option<String>,
        chunks: Vec<Chunk>,
    },
}

impl PatchOp {
    pub fn path(&self) -> &str {
        match self {
            Self::Add { path, .. } | Self::Delete { path } | Self::Update { path, .. } => path,
        }
    }
}

/// One `@@` section: the old lines (context and `-`) become the new lines
/// (context and `+`). `anchor` is the text after `@@`, a line to search from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chunk {
    pub anchor: String,
    pub old: Vec<String>,
    pub new: Vec<String>,
    /// (new line, old line) positions of unchanged context.
    pub context: Vec<(usize, usize)>,
    pub end_of_file: bool,
}

/// Every path the patch touches, including move targets, once each, in order.
pub fn paths(ops: &[PatchOp]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for op in ops {
        let to = match op {
            PatchOp::Update {
                move_to: Some(to), ..
            } => Some(to),
            _ => None,
        };
        for path in std::iter::once(op.path()).chain(to.map(String::as_str)) {
            if !out.iter().any(|p| p == path) {
                out.push(path.to_owned());
            }
        }
    }
    out
}

pub fn parse(text: &str) -> Result<Vec<PatchOp>, String> {
    if text.len() > MAX_BYTES {
        return Err("Patch exceeds 512 KiB.".into());
    }
    let mut targets = std::collections::HashSet::new();
    let text = text.replace("\r\n", "\n");
    let mut lines: Vec<&str> = text.trim_matches('\n').split('\n').collect();
    // `apply_patch <<'EOF' ... EOF`, as Codex models sometimes write it.
    if lines.first().is_some_and(|l| l.contains("<<")) {
        lines.remove(0);
        if lines.last().is_some_and(|l| {
            l.trim()
                .chars()
                .all(|c| c.is_ascii_uppercase() || c == '\'' || c == '"')
                && !l.trim().is_empty()
        }) {
            lines.pop();
        }
    }
    if lines.first().is_some_and(|l| l.trim() == "*** Begin Patch") {
        lines.remove(0);
    }
    if lines.last().is_some_and(|l| l.trim() == "*** End Patch") {
        lines.pop();
    }
    let mut ops = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim_end();
        if line.trim().is_empty() {
            i += 1;
            continue;
        }
        if let Some(path) = header(line, "Add File") {
            i += 1;
            let mut body = Vec::new();
            while i < lines.len() && !is_header(lines[i]) {
                body.push(lines[i]);
                i += 1;
            }
            // Bare blank lines at the end are spacing; a `+` line is content.
            while body.last().is_some_and(|l| l.trim().is_empty()) {
                body.pop();
            }
            let body: Vec<&str> = body
                .into_iter()
                .map(|l| l.strip_prefix('+').unwrap_or(l))
                .collect();
            let mut content = body.join("\n");
            if !body.is_empty() {
                content.push('\n');
            }
            ops.push(PatchOp::Add { path, content });
        } else if let Some(path) = header(line, "Delete File") {
            ops.push(PatchOp::Delete { path });
            i += 1;
        } else if let Some(path) = header(line, "Update File") {
            i += 1;
            let mut move_to = None;
            if i < lines.len() {
                if let Some(to) = header(lines[i].trim_end(), "Move to") {
                    move_to = Some(to);
                    i += 1;
                }
            }
            let mut chunks: Vec<Chunk> = Vec::new();
            // Bare blank lines at the end of each chunk; ' '-prefixed ones are context.
            let mut spacing: Vec<usize> = Vec::new();
            while i < lines.len() && !is_header(lines[i]) {
                let l = lines[i];
                i += 1;
                if l.trim_end() == "*** End of File" {
                    if let Some(chunk) = chunks.last_mut() {
                        chunk.end_of_file = true;
                    }
                    continue;
                }
                if let Some(anchor) = l.strip_prefix("@@") {
                    chunks.push(Chunk {
                        anchor: anchor.trim().trim_end_matches("@@").trim().to_owned(),
                        ..Chunk::default()
                    });
                    spacing.push(0);
                    continue;
                }
                if chunks.is_empty() {
                    chunks.push(Chunk::default());
                    spacing.push(0);
                }
                let chunk = chunks.last_mut().expect("a chunk was just added");
                let blank = spacing.last_mut().expect("one count per chunk");
                *blank = if l.is_empty() { *blank + 1 } else { 0 };
                match l.chars().next() {
                    None => {
                        chunk.context.push((chunk.new.len(), chunk.old.len()));
                        chunk.old.push(String::new());
                        chunk.new.push(String::new());
                    }
                    Some(' ') => {
                        chunk.context.push((chunk.new.len(), chunk.old.len()));
                        chunk.old.push(l[1..].to_owned());
                        chunk.new.push(l[1..].to_owned());
                    }
                    Some('-') => chunk.old.push(l[1..].to_owned()),
                    Some('+') => chunk.new.push(l[1..].to_owned()),
                    Some(_) => {
                        return Err(format!(
                            "In {path}: the line {l:?} has no ' ', '-' or '+' prefix. Context lines start with a space."
                        ))
                    }
                }
            }
            for (chunk, blank) in chunks.iter_mut().zip(spacing) {
                // A bare blank line before the next header is usually spacing, not file content.
                for _ in 0..blank {
                    chunk.old.pop();
                    chunk.new.pop();
                }
                chunk
                    .context
                    .retain(|&(new, old)| new < chunk.new.len() && old < chunk.old.len());
            }
            chunks.retain(|c| !(c.old.is_empty() && c.new.is_empty()));
            if chunks.is_empty() {
                return Err(format!("{path}: the update has no changes."));
            }
            ops.push(PatchOp::Update {
                path,
                move_to,
                chunks,
            });
        } else {
            return Err(format!(
                "Expected '*** Add File: <path>', '*** Update File: <path>' or '*** Delete File: <path>', found {line:?}."
            ));
        }
        let op = ops.last().expect("an operation was parsed");
        targets.insert(op.path().to_owned());
        if let PatchOp::Update {
            move_to: Some(to), ..
        } = op
        {
            targets.insert(to.clone());
        }
        if targets.len() > MAX_FILES {
            return Err("Patch exceeds 32 files.".into());
        }
    }
    if ops.is_empty() {
        return Err("The patch has no files. Start with '*** Begin Patch'.".into());
    }
    Ok(ops)
}

fn header(line: &str, kind: &str) -> Option<String> {
    let rest = line.strip_prefix("***")?.trim_start();
    let path = rest
        .strip_prefix(kind)?
        .trim_start()
        .strip_prefix(':')?
        .trim();
    (!path.is_empty()).then(|| path.trim_matches('"').trim_matches('`').to_owned())
}

fn is_header(line: &str) -> bool {
    let line = line.trim_end();
    ["Add File", "Delete File", "Update File"]
        .iter()
        .any(|kind| header(line, kind).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_codex_patches_with_every_operation() {
        let ops = parse(
            "*** Begin Patch\n*** Add File: a.txt\n+one\n+two\n*** Update File: b.py\n*** Move to: c.py\n@@ def f():\n     x = 1\n-    y = 2\n+    y = 3\n*** End of File\n*** Delete File: d.txt\n*** End Patch\n",
        )
        .unwrap();
        assert_eq!(
            ops[0],
            PatchOp::Add {
                path: "a.txt".into(),
                content: "one\ntwo\n".into()
            }
        );
        let PatchOp::Update {
            path,
            move_to,
            chunks,
        } = &ops[1]
        else {
            panic!("expected an update")
        };
        assert_eq!((path.as_str(), move_to.as_deref()), ("b.py", Some("c.py")));
        assert_eq!(chunks[0].anchor, "def f():");
        assert_eq!(chunks[0].old, ["    x = 1", "    y = 2"]);
        assert_eq!(chunks[0].new, ["    x = 1", "    y = 3"]);
        assert!(chunks[0].end_of_file);
        assert_eq!(
            ops[2],
            PatchOp::Delete {
                path: "d.txt".into()
            }
        );
        assert_eq!(paths(&ops), ["a.txt", "b.py", "c.py", "d.txt"]);
    }

    #[test]
    fn accepts_common_slips() {
        // No Begin/End, a heredoc, a bare new-file body and a chunk without @@.
        let ops = parse(
            "apply_patch <<'EOF'\n*** Add File: n.txt\nplain\n*** Update File: m.txt\n-a\n+b\nEOF",
        )
        .unwrap();
        assert_eq!(
            ops[0],
            PatchOp::Add {
                path: "n.txt".into(),
                content: "plain\n".into()
            }
        );
        assert!(
            matches!(&ops[1], PatchOp::Update { chunks, .. } if chunks[0].old == ["a"] && chunks[0].new == ["b"])
        );
    }

    #[test]
    fn keeps_blank_lines_the_model_marked() {
        let ops =
            parse("*** Add File: f\n+one\n+\n\n*** Update File: g\n@@\n-x\n+y\n \n\n").unwrap();
        assert!(matches!(&ops[0], PatchOp::Add { content, .. } if content == "one\n\n"));
        assert!(
            matches!(&ops[1], PatchOp::Update { chunks, .. } if chunks[0].old == ["x", ""] && chunks[0].new == ["y", ""])
        );
        let twice = parse("*** Add File: f\n+one\n*** Update File: f\n-one\n+two").unwrap();
        assert_eq!(paths(&twice), ["f"]);
    }

    #[test]
    fn bounds_are_checked_before_building_a_large_target_list() {
        let patch: String = (0..20_000)
            .map(|n| format!("*** Add File: {n}\n+x\n"))
            .collect();
        assert!(parse(&patch).unwrap_err().contains("32 files"));
        assert!(parse(&"x".repeat(MAX_BYTES + 1))
            .unwrap_err()
            .contains("512 KiB"));
    }

    #[test]
    fn operation_headers_in_update_context_are_content() {
        for kind in ["Add File", "Update File", "Delete File"] {
            let context = format!("*** {kind}: notes.txt");
            let ops = parse(&format!(
                "*** Update File: README.md\n@@\n-before\n+after\n {context}\n"
            ))
            .unwrap();
            assert_eq!(ops.len(), 1);
            let PatchOp::Update { chunks, .. } = &ops[0] else {
                panic!("expected an update")
            };
            assert_eq!(chunks[0].old, ["before", context.as_str()]);
            assert_eq!(chunks[0].new, ["after", context.as_str()]);
        }
    }

    #[test]
    fn explains_what_is_wrong() {
        assert!(parse("").unwrap_err().contains("no files"));
        assert!(parse("*** Frob File: x").unwrap_err().contains("Expected"));
        assert!(parse("*** Update File: x\n@@\nno prefix")
            .unwrap_err()
            .contains("prefix"));
        assert!(parse("*** Update File: x\n")
            .unwrap_err()
            .contains("no changes"));
    }
}
