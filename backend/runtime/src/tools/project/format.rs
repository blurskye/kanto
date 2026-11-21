//! Formats files after an agent edit when "Format files after agent edits" is on in Editor &
//! terminal settings. The formatter reads the file on stdin and prints the result, so it never
//! writes the file itself. Running a project-selected formatter requires workspace write access;
//! the result replaces the file only if the file still holds the agent's
//! edit. A missing, slow or failing formatter leaves the edit as it is and says so in the result.
use super::*;
use std::{sync::Arc, time::Duration};

const PRETTIER: &[&str] = &[
    "js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "json", "css", "scss", "less", "html",
    "vue", "md", "yaml", "yml", "graphql",
];

/// The formatter for a file type, by extension.
fn formatter(path: &str) -> Option<&'static str> {
    let extension = std::path::Path::new(path).extension()?.to_str()?;
    match extension {
        "rs" => Some("rustfmt"),
        "py" | "pyi" => Some("black"),
        _ if PRETTIER.contains(&extension) => Some("prettier"),
        _ => None,
    }
}

/// Arguments that make each formatter read stdin and print the result.
fn arguments(program: &str, path: &str, edition: Option<&str>) -> Vec<String> {
    match program {
        "rustfmt" => {
            edition.map_or_else(Vec::new, |edition| vec!["--edition".into(), edition.into()])
        }
        "black" => vec![
            "-q".into(),
            "--stdin-filename".into(),
            path.into(),
            "-".into(),
        ],
        _ => vec!["--stdin-filepath".into(), path.into()],
    }
}

/// Read only configuration inside the authorized project, nearest directory first.
fn rust_edition(dir: &crate::projects::Directory, path: &str) -> anyhow::Result<Option<String>> {
    let parts = crate::projects::Directory::parts(path)?;
    let mut parent: std::path::PathBuf = parts[..parts.len().saturating_sub(1)].iter().collect();
    let mut package = None;
    let mut workspace = None;
    let mut config_checked = false;
    loop {
        if !config_checked {
            for name in [".rustfmt.toml", "rustfmt.toml"] {
                let config = parent.join(name);
                if let Some(text) = dir.read_optional(&config.to_string_lossy())? {
                    let config: toml::Value = toml::from_str(&text)?;
                    if let Some(edition) = config.get("edition").and_then(toml::Value::as_str) {
                        return Ok(Some(edition.to_owned()));
                    }
                    config_checked = true;
                    break;
                }
            }
        }
        if let Some(text) = dir.read_optional(&parent.join("Cargo.toml").to_string_lossy())? {
            let manifest: toml::Value = toml::from_str(&text)?;
            if package.is_none() {
                if let Some(found) = manifest.get("package") {
                    package = Some(
                        found
                            .get("edition")
                            .cloned()
                            .unwrap_or(toml::Value::String("2015".into())),
                    );
                }
            }
            if workspace.is_none() {
                workspace = manifest
                    .get("workspace")
                    .and_then(|v| v.get("package"))
                    .and_then(|v| v.get("edition"))
                    .and_then(toml::Value::as_str)
                    .map(str::to_owned);
            }
        }
        if !parent.pop() {
            break;
        }
    }
    match package {
        Some(toml::Value::String(edition)) => Ok(Some(edition)),
        Some(value) if value.get("workspace").and_then(toml::Value::as_bool) == Some(true) => {
            Ok(Some(workspace.ok_or_else(|| {
                anyhow::anyhow!("Workspace Rust edition is unavailable inside this project.")
            })?))
        }
        Some(_) => anyhow::bail!("Invalid package Rust edition."),
        None => Ok(None),
    }
}

fn switched_on(request: &AdmittedRunRequest) -> bool {
    request
        .configuration
        .as_ref()
        .is_some_and(|configuration| configuration.preferences.editor.format_after_edits)
}

/// Formats every file the edit changed and adds one line per file that was formatted or not.
pub(super) async fn after_edit(
    database: &Database,
    handles: &RuntimeHandles,
    request: &AdmittedRunRequest,
    chat_id: i64,
    run_id: &str,
    files: Vec<(String, String)>,
    mut result: ProjectToolResult,
) -> ProjectToolResult {
    if !switched_on(request) {
        return result;
    }
    let can_format = request
        .access_scope()
        .is_some_and(|scope| scope != kanto_contracts::runs::access::AccessScope::ReadOnly);
    let mut notes = Vec::new();
    // Use the published text, including files too large for a diff preview.
    for (path, expected) in files {
        let Some(program) = formatter(&path) else {
            continue;
        };
        if !can_format {
            notes.push(format!(
                "Not formatted {path}: formatting requires workspace write access."
            ));
            continue;
        }
        match format_file(
            database, handles, request, chat_id, run_id, &path, expected, program,
        )
        .await
        {
            Ok(Some(formatted)) => {
                if let Some(ProjectToolDetails::FileEdits { files, .. }) =
                    &mut result.project_details
                {
                    if let Some(file) = files.iter_mut().find(|file| file.path == path) {
                        file.after = formatted;
                    }
                }
                notes.push(format!("Formatted {path} with {program}."));
            }
            Ok(None) => {}
            Err(problem) => notes.push(format!("Not formatted {path}: {problem}")),
        }
    }
    if !notes.is_empty() {
        result.output = format!("{}\n\n{}", result.output, notes.join("\n"));
    }
    result
}

#[allow(clippy::too_many_arguments)]
async fn format_file(
    database: &Database,
    handles: &RuntimeHandles,
    request: &AdmittedRunRequest,
    chat_id: i64,
    run_id: &str,
    path: &str,
    before: String,
    program: &str,
) -> Result<Option<String>, String> {
    let read_path = path.to_owned();
    let expected = before.clone();
    let rust = program == "rustfmt";
    let (root, edition) = file_operation(move |dir| {
        anyhow::ensure!(
            dir.read_optional(&read_path)?.as_deref() == Some(expected.as_str()),
            "the file changed after the agent's edit."
        );
        let edition = if rust {
            rust_edition(dir, &read_path)?
        } else {
            None
        };
        Ok((dir.mutation_lease()?, edition))
    })
    .await
    .map_err(|error| format!("{error:#}"))?;
    if let Some(gate) = crate::tools::dispatch::current_effect_authority() {
        gate().await.map_err(|error| format!("{error:#}"))?;
    }
    let captured_database = database.clone();
    let admitted = request.clone();
    let captured_run = run_id.to_owned();
    let lifecycle = handles.lifecycle.clone();
    let inherited = crate::tools::dispatch::current_effect_authority();
    let authority: crate::projects::effect::LiveAuthority = Arc::new(move || {
        let database = captured_database.clone();
        let request = admitted.clone();
        let run = captured_run.clone();
        let lifecycle = lifecycle.clone();
        let inherited = inherited.clone();
        Box::pin(async move {
            anyhow::ensure!(
                !lifecycle.is_stopping(),
                "Runtime stopped before formatting."
            );
            crate::policy::access::require_bound(&database, &request, &run, chat_id).await?;
            if let Some(check) = inherited {
                check().await?;
            }
            Ok(())
        })
    });
    let formatted = run(
        program,
        path,
        edition.as_deref(),
        root,
        &before,
        handles,
        authority,
    )
    .await?;
    if formatted == before {
        return Ok(None);
    }
    let authority = crate::projects::lease::RunFileAuthority::capture(
        database, handles, request, chat_id, run_id,
    )
    .map_err(|error| format!("{error:#}"))?;
    let write_path = path.to_owned();
    let written = authority
        .mutate(move |dir| {
            // A change made while the formatter ran wins; the formatted text is dropped.
            if dir.read_optional(&write_path)?.as_deref() != Some(before.as_str()) {
                return Ok(None);
            }
            dir.write_locked(
                &write_path,
                &formatted,
                crate::projects::ExpectedFile::Content(&before),
            )?;
            Ok(Some(formatted))
        })
        .await;
    match written {
        Ok(Some(formatted)) => Ok(Some(formatted)),
        Ok(None) => Err(format!("the file changed while {program} ran.")),
        Err(error) => Err(format!("{error:#}")),
    }
}

/// Runs one formatter in the project folder with the file on stdin. The error is a short plain
/// reason: not installed, too slow, or the formatter's first error line.
async fn run(
    program: &str,
    path: &str,
    edition: Option<&str>,
    root: std::fs::File,
    content: &str,
    handles: &RuntimeHandles,
    authority: crate::projects::effect::LiveAuthority,
) -> Result<String, String> {
    use crate::execution::command;
    use kanto_contracts::tools::project::{CommandStatus, RunCommand};
    // Program is selected above, and every literal argument is shell-quoted.
    let args = arguments(program, path, edition)
        .into_iter()
        .map(|arg| format!("'{}'", arg.replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join(" ");
    let request = RunCommand {
        command: format!("exec {program} {args}"),
        cwd: ".".into(),
        timeout_seconds: Some(15),
        background: false,
        notify: None,
    };
    let live = authority.clone();
    let lifecycle = handles.lifecycle.clone();
    let cancelled = async move {
        loop {
            tokio::select! {
                biased;
                _ = lifecycle.wait_for_stop() => return Ok(()),
                result = live() => result?,
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };
    let result = command::run_authorized_with_input(
        &handles.lifecycle,
        root,
        &request,
        Some(content.as_bytes().to_vec()),
        authority,
        crate::execution::engine::host(),
        cancelled,
    )
    .await
    .map_err(|error| format!("{program} failed: {error}"))?;
    if !result.outcome.cleanup_confirmed
        || result.outcome.status != CommandStatus::Exited
        || result.outcome.exit_code != Some(0)
        || result.outcome.output_lossy
        || result.outcome.output_truncated
    {
        return Err(format!(
            "{program} did not finish with complete output ({:?}).",
            result.outcome.status
        ));
    }
    Ok(formatted_or_original(result.stdout, content))
}

/// Black can successfully exclude --stdin-filename without returning source.
/// No formatter may turn a nonempty edit into an empty file that way.
fn formatted_or_original(stdout: String, content: &str) -> String {
    if stdout.is_empty() && !content.is_empty() {
        content.to_owned()
    } else {
        stdout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatters_are_chosen_by_file_type() {
        assert_eq!(formatter("src/main.rs"), Some("rustfmt"));
        assert_eq!(formatter("app/view.tsx"), Some("prettier"));
        assert_eq!(formatter("tool.py"), Some("black"));
        assert_eq!(formatter("notes.txt"), None);
        assert_eq!(formatter("Makefile"), None);
    }

    #[test]
    fn successful_formatter_without_source_preserves_nonempty_input() {
        assert_eq!(formatted_or_original(String::new(), "x = 1\n"), "x = 1\n");
        assert_eq!(formatted_or_original(String::new(), ""), "");
        assert_eq!(formatted_or_original("y\n".into(), "x\n"), "y\n");
    }

    #[test]
    fn formatters_read_stdin() {
        assert_eq!(
            arguments("prettier", "a.js", None),
            ["--stdin-filepath", "a.js"]
        );
        assert_eq!(
            arguments("black", "a.py", None),
            ["-q", "--stdin-filename", "a.py", "-"]
        );
    }
}
