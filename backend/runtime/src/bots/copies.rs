//! A bot's copy of a project: a git worktree on the bot's own branch, or a plain
//! copy of every file that `.gitignore` leaves in. The owner's checkout changes
//! only by the worktree entry that `git worktree add` records.
use super::grants::copy_path;
use crate::storage::db::{queries, Database};
use anyhow::{bail, ensure, Context, Result};
use kanto_contracts::bots::{Bot, CopyMethod};
use kanto_contracts::projects::ProjectDirectory;
use std::path::{Path, PathBuf};

/// Copies are made one at a time, so two runs that start together cannot
/// publish the same folder twice or see each other's half-made copy.
pub(super) static CREATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The copy method for one project: its own setting, else the machine default.
pub async fn method_for(database: &Database, project_id: &str) -> Result<CopyMethod> {
    if let Some(key) = queries::projects::bot_copy_method(database, project_id).await? {
        return Ok(CopyMethod::from_key(&key));
    }
    Ok(queries::configuration::load_configuration(database)
        .await?
        .preferences
        .bots
        .copy_method)
}

/// Make the bot's copy of a project. The folder must not exist yet; the caller
/// records the copy's identity once this returns.
pub async fn create(
    database: &Database,
    data_dir: &Path,
    bot: &Bot,
    project: &ProjectDirectory,
) -> Result<PathBuf> {
    let path = copy_path(data_dir, &bot.id, &project.id);
    ensure!(
        !path.exists(),
        "A folder is already in the way of this bot's copy. Remove it and start again."
    );
    let source = Path::new(&project.path);
    let method = method_for(database, &project.id).await?;
    let use_worktree = method == CopyMethod::Worktree && is_git_root(source).await;
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    if use_worktree {
        add_worktree(source, &path, bot, project).await?;
    } else {
        plain_copy(source, &path).await?;
    }
    Ok(path)
}

/// A git worktree marks itself with a `.git` file. Plain copies have none.
pub fn is_worktree(path: &Path) -> bool {
    path.join(".git").is_file()
}

/// `git diff` for a worktree copy, followed by the files it adds. Repository
/// configuration can name programs (text conversion, fsmonitor); a read-only
/// run must never start them, so both are switched off here.
pub async fn diff(path: &Path) -> Result<String> {
    let mut text = git(
        path,
        &[
            "-c",
            "core.fsmonitor=false",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "HEAD",
        ],
    )
    .await?;
    let added = git(
        path,
        &[
            "-c",
            "core.fsmonitor=false",
            "ls-files",
            "-z",
            "--others",
            "--exclude-standard",
        ],
    )
    .await?;
    let names: Vec<&str> = added.split('\0').filter(|name| !name.is_empty()).collect();
    if !names.is_empty() {
        text.push_str("\nNew files:\n");
        for name in names {
            text.push_str(name);
            text.push('\n');
        }
    }
    Ok(text)
}

/// A git branch segment from a bot name: lowercase letters and digits, joined by dashes.
pub fn branch_segment(name: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| word.to_ascii_lowercase())
        .collect();
    if words.is_empty() {
        "bot".into()
    } else {
        words.join("-")
    }
}

/// The branch for one bot's copy of one project. The name keeps the bot's
/// readable name, and short ids keep two bots with one name, or two worktrees
/// of one repository, from sharing a branch that git refuses to check out twice.
pub fn branch_name(bot: &Bot, project: &ProjectDirectory) -> String {
    let bot_tag: String = bot.id.trim_start_matches("bot_").chars().take(8).collect();
    let project_tag: String = project.id.chars().take(8).collect();
    format!("bot/{}-{bot_tag}-{project_tag}", branch_segment(&bot.name))
}

/// True only for the top of a git checkout, not a folder inside one.
pub(super) async fn is_git_root(source: &Path) -> bool {
    git(source, &["rev-parse", "--show-prefix"])
        .await
        .is_ok_and(|prefix| prefix.trim().is_empty())
}

/// Add the bot's worktree from the project's HEAD, or reuse its branch when it exists.
async fn add_worktree(
    source: &Path,
    path: &Path,
    bot: &Bot,
    project: &ProjectDirectory,
) -> Result<()> {
    let target = utf8(path)?;
    let branch = branch_name(bot, project);
    let branch_ref = format!("refs/heads/{branch}");
    let exists = git(source, &["rev-parse", "--verify", "--quiet", &branch_ref])
        .await
        .is_ok();
    if exists {
        git(source, &["worktree", "add", target, &branch]).await?;
    } else {
        git(source, &["worktree", "add", "-b", &branch, target, "HEAD"]).await?;
    }
    Ok(())
}

/// Copy into a staging folder, then rename it into place, so an interrupted
/// copy never looks finished.
pub(super) async fn plain_copy(source: &Path, path: &Path) -> Result<()> {
    let staging = PathBuf::from(format!("{}.partial", path.display()));
    let rules = PathBuf::from(format!("{}.rules", path.display()));
    let _ = tokio::fs::remove_dir_all(&staging).await;
    tokio::fs::create_dir_all(&staging).await?;
    if let Err(error) = copy_listed(source, &staging, &rules).await {
        let _ = tokio::fs::remove_dir_all(&staging).await;
        return Err(error);
    }
    tokio::fs::rename(&staging, path).await?;
    Ok(())
}

async fn copy_listed(source: &Path, staging: &Path, rules: &Path) -> Result<()> {
    let root = tokio::fs::canonicalize(source).await?;
    for relative in listed_files(source, rules).await? {
        let from = source.join(&relative);
        let to = staging.join(&relative);
        // A folder inside the project that is a link out of it is never followed.
        let inside = match from.parent() {
            Some(parent) => tokio::fs::canonicalize(parent)
                .await
                .is_ok_and(|real| real.starts_with(&root)),
            None => false,
        };
        if !inside {
            continue;
        }
        // A tracked file deleted since the listing is simply not copied.
        let Ok(metadata) = tokio::fs::symlink_metadata(&from).await else {
            continue;
        };
        if let Some(parent) = to.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        if metadata.file_type().is_symlink() {
            // A link is copied only while it still points inside the project.
            let points_inside = tokio::fs::canonicalize(&from)
                .await
                .is_ok_and(|real| real.starts_with(&root));
            if points_inside {
                copy_symlink(&from, &to).await?;
            }
        } else if metadata.is_file() {
            tokio::fs::copy(&from, &to).await?;
        }
    }
    Ok(())
}

/// Relative paths git keeps for this folder: tracked files (including the files
/// of initialized submodules) plus untracked files that no ignore rule excludes.
/// Nothing in the folder is changed.
pub(super) async fn listed_files(source: &Path, rules: &Path) -> Result<Vec<PathBuf>> {
    let inside_repository = git(source, &["rev-parse", "--is-inside-work-tree"])
        .await
        .is_ok_and(|answer| answer.trim() == "true");
    let listing = if inside_repository {
        let tracked = git(
            source,
            &["ls-files", "-z", "--cached", "--recurse-submodules"],
        )
        .await?;
        let untracked = git(
            source,
            &["ls-files", "-z", "--others", "--exclude-standard"],
        )
        .await?;
        format!("{tracked}{untracked}")
    } else {
        // A folder outside git still gets git's ignore rules: an empty bare
        // repository reads the folder's own .gitignore files through --work-tree.
        let _ = tokio::fs::remove_dir_all(rules).await;
        let rules_dir = utf8(rules)?;
        git(source, &["init", "--bare", "-q", rules_dir]).await?;
        let listing = git(
            source,
            &[
                "--git-dir",
                rules_dir,
                "--work-tree",
                utf8(source)?,
                "ls-files",
                "-z",
                "--others",
                "--exclude-standard",
            ],
        )
        .await;
        let _ = tokio::fs::remove_dir_all(rules).await;
        listing?
    };
    Ok(listing
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(PathBuf::from)
        .collect())
}

#[cfg(unix)]
async fn copy_symlink(from: &Path, to: &Path) -> Result<()> {
    let target = tokio::fs::read_link(from).await?;
    std::os::unix::fs::symlink(target, to)?;
    Ok(())
}

#[cfg(not(unix))]
async fn copy_symlink(_from: &Path, _to: &Path) -> Result<()> {
    Ok(())
}

pub(super) fn utf8(path: &Path) -> Result<&str> {
    path.to_str().context("Bot copy paths must be UTF-8.")
}

/// Run git in `dir` and return stdout. A failure carries git's own message.
pub(super) async fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = git_raw(dir, args).await?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Run git in `dir` and return its whole output, whatever the exit code.
pub(super) async fn git_raw(dir: &Path, args: &[&str]) -> Result<std::process::Output> {
    tokio::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .await
        .context("Git is not available on this machine.")
}
