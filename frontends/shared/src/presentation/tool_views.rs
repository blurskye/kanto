//! What the desktop transcript's tool rows say: a call's status and time, a codemode
//! script with the calls it made, and a spawned agent's label. Pure text, so every
//! desktop client draws the same words from the same recorded call.

use crate::conversations::run_projection::{ToolCall, ToolStatus};
use kanto_contracts::tools::ToolPresentation;

/// Script output longer than this many lines folds behind "Show all n lines".
pub const OUTPUT_FOLD: usize = 8;

pub fn presentation(tool: &ToolCall) -> Option<ToolPresentation> {
    serde_json::from_str(tool.presentation_json.as_deref()?).ok()
}

/// "120 ms" under a second, else "1.4 s".
pub fn format_duration(milliseconds: u64) -> String {
    if milliseconds < 1_000 {
        format!("{milliseconds} ms")
    } else {
        format!("{:.1} s", milliseconds as f64 / 1_000.0)
    }
}

/// Seconds as the mock's clock: "0:22", "1:05:09".
pub fn clock(milliseconds: u64) -> String {
    let total = milliseconds / 1000;
    let (hours, minutes, seconds) = (total / 3600, total % 3600 / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

pub fn status_label(status: ToolStatus) -> &'static str {
    match status {
        ToolStatus::Pending => "Preparing",
        ToolStatus::Running => "Running",
        ToolStatus::Succeeded => "Done",
        ToolStatus::Failed => "Failed",
        ToolStatus::Interrupted => "Interrupted",
        ToolStatus::Cancelled => "Stopped",
        ToolStatus::Unknown => "Unknown",
    }
}

/// A call that did not finish well, stopped calls included.
pub fn failed(status: ToolStatus) -> bool {
    matches!(
        status,
        ToolStatus::Failed | ToolStatus::Interrupted | ToolStatus::Cancelled | ToolStatus::Unknown
    )
}

/// The call's own time, or the time its presentation recorded.
pub fn duration_ms(tool: &ToolCall, presentation: Option<&ToolPresentation>) -> Option<u64> {
    tool.duration_ms
        .or_else(|| presentation.and_then(|p| p.duration_ms))
}

pub fn is_exec(tool: &ToolCall) -> bool {
    tool.name == "exec"
}

/// The exec call that made this call, when a script made it.
pub fn parent_call_id(tool: &ToolCall) -> Option<String> {
    presentation(tool)?.parent_call_id
}

/// Nested calls are numbered `{exec}:js:{n}` in the order the script made them.
pub fn call_index(id: &str) -> u64 {
    id.rsplit_once(":js:")
        .and_then(|(_, n)| n.parse().ok())
        .unwrap_or(u64::MAX)
}

/// One call the exec result's audit record lists.
struct AuditCall {
    name: String,
    /// The script's own name for the call, such as `shell.execute`.
    method: Option<String>,
    target: Option<String>,
    ok: bool,
    duration_ms: Option<u64>,
    output_preview: String,
}

/// The exec result's audit record: the script, what it returned and each call it made.
struct Audit {
    code: String,
    model: serde_json::Value,
    calls: Vec<AuditCall>,
}

fn audit(details: &str) -> Option<Audit> {
    let value: serde_json::Value = serde_json::from_str(details).ok()?;
    let object = value.as_object()?;
    let text = |value: &serde_json::Value, key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    Some(Audit {
        code: text(&value, "code").unwrap_or_default(),
        model: object.get("model").cloned().unwrap_or_default(),
        calls: object
            .get("calls")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .map(|call| AuditCall {
                name: text(call, "name").unwrap_or_default(),
                method: text(call, "method"),
                target: text(call, "target"),
                ok: call
                    .get("ok")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                duration_ms: call.get("duration_ms").and_then(serde_json::Value::as_u64),
                output_preview: text(call, "output_preview").unwrap_or_default(),
            })
            .collect(),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScriptCall {
    pub name: String,
    pub target: String,
    pub failed: bool,
    pub pending: bool,
    pub duration: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Script {
    pub code: String,
    pub output: String,
    pub calls: Vec<ScriptCall>,
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

/// What the Script view shows for one exec call. The recorded calls come first; the
/// audit's own list stands in when the call rows are not loaded.
pub fn script(tool: &ToolCall, recorded: &[ToolCall]) -> Script {
    let audit = audit(&tool.details);
    let shown = presentation(tool);
    let argument = |arguments: &serde_json::Value| {
        arguments
            .get("code")
            .and_then(serde_json::Value::as_str)
            // Long scripts are stored as "<N bytes>" in the presentation.
            .filter(|code| !(code.starts_with('<') && code.ends_with(" bytes>")))
            .map(str::to_owned)
    };
    let code = audit
        .as_ref()
        .map(|audit| audit.code.clone())
        .filter(|code| !code.is_empty())
        .or_else(|| shown.as_ref().and_then(|p| argument(&p.arguments)))
        .or_else(|| {
            serde_json::from_str::<serde_json::Value>(&tool.arguments_json)
                .ok()
                .and_then(|arguments| argument(&arguments))
        })
        .unwrap_or_default();
    let output = match &audit {
        Some(audit) => ["text", "error"]
            .iter()
            .find_map(|key| audit.model.get(key).and_then(serde_json::Value::as_str))
            .unwrap_or_default()
            .to_owned(),
        None => tool.details.clone(),
    };
    let calls = if recorded.is_empty() {
        audit
            .map(|audit| audit.calls)
            .unwrap_or_default()
            .into_iter()
            .map(|call| ScriptCall {
                name: call.method.unwrap_or(call.name),
                target: call.target.unwrap_or_default(),
                failed: !call.ok,
                pending: false,
                duration: call.duration_ms.map(format_duration),
                error: (!call.ok)
                    .then(|| first_line(&call.output_preview))
                    .flatten(),
            })
            .collect()
    } else {
        recorded
            .iter()
            .map(|call| {
                let shown = presentation(call);
                let bad = failed(call.status);
                ScriptCall {
                    name: shown
                        .as_ref()
                        .and_then(|p| p.script_method.clone())
                        .unwrap_or_else(|| call.name.clone()),
                    target: shown
                        .as_ref()
                        .and_then(|p| p.target.clone())
                        .or_else(|| call.target.clone())
                        .unwrap_or_default(),
                    failed: bad,
                    pending: call.status.is_running(),
                    duration: duration_ms(call, shown.as_ref()).map(format_duration),
                    error: bad.then(|| first_line(&call.details)).flatten(),
                }
            })
            .collect()
    };
    Script {
        code,
        output: output.trim_end_matches('\n').to_owned(),
        calls,
    }
}

/// The kinds of script text the Script card colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    Keyword,
    String,
    Number,
    Function,
    Type,
    Comment,
}

/// Words the mock's script grammar marks as keywords.
const KEYWORDS: &[&str] = &[
    "const",
    "let",
    "var",
    "function",
    "return",
    "if",
    "else",
    "for",
    "while",
    "import",
    "export",
    "from",
    "class",
    "new",
    "async",
    "await",
    "throw",
    "try",
    "catch",
    "finally",
    "interface",
    "type",
    "extends",
    "true",
    "false",
    "null",
    "undefined",
];

/// Colours captured source by its file extension; unknown languages stay plain.
pub fn highlight(code: &str, path: &str) -> Vec<Vec<(Option<Syntax>, String)>> {
    let extension = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let extension = extension.as_str();
    let (keywords, hash_comments, slash_comments): (&[&str], bool, bool) = match extension {
        "py" | "pyw" => (
            &[
                "def", "class", "return", "if", "elif", "else", "for", "in", "while", "import",
                "from", "as", "with", "try", "except", "finally", "raise", "pass", "async",
                "await", "yield", "lambda", "and", "or", "not", "is", "True", "False", "None",
                "assert", "break", "continue", "del", "global", "nonlocal",
            ],
            true,
            false,
        ),
        "rs" => (
            &[
                "fn", "let", "mut", "pub", "use", "impl", "struct", "enum", "trait", "return",
                "if", "else", "for", "in", "while", "loop", "match", "async", "await", "mod",
                "const", "static", "move", "where", "true", "false", "as", "self", "Self",
            ],
            false,
            true,
        ),
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" => (KEYWORDS, false, true),
        "sh" | "bash" | "zsh" => (
            &[
                "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until",
                "case", "esac", "function", "select", "time", "export", "local", "return",
            ],
            true,
            false,
        ),
        _ => {
            return code
                .strip_suffix('\n')
                .unwrap_or(code)
                .split('\n')
                .filter(|_| !code.is_empty())
                .map(|line| vec![(None, line.to_owned())])
                .collect()
        }
    };
    let chars: Vec<char> = code.strip_suffix('\n').unwrap_or(code).chars().collect();
    let mut tokens: Vec<(Option<Syntax>, String)> = Vec::new();
    let mut i = 0;
    let take = |from: usize, to: usize| chars[from..to].iter().collect::<String>();
    let mut after_function = false;
    let mut after_type = false;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        let kind = if (hash_comments && c == '#')
            || (slash_comments && c == '/' && chars.get(i + 1) == Some(&'/'))
        {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            Some(Syntax::Comment)
        } else if slash_comments && c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            Some(Syntax::Comment)
        } else if matches!(c, '"' | '\'' | '`') {
            // Python triple quotes span lines; Rust lifetimes are not strings.
            let triple =
                extension == "py" && chars.get(i + 1) == Some(&c) && chars.get(i + 2) == Some(&c);
            let lifetime = extension == "rs"
                && c == '\''
                && chars.get(i + 1).is_some_and(|c| c.is_alphabetic())
                && chars.get(i + 2) != Some(&'\'');
            i += if triple { 3 } else { 1 };
            if lifetime {
                None
            } else {
                while i < chars.len() {
                    if chars[i] == c
                        && (!triple
                            || (chars.get(i + 1) == Some(&c) && chars.get(i + 2) == Some(&c)))
                    {
                        i = (i + if triple { 3 } else { 1 }).min(chars.len());
                        break;
                    }
                    if !triple && c != '`' && chars[i] == '\n' {
                        break;
                    }
                    i = (i + if chars[i] == '\\' { 2 } else { 1 }).min(chars.len());
                }
                Some(Syntax::String)
            }
        } else if c.is_ascii_digit() {
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '.' | '_'))
            {
                i += 1;
            }
            Some(Syntax::Number)
        } else if c.is_alphabetic() || matches!(c, '_' | '$') {
            while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '$')) {
                i += 1;
            }
            let word = take(start, i);
            let member =
                start > 0 && chars[..start].iter().rev().find(|c| !c.is_whitespace()) == Some(&'.');
            let called = chars[i..].iter().find(|c| !c.is_whitespace()) == Some(&'(');
            if keywords.contains(&word.as_str()) {
                after_function = matches!(word.as_str(), "function" | "def" | "fn");
                after_type = matches!(
                    word.as_str(),
                    "class" | "struct" | "enum" | "trait" | "interface" | "type"
                );
                tokens.push((Some(Syntax::Keyword), word));
                continue;
            }
            let named = std::mem::take(&mut after_function);
            let type_name = std::mem::take(&mut after_type);
            if type_name
                || (matches!(extension, "rs" | "ts" | "tsx")
                    && word.chars().next().is_some_and(char::is_uppercase))
            {
                Some(Syntax::Type)
            } else if named || (called && !member) {
                Some(Syntax::Function)
            } else {
                None
            }
        } else {
            i += 1;
            None
        };
        if !c.is_whitespace() && !(c.is_alphabetic() || matches!(c, '_' | '$')) {
            after_function = false;
            after_type = false;
        }
        let text = take(start, i.min(chars.len()));
        // Plain text runs together into one token.
        if kind.is_none() && matches!(tokens.last(), Some((None, _))) {
            if let Some((_, last)) = tokens.last_mut() {
                last.push_str(&text);
            }
        } else {
            tokens.push((kind, text));
        }
    }
    let mut lines = vec![Vec::new()];
    for (kind, text) in tokens {
        for (index, part) in text.split('\n').enumerate() {
            if index > 0 {
                lines.push(Vec::new());
            }
            if !part.is_empty() {
                lines.last_mut().unwrap().push((kind, part.to_owned()));
            }
        }
    }
    if code.is_empty() {
        lines.clear();
    }
    lines
}

/// A `subagent_start` call as the transcript names it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpawnedAgent {
    /// "Atlas — Compare the source evidence": the agent and the first line of its task.
    pub label: String,
    pub agent: String,
    pub task: String,
    /// Started in the background rather than waited for.
    pub background: bool,
    /// The run a background start returned.
    pub run_id: Option<String>,
}

pub fn spawned_agent(tool: &ToolCall) -> SpawnedAgent {
    let shown = presentation(tool);
    let arguments = shown
        .as_ref()
        .map(|p| p.arguments.clone())
        .unwrap_or_default();
    let agent = arguments
        .get("agent_id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .or_else(|| shown.as_ref().and_then(|p| p.target.clone()))
        .or_else(|| tool.target.clone())
        .unwrap_or_default();
    // Long tasks are stored as "<N bytes>" in the presentation.
    let task = arguments
        .get("task")
        .and_then(serde_json::Value::as_str)
        .filter(|task| !(task.starts_with('<') && task.ends_with(" bytes>")))
        .unwrap_or_default()
        .to_owned();
    let first = task
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let mut short: String = first.chars().take(120).collect();
    if first.chars().count() > 120 {
        short.push('…');
    }
    let label = match (agent.is_empty(), short.is_empty()) {
        (false, false) => format!("{agent} — {short}"),
        (false, true) => agent.clone(),
        (true, _) => short,
    };
    let background = arguments
        .get("background")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    // A background start returns its run; a waited one returns the agent's report.
    let run_id = background
        .then(|| serde_json::from_str::<serde_json::Value>(&tool.details).ok())
        .flatten()
        .and_then(|handle| handle.get("run_id")?.as_str().map(str::to_owned));
    SpawnedAgent {
        label,
        agent,
        task,
        background,
        run_id,
    }
}

/// A worker run the Subagents panel lists, as far as matching a spawned-agent row needs.
pub struct Worker<'a> {
    pub run_id: &'a str,
    pub agent_id: Option<&'a str>,
    pub assignment: &'a str,
    pub assignment_truncated: bool,
}

/// Whether a worker run is the one a spawned-agent row started: the run it returned, or
/// the same agent given the same task (the worker may keep only the task's start).
pub fn agent_matches(agent: &SpawnedAgent, worker: &Worker<'_>) -> bool {
    match &agent.run_id {
        Some(run) => worker.run_id == run,
        None => {
            worker.agent_id == Some(agent.agent.as_str())
                && (worker.assignment == agent.task
                    || (worker.assignment_truncated && agent.task.starts_with(worker.assignment)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(line: &[(Option<Syntax>, String)]) -> Vec<(Syntax, &str)> {
        line.iter()
            .filter_map(|(kind, text)| kind.map(|kind| (kind, text.as_str())))
            .collect()
    }

    #[test]
    fn a_script_is_coloured_by_line() {
        let lines = highlight(
            "// read it\nconst source = await file.read(\"a.py\");\nreturn guard(source, 7);\n",
            "script.ts",
        );
        assert_eq!(lines.len(), 3);
        assert_eq!(
            lines[0],
            vec![(Some(Syntax::Comment), "// read it".to_owned())]
        );
        assert_eq!(
            kinds(&lines[1]),
            [
                (Syntax::Keyword, "const"),
                (Syntax::Keyword, "await"),
                (Syntax::String, "\"a.py\"")
            ]
        );
        assert_eq!(
            kinds(&lines[2]),
            [
                (Syntax::Keyword, "return"),
                (Syntax::Function, "guard"),
                (Syntax::Number, "7")
            ]
        );
        let text: String = lines[1].iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(text, "const source = await file.read(\"a.py\");");
    }

    #[test]
    fn an_unclosed_escape_at_the_end_does_not_overrun() {
        let lines = highlight("\"a\\", "script.ts");
        assert_eq!(
            lines,
            vec![vec![(Some(Syntax::String), "\"a\\".to_owned())]]
        );
    }

    fn call(id: &str, status: ToolStatus, presentation: &str, details: &str) -> ToolCall {
        ToolCall {
            id: id.to_owned(),
            name: "command_run".to_owned(),
            title: "Run".to_owned(),
            target: None,
            presentation_json: Some(presentation.to_owned()),
            arguments_json: String::new(),
            details: details.to_owned(),
            success: status == ToolStatus::Succeeded,
            status,
            duration_ms: Some(1_400),
        }
    }

    #[test]
    fn a_script_lists_the_methods_it_called_and_its_first_error() {
        let exec = ToolCall {
            name: "exec".to_owned(),
            presentation_json: None,
            details: r#"{"code":"return 1;","model":{"text":"done\n"},"calls":[]}"#.to_owned(),
            ..call("x", ToolStatus::Succeeded, "", "")
        };
        let ok = call(
            "x:js:1",
            ToolStatus::Succeeded,
            r#"{"version":1,"kind":"command","title":"Run","target":"bun test","parent_call_id":"x","script_method":"shell.execute","arguments":{},"before":null,"after":null,"preview_omitted":null,"duration_ms":null}"#,
            "",
        );
        let bad = call(
            "x:js:2",
            ToolStatus::Failed,
            r#"{"version":1,"kind":"read","title":"Read","target":"a.py","parent_call_id":"x","script_method":"file.read","arguments":{},"before":null,"after":null,"preview_omitted":null,"duration_ms":null}"#,
            "\nFile not found: a.py\nmore",
        );
        let script = script(&exec, &[ok, bad]);
        assert_eq!(script.code, "return 1;");
        assert_eq!(script.output, "done");
        assert_eq!(script.calls[0].name, "shell.execute");
        assert_eq!(script.calls[0].target, "bun test");
        assert_eq!(script.calls[0].duration.as_deref(), Some("1.4 s"));
        assert_eq!(script.calls[1].name, "file.read");
        assert_eq!(
            script.calls[1].error.as_deref(),
            Some("File not found: a.py")
        );
    }

    #[test]
    fn a_spawned_agent_reads_as_its_name_and_task() {
        let tool = ToolCall {
            name: "subagent_start".to_owned(),
            ..call(
                "a",
                ToolStatus::Succeeded,
                r#"{"version":1,"kind":"delegate","title":"Start","target":null,"arguments":{"agent_id":"Atlas","task":"Compare the source evidence\nthen report","background":true},"before":null,"after":null,"preview_omitted":null,"duration_ms":null}"#,
                r#"{"run_id":"run-7"}"#,
            )
        };
        let agent = spawned_agent(&tool);
        assert_eq!(agent.label, "Atlas — Compare the source evidence");
        assert_eq!(agent.run_id.as_deref(), Some("run-7"));
        let worker = |run_id, assignment, assignment_truncated| Worker {
            run_id,
            agent_id: Some("Atlas"),
            assignment,
            assignment_truncated,
        };
        assert!(agent_matches(&agent, &worker("run-7", "", false)));
        assert!(!agent_matches(&agent, &worker("run-8", "", false)));
        let waited = SpawnedAgent {
            run_id: None,
            ..agent.clone()
        };
        assert!(agent_matches(
            &waited,
            &worker("r", "Compare the source", true)
        ));
        assert!(!agent_matches(
            &waited,
            &worker("r", "Compare the source", false)
        ));
        assert_eq!(clock(22_000), "0:22");
        assert_eq!(clock(3_909_000), "1:05:09");
        assert_eq!(format_duration(120), "120 ms");
    }
}
