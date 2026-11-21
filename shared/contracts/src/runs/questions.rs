//! Questions addressed to the person who owns a chat. Answers follow question order.
//! The `ask_user` tool, and the interactive `show` pieces (choices and forms), all
//! become a list of these.
use serde::{Deserialize, Serialize};

pub const MAX_QUESTIONS: usize = 8;
pub const MAX_OPTIONS: usize = 8;
const MAX_ANSWER_BYTES: usize = 16384;
const MAX_TYPED_CHARS: usize = 500;
const MAX_LABEL_CHARS: usize = 160;

pub(super) fn validate_options<'a>(
    options: impl Iterator<Item = &'a str>,
) -> Result<(), &'static str> {
    let mut labels = std::collections::BTreeSet::new();
    for label in options {
        if label.trim().is_empty() || label.chars().count() > MAX_LABEL_CHARS {
            return Err("Every option needs a label of 1–160 characters.");
        }
        if !labels.insert(label) {
            return Err("Option labels must be unique.");
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// How a question is answered: pick options, type text, type a number or tick a box.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QuestionKind {
    #[default]
    Choice,
    Text,
    Number,
    /// Answered "yes" or "no".
    Checkbox,
}

fn allow_other_default() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub question: String,
    #[serde(default)]
    pub header: Option<String>,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    #[serde(default)]
    pub multi_select: bool,
    #[serde(default)]
    pub kind: QuestionKind,
    /// A choice question the person may also answer in their own words.
    #[serde(default = "allow_other_default")]
    pub allow_other: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AskUser {
    pub questions: Vec<Question>,
}

impl AskUser {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !(1..=MAX_QUESTIONS).contains(&self.questions.len()) {
            return Err("Provide between one and eight questions.");
        }
        for q in &self.questions {
            let options_fit = match q.kind {
                QuestionKind::Choice => (2..=MAX_OPTIONS).contains(&q.options.len()),
                _ => q.options.is_empty(),
            };
            validate_options(q.options.iter().map(|o| o.label.as_str()))?;
            if q.question.trim().is_empty()
                || q.question.chars().count() > 2000
                || q.options.iter().any(|o| {
                    o.description
                        .as_ref()
                        .is_some_and(|d| d.chars().count() > 2000)
                })
                || q.header.as_ref().is_some_and(|h| h.chars().count() > 12)
                || !options_fit
            {
                return Err("Each question needs text, two to eight labelled options (none for text, number and checkbox), and a header of at most 12 characters.");
            }
        }
        Ok(())
    }

    /// `ask_user` offers choices only, with at most four questions and four options each.
    pub fn validate_for_ask_user(&self) -> Result<(), &'static str> {
        if self.questions.len() > 4
            || self
                .questions
                .iter()
                .any(|q| q.kind != QuestionKind::Choice || q.options.len() > 4)
        {
            return Err("Provide one to four questions, each with two to four options.");
        }
        self.validate()
    }

    pub fn validate_answers(&self, answers: &[Vec<String>]) -> Result<(), &'static str> {
        const INVALID: &str = "Answer every question; single-choice questions accept one answer, numbers must be numbers, and options without a typed answer must be picked from the list.";
        if answers.len() != self.questions.len()
            || !self
                .questions
                .iter()
                .zip(answers)
                .all(|(q, a)| answer_fits(q, a))
        {
            return Err(INVALID);
        }
        Ok(())
    }
    pub fn format_answers(&self, answers: &[Vec<String>]) -> String {
        self.questions
            .iter()
            .zip(answers)
            .map(|(q, a)| {
                // JSON arrays preserve selections and keep multiline answers on one line.
                format!(
                    "{} = {}",
                    serde_json::to_string(&q.question).unwrap(),
                    serde_json::to_string(a).unwrap()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn answer_fits(q: &Question, a: &[String]) -> bool {
    if a.is_empty()
        || a.iter()
            .any(|s| s.trim().is_empty() || s.len() > MAX_ANSWER_BYTES)
    {
        return false;
    }
    match q.kind {
        QuestionKind::Choice => {
            (q.multi_select || a.len() == 1)
                && a.len() <= q.options.len() + usize::from(q.allow_other)
                && (q.allow_other || a.iter().all(|s| q.options.iter().any(|o| &o.label == s)))
        }
        // Typed fields are short, so a form and its answers stay within one stored row.
        QuestionKind::Text => a.len() == 1 && a[0].chars().count() <= MAX_TYPED_CHARS,
        QuestionKind::Number => {
            a.len() == 1 && a[0].len() <= 64 && a[0].trim().parse::<f64>().is_ok_and(f64::is_finite)
        }
        QuestionKind::Checkbox => a.len() == 1 && matches!(a[0].as_str(), "yes" | "no"),
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QuestionStatus {
    Pending,
    Answered,
    Dismissed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingQuestion {
    pub id: String,
    pub chat_id: i64,
    pub run_id: String,
    pub tool_call_id: String,
    pub questions: Vec<Question>,
    pub created_at: i64,
    pub answers: Option<Vec<Vec<String>>>,
    pub answered_at: Option<i64>,
    pub status: QuestionStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AnswerQuestion {
    pub question_id: String,
    pub answers: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DismissQuestion {
    pub run_id: String,
    pub question_id: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum QuestionDismissConflict {
    QuestionNotPending,
}

#[cfg(test)]
mod tests;
