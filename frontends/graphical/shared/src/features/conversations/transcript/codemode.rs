//! A codemode `exec` call, wide layout. Tools view shows the calls its script made as
//! ordinary rows; Script view shows the script itself with those calls listed under it.
use super::*;
use crate::components::shared::copy_button::CopyButton;
use crate::features::tool_message::{format_duration, parse_tool_presentation};
use kanto_contracts::device_preferences::{CodemodeCallView, ToolCallView};

/// Output longer than this many lines folds behind "Show all n lines".
const FOLD: usize = 8;

pub(super) fn is_exec(tool: &ToolCallDisplay) -> bool {
    tool.name == "exec"
}

/// Hides the rows the chosen view folds away and returns, for each exec row that
/// stays, the calls its script made (in call order). Calls whose script row is not
/// loaded stay on screen.
pub(super) fn arrange(
    rows: Vec<(ChatMessage, bool)>,
    view: CodemodeCallView,
) -> (
    Vec<(ChatMessage, bool)>,
    HashMap<usize, Vec<ToolCallDisplay>>,
) {
    let parent = |message: &ChatMessage| {
        message
            .tool
            .as_ref()
            .filter(|_| message.role == MessageRole::Tool)
            .and_then(parse_tool_presentation)
            .and_then(|presentation| presentation.parent_call_id)
    };
    let execs: HashMap<String, usize> = rows
        .iter()
        .filter_map(|(message, _)| {
            let tool = message.tool.as_ref()?;
            (message.role == MessageRole::Tool && is_exec(tool))
                .then(|| (tool.id.clone(), message.id))
        })
        .collect();
    let mut calls: HashMap<usize, Vec<ToolCallDisplay>> = HashMap::new();
    for (message, _) in &rows {
        if let (Some(exec), Some(tool)) =
            (parent(message).and_then(|id| execs.get(&id)), &message.tool)
        {
            calls.entry(*exec).or_default().push(tool.clone());
        }
    }
    for list in calls.values_mut() {
        list.sort_by_key(|tool| call_index(&tool.id));
    }
    let kept = rows
        .into_iter()
        .filter(|(message, _)| match view {
            CodemodeCallView::Script => parent(message).is_none_or(|id| !execs.contains_key(&id)),
            // A script that called nothing keeps its own row, so its result stays readable.
            CodemodeCallView::Tools => !calls.contains_key(&message.id),
        })
        .collect();
    let scripts = match view {
        CodemodeCallView::Script => execs
            .into_values()
            .map(|exec| (exec, calls.remove(&exec).unwrap_or_default()))
            .collect(),
        CodemodeCallView::Tools => HashMap::new(),
    };
    (kept, scripts)
}

/// Nested calls are numbered `{exec}:js:{n}` in the order the script made them.
fn call_index(id: &str) -> u64 {
    id.rsplit_once(":js:")
        .and_then(|(_, n)| n.parse().ok())
        .unwrap_or(u64::MAX)
}

/// The exec result's audit record: the script, what it returned and each call it made.
#[derive(Default, serde::Deserialize)]
struct Audit {
    #[serde(default)]
    code: String,
    #[serde(default)]
    model: serde_json::Value,
    #[serde(default)]
    calls: Vec<AuditCall>,
}

#[derive(serde::Deserialize)]
struct AuditCall {
    #[serde(default)]
    name: String,
    /// The script's own name for the call, such as `shell.execute`.
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    duration_ms: Option<u64>,
    #[serde(default)]
    output_preview: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ScriptCall {
    pub name: String,
    pub target: String,
    pub failed: bool,
    pub pending: bool,
    pub duration: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Script {
    pub code: String,
    pub output: String,
    pub calls: Vec<ScriptCall>,
}

fn failed(status: ToolStatus) -> bool {
    matches!(
        status,
        ToolStatus::Failed | ToolStatus::Interrupted | ToolStatus::Cancelled | ToolStatus::Unknown
    )
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

/// What the Script view shows for one exec call. The recorded calls come first; the
/// audit's own list stands in when the call rows are not loaded.
pub(super) fn script(tool: &ToolCallDisplay, recorded: &[ToolCallDisplay]) -> Script {
    let audit = serde_json::from_str::<Audit>(&tool.details).ok();
    let presentation = parse_tool_presentation(tool);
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
        .or_else(|| presentation.as_ref().and_then(|p| argument(&p.arguments)))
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
                let presentation = parse_tool_presentation(call);
                let bad = failed(call.status);
                ScriptCall {
                    name: presentation
                        .as_ref()
                        .and_then(|p| p.script_method.clone())
                        .unwrap_or_else(|| call.name.clone()),
                    target: presentation
                        .as_ref()
                        .and_then(|p| p.target.clone())
                        .or_else(|| call.target.clone())
                        .unwrap_or_default(),
                    failed: bad,
                    pending: matches!(call.status, ToolStatus::Pending | ToolStatus::Running),
                    duration: call
                        .duration_ms
                        .or_else(|| presentation.as_ref().and_then(|p| p.duration_ms))
                        .map(format_duration),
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

/// An exec call drawn as its script: header, then the code, the calls and the output.
#[component]
pub(super) fn CodemodeCall(
    tool: ToolCallDisplay,
    calls: Vec<ToolCallDisplay>,
    #[props(default)] row_id: Option<usize>,
) -> Element {
    let mut app = use_context::<Signal<AppState>>();
    let mut local = use_signal(|| None::<(u64, bool)>);
    let mut unfolded = use_signal(|| false);
    let (epoch, view) = {
        let state = app.read();
        (state.chat.tool_toggle_epoch, state.chat.tool_calls)
    };
    let chosen = row_id
        .and_then(|id| app.read().chat.tool_overrides.get(&id).copied())
        .or(local());
    let expanded = chosen
        .filter(|(seen, _)| *seen == epoch)
        .map_or(view == ToolCallView::Full, |(_, open)| open);
    let script = script(&tool, &calls);
    let pending = matches!(tool.status, ToolStatus::Pending | ToolStatus::Running);
    let exec_failed = failed(tool.status);
    let failed_calls = script.calls.iter().filter(|call| call.failed).count();
    let count = match script.calls.len() {
        0 => String::new(),
        1 => " · 1 tool".into(),
        n => format!(" · {n} tools"),
    };
    let label = format!(
        "Ran a script{count}{}",
        if failed_calls > 0 {
            format!(", {failed_calls} failed")
        } else {
            String::new()
        }
    );
    let duration = tool
        .duration_ms
        .or_else(|| parse_tool_presentation(&tool).and_then(|p| p.duration_ms))
        .map(format_duration);
    let toggle = move |_| match row_id {
        Some(id) => app.with_mut(|state| {
            state.chat.tool_overrides.insert(id, (epoch, !expanded));
        }),
        None => local.set(Some((epoch, !expanded))),
    };
    let lines = highlight(&script.code);
    let output_lines = if script.output.is_empty() {
        0
    } else {
        script.output.split('\n').count()
    };
    let shown_output = if unfolded() {
        script.output.clone()
    } else {
        script
            .output
            .split('\n')
            .take(FOLD)
            .collect::<Vec<_>>()
            .join("\n")
    };
    rsx! {
        article { class: if expanded { "tool transcript-tool codemode-call" } else { "tool transcript-tool codemode-call minimal" }, aria_label: "{label}",
            Button { class: "tool-head", title: "Script", aria_expanded: expanded, onclick: toggle,
                span { class: if pending { "tool-icon tool-spinner" } else if exec_failed { "tool-icon tool-failed" } else { "tool-icon" },
                    if pending { LoaderIcon {} } else if exec_failed { ErrorIcon {} } else { CodeIcon {} }
                }
                span { class: "tool-summary",
                    if pending { "Running a script" } else { "Ran a script" }
                    if !count.is_empty() { span { class: "codemode-count", "{count}" } }
                }
                if failed_calls > 0 {
                    span { class: "tool-status tool-failed", "{failed_calls} failed" }
                } else if !pending && !exec_failed {
                    span { class: "codemode-ok", aria_label: "Done", CheckIcon { size: 13 } }
                }
                if expanded {
                    if let Some(duration) = duration { span { class: "tool-duration", "{duration}" } }
                    ChevronIcon { open: true }
                }
            }
            if expanded {
                div { class: "codemode-card",
                    if !script.code.is_empty() {
                        div { class: "codemode-code", aria_label: "Script",
                            CopyButton { content: script.code.clone(), label: "Copy script", copied_label: "Copied script", class: "copy-button" }
                            pre { code {
                                for line in lines {
                                    span { class: "codemode-line",
                                        for (kind, text) in line {
                                            if let Some(kind) = kind { span { class: "syntax-{kind}", "{text}" } } else { "{text}" }
                                        }
                                        "\n"
                                    }
                                }
                            } }
                        }
                    }
                    if !script.calls.is_empty() {
                        ol { class: "codemode-calls", aria_label: "Tools the script called",
                            for call in script.calls.clone() {
                                li { class: if call.failed { "failed" } else { "" },
                                    span { class: if call.pending { "codemode-mark tool-spinner" } else { "codemode-mark" },
                                        aria_label: if call.failed { "Failed" } else if call.pending { "Running" } else { "Done" },
                                        if call.failed { CrossIcon {} } else if call.pending { LoaderIcon { size: 13 } } else { CheckIcon { size: 13 } }
                                    }
                                    span { class: "codemode-fn", "{call.name}" }
                                    span { class: "codemode-args", "{call.target}" }
                                    span { class: "codemode-time", {call.duration.clone().unwrap_or_default()} }
                                    if call.failed {
                                        if let Some(error) = call.error.clone() { p { class: "codemode-error", "{error}" } }
                                    }
                                }
                            }
                        }
                    }
                    if !script.output.is_empty() {
                        div { class: "codemode-output",
                            div { class: "codemode-output-head",
                                span { "Output" }
                                CopyButton { content: script.output.clone(), label: "Copy script output", copied_label: "Copied script output", class: "copy-button" }
                            }
                            pre { "{shown_output}" }
                            if output_lines > FOLD {
                                Button { class: "codemode-more", onclick: move |_| unfolded.set(!unfolded()),
                                    if unfolded() { "Show less" } else { "Show all {output_lines} lines" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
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

/// Colours a script by line: comments, strings, numbers, keywords and called names.
pub(super) fn highlight(code: &str) -> Vec<Vec<(Option<&'static str>, String)>> {
    let chars: Vec<char> = code.trim_end_matches('\n').chars().collect();
    let mut tokens: Vec<(Option<&'static str>, String)> = Vec::new();
    let mut i = 0;
    let take = |from: usize, to: usize| chars[from..to].iter().collect::<String>();
    let mut after_function = false;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        let kind = if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            Some("comment")
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            Some("comment")
        } else if matches!(c, '"' | '\'' | '`') {
            i += 1;
            while i < chars.len() && chars[i] != c && (c == '`' || chars[i] != '\n') {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i = (i + 1).min(chars.len());
            Some("string")
        } else if c.is_ascii_digit() {
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '.' | '_'))
            {
                i += 1;
            }
            Some("number")
        } else if c.is_alphabetic() || matches!(c, '_' | '$') {
            while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '$')) {
                i += 1;
            }
            let word = take(start, i);
            let member =
                start > 0 && chars[..start].iter().rev().find(|c| !c.is_whitespace()) == Some(&'.');
            let called = chars[i..].iter().find(|c| !c.is_whitespace()) == Some(&'(');
            if KEYWORDS.contains(&word.as_str()) {
                after_function = word == "function";
                tokens.push((Some("keyword"), word));
                continue;
            }
            let named = std::mem::take(&mut after_function);
            if named || (called && !member) {
                Some("function")
            } else {
                None
            }
        } else {
            i += 1;
            None
        };
        if !c.is_whitespace() && !(c.is_alphabetic() || matches!(c, '_' | '$')) {
            after_function = false;
        }
        let text = take(start, i);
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

#[component]
pub(super) fn LoaderIcon(#[props(default = 15)] size: u32) -> Element {
    rsx! { svg { width: "{size}", height: "{size}", view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
        path { d: "M21 12a9 9 0 1 1-6.219-8.56" }
    } }
}

#[component]
pub(super) fn ErrorIcon() -> Element {
    rsx! { svg { width: "15", height: "15", view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
        circle { cx: "12", cy: "12", r: "10" }
        path { d: "M12 8v4 M12 16h.01" }
    } }
}

#[component]
fn CodeIcon() -> Element {
    rsx! { svg { width: "15", height: "15", view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
        path { d: "m16 18 6-6-6-6 M8 6l-6 6 6 6" }
    } }
}

#[component]
pub(super) fn CheckIcon(#[props(default = 15)] size: u32) -> Element {
    rsx! { svg { width: "{size}", height: "{size}", view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
        path { d: "M20 6 9 17l-5-5" }
    } }
}

/// Lucide "check-check": a run of calls that all settled.
#[component]
pub(super) fn ChecksIcon() -> Element {
    rsx! { svg { width: "15", height: "15", view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
        path { d: "M18 6 7 17l-5-5 M22 10l-7.5 7.5L13 16" }
    } }
}

#[component]
fn CrossIcon() -> Element {
    rsx! { svg { width: "13", height: "13", view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
        path { d: "M18 6 6 18 M6 6l12 12" }
    } }
}

/// Down when open, right when closed.
#[component]
pub(super) fn ChevronIcon(open: bool) -> Element {
    rsx! { svg { width: "12", height: "12", view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
        path { d: if open { "m6 9 6 6 6-6" } else { "m9 18 6-6-6-6" } }
    } }
}

#[cfg(test)]
mod tests {
    use super::highlight;

    #[test]
    fn a_script_is_coloured_by_line() {
        let lines = highlight(
            "// read it\nconst source = await file.read(\"a.py\");\nreturn guard(source, 7);\n",
        );
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], vec![(Some("comment"), "// read it".to_owned())]);
        fn kinds<'a>(line: &'a [(Option<&'static str>, String)]) -> Vec<(&'static str, &'a str)> {
            line.iter()
                .filter_map(|(kind, text)| kind.map(|kind| (kind, text.as_str())))
                .collect()
        }
        assert_eq!(
            kinds(&lines[1]),
            [
                ("keyword", "const"),
                ("keyword", "await"),
                ("string", "\"a.py\"")
            ]
        );
        assert_eq!(
            kinds(&lines[2]),
            [
                ("keyword", "return"),
                ("function", "guard"),
                ("number", "7")
            ]
        );
        let text: String = lines[1].iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(text, "const source = await file.read(\"a.py\");");
    }

    #[test]
    fn a_template_string_spans_lines() {
        let lines = highlight("const a = `one\ntwo`;");
        assert_eq!(lines[1][0], (Some("string"), "two`".to_owned()));
    }
}
