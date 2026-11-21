//! Definition and reference answers for the agent. Unlike the editor's
//! definitions, targets may be in any project file: those files are read from
//! disk, since the server only has this one document open.
use super::positions::{line_column, Encoding};
use anyhow::{ensure, Context, Result};
use kanto_contracts::projects::language::{LanguageResult, Place};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::{Component, Path},
};

const MAX_PLACES: usize = 512;
const MAX_LINE: usize = 300;

/// Reads another project file; shared across await points, so it must be Sync.
pub(crate) type ReadFile<'a> = &'a (dyn Fn(&str) -> Result<String> + Sync);

/// What the document and the rest of the project look like to a result parser.
pub(super) struct Files<'a> {
    pub encoding: Encoding,
    pub root: &'a Path,
    pub path: &'a str,
    pub text: &'a str,
    /// The version of `text` the server was last given.
    pub version: i32,
    pub read: ReadFile<'a>,
}

/// `allowed` says whether the saved tool rules let a location's path be used.
pub(super) fn parse(
    files: &Files,
    response: &Value,
    allowed: &(dyn Fn(&str) -> bool + Sync),
) -> Result<LanguageResult> {
    let values: &[Value] = if response.is_null() {
        &[]
    } else if let Some(values) = response.as_array() {
        values
    } else {
        ensure!(
            response.is_object(),
            "Invalid definition or reference response."
        );
        std::slice::from_ref(response)
    };
    ensure!(
        values.len() <= MAX_PLACES,
        "Location result limit exceeded."
    );
    let mut places = Vec::new();
    let mut read = HashMap::new();
    for value in values {
        let (uri, range) = if let Some(uri) = value.get("targetUri") {
            (uri, &value["targetSelectionRange"])
        } else {
            (&value["uri"], &value["range"])
        };
        let uri = uri.as_str().context("Invalid location URI.")?;
        let Some(file) = file_path(uri) else {
            continue;
        };
        let place = match relative(files.root, &file) {
            Some(path) if allowed(&path) => inside(files, path, range, &mut read)?,
            None if allowed(&file.display().to_string()) => outside(&file, range)?,
            // A location the saved rules deny is left out before its file is read.
            _ => continue,
        };
        places.push(place);
    }
    Ok(LanguageResult::Places(places))
}

/// The project-relative path of a `file:` URI, or None for another file or scheme.
pub(super) fn relative_uri(root: &Path, uri: &str) -> Option<String> {
    relative(root, &file_path(uri)?)
}
fn file_path(uri: &str) -> Option<std::path::PathBuf> {
    url::Url::parse(uri).ok()?.to_file_path().ok()
}
fn relative(root: &Path, file: &Path) -> Option<String> {
    let parts = file
        .strip_prefix(root)
        .ok()?
        .components()
        .map(|part| match part {
            Component::Normal(name) => name.to_str().map(str::to_owned),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn inside(
    files: &Files,
    path: String,
    range: &Value,
    read: &mut HashMap<String, Option<String>>,
) -> Result<Place> {
    let text = if path == files.path {
        Some(files.text)
    } else {
        // Many results fall in one file; read it once.
        read.entry(path.clone())
            .or_insert_with(|| (files.read)(&path).ok())
            .as_deref()
    };
    // A result for a file that cannot be read still says where it is.
    let Some(text) = text else {
        return place_from_wire(path, range, String::new());
    };
    // Disk may have moved on since the server read the file.
    let Ok(start) = files.encoding.offset(text, &range["start"]) else {
        return place_from_wire(path, range, String::new());
    };
    let (line, column) = line_column(text, start);
    Ok(Place {
        path,
        line,
        column: Some(column),
        text: super::positions::line_text(text, line - 1)
            .unwrap_or_default()
            .chars()
            .take(MAX_LINE)
            .collect(),
    })
}
/// Dependencies and the standard library are not project files and are never read.
fn outside(file: &Path, range: &Value) -> Result<Place> {
    place_from_wire(file.display().to_string(), range, String::new())
}
fn place_from_wire(path: String, range: &Value, text: String) -> Result<Place> {
    // Positions are zero-based on the wire; one-based output must not overflow.
    let number = |key: &str| {
        range["start"][key]
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .and_then(|value| value.checked_add(1))
            .context("Invalid location position.")
    };
    // Validate the wire position, but never relabel encoding-dependent units
    // as a character count without authorized source text.
    number("character")?;
    Ok(Place {
        path,
        line: number("line")?,
        column: None,
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn files<'a>(read: ReadFile<'a>) -> Files<'a> {
        Files {
            encoding: Encoding::Utf16,
            root: Path::new("/project"),
            path: "src/main.rs",
            text: "fn main() {}\n",
            version: 1,
            read,
        }
    }
    fn range(line: u64, start: u64) -> Value {
        json!({"start":{"line":line,"character":start},"end":{"line":line,"character":start+1}})
    }

    #[test]
    fn places_in_the_document_other_project_files_and_outside_it() {
        let read = |path: &str| -> Result<String> {
            match path {
                "src/lib.rs" => Ok("// x\nlet 🙂a = 1;\n".into()),
                _ => anyhow::bail!("missing"),
            }
        };
        let response = json!([
            {"uri":"file:///project/src/main.rs","range":range(0,3)},
            {"targetUri":"file:///project/src/lib.rs","targetRange":range(1,0),"targetSelectionRange":range(1,6)},
            {"uri":"file:///project/src/gone.rs","range":range(4,2)},
            {"uri":"file:///home/me/.cargo/dep/lib.rs","range":range(9,0)},
            {"uri":"untitled:scratch","range":range(0,0)},
        ]);
        let LanguageResult::Places(places) =
            parse(&files(&read), &response, &|_: &str| true).unwrap()
        else {
            panic!("places required")
        };
        let summary: Vec<_> = places
            .iter()
            .map(|p| (p.path.as_str(), p.line, p.column, p.text.as_str()))
            .collect();
        assert_eq!(
            summary,
            [
                ("src/main.rs", 1, Some(4), "fn main() {}"),
                ("src/lib.rs", 2, Some(6), "let 🙂a = 1;"),
                ("src/gone.rs", 5, None, ""),
                ("/home/me/.cargo/dep/lib.rs", 10, None, ""),
            ]
        );
    }

    #[test]
    fn a_location_the_rules_deny_is_left_out_before_its_file_is_read() {
        let read = |path: &str| -> Result<String> { panic!("the denied file {path} was read") };
        let LanguageResult::Places(places) = parse(
            &files(&read),
            &json!([{"uri":"file:///project/src/private.rs","range":range(0,0)}]),
            &|path: &str| path != "src/private.rs",
        )
        .unwrap() else {
            panic!("places required")
        };
        assert!(places.is_empty());
    }

    #[test]
    fn nothing_and_malformed_answers() {
        let read = |_: &str| -> Result<String> { anyhow::bail!("unused") };
        for empty in [Value::Null, json!([])] {
            assert_eq!(
                parse(&files(&read), &empty, &|_: &str| true).unwrap(),
                LanguageResult::Places(vec![])
            );
        }
        for bad in [
            json!(false),
            json!([{}]),
            json!([{"uri":"file:///project/src/main.rs"}]),
        ] {
            assert!(parse(&files(&read), &bad, &|_: &str| true).is_err());
        }
        // LSP character offsets beyond the line are clamped to its end.
        let LanguageResult::Places(places) = parse(
            &files(&read),
            &json!([{"uri":"file:///project/src/main.rs","range":range(0,99)}]),
            &|_: &str| true,
        )
        .unwrap() else {
            panic!("places required")
        };
        assert_eq!((places[0].line, places[0].column), (1, Some(13)));
    }

    #[test]
    fn snippets_and_coordinates_use_the_same_logical_lines() {
        let read = |_: &str| -> Result<String> { anyhow::bail!("unused") };
        for text in [
            "first\rtarget\rthird",
            "first\rtarget\nthird",
            "first\r\ntarget\rthird",
        ] {
            let mut files = files(&read);
            files.text = text;
            let response = json!((0..3)
                .map(|line| json!({"uri":"file:///project/src/main.rs","range":range(line, 0)}))
                .collect::<Vec<_>>());
            let LanguageResult::Places(places) = parse(&files, &response, &|_| true).unwrap()
            else {
                panic!("places required")
            };
            for (i, (place, expected)) in
                places.iter().zip(["first", "target", "third"]).enumerate()
            {
                assert_eq!(
                    (
                        place.path.as_str(),
                        place.line,
                        place.column,
                        place.text.as_str()
                    ),
                    ("src/main.rs", i as u32 + 1, Some(1), expected)
                );
            }
        }
    }

    #[test]
    fn unreadable_and_external_targets_have_no_character_column() {
        let read = |_: &str| -> Result<String> { anyhow::bail!("must not read dependencies") };
        // Equivalent positions after é🙂 in the three negotiated encodings.
        for (encoding, units) in [
            (Encoding::Utf8, 6),
            (Encoding::Utf16, 3),
            (Encoding::Utf32, 2),
        ] {
            let mut files = files(&read);
            files.encoding = encoding;
            let response = json!([
                {"uri":"file:///project/unreadable.rs","range":range(0,units)},
                {"uri":"file:///dependency/lib.rs","range":range(0,units)}
            ]);
            let LanguageResult::Places(places) = parse(&files, &response, &|_| true).unwrap()
            else {
                panic!("places required")
            };
            assert_eq!(places.len(), 2);
            assert!(places
                .iter()
                .all(|p| p.line == 1 && p.column.is_none() && p.text.is_empty()));
        }
    }

    #[test]
    fn uris_resolve_only_inside_the_project_root() {
        let root = Path::new("/project");
        assert_eq!(
            relative_uri(root, "file:///project/a/b.rs").as_deref(),
            Some("a/b.rs")
        );
        for uri in [
            "file:///project",
            "file:///projectx/a.rs",
            "file:///other/a.rs",
            "file:///project/../etc/passwd",
            "https://example.com/project/a.rs",
        ] {
            assert_eq!(relative_uri(root, uri), None, "{uri}");
        }
    }
}
