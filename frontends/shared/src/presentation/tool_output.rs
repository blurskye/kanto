//! Readable views of tool results whose recorded output carries a fixed header.
//!
//! `command_run` records `<outcome JSON>\n<note>\nstdout:\n<out>\nstderr:\n<err>`
//! and `file_read` records `Read file, lines A-B. <next>.\n` followed by
//! `N: line` rows. Both shapes come from the backend renderers; anything that
//! does not match them exactly returns `None` so the caller keeps the raw text.

use kanto_contracts::tools::project::CommandOutcome;

/// The note the supervisor writes when a command settled normally.
pub const SETTLED_NOTE: &str = "Process tree settled. Project writes, if any, remain applied.";

/// A command's own output, without the supervisor header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandText {
    pub stdout: String,
    pub stderr: String,
    /// A supervisor note other than the ordinary settled one.
    pub note: Option<String>,
}

impl CommandText {
    /// What the command printed: stdout, then stderr when there is any.
    #[must_use]
    pub fn shown(&self) -> String {
        match (self.stdout.is_empty(), self.stderr.is_empty()) {
            (_, true) => self.stdout.clone(),
            (true, false) => self.stderr.clone(),
            (false, false) => {
                let mut text = self.stdout.clone();
                if !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&self.stderr);
                text
            }
        }
    }
}

/// Splits a recorded `command_run` output. The first line must be exactly the
/// typed outcome the presentation carries.
#[must_use]
pub fn command_text(raw: &str, outcome: &CommandOutcome) -> Option<CommandText> {
    let (header, rest) = raw.split_once('\n')?;
    if serde_json::from_str::<CommandOutcome>(header).ok().as_ref() != Some(outcome) {
        return None;
    }
    let (note, streams) = rest.split_once("\nstdout:\n")?;
    let stdout_len = usize::try_from(outcome.stdout_bytes).ok();
    // The retained byte count places the stderr marker exactly; output that
    // was converted lossily falls back to the last marker.
    let split = stdout_len
        .filter(|len| {
            streams.is_char_boundary(*len)
                && streams
                    .get(*len..)
                    .is_some_and(|tail| tail.starts_with("\nstderr:\n"))
        })
        .or_else(|| streams.rfind("\nstderr:\n"))?;
    let stdout = streams[..split].to_owned();
    let stderr = streams[split + "\nstderr:\n".len()..].to_owned();
    let note = (note != SETTLED_NOTE && !note.trim().is_empty()).then(|| note.to_owned());
    Some(CommandText {
        stdout,
        stderr,
        note,
    })
}

/// One page of a `file_read` result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadPage {
    /// Line number of the first source line.
    pub first_line: u64,
    /// The exact file text of this page.
    pub source: String,
    /// The file goes on past this page.
    pub more: bool,
}

/// Parses a recorded `file_read` page. Every row must carry the next line
/// number, so the source is the file text exactly.
#[must_use]
pub fn read_page(raw: &str) -> Option<ReadPage> {
    let rest = raw.strip_prefix("Read file, ")?;
    if let Some(tail) = rest.strip_prefix("0 lines. ") {
        return (!tail.contains('\n')).then(|| ReadPage {
            first_line: 1,
            source: String::new(),
            more: tail != "EOF.",
        });
    }
    let (header, body) = rest.split_once('\n')?;
    let header = header.strip_prefix("lines ")?;
    let (range, next) = header.split_once(". ")?;
    let (first, last) = range.split_once('-')?;
    let first: u64 = first.parse().ok()?;
    let last: u64 = last.parse().ok()?;
    if last < first {
        return None;
    }
    let mut source = String::with_capacity(body.len());
    let mut number = first;
    for row in body.split_inclusive('\n') {
        let prefix = format!("{number}: ");
        source.push_str(row.strip_prefix(&prefix)?);
        number += 1;
    }
    (number == last + 1).then(|| ReadPage {
        first_line: first,
        source,
        more: next != "EOF.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::tools::project::CommandStatus;

    fn outcome(stdout: &str) -> CommandOutcome {
        CommandOutcome {
            scope: "kanto-command-1".into(),
            status: CommandStatus::Exited,
            exit_code: Some(0),
            signal: None,
            stdout_bytes: stdout.len() as u64,
            stderr_bytes: 0,
            output_lossy: false,
            output_truncated: false,
            cleanup_confirmed: true,
        }
    }

    fn recorded(outcome: &CommandOutcome, note: &str, stdout: &str, stderr: &str) -> String {
        format!(
            "{}\n{note}\nstdout:\n{stdout}\nstderr:\n{stderr}",
            serde_json::to_string(outcome).unwrap()
        )
    }

    #[test]
    fn command_output_drops_the_supervisor_header_and_settled_note() {
        let stdout = "a1b2c3 Add the guard\nd4e5f6 Test it\n";
        let facts = outcome(stdout);
        let text = command_text(&recorded(&facts, SETTLED_NOTE, stdout, ""), &facts).unwrap();
        assert_eq!(text.shown(), stdout);
        assert_eq!(text.note, None);
    }

    #[test]
    fn command_output_keeps_a_marker_printed_by_the_command() {
        let stdout = "before\nstderr:\nafter";
        let facts = outcome(stdout);
        let text = command_text(
            &recorded(&facts, "Partial output retained.", stdout, "oops"),
            &facts,
        )
        .unwrap();
        assert_eq!(text.stdout, stdout);
        assert_eq!(text.stderr, "oops");
        assert_eq!(text.note.as_deref(), Some("Partial output retained."));
        assert_eq!(text.shown(), "before\nstderr:\nafter\noops");
    }

    #[test]
    fn command_output_needs_the_matching_outcome() {
        let facts = outcome("x");
        let other = outcome("xy");
        assert!(command_text(&recorded(&other, SETTLED_NOTE, "xy", ""), &facts).is_none());
        assert!(command_text("{\"scope\":1}\nno streams", &facts).is_none());
    }

    #[test]
    fn read_page_returns_the_exact_source() {
        let page = read_page("Read file, lines 1-3. EOF.\n1: # Sample\n2: \r\n3: last").unwrap();
        assert_eq!(page.first_line, 1);
        assert_eq!(page.source, "# Sample\n\r\nlast");
        assert!(!page.more);
        let more = read_page(
            "Read file, lines 40-41. More content: file_read with the same path and offset=42.\n40: a\n41: b\n",
        )
        .unwrap();
        assert_eq!(
            (more.first_line, more.source.as_str(), more.more),
            (40, "a\nb\n", true)
        );
        assert_eq!(read_page("Read file, 0 lines. EOF.").unwrap().source, "");
    }

    #[test]
    fn read_page_rejects_rows_that_do_not_follow_the_numbers() {
        assert!(read_page("Read file, lines 1-2. EOF.\n1: a\n3: b").is_none());
        assert!(read_page("Read file, lines 1-3. EOF.\n1: a\n2: b").is_none());
        assert!(read_page("Something else").is_none());
    }
}
