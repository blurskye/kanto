//! Bot-only project tools. `project_list` names the bot's grants, `project_open`
//! confirms the project this run works in, and `project_diff` shows what a copy
//! changed. None of them starts, moves or copies anything by itself.
use super::{copies, grants};
use crate::projects::Projects;
use crate::storage::db::Database;
use anyhow::{bail, Result};
use kanto_contracts::bots::{Bot, GrantMode};
use std::path::Path;

/// Longest diff returned to the model; the rest is cut and marked.
const MAX_DIFF_BYTES: usize = 64 * 1024;

/// One granted project by its name. Names are the folder names projects show.
async fn named_grant(
    database: &Database,
    data_dir: &Path,
    user_id: &str,
    bot: &Bot,
    name: &str,
) -> Result<grants::GrantedRoot> {
    let wanted = name.trim();
    anyhow::ensure!(!wanted.is_empty(), "Name a project from project_list.");
    let principal = grants::principal_of(database, user_id).await?;
    let mut matches: Vec<grants::GrantedRoot> =
        grants::granted_roots(&Projects::new(database.clone()), &principal, bot, data_dir)
            .await?
            .into_iter()
            .filter(|root| root.name == wanted)
            .collect();
    match matches.len() {
        0 => bail!("This bot can't use {wanted}."),
        1 => Ok(matches.remove(0)),
        _ => bail!("More than one project is named {wanted}. Ask the owner to rename one."),
    }
}

/// The bot's grants: name, folder and whether it works live or in a copy.
pub async fn list(
    database: &Database,
    data_dir: &Path,
    user_id: &str,
    bot: &Bot,
) -> Result<String> {
    let principal = grants::principal_of(database, user_id).await?;
    let roots =
        grants::granted_roots(&Projects::new(database.clone()), &principal, bot, data_dir).await?;
    if roots.is_empty() {
        return Ok("This bot has no project access. The owner can grant projects to it.".into());
    }
    Ok(roots
        .iter()
        .map(|root| {
            format!(
                "- {} at {} ({})",
                root.name,
                root.path.display(),
                root.mode.label()
            )
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

/// Confirm the project this run works in. A run's project is chosen when it
/// starts, so this cannot switch to another one.
pub async fn open(
    database: &Database,
    data_dir: &Path,
    user_id: &str,
    bot: &Bot,
    name: &str,
    current_project: Option<&str>,
) -> Result<String> {
    let root = named_grant(database, data_dir, user_id, bot, name).await?;
    match current_project {
        Some(current) if current == root.project_id => Ok(format!(
            "Working in {} ({}). Files and commands use {}.",
            root.name,
            root.mode.label(),
            root.path.display()
        )),
        Some(_) => bail!(
            "This run already works in another project. Start a new run to use {}.",
            root.name
        ),
        None => bail!(
            "This run has no project. Start a run in {} to work there.",
            root.name
        ),
    }
}

/// What a worktree copy changed. Live projects work in place, and plain copies
/// have no history to compare with.
pub async fn diff(
    database: &Database,
    data_dir: &Path,
    user_id: &str,
    bot: &Bot,
    name: &str,
) -> Result<String> {
    let root = named_grant(database, data_dir, user_id, bot, name).await?;
    if root.mode == GrantMode::Live {
        return Ok("This project works in place, so there is no copy to diff.".into());
    }
    // Only the recorded copy, and only while it is still the folder recorded for it.
    let Some(path) = grants::verified_copy(database, &bot.id, &root.project_id).await? else {
        return Ok("This copy has not been made yet. Start a run in it first.".into());
    };
    if !copies::is_worktree(&path) {
        return Ok("Plain copies can't show a diff.".into());
    }
    let text = copies::diff(&path).await?;
    if text.trim().is_empty() {
        return Ok("No changes.".into());
    }
    Ok(capped(text))
}

fn capped(mut text: String) -> String {
    if text.len() > MAX_DIFF_BYTES {
        let mut end = MAX_DIFF_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n(diff cut short)");
    }
    text
}
