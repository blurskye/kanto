//! CLI entry point, prompt options and terminal inspection exports.

mod dispatch;
mod goal;
mod machines;
pub(crate) mod original;
mod prompt;
mod resets;
mod run_output;
mod saved_output;
mod workflows;

#[cfg(test)]
mod tests;

use run_output::consume_run;
pub(crate) use saved_output::*;

use kanto_contracts::providers::ThinkingVariant;
use std::io::{Read, Write};

/// The line a failed command prints. A refused sign-in names the command that fixes it.
pub fn failure_message(error: &anyhow::Error) -> String {
    if let Some(kanto_client::connection::ClientError::Unauthorized) = error.downcast_ref() {
        return "Not signed in to Kanto. Run `kanto login USERNAME`, then try again.".into();
    }
    format!("error: {error}")
}

pub async fn run<I, R, W>(args: I, input: R, output: W) -> anyhow::Result<()>
where
    I: IntoIterator<Item = String>,
    R: Read,
    W: Write,
{
    dispatch::run_with_io(args, input, output, std::io::stderr()).await
}

struct PromptOptions {
    files: Vec<kanto_platform::native_files::SelectedFile>,
    prompt: String,
    chat_id: i64,
    agent: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    account: Option<String>,
    thinking: Option<ThinkingVariant>,
    access: Option<kanto_contracts::runs::access::AccessScope>,
    codemode: kanto_contracts::configuration::Codemode,
    json: bool,
}

struct StartedPrompt {
    run_id: String,
    chat_id: i64,
    json: bool,
}

fn parse_thinking(value: &str) -> anyhow::Result<ThinkingVariant> {
    if value.eq_ignore_ascii_case("default") {
        return Ok(ThinkingVariant::Default);
    }
    ThinkingVariant::from_wire(value).ok_or_else(|| anyhow::anyhow!("Unknown thinking level '{value}'. Use default, none, minimal, low, medium, high, xhigh, or max."))
}
