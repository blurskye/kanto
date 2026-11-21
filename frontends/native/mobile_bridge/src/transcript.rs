//! Rows for the chat screen: persisted messages, one run's live events, tool-call
//! groups and the diff that keeps streaming updates small. Meaning comes from
//! `kanto-frontend-shared`; this module only chooses each row's shape.

use crate::api::{
    ChatRow, FailedRunNotice, NoticeKind, PhoneQuestionStatus, PhoneUsageLimit, PromptKind,
    QuestionPrompt, RowAppend, RunOutcome, ScriptCall, ToolScript, ToolState,
};
use kanto_contracts::{
    conversations::{sessions::StoredMessage, transcript},
    runs::{
        questions::{PendingQuestion, QuestionKind, QuestionStatus},
        AgentEvent, RunStop, UsageLimitResume,
    },
};
use kanto_frontend_shared::{
    conversations::{
        ending::RunEnding,
        run_projection::{
            retry_activity, MessageChange, MessageRole, RunProjection, ToolCall, ToolStatus,
        },
        stored_tool::stored_tool_call,
    },
    tool_fold,
};
use std::collections::HashMap;

/// One message before tool calls are folded into groups.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Item {
    User {
        id: String,
        text: String,
        attachments: Vec<crate::api::AttachmentInfo>,
        steered: bool,
    },
    Assistant {
        id: String,
        text: String,
        streaming: bool,
        final_answer: bool,
    },
    Thinking {
        id: String,
        text: String,
        streaming: bool,
    },
    Tool {
        id: String,
        tool: ToolCall,
        has_result: bool,
    },
    Notice {
        id: String,
        text: String,
        kind: NoticeKind,
        failed_run: Option<FailedRunNotice>,
    },
    UsageLimit {
        id: String,
        limit: PhoneUsageLimit,
    },
    Question {
        id: String,
        question_id: String,
        run_id: String,
        prompts: Vec<QuestionPrompt>,
        status: PhoneQuestionStatus,
        answers: Vec<String>,
    },
}

impl Item {
    fn id(&self) -> &str {
        match self {
            Self::User { id, .. }
            | Self::Assistant { id, .. }
            | Self::Thinking { id, .. }
            | Self::Tool { id, .. }
            | Self::Notice { id, .. }
            | Self::UsageLimit { id, .. }
            | Self::Question { id, .. } => id,
        }
    }

    pub(crate) fn with_final_answer(mut self, value: bool) -> Self {
        if let Self::Assistant { final_answer, .. } = &mut self {
            *final_answer = value;
        }
        self
    }

    fn row(&self, in_group: bool, script_call: bool, script: Option<ToolScript>) -> ChatRow {
        match self {
            Self::User {
                id,
                text,
                attachments,
                steered,
            } => ChatRow::User {
                id: id.clone(),
                text: text.clone(),
                attachments: attachments.clone(),
                steered: *steered,
            },
            Self::Assistant {
                id,
                text,
                streaming,
                final_answer,
            } => ChatRow::Assistant {
                id: id.clone(),
                text: text.clone(),
                streaming: *streaming,
                final_answer: *final_answer,
            },
            Self::Thinking {
                id,
                text,
                streaming,
            } => ChatRow::Thinking {
                id: id.clone(),
                text: text.clone(),
                streaming: *streaming,
            },
            Self::Tool {
                id,
                tool,
                has_result,
            } => ChatRow::Tool {
                id: id.clone(),
                title: tool.title.clone(),
                target: tool.target.clone(),
                state: tool_state(tool.status),
                details: full_tool_details(tool),
                output: has_result.then(|| tool.details.clone()),
                files: tool_files(tool),
                duration_ms: tool.duration_ms,
                in_group,
                activity_pinned: Some(presentation(tool).is_some_and(|p| {
                    tool_fold::visible(&p)
                        || (p.kind == kanto_contracts::tools::ToolPresentationKind::Delegate
                            && !matches!(
                                tool.name.as_str(),
                                "subagent_message" | "subagent_stop" | "subagent_list"
                            ))
                })),
                script_call,
                script,
            },
            Self::Notice {
                id,
                text,
                kind,
                failed_run,
            } => ChatRow::Notice {
                id: id.clone(),
                text: text.clone(),
                kind: *kind,
                failed_run: failed_run.clone(),
            },
            Self::UsageLimit { id, limit } => ChatRow::UsageLimit {
                id: id.clone(),
                limit: limit.clone(),
            },
            Self::Question {
                id,
                question_id,
                run_id,
                prompts,
                status,
                answers,
            } => ChatRow::Question {
                id: id.clone(),
                question_id: question_id.clone(),
                run_id: run_id.clone(),
                prompts: prompts.clone(),
                status: *status,
                answers: answers.clone(),
            },
        }
    }
}

fn tool_files(tool: &ToolCall) -> Vec<crate::api::DiffFile> {
    use kanto_contracts::tools::{project::ProjectToolDetails, ToolPresentation};
    use kanto_frontend_shared::presentation::diffs::{line_diff, LineOp};
    let Some(presentation) = tool
        .presentation_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<ToolPresentation>(raw).ok())
    else {
        return Vec::new();
    };
    let mut files = Vec::new();
    if let Some(ProjectToolDetails::FileEdits { files: edits, .. }) = presentation.project_details {
        for file in edits {
            files.push((file.path, file.before, file.after));
        }
    } else if let Some(after) = presentation.after {
        files.push((
            tool.target.clone().unwrap_or_default(),
            presentation.before.unwrap_or_default(),
            after,
        ));
    }
    files
        .into_iter()
        .map(|(path, before, after)| {
            let newline_note = (before != after && before.ends_with('\n') != after.ends_with('\n'))
                .then(|| {
                    if after.ends_with('\n') {
                        "Added final newline"
                    } else {
                        "Removed final newline"
                    }
                    .to_owned()
                });
            let before = before.lines().map(str::to_owned).collect::<Vec<_>>();
            let after = after.lines().map(str::to_owned).collect::<Vec<_>>();
            let (mut old, mut new) = (1, 1);
            let lines = line_diff(&before, &after)
                .into_iter()
                .map(|op| {
                    let (old_line, new_line, kind, text) = match op {
                        LineOp::Context(text) => (Some(old), Some(new), "context", text),
                        LineOp::Remove(text) => (Some(old), None, "remove", text),
                        LineOp::Add(text) => (None, Some(new), "add", text),
                    };
                    if old_line.is_some() {
                        old += 1;
                    }
                    if new_line.is_some() {
                        new += 1;
                    }
                    crate::api::DiffLine {
                        old_line,
                        new_line,
                        kind: kind.into(),
                        text,
                    }
                })
                .collect();
            crate::api::DiffFile {
                path,
                lines,
                newline_note,
            }
        })
        .collect()
}

/// Flutter's expanded selectable text keeps the captured content as well as the acknowledgement.
fn full_tool_details(tool: &ToolCall) -> String {
    use kanto_contracts::tools::{project::ProjectToolDetails, ToolPresentation};
    let mut sections = vec![tool.details.clone()];
    if let Some(raw) = &tool.presentation_json {
        if let Ok(presentation) = serde_json::from_str::<ToolPresentation>(raw) {
            if let Some(before) = &presentation.before {
                sections.push(format!("Before:\n{before}"));
            }
            if let Some(after) = &presentation.after {
                sections.push(format!("After:\n{after}"));
            }
            if let Some(ProjectToolDetails::FileEdits { files, .. }) = &presentation.project_details
            {
                for file in files {
                    sections.push(format!(
                        "{}\nBefore:\n{}\nAfter:\n{}",
                        file.path, file.before, file.after
                    ));
                }
            }
        }
        // Include all fields, including new semantic pieces and sources, without truncation.
        let raw = serde_json::from_str::<serde_json::Value>(raw)
            .and_then(|value| serde_json::to_string_pretty(&value))
            .unwrap_or_else(|_| raw.clone());
        sections.push(format!("Raw presentation:\n{raw}"));
    }
    if !tool.arguments_json.is_empty() {
        sections.push(format!("Arguments:\n{}", tool.arguments_json));
    }
    sections.join("\n\n")
}

/// The server persists a plain error marker; its run inspection owns the typed state.
pub(crate) const USAGE_LIMIT_MARKER: &str = "Usage limit reached.";

pub(crate) fn usage_limit(
    run_id: String,
    state: UsageLimitResume,
    successor_run_id: Option<String>,
) -> PhoneUsageLimit {
    let RunStop::UsageLimit {
        provider,
        account_label,
        resets_at,
        ..
    } = state.stop;
    let resumed_account = state.resumed.map(|resumed| resumed.account_label);
    PhoneUsageLimit {
        run_id,
        provider: kanto_contracts::providers::inventory::find_provider(&provider)
            .map_or(provider.as_str(), |entry| entry.label)
            .to_owned(),
        resets_at,
        resume_at_reset: state.resume_at_reset,
        // Inspection stores the account label, not the continuation's trigger.
        resumed_at_reset: resumed_account.as_ref() == Some(&account_label),
        can_resume: resumed_account.is_none() && successor_run_id.is_none(),
        resumed_account,
        successor_run_id,
    }
}

/// A persisted message as a chat item. Attachment-only user turns stay visible.
pub(crate) fn stored_item(
    message: &StoredMessage,
    tool_call_id: Option<String>,
    failed_run: Option<transcript::FailedRunNotice>,
) -> Option<Item> {
    let id = format!("m:{}", message.id);
    let text = message.content.clone();
    let shown = !text.trim().is_empty();
    match message.role.as_str() {
        "tool" => {
            if let Some(question) = message
                .tool_presentation_json
                .as_deref()
                .and_then(|raw| {
                    serde_json::from_str::<kanto_contracts::tools::ToolPresentation>(raw).ok()
                })
                .and_then(|presentation| presentation.question)
            {
                return Some(question_item(&question));
            }
            // A tool keeps the provider call id, so a replayed copy of the same call
            // identifies the stored row instead of adding a second one.
            let id = match &tool_call_id {
                Some(call) => format!("tool:{call}"),
                None => format!("m:{}", message.id),
            };
            Some(Item::Tool {
                id,
                tool: stored_tool_call(message, tool_call_id),
                has_result: true,
            })
        }
        "compaction" => Some(Item::Notice {
            id,
            text: message
                .tool_title
                .clone()
                .unwrap_or_else(|| "Compaction summary".to_owned()),
            kind: NoticeKind::Compaction,
            failed_run: None,
        }),
        "error" => (shown || failed_run.is_some()).then_some(Item::Notice {
            id,
            text: if text == USAGE_LIMIT_MARKER {
                text
            } else {
                "Couldn't finish.".into()
            },
            kind: NoticeKind::Error,
            failed_run: failed_run.map(|notice| FailedRunNotice {
                run_id: notice.run_id,
                retry_allowed: notice.retry_allowed,
            }),
        }),
        "user" => (shown || !message.attachments.is_empty()).then(|| Item::User {
            id,
            text,
            steered: message.steered,
            attachments: message
                .attachments
                .iter()
                .map(|file| crate::api::AttachmentInfo {
                    id: file.id.clone(),
                    name: file.name.clone(),
                    content_type: file.content_type.clone(),
                    size: file.size,
                })
                .collect(),
        }),
        "thinking" => shown.then_some(Item::Thinking {
            id,
            text,
            streaming: false,
        }),
        _ => shown.then_some(Item::Assistant {
            id,
            text,
            streaming: false,
            final_answer: false,
        }),
    }
}

fn question_item(question: &PendingQuestion) -> Item {
    Item::Question {
        id: format!("q:{}", question.id),
        question_id: question.id.clone(),
        run_id: question.run_id.clone(),
        prompts: prompts(question),
        status: match question.status {
            QuestionStatus::Pending => PhoneQuestionStatus::Pending,
            QuestionStatus::Answered => PhoneQuestionStatus::Answered,
            QuestionStatus::Dismissed => PhoneQuestionStatus::Dismissed,
            QuestionStatus::Cancelled => PhoneQuestionStatus::Stopped,
        },
        answers: question
            .answers
            .iter()
            .flatten()
            .flatten()
            .cloned()
            .collect(),
    }
}

/// What the person is asked, as the app shows it.
pub(crate) fn prompts(question: &PendingQuestion) -> Vec<QuestionPrompt> {
    question
        .questions
        .iter()
        .map(|prompt| QuestionPrompt {
            text: prompt.question.clone(),
            header: prompt.header.clone(),
            kind: prompt_kind(prompt.kind),
            options: prompt
                .options
                .iter()
                .map(|option| option.label.clone())
                .collect(),
            multi_select: prompt.multi_select,
            allow_other: prompt.allow_other,
        })
        .collect()
}

fn prompt_kind(kind: QuestionKind) -> PromptKind {
    match kind {
        QuestionKind::Choice => PromptKind::Choice,
        QuestionKind::Text => PromptKind::Text,
        QuestionKind::Number => PromptKind::Number,
        QuestionKind::Checkbox => PromptKind::Checkbox,
    }
}

fn tool_state(status: ToolStatus) -> ToolState {
    match status {
        ToolStatus::Pending | ToolStatus::Running => ToolState::Running,
        ToolStatus::Succeeded => ToolState::Succeeded,
        ToolStatus::Failed => ToolState::Failed,
        ToolStatus::Interrupted => ToolState::Interrupted,
        ToolStatus::Cancelled => ToolState::Cancelled,
        ToolStatus::Unknown => ToolState::Unknown,
    }
}

fn presentation(tool: &ToolCall) -> Option<kanto_contracts::tools::ToolPresentation> {
    tool.presentation_json
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
}

fn is_exec(tool: &ToolCall) -> bool {
    tool.name == "exec"
}

fn tool_failed(status: ToolStatus) -> bool {
    matches!(
        status,
        ToolStatus::Failed | ToolStatus::Interrupted | ToolStatus::Cancelled | ToolStatus::Unknown
    )
}

/// Nested calls are numbered `{exec}:js:{n}` in the order the script made them.
fn call_index(id: &str) -> u64 {
    id.rsplit_once(":js:")
        .and_then(|(_, n)| n.parse().ok())
        .unwrap_or(u64::MAX)
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

/// The exec result's audit record: the script, what it returned and each call it made.
#[derive(Default, serde::Deserialize)]
struct Audit {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    model: serde_json::Value,
    #[serde(default)]
    calls: Vec<AuditCall>,
}

#[derive(serde::Deserialize)]
struct AuditCall {
    #[serde(default)]
    name: String,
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

/// What the Script view shows for one exec call. The recorded call rows come
/// first; the audit's own list stands in when they are not loaded.
fn script(tool: &ToolCall, recorded: &[&ToolCall], has_result: bool) -> ToolScript {
    let audit = serde_json::from_str::<Audit>(&tool.details).ok();
    let argument = |arguments: &serde_json::Value| {
        arguments
            .get("code")
            .and_then(serde_json::Value::as_str)
            // Long scripts are stored as "<N bytes>" in the presentation.
            .filter(|code| {
                !code
                    .strip_prefix('<')
                    .and_then(|code| code.strip_suffix(" bytes>"))
                    .is_some_and(|size| {
                        !size.is_empty() && size.bytes().all(|b| b.is_ascii_digit())
                    })
            })
            .map(str::to_owned)
    };
    let source = audit
        .as_ref()
        .and_then(|audit| audit.code.clone())
        .or_else(|| presentation(tool).and_then(|p| argument(&p.arguments)))
        .or_else(|| {
            serde_json::from_str::<serde_json::Value>(&tool.arguments_json)
                .ok()
                .and_then(|arguments| argument(&arguments))
        });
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
                duration_ms: call.duration_ms,
                error: (!call.ok)
                    .then(|| first_line(&call.output_preview))
                    .flatten(),
            })
            .collect()
    } else {
        recorded
            .iter()
            .map(|call| {
                let presentation = presentation(call);
                let failed = tool_failed(call.status);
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
                    failed,
                    pending: matches!(call.status, ToolStatus::Pending | ToolStatus::Running),
                    duration_ms: call
                        .duration_ms
                        .or_else(|| presentation.as_ref().and_then(|p| p.duration_ms)),
                    error: failed.then(|| first_line(&call.details)).flatten(),
                }
            })
            .collect()
    };
    ToolScript {
        code: source.clone().unwrap_or_default(),
        source,
        output: output.trim_end_matches('\n').to_owned(),
        result: has_result.then_some(output),
        calls,
        recorded: !recorded.is_empty(),
    }
}

/// Rows in display order. Every stretch of tool calls up to the next text gets a
/// header row for the Compressed view, even a single call, with its members after
/// it. Thinking does not end a stretch; a call that must stay on screen (a
/// question, a todo list, a document) does. A script counts as the calls it made.
pub(crate) fn fold_rows(items: &[Item]) -> Vec<ChatRow> {
    let tools: Vec<Option<&ToolCall>> = items
        .iter()
        .map(|item| match item {
            Item::Tool { tool, .. } => Some(tool),
            _ => None,
        })
        .collect();
    let execs: HashMap<&str, usize> = tools
        .iter()
        .enumerate()
        .filter_map(|(index, tool)| {
            (*tool)
                .filter(|tool| is_exec(tool))
                .map(|tool| (tool.id.as_str(), index))
        })
        .collect();
    // For each loaded script, the calls it made, in call order.
    let mut made: HashMap<usize, Vec<&ToolCall>> = HashMap::new();
    let mut script_call = vec![false; items.len()];
    for (index, tool) in tools.iter().enumerate() {
        let Some(tool) = *tool else { continue };
        let parent = presentation(tool).and_then(|p| p.parent_call_id);
        if let Some(&exec) = parent.as_deref().and_then(|id| execs.get(id)) {
            made.entry(exec).or_default().push(tool);
            script_call[index] = true;
        }
    }
    for calls in made.values_mut() {
        calls.sort_by_key(|call| call_index(&call.id));
    }
    let foldable = |index: usize, tool: &ToolCall| {
        !presentation(tool).is_some_and(|p| !p.bot_asks.is_empty())
            && (script_call[index]
                || execs.contains_key(tool.id.as_str())
                || tool_fold::call(tool).is_some_and(|call| !call.visible))
    };
    // Each stretch as the indexes of its tool calls.
    let mut stretches: Vec<Vec<usize>> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        match (item, tools[index]) {
            (Item::Thinking { .. }, _) => {}
            (_, Some(tool)) if foldable(index, tool) => open.push(index),
            _ => {
                if !open.is_empty() {
                    stretches.push(std::mem::take(&mut open));
                }
            }
        }
    }
    if !open.is_empty() {
        stretches.push(open);
    }
    let mut headers: HashMap<usize, ChatRow> = HashMap::new();
    let mut member = vec![false; items.len()];
    for stretch in &stretches {
        // The calls the person would count: a script with recorded calls stands
        // for them, so it is left out and they are counted instead.
        let leaves: Vec<&ToolCall> = stretch
            .iter()
            .filter(|index| !made.contains_key(*index))
            .filter_map(|index| tools[*index])
            .collect();
        let calls: Vec<_> = leaves
            .iter()
            .filter_map(|tool| tool_fold::call(tool))
            .collect();
        let first = stretch[0];
        headers.insert(
            first,
            ChatRow::ToolGroup {
                id: format!("group:{}", items[first].id()),
                summary: tool_fold::listing(&calls),
                failed: leaves
                    .iter()
                    .filter(|tool| {
                        matches!(
                            tool.status,
                            ToolStatus::Failed | ToolStatus::Interrupted | ToolStatus::Unknown
                        )
                    })
                    .count() as i64,
                count: stretch.len() as i64,
                running: leaves
                    .iter()
                    .any(|tool| matches!(tool.status, ToolStatus::Pending | ToolStatus::Running)),
            },
        );
        for index in stretch {
            member[*index] = true;
        }
    }
    let mut rows = Vec::with_capacity(items.len() + headers.len());
    for (index, item) in items.iter().enumerate() {
        if let Some(header) = headers.remove(&index) {
            rows.push(header);
        }
        let script = match item {
            Item::Tool {
                tool, has_result, ..
            } if is_exec(tool) => Some(script(
                tool,
                made.get(&index).map(Vec::as_slice).unwrap_or(&[]),
                *has_result,
            )),
            _ => None,
        };
        rows.push(item.row(member[index], script_call[index], script));
    }
    rows
}

/// One run's events as chat items, in the order they arrived.
pub(crate) struct LiveRun {
    run_id: String,
    projection: RunProjection,
    retry: Option<ChatRow>,
    entries: Vec<Entry>,
    questions: HashMap<String, PendingQuestion>,
    answer_candidate: Option<usize>,
    final_answer: Option<usize>,
}

enum Entry {
    /// Index into the projection's messages.
    Message(usize),
    Question(String),
    Notice(Item),
}

impl LiveRun {
    pub(crate) fn new(run_id: String, chat_id: i64) -> Self {
        Self {
            run_id,
            projection: RunProjection::new(chat_id),
            retry: None,
            entries: Vec::new(),
            questions: HashMap::new(),
            answer_candidate: None,
            final_answer: None,
        }
    }

    /// Questions still open when a watch starts. Their events may sit before the
    /// replay point, so the snapshot's copies are the source.
    pub(crate) fn seed_questions(&mut self, questions: &[PendingQuestion]) {
        for question in questions {
            self.upsert_question(question.clone());
        }
    }

    fn upsert_question(&mut self, question: PendingQuestion) {
        if !self.questions.contains_key(&question.id) {
            self.entries.push(Entry::Question(question.id.clone()));
        }
        self.questions.insert(question.id.clone(), question);
    }

    /// Applies one event. Returns the outcome when the run settled durably.
    pub(crate) fn apply(&mut self, event: &AgentEvent) -> Option<RunOutcome> {
        // Questions have their own rows, not a second projected tool card.
        if let AgentEvent::QuestionUpdated { question } = event {
            self.answer_candidate = None;
            self.upsert_question(question.clone());
            return None;
        }
        let update = self.projection.apply(event);
        match event {
            AgentEvent::RetryScheduled {
                turn,
                delay_ms,
                attempt,
                max,
                ..
            } => {
                self.retry = retry_activity(event).map(|_| ChatRow::Retry {
                    id: format!("run:{}:retry:{turn}:{attempt}", self.run_id),
                    delay_ms: u32::try_from(*delay_ms).unwrap_or(u32::MAX),
                    attempt: *attempt,
                    max: *max,
                });
            }
            _ if update.activity_changed || update.ending.is_some() => self.retry = None,
            _ => {}
        }
        match event {
            AgentEvent::TurnStarted { .. }
            | AgentEvent::AssistantDelta { .. }
            | AgentEvent::ThinkingDelta { .. }
            | AgentEvent::ThinkingPromotedToAnswer
            | AgentEvent::ToolStarted { .. }
            | AgentEvent::ToolResult { .. } => self.answer_candidate = None,
            AgentEvent::AssistantMessageCompleted => {
                self.answer_candidate = update.messages.iter().find_map(|change| match change {
                    MessageChange::Completed(index)
                        if self.projection.messages[*index].role == MessageRole::Assistant =>
                    {
                        Some(*index)
                    }
                    _ => None,
                });
            }
            _ => {}
        }
        for change in &update.messages {
            // The shared projection adds a plain assistant message for a typed
            // stop. Use a single actionable notice instead of showing both.
            if self.projection.stop.is_some() && update.ending.is_some() {
                break;
            }
            if let MessageChange::Added { index, .. } = change {
                self.entries.push(Entry::Message(*index));
            }
        }
        let ending = update.ending.filter(|ending| ending.is_durable())?;
        let outcome = match ending {
            RunEnding::Completed => {
                self.final_answer = self.answer_candidate;
                RunOutcome::Completed
            }
            RunEnding::Cancelled => RunOutcome::Cancelled,
            RunEnding::Interrupted => RunOutcome::Interrupted,
            RunEnding::Failed | RunEnding::Disconnected => RunOutcome::Failed,
        };
        if let Some(notice) = self.ending_notice(outcome) {
            self.entries.push(Entry::Notice(notice));
        }
        Some(outcome)
    }

    fn ending_notice(&self, outcome: RunOutcome) -> Option<Item> {
        let id = format!("run:{}:end", self.run_id);
        let (text, kind) = match outcome {
            RunOutcome::Completed => return None,
            RunOutcome::Cancelled => ("Stopped.".to_owned(), NoticeKind::Stopped),
            RunOutcome::Interrupted => ("The run was interrupted.".to_owned(), NoticeKind::Error),
            RunOutcome::Failed => {
                self.projection.terminal_message.as_ref()?;
                if let Some(stop) = &self.projection.stop {
                    return Some(Item::UsageLimit {
                        id,
                        limit: usage_limit(
                            self.run_id.clone(),
                            UsageLimitResume {
                                stop: stop.clone(),
                                resume_at_reset: false,
                                resumed: None,
                            },
                            None,
                        ),
                    });
                }
                ("Couldn't finish.".into(), NoticeKind::Error)
            }
        };
        Some(Item::Notice {
            id,
            text,
            kind,
            failed_run: None,
        })
    }

    pub(crate) fn rows(&self) -> Vec<ChatRow> {
        let items: Vec<Item> = self
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Message(index) => self.message_item(*index),
                Entry::Question(id) => self.questions.get(id).map(question_item),
                Entry::Notice(item) => Some(item.clone()),
            })
            .collect();
        let mut rows = fold_rows(&items);
        rows.extend(self.retry.clone());
        rows
    }

    fn message_item(&self, index: usize) -> Option<Item> {
        let message = self.projection.messages.get(index)?;
        let id = format!("run:{}:{index}", self.run_id);
        let shown = !message.content.trim().is_empty();
        match message.role {
            MessageRole::Tool => message
                .tool
                .as_ref()
                .filter(|tool| {
                    !self
                        .questions
                        .values()
                        .any(|question| question.tool_call_id == tool.id)
                })
                .map(|tool| Item::Tool {
                    id: format!("tool:{}", tool.id),
                    tool: tool.clone(),
                    has_result: message.persisted,
                }),
            MessageRole::Assistant => shown.then(|| Item::Assistant {
                id,
                text: message.content.clone(),
                streaming: message.streaming,
                final_answer: self.final_answer == Some(index),
            }),
            MessageRole::Thinking => shown.then(|| Item::Thinking {
                id,
                text: message.content.clone(),
                streaming: message.streaming,
            }),
        }
    }
}

/// What the watcher has already sent, so each batch sends only the difference.
#[derive(Default)]
pub(crate) struct Emitted {
    order: Vec<String>,
    rows: Vec<ChatRow>,
}

/// The parts of one update: a new order when it changed, rows that are new or
/// changed, and text appended to rows that already exist.
pub(crate) type Changes = (Option<Vec<String>>, Vec<ChatRow>, Vec<RowAppend>);

impl Emitted {
    pub(crate) fn diff(&mut self, rows: Vec<ChatRow>) -> Changes {
        let order: Vec<String> = rows.iter().map(|row| row_id(row).to_owned()).collect();
        let mut changed = Vec::new();
        let mut appends = Vec::new();
        {
            let previous: HashMap<&str, &ChatRow> =
                self.rows.iter().map(|row| (row_id(row), row)).collect();
            for row in &rows {
                match previous.get(row_id(row)) {
                    Some(old) if *old == row => {}
                    Some(old) => match appended_text(old, row) {
                        Some(text) => appends.push(RowAppend {
                            id: row_id(row).to_owned(),
                            text: text.to_owned(),
                        }),
                        None => changed.push(row.clone()),
                    },
                    None => changed.push(row.clone()),
                }
            }
        }
        let order_changed = order != self.order;
        self.order = order.clone();
        self.rows = rows;
        (order_changed.then_some(order), changed, appends)
    }
}

fn row_id(row: &ChatRow) -> &str {
    match row {
        ChatRow::User { id, .. }
        | ChatRow::Assistant { id, .. }
        | ChatRow::Thinking { id, .. }
        | ChatRow::ToolGroup { id, .. }
        | ChatRow::Tool { id, .. }
        | ChatRow::Notice { id, .. }
        | ChatRow::UsageLimit { id, .. }
        | ChatRow::Retry { id, .. }
        | ChatRow::Question { id, .. } => id,
    }
}

/// The text a streaming row gained since it was last sent, when that is all that changed.
fn appended_text<'a>(old: &ChatRow, new: &'a ChatRow) -> Option<&'a str> {
    match (old, new) {
        (
            ChatRow::Assistant {
                text: before,
                streaming: was,
                final_answer: was_final,
                ..
            },
            ChatRow::Assistant {
                text: after,
                streaming: now,
                final_answer: is_final,
                ..
            },
        ) if was == now && was_final == is_final => (after.len() > before.len()
            && after.starts_with(before.as_str()))
        .then(|| &after[before.len()..]),
        (
            ChatRow::Thinking {
                text: before,
                streaming: was,
                ..
            },
            ChatRow::Thinking {
                text: after,
                streaming: now,
                ..
            },
        ) if was == now => (after.len() > before.len() && after.starts_with(before.as_str()))
            .then(|| &after[before.len()..]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_persons_rate_limit_retry_disappears_when_the_turn_restarts() {
        use kanto_contracts::providers::ProviderFailureReason;

        let mut live = LiveRun::new("run".into(), 1);
        let retry = |user_started| AgentEvent::RetryScheduled {
            turn: 1,
            attempt: 2,
            max: 3,
            delay_ms: 3000,
            reason: ProviderFailureReason::RateLimit,
            user_started,
        };
        live.apply(&retry(false));
        assert!(live.rows().is_empty());
        live.apply(&retry(true));
        assert!(matches!(
            live.rows().as_slice(),
            [ChatRow::Retry {
                delay_ms: 3000,
                attempt: 2,
                max: 3,
                ..
            }]
        ));
        live.apply(&AgentEvent::TurnStarted {
            turn: 1,
            attempt: 2,
        });
        assert!(live.rows().is_empty());
    }

    fn stored(id: i64, role: &str, content: &str) -> StoredMessage {
        StoredMessage {
            steered: false,
            bot_id: None,
            attachments: Vec::new(),
            id,
            chat_id: 1,
            role: role.to_owned(),
            content: content.to_owned(),
            tool_name: None,
            tool_title: None,
            tool_target: None,
            tool_success: None,
            tool_presentation_json: None,
            provider_payload_json: None,
        }
    }

    fn tool(id: &str) -> Item {
        Item::Tool {
            has_result: true,
            id: format!("tool:{id}"),
            tool: ToolCall {
                id: id.to_owned(),
                name: "file_read".to_owned(),
                title: "Read file".to_owned(),
                target: Some("notes.md".to_owned()),
                presentation_json: None,
                arguments_json: String::new(),
                details: "contents".to_owned(),
                success: true,
                status: ToolStatus::Succeeded,
                duration_ms: None,
            },
        }
    }

    #[test]
    fn expanded_tools_keep_captured_changes_plans_and_raw_fields() {
        let mut item = tool("write");
        let Item::Tool { tool, .. } = &mut item else {
            unreachable!()
        };
        let mut presentation = kanto_contracts::tools::ToolPresentation::default();
        presentation.before = Some("old\ncontent".into());
        presentation.after = Some("new\ncontent".into());
        presentation.arguments = serde_json::json!({"path":"notes.md"});
        tool.presentation_json = Some(serde_json::to_string(&presentation).unwrap());
        let ChatRow::Tool { details, files, .. } = item.row(false, false, None) else {
            unreachable!()
        };
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "notes.md");
        assert_eq!(
            files[0]
                .lines
                .iter()
                .map(|line| line.kind.as_str())
                .collect::<Vec<_>>(),
            ["remove", "add", "context"]
        );
        assert_eq!(files[0].lines[0].old_line, Some(1));
        assert_eq!(files[0].lines[0].new_line, None);
        assert_eq!(files[0].lines[1].new_line, Some(1));
        assert_eq!(files[0].lines[2].new_line, Some(2));
        assert!(details.contains("Before:\nold\ncontent"));
        assert!(details.contains("After:\nnew\ncontent"));
        assert!(details.contains("Raw presentation:"));
        assert!(details.contains("notes.md"));
        let Item::Tool { tool, .. } = &mut item else {
            unreachable!()
        };
        presentation.after = Some("# Plan\n\nComplete plan body".into());
        tool.presentation_json = Some(serde_json::to_string(&presentation).unwrap());
        let ChatRow::Tool { details, .. } = item.row(false, false, None) else {
            unreachable!()
        };
        assert!(details.contains("# Plan\n\nComplete plan body"));
    }

    #[test]
    fn tool_rows_carry_the_runtime_duration() {
        let mut item = tool("timed");
        let Item::Tool { tool, .. } = &mut item else {
            unreachable!("the helper builds a tool item");
        };
        tool.duration_ms = Some(20);
        assert!(matches!(
            item.row(false, false, None),
            ChatRow::Tool {
                duration_ms: Some(20),
                ..
            }
        ));
    }

    /// A read call with a presentation, so it folds like a real one.
    fn read(id: &str) -> Item {
        let mut item = tool(id);
        let Item::Tool { tool, .. } = &mut item else {
            unreachable!()
        };
        let presentation = kanto_contracts::tools::ToolPresentation {
            kind: kanto_contracts::tools::ToolPresentationKind::Read,
            ..Default::default()
        };
        tool.presentation_json = Some(serde_json::to_string(&presentation).unwrap());
        tool.target = Some(format!("{id}.md"));
        item
    }

    fn text(id: &str) -> Item {
        Item::Assistant {
            id: id.into(),
            text: "Done".into(),
            streaming: false,
            final_answer: false,
        }
    }

    #[test]
    fn every_stretch_of_tool_calls_gets_one_run_row_even_a_single_call() {
        let items = vec![
            read("a"),
            Item::Thinking {
                id: "t:1".into(),
                text: "Next".into(),
                streaming: false,
            },
            read("b"),
            text("m:9"),
            read("c"),
        ];
        let rows = fold_rows(&items);
        assert_eq!(rows.len(), 7);
        assert!(matches!(
            &rows[0],
            ChatRow::ToolGroup { id, count: 2, summary, running: false, .. }
                if id == "group:tool:a" && summary == "Read 2 files"
        ));
        assert!(matches!(&rows[1], ChatRow::Tool { in_group: true, .. }));
        assert!(matches!(&rows[2], ChatRow::Thinking { .. }));
        assert!(matches!(&rows[3], ChatRow::Tool { in_group: true, .. }));
        assert!(matches!(&rows[4], ChatRow::Assistant { .. }));
        assert!(matches!(
            &rows[5],
            ChatRow::ToolGroup { id, count: 1, .. } if id == "group:tool:c"
        ));
        assert!(matches!(&rows[6], ChatRow::Tool { in_group: true, .. }));
    }

    #[test]
    fn a_call_that_stays_on_screen_ends_the_stretch_and_stays_plain() {
        // No presentation: the call is unknown and stays visible.
        let rows = fold_rows(&[read("a"), tool("b"), read("c")]);
        assert_eq!(rows.len(), 5);
        assert!(matches!(&rows[0], ChatRow::ToolGroup { count: 1, .. }));
        assert!(matches!(
            &rows[2],
            ChatRow::Tool {
                in_group: false,
                ..
            }
        ));
        assert!(matches!(&rows[3], ChatRow::ToolGroup { count: 1, .. }));
    }

    fn exec(id: &str, details: &str) -> Item {
        let mut item = tool(id);
        let Item::Tool { tool, .. } = &mut item else {
            unreachable!()
        };
        tool.name = "exec".into();
        tool.details = details.into();
        item
    }

    fn inner(exec: &str, n: u32, method: &str, status: ToolStatus) -> Item {
        let mut item = read(&format!("{exec}:js:{n}"));
        let Item::Tool { tool, .. } = &mut item else {
            unreachable!()
        };
        let mut presentation: kanto_contracts::tools::ToolPresentation =
            serde_json::from_str(tool.presentation_json.as_deref().unwrap()).unwrap();
        presentation.parent_call_id = Some(exec.into());
        presentation.script_method = Some(method.into());
        presentation.target = Some("notes.md".into());
        tool.presentation_json = Some(serde_json::to_string(&presentation).unwrap());
        tool.status = status;
        tool.details = "no such file\nmore".into();
        item
    }

    #[test]
    fn a_script_counts_as_its_calls_and_carries_them_for_its_card() {
        let audit =
            r#"{"code":"await file.read(\"notes.md\")","model":{"text":"4 pass\n"},"calls":[]}"#;
        let items = vec![
            exec("x", audit),
            inner("x", 2, "file.read", ToolStatus::Failed),
            inner("x", 1, "file.read", ToolStatus::Succeeded),
        ];
        let rows = fold_rows(&items);
        assert_eq!(rows.len(), 4);
        assert!(matches!(
            &rows[0],
            ChatRow::ToolGroup { count: 3, failed: 1, summary, .. } if summary == "Read 2 files"
        ));
        let ChatRow::Tool {
            script: Some(script),
            script_call: false,
            ..
        } = &rows[1]
        else {
            panic!("the exec row carries its script")
        };
        assert!(script.recorded);
        assert_eq!(script.code, "await file.read(\"notes.md\")");
        assert_eq!(script.output, "4 pass");
        assert_eq!(
            script
                .calls
                .iter()
                .map(|call| (call.name.as_str(), call.failed, call.error.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("file.read", false, None),
                ("file.read", true, Some("no such file"))
            ]
        );
        assert!(matches!(
            &rows[2],
            ChatRow::Tool {
                script_call: true,
                ..
            }
        ));
    }

    #[test]
    fn copy_fields_keep_exact_result_and_source() {
        let audit = r#"{"code":"  return 1;\r\n","model":{"text":"雪 \n\n"},"calls":[]}"#;
        let mut item = exec("x", audit);
        let Item::Tool { tool, .. } = &mut item else {
            unreachable!()
        };
        tool.arguments_json = r#"{"debug":true}"#.into();
        let rows = fold_rows(&[item]);
        let ChatRow::Tool {
            output,
            details,
            script: Some(script),
            ..
        } = &rows[1]
        else {
            panic!("expected script tool row");
        };
        assert_eq!(output.as_deref(), Some(audit));
        assert!(details.contains("Arguments:"));
        assert_eq!(script.source.as_deref(), Some("  return 1;\r\n"));
        assert_eq!(script.result.as_deref(), Some("雪 \n\n"));
    }

    #[test]
    fn a_script_without_loaded_calls_lists_them_from_its_audit() {
        let audit = r#"{"code":"x()","model":{"error":"boom"},"calls":[{"name":"shell_execute","method":"shell.execute","target":"bun test","ok":false,"duration_ms":40,"output_preview":"\nexit 1"}]}"#;
        let rows = fold_rows(&[exec("x", audit)]);
        let ChatRow::Tool {
            script: Some(script),
            ..
        } = &rows[1]
        else {
            panic!("the exec row carries its script")
        };
        assert!(!script.recorded);
        assert_eq!(script.output, "boom");
        assert_eq!(
            script.calls,
            [ScriptCall {
                name: "shell.execute".into(),
                target: "bun test".into(),
                failed: true,
                pending: false,
                duration_ms: Some(40),
                error: Some("exit 1".into()),
            }]
        );
    }

    #[test]
    fn persisted_user_attachments_survive_reload_including_file_only_turns() {
        let mut message = stored(7, "user", "");
        assert!(stored_item(&message, None, None).is_none());
        message
            .attachments
            .push(kanto_contracts::attachments::StoredAttachment {
                id: "image-1".into(),
                name: "研究.png".into(),
                content_type: "image/png".into(),
                size: 42,
            });
        for text in ["", "Look at this"] {
            message.content = text.into();
            let row = stored_item(&message, None, None)
                .unwrap()
                .row(false, false, None);
            let ChatRow::User {
                id,
                text: actual,
                attachments,
                ..
            } = row
            else {
                panic!("expected a user message");
            };
            assert_eq!(id, "m:7");
            assert_eq!(actual, text);
            assert_eq!(
                attachments,
                vec![crate::api::AttachmentInfo {
                    id: "image-1".into(),
                    name: "研究.png".into(),
                    content_type: "image/png".into(),
                    size: 42,
                }]
            );
        }
    }

    #[test]
    fn a_limit_stop_emits_one_typed_row_only_for_an_interactive_run() {
        let stop = RunStop::UsageLimit {
            provider: "openai".into(),
            account_id: "primary".into(),
            account_label: "Primary".into(),
            model: "model".into(),
            resets_at: Some(123),
        };
        let event = |user_started| AgentEvent::RunFailed {
            message: String::new(),
            stop: Some(stop.clone()),
            user_started,
        };
        let mut live = LiveRun::new("run".into(), 7);
        assert_eq!(live.apply(&event(true)), Some(RunOutcome::Failed));
        assert!(
            matches!(live.rows().as_slice(), [ChatRow::UsageLimit { limit, .. }]
            if limit.run_id == "run" && limit.resets_at == Some(123) && limit.can_resume)
        );
        let mut background = LiveRun::new("background".into(), 7);
        background.apply(&event(false));
        assert!(background.rows().is_empty());
    }

    #[test]
    fn failed_turns_have_quiet_copy_and_no_provider_detail() {
        let mut live = LiveRun::new("run".into(), 7);
        live.apply(&AgentEvent::RunFailed {
            message: "provider error".into(),
            stop: None,
            user_started: true,
        });
        let stored = stored_item(&stored(1, "error", "provider error"), None, None)
            .unwrap()
            .row(false, false, None);
        for row in [live.rows().remove(0), stored] {
            assert!(
                matches!(row, ChatRow::Notice { text, kind: NoticeKind::Error, .. }
                if text == "Couldn't finish.")
            );
        }
    }

    #[test]
    fn empty_text_turns_are_not_rows() {
        assert!(stored_item(&stored(3, "assistant", "  \n"), None, None).is_none());
        assert!(stored_item(&stored(4, "assistant", "Hi"), None, None).is_some());
    }

    #[test]
    fn saved_error_rows_keep_the_failed_run_and_retry_eligibility() {
        let message = stored(42, "error", "Failed.");
        for retry_allowed in [false, true] {
            let item = stored_item(
                &message,
                None,
                Some(transcript::FailedRunNotice {
                    run_id: "failed-run".into(),
                    retry_allowed,
                }),
            )
            .unwrap();
            assert_eq!(
                fold_rows(&[item]),
                vec![ChatRow::Notice {
                    id: "m:42".into(),
                    text: "Couldn't finish.".into(),
                    kind: NoticeKind::Error,
                    failed_run: Some(FailedRunNotice {
                        run_id: "failed-run".into(),
                        retry_allowed,
                    }),
                }]
            );
        }
    }

    #[test]
    fn growing_text_is_sent_as_an_append_after_the_first_full_row() {
        let row = |text: &str| ChatRow::Assistant {
            id: "run:r:0".into(),
            text: text.into(),
            streaming: true,
            final_answer: false,
        };
        let mut emitted = Emitted::default();
        let (order, changed, appends) = emitted.diff(vec![row("He")]);
        assert_eq!(order, Some(vec!["run:r:0".to_owned()]));
        assert_eq!(changed, vec![row("He")]);
        assert!(appends.is_empty());

        let (order, changed, appends) = emitted.diff(vec![row("Hello")]);
        assert_eq!(order, None);
        assert!(changed.is_empty());
        assert_eq!(
            appends,
            vec![RowAppend {
                id: "run:r:0".into(),
                text: "llo".into()
            }]
        );
    }

    #[test]
    fn a_pending_question_is_a_row_until_it_is_answered() {
        let question = PendingQuestion {
            id: "question-1".into(),
            chat_id: 1,
            run_id: "run-1".into(),
            tool_call_id: "call-1".into(),
            questions: Vec::new(),
            created_at: 1,
            answers: None,
            answered_at: None,
            status: QuestionStatus::Pending,
        };
        let row = question_item(&question).row(false, false, None);
        assert!(matches!(
            row,
            ChatRow::Question { ref question_id, status: PhoneQuestionStatus::Pending, .. } if question_id == "question-1"
        ));
        let mut live = LiveRun::new("run-1".into(), 1);
        live.seed_questions(&[question.clone()]);
        assert_eq!(live.rows(), vec![row]);
        let mut cancelled = question;
        cancelled.status = QuestionStatus::Cancelled;
        live.apply(&AgentEvent::QuestionUpdated {
            question: cancelled,
        });
        assert!(matches!(
            live.rows().as_slice(),
            [ChatRow::Question {
                status: PhoneQuestionStatus::Stopped,
                ..
            }]
        ));
    }
}
