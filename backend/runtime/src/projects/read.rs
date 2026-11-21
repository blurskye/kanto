//! Bounded, line-oriented context retrieval. The caller owns file authorization.
use anyhow::{ensure, Result};
use kanto_contracts::tools::project::ReadFile;
use std::io::{BufRead, BufReader, Read};

pub const DESCRIPTION: &str = "Read UTF-8 text from a project-relative file. offset is a 1-based line number and limit defaults to 2000. Output prefixes each line with its source line number; omit that prefix when editing. Pages are bounded to 50 KiB and return a next offset when truncated. Prefer grep for targeted discovery and reread current text before editing.";
const PAGE_BYTES: usize = 50 * 1024;
const SCAN_BYTES: u64 = 8 * 1024 * 1024;

pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "type":"object", "additionalProperties":false,
        "properties":{
            "path":{"type":"string"},
            "offset":{"type":"integer","minimum":1,"maximum":SCAN_BYTES,"default":1},
            "limit":{"type":"integer","minimum":1,"maximum":2000,"default":2000}
        }, "required":["path"]
    })
}

pub fn validate(request: &ReadFile) -> Result<()> {
    ensure!(
        (1..=SCAN_BYTES).contains(&request.offset),
        "offset must be a 1-based line number at most {SCAN_BYTES}."
    );
    ensure!(
        (1..=2000).contains(&request.limit),
        "limit must be between 1 and 2000 lines."
    );
    Ok(())
}

#[derive(Debug)]
pub struct Page {
    pub content: String,
    pub offset: u64,
    pub lines: u32,
    pub next_offset: Option<u64>,
}
impl Page {
    pub fn render(&self) -> String {
        let continuation = self.next_offset.map_or_else(
            || "EOF".into(),
            |offset| format!("More content: file_read with the same path and offset={offset}"),
        );
        let mut numbered = String::new();
        for (index, line) in self.content.split_inclusive('\n').enumerate() {
            numbered.push_str(&format!("{}: {line}", self.offset + index as u64));
        }
        if self.lines == 0 {
            format!("Read file, 0 lines. {continuation}.")
        } else {
            format!(
                "Read file, lines {}-{}. {continuation}.\n{}",
                self.offset,
                self.offset + u64::from(self.lines - 1),
                numbered
            )
        }
    }
}

pub(crate) fn page(file: impl Read, request: &ReadFile) -> Result<Page> {
    validate(request)?;
    // ponytail: bounded linear scan; byte-index caching only if measured reads
    // justify its invalidation/ownership cost. No unbounded line allocation.
    let mut reader = BufReader::new(file).take(SCAN_BYTES + 1);
    for _ in 1..request.offset {
        let skipped = reader.skip_until(b'\n')?;
        ensure!(
            reader.limit() > 0,
            "Read exceeds the 8 MiB scan limit; use a targeted search."
        );
        ensure!(skipped > 0, "offset is beyond end of file.");
    }
    let mut result = Page {
        content: String::new(),
        offset: request.offset,
        lines: 0,
        next_offset: None,
    };
    while result.lines < request.limit {
        let mut line = Vec::new();
        (&mut reader)
            .take(PAGE_BYTES as u64 + 1)
            .read_until(b'\n', &mut line)?;
        ensure!(
            reader.limit() > 0,
            "Read exceeds the 8 MiB scan limit; use a targeted search."
        );
        if line.is_empty() {
            ensure!(
                result.lines > 0 || request.offset == 1,
                "offset is beyond end of file."
            );
            return Ok(result);
        }
        if result.content.len() + line.len() > PAGE_BYTES {
            ensure!(
                result.lines > 0,
                "Line exceeds the 50 KiB page limit; use a targeted search."
            );
            result.next_offset = Some(request.offset + u64::from(result.lines));
            return Ok(result);
        }
        let line = String::from_utf8(line)?;
        ensure!(
            !line.contains('\0'),
            "Text page contains NUL; use a binary-aware tool."
        );
        result.content.push_str(&line);
        result.lines += 1;
    }
    if !reader.fill_buf()?.is_empty() {
        result.next_offset = Some(request.offset + u64::from(result.lines));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(offset: u64, limit: u32) -> ReadFile {
        ReadFile {
            path: "example".into(),
            offset,
            limit,
        }
    }
    #[test]
    fn pages_reconstruct_exact_unicode_crlf_and_unterminated_last_line() {
        let input = "α  \r\n\n🐎\t\nlast  ";
        let mut offset = 1;
        let mut joined = String::new();
        loop {
            let result = page(input.as_bytes(), &request(offset, 1)).unwrap();
            joined.push_str(&result.content);
            match result.next_offset {
                Some(next) => {
                    assert!(next > offset);
                    offset = next;
                }
                None => break,
            }
        }
        assert_eq!(joined, input);
        assert_eq!(offset, 4);
    }
    #[test]
    fn retrieves_beyond_the_old_inference_and_file_read_limits() {
        let input = format!("{}target\n", "padding\n".repeat(40000));
        let result = page(input.as_bytes(), &request(40001, 10)).unwrap();
        assert_eq!(result.content, "target\n");
        assert_eq!(result.next_offset, None);
    }
    #[test]
    fn byte_budget_returns_a_reachable_next_line() {
        let line = format!("{}\n", "α".repeat(4000));
        let input = line.repeat(7);
        let first = page(input.as_bytes(), &request(1, 20)).unwrap();
        assert_eq!(first.next_offset, Some(7));
        let next = page(input.as_bytes(), &request(7, 20)).unwrap();
        let rendered = first.render();
        assert!(rendered.chars().count() < 54000);
        assert!(rendered.contains("1: α"));
        assert_eq!(first.content + &next.content, input);
    }
    #[test]
    fn bounds_and_binary_data_fail_without_partial_success() {
        for value in [
            request(0, 1),
            request(SCAN_BYTES + 1, 1),
            request(1, 0),
            request(1, 2001),
        ] {
            assert!(page(&b"x"[..], &value).is_err());
        }
        for input in [vec![b'x'; PAGE_BYTES + 1], vec![0xff], vec![0]] {
            assert!(page(input.as_slice(), &request(1, 1)).is_err());
        }
        let input = vec![b'x'; SCAN_BYTES as usize + 1];
        assert!(page(input.as_slice(), &request(2, 1))
            .unwrap_err()
            .to_string()
            .contains("scan limit"));
    }
    #[test]
    fn empty_file_eof_and_exact_page_boundary() {
        let empty = page(&b""[..], &request(1, 1)).unwrap();
        assert_eq!(empty.lines, 0);
        assert_eq!(empty.render(), "Read file, 0 lines. EOF.");
        assert!(page(&b"x\n"[..], &request(2, 1)).is_err());
        let input = vec![b'x'; PAGE_BYTES];
        assert_eq!(
            page(input.as_slice(), &request(1, 1)).unwrap().next_offset,
            None
        );
        assert_eq!(
            page(&b"a\nb\n"[..], &request(1, 2)).unwrap().next_offset,
            None
        );
    }
    #[test]
    fn schema_defaults_and_strict_arguments_match_execution() {
        let request: ReadFile = serde_json::from_value(serde_json::json!({"path":"x"})).unwrap();
        assert_eq!((request.offset, request.limit), (1, 2000));
        assert_eq!(schema()["properties"]["limit"]["default"], 2000);
        for value in [
            serde_json::json!({"path":"x","offset":1.5}),
            serde_json::json!({"path":"x","limit":-1}),
            serde_json::json!({"path":"x","unknown":1}),
        ] {
            assert!(serde_json::from_value::<ReadFile>(value).is_err());
        }
        validate(&request).unwrap();
    }
}
