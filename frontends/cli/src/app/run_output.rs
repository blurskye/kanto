//! Consume run events and render human progress or JSON output.

use crate::{connection::Session, render::ToolDisplay};
use kanto_contracts::runs::questions::{
    AnswerQuestion, AskUser, PendingQuestion, Question, QuestionKind, QuestionStatus,
};
use kanto_frontend_shared::conversations::{
    ending::RunEnding,
    run_projection::{ChildStatus, RunProgress, RunProjection},
};
use std::io::{IsTerminal, Read, Write};

/// `answers` is where a pending question is answered; None means there is no terminal,
/// so a pending question stops the command with instructions instead.
pub(super) async fn consume_run(
    session: &Session,
    run_id: &str,
    chat_id: i64,
    json: bool,
    mut answers: Option<Answers<'_>>,
    output: &mut impl Write,
    error: &mut impl Write,
) -> anyhow::Result<()> {
    if json {
        serde_json::to_writer(
            &mut *output,
            &serde_json::json!({"version":1,"type":"run_attached","run_id":run_id,"chat_id":chat_id}),
        )?;
        writeln!(output)?;
    } else {
        writeln!(error, "kanto: run {run_id} · chat {chat_id}")?;
    }
    let mut stream = session
        .subscribe_run(run_id, 0)
        .await
        .into_current(session)?;
    let mut projection = RunProjection::new(chat_id);
    let mut cancellation_requested = false;
    loop {
        // A framed transport read must stay alive across Ctrl-C: it may already
        // have consumed part of the next frame when the signal arrives.
        let next = stream.next();
        tokio::pin!(next);
        let item = loop {
            tokio::select! {
                item = &mut next => break item,
                signal = tokio::signal::ctrl_c(), if !cancellation_requested => {
                    signal?;
                    match session.cancel_run(run_id).await.into_current(session) {
                        Ok(()) => { cancellation_requested = true; writeln!(error, "kanto: stopping…")?; }
                        Err(e) => writeln!(error, "kanto: could not stop yet: {e}")?,
                    }
                }
            }
        };
        let Some(envelope) = item.into_current(session)? else {
            break;
        };
        let update = projection.apply(&envelope.event);
        if json {
            serde_json::to_writer(
                &mut *output,
                &serde_json::json!({"version":1,"type":"run_event","run_id":run_id,"sequence":envelope.sequence,"event":envelope.event}),
            )?;
            writeln!(output)?;
            output.flush()?;
        } else {
            print_progress(error, &projection, update.progress.as_ref())?;
        }
        if let kanto_contracts::runs::AgentEvent::QuestionUpdated { question } = &envelope.event {
            if question.status == QuestionStatus::Pending
                && still_waiting(session, run_id, &question.id).await
            {
                let asked = match answers.as_mut() {
                    Some(source) => {
                        answer_or_stop(session, run_id, chat_id, question, source, error).await?
                    }
                    None => {
                        print_question(error, question)?;
                        anyhow::bail!("{}", waiting_message(run_id, chat_id));
                    }
                };
                if matches!(asked, Asked::Interrupted) && !cancellation_requested {
                    // Ctrl-C while the question waited stops the run, as it does while the
                    // run streams.
                    match session.cancel_run(run_id).await.into_current(session) {
                        Ok(()) => {
                            cancellation_requested = true;
                            writeln!(error, "kanto: stopping…")?;
                        }
                        Err(failure) => writeln!(error, "kanto: could not stop yet: {failure}")?,
                    }
                }
            }
        }
        // The durable terminal fact is authoritative. A later transport EOF or
        // missing cosmetic Done cannot turn a completed run into a failure.
        if update.ending.is_some() {
            break;
        }
    }
    finish_run(&projection)?;
    let answer = projection.latest_answer();
    if !json && !answer.trim().is_empty() {
        let answer = for_terminal_output(answer);
        write!(output, "{answer}")?;
        if !answer.ends_with('\n') {
            writeln!(output)?;
        }
    }
    Ok(())
}
fn print_question(error: &mut impl Write, pending: &PendingQuestion) -> anyhow::Result<()> {
    writeln!(error, "kanto: waiting for your answer")?;
    for question in &pending.questions {
        writeln!(error, "{}", one_line(&question.question, usize::MAX))?;
        for (index, option) in question.options.iter().enumerate() {
            let label = one_line(&option.label, usize::MAX);
            match option
                .description
                .as_deref()
                .map(|text| one_line(text, usize::MAX))
            {
                Some(description) if !description.is_empty() => {
                    writeln!(error, "  {}) {label} · {description}", index + 1)?
                }
                _ => writeln!(error, "  {}) {label}", index + 1)?,
            }
        }
        if question.kind == QuestionKind::Choice && question.allow_other {
            writeln!(error, "  or type your own answer")?;
        }
    }
    error.flush()?;
    Ok(())
}

/// Whether this run still waits on this question, read from the run itself rather than
/// from the chat's latest active run. A question replayed from before it was answered,
/// or a run that has finished, must not stop the command. A failed read keeps the
/// question open, so the person is never silently skipped.
async fn still_waiting(session: &Session, run_id: &str, question_id: &str) -> bool {
    match session.run_snapshot(run_id).await.into_current(session) {
        Ok(run) => run
            .pending_questions
            .iter()
            .any(|pending| pending.id == question_id),
        Err(_) => true,
    }
}

/// Where a question's answers come from. The person's terminal is read on a thread of its
/// own, so Ctrl-C still reaches the run while a question waits for a line.
pub(super) enum Answers<'a> {
    Terminal,
    /// Typed answers from a reader the caller holds, such as scripted input and tests.
    #[allow(dead_code)]
    Reader(&'a mut dyn Read),
}

/// The next line for a question.
enum Next {
    Line(TypedLine),
    End,
    Interrupted,
}

impl Answers<'_> {
    async fn next_line(&mut self) -> anyhow::Result<Next> {
        match self {
            Answers::Reader(input) => Ok(read_line(&mut **input)?.map_or(Next::End, Next::Line)),
            Answers::Terminal => {
                let (sender, receiver) = tokio::sync::oneshot::channel();
                // A thread of its own: a read that waits for the person must not hold the
                // runtime, and Ctrl-C must still be heard while it waits.
                std::thread::spawn(move || {
                    let _ = sender.send(read_line(&mut std::io::stdin()));
                });
                tokio::select! {
                    line = receiver => match line {
                        Ok(read) => Ok(read?.map_or(Next::End, Next::Line)),
                        Err(_) => Ok(Next::End),
                    },
                    signal = tokio::signal::ctrl_c() => {
                        signal?;
                        Ok(Next::Interrupted)
                    }
                }
            }
        }
    }
}

/// What came of asking one question at the terminal.
enum Asked {
    Answered,
    Interrupted,
}

/// The typed answers to one question, or how the wait for them ended.
enum Typed {
    Answer(AnswerQuestion),
    Ended,
    Interrupted,
}

fn waiting_message(run_id: &str, chat_id: i64) -> String {
    format!(
        "Run {run_id} is waiting for your answer, not stopped. Open `kanto tui`, select chat {chat_id}, and answer there, or run `kanto resume --chat {chat_id}` in a terminal to answer here."
    )
}

/// Asks at the terminal and sends the answer. When input ends before an answer, the
/// command stops and says how to answer; the run keeps waiting.
async fn answer_or_stop(
    session: &Session,
    run_id: &str,
    chat_id: i64,
    question: &PendingQuestion,
    source: &mut Answers<'_>,
    error: &mut impl Write,
) -> anyhow::Result<Asked> {
    print_question(error, question)?;
    let answer = match read_answer(source, error, question).await? {
        Typed::Answer(answer) => answer,
        Typed::Ended => anyhow::bail!("{}", waiting_message(run_id, chat_id)),
        Typed::Interrupted => return Ok(Asked::Interrupted),
    };
    session
        .connection()
        .answer_question(answer)
        .await
        .map_err(|failure| {
            anyhow::anyhow!(
                "Couldn't send your answer ({failure}). The run is still waiting; run `kanto resume --chat {chat_id}` to answer again."
            )
        })?;
    writeln!(error, "kanto: answer sent")?;
    Ok(Asked::Answered)
}

/// One typed answer per question, asked again until each one is valid.
async fn read_answer(
    source: &mut Answers<'_>,
    error: &mut impl Write,
    pending: &PendingQuestion,
) -> anyhow::Result<Typed> {
    let mut answers = Vec::new();
    for question in &pending.questions {
        let single = AskUser {
            questions: vec![question.clone()],
        };
        loop {
            writeln!(error, "{}", answer_hint(question))?;
            write!(error, "> ")?;
            error.flush()?;
            let line = match source.next_line().await? {
                Next::Line(TypedLine::Text(line)) => line,
                Next::Line(TypedLine::Overlong) => {
                    writeln!(error, "That answer is too long. Try again.")?;
                    continue;
                }
                Next::End => return Ok(Typed::Ended),
                Next::Interrupted => return Ok(Typed::Interrupted),
            };
            match parse_answer(question, line.trim()) {
                Some(answer)
                    if single
                        .validate_answers(std::slice::from_ref(&answer))
                        .is_ok() =>
                {
                    answers.push(answer);
                    break;
                }
                _ => writeln!(error, "That isn't one of the choices. Try again.")?,
            }
        }
    }
    Ok(Typed::Answer(AnswerQuestion {
        question_id: pending.id.clone(),
        answers,
    }))
}

fn answer_hint(question: &Question) -> &'static str {
    match question.kind {
        QuestionKind::Choice if question.multi_select => {
            "Enter the numbers of your choices, separated by commas."
        }
        QuestionKind::Choice if question.allow_other => "Enter a number, or type your own answer.",
        QuestionKind::Choice => "Enter a number.",
        QuestionKind::Text => "Type your answer.",
        QuestionKind::Number => "Type a number.",
        QuestionKind::Checkbox => "Answer yes or no.",
    }
}

/// What one typed line answers, or None when it does not answer this question.
fn parse_answer(question: &Question, line: &str) -> Option<Vec<String>> {
    if line.is_empty() {
        return None;
    }
    match question.kind {
        QuestionKind::Choice => {
            let labels: Option<Vec<String>> = line
                .split(',')
                .map(|part| {
                    let number: usize = part.trim().parse().ok()?;
                    let option = question.options.get(number.checked_sub(1)?)?;
                    Some(option.label.clone())
                })
                .collect();
            match labels {
                Some(labels) if question.multi_select || labels.len() == 1 => Some(labels),
                None if question.allow_other => Some(vec![line.to_owned()]),
                _ => None,
            }
        }
        QuestionKind::Checkbox => match line.to_ascii_lowercase().as_str() {
            "y" | "yes" => Some(vec!["yes".to_owned()]),
            "n" | "no" => Some(vec!["no".to_owned()]),
            _ => None,
        },
        QuestionKind::Text | QuestionKind::Number => Some(vec![line.to_owned()]),
    }
}

/// What one terminal line holds: its text, or more text than an answer can be.
enum TypedLine {
    Text(String),
    Overlong,
}

/// One line without its line ending; None once the input has ended. A line past the
/// limit is read to its end and reported as overlong. It is never cut down to a prefix,
/// because a prefix can be a different, valid-looking answer.
fn read_line<R: Read + ?Sized>(input: &mut R) -> anyhow::Result<Option<TypedLine>> {
    const LIMIT: usize = 4096;
    let mut line = Vec::new();
    let mut overlong = false;
    let mut byte = [0u8; 1];
    loop {
        if input.read(&mut byte)? == 0 {
            if line.is_empty() && !overlong {
                return Ok(None);
            }
            break;
        }
        if byte[0] == b'\n' {
            break;
        }
        if line.len() < LIMIT {
            line.push(byte[0]);
        } else {
            overlong = true;
        }
    }
    if overlong {
        return Ok(Some(TypedLine::Overlong));
    }
    Ok(Some(TypedLine::Text(
        String::from_utf8_lossy(&line)
            .trim_end_matches('\r')
            .to_owned(),
    )))
}
fn finish_run(projection: &RunProjection) -> anyhow::Result<()> {
    if let Some(message) = &projection.error {
        anyhow::bail!("{}", terminal_safe(message));
    }
    if let Some(message) = &projection.terminal_message {
        anyhow::bail!("{}", terminal_safe(message));
    }
    anyhow::ensure!(
        projection.ending == Some(RunEnding::Completed),
        "Lost the run's updates before it finished. Check the run before retrying."
    );
    Ok(())
}
fn print_progress(
    error: &mut impl Write,
    run: &RunProjection,
    progress: Option<&RunProgress>,
) -> anyhow::Result<()> {
    match progress {
        Some(RunProgress::ToolStarted(index) | RunProgress::ToolResult(index)) => {
            let tool = ToolDisplay::projected(run.messages[*index].tool.as_ref().unwrap());
            writeln!(
                error,
                "{} {}",
                tool.state.symbol(),
                one_line(&tool.title(), usize::MAX)
            )?;
        }
        Some(RunProgress::Retry(activity)) => writeln!(error, "{activity}")?,
        Some(RunProgress::Child(index)) => {
            let child = &run.children[*index];
            let name = terminal_safe(&child.agent_name);
            match child.status {
                ChildStatus::Working => {
                    let label = run.activity.as_deref().unwrap_or(&name);
                    writeln!(error, "↗ {}", terminal_safe(label))?
                }
                ChildStatus::Progress(_) => {
                    writeln!(error, "  {name} · {}", one_line(&child.detail, 160))?
                }
                ChildStatus::Completed { ok } => writeln!(
                    error,
                    "{} {name} · {}",
                    if ok { "✓" } else { "×" },
                    one_line(&child.detail, 160)
                )?,
            }
        }
        None => {}
    }
    Ok(())
}
/// Text written to stdout. Redirected output keeps its exact bytes; a terminal gets
/// no escape sequences that could rewrite the screen or set the clipboard.
pub(super) fn for_terminal_output(text: String) -> String {
    if std::io::stdout().is_terminal() {
        terminal_safe(&text)
    } else {
        text
    }
}
/// Model and tool text can carry escape sequences that rewrite the terminal or
/// set the clipboard. Only line breaks and tabs survive.
fn terminal_safe(value: &str) -> String {
    value
        .chars()
        .filter(|c| matches!(c, '\n' | '\t') || !c.is_control())
        .collect()
}
pub(super) fn one_line(value: &str, max_chars: usize) -> String {
    let value = terminal_safe(value)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = value.chars();
    let result = chars.by_ref().take(max_chars).collect::<String>();
    if chars.next().is_some() {
        format!("{result}…")
    } else {
        result
    }
}

#[cfg(test)]
mod tests;
