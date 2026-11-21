//! What a bot changed in its own copy of a project, and what the owner does
//! with it: list the changes, throw them away, or merge them into the project.
//! A worktree copy is compared with the point where it left the project, so
//! the bot's commits count too. A plain copy has no history, so it is compared
//! file by file with the project as it is now. Merge needs a worktree copy.
use super::{copies, grants};
use crate::identity::Principal;
use crate::projects::Projects;
use crate::storage::db::{queries, Database};
use anyhow::{bail, ensure, Context, Result};
use kanto_contracts::bots::{Bot, BotChange, BotChangeTarget, CopyMethod, GrantMode};
use kanto_contracts::projects::ProjectDirectory;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Changed files named in one change.
const LISTED_PATHS: usize = 6;
/// Largest file whose lines are counted; a bigger one counts as no lines.
const MAX_COUNTED_BYTES: u64 = 2 * 1024 * 1024;

/// Every copy of a bot of this user that differs from its project.
/// A copy that is missing or no longer the recorded folder shows nothing.
pub async fn list(database: &Database, principal: &Principal) -> Result<Vec<BotChange>> {
    Ok(list_with_revision(database, principal)
        .await?
        .into_iter()
        .map(|(change, _)| change)
        .collect())
}

pub(crate) async fn list_with_revision(
    database: &Database,
    principal: &Principal,
) -> Result<Vec<(BotChange, String)>> {
    let user = principal.user_id();
    let projects = Projects::new(database.clone());
    let mut found = Vec::new();
    for bot in queries::bots::list(database, user).await? {
        for (project, mode) in grants::reachable(&projects, principal, &bot).await? {
            if mode != GrantMode::Copy {
                continue;
            }
            let Ok(Some(copy)) = grants::verified_copy(database, &bot.id, &project.id).await else {
                continue;
            };
            let Ok(root) = projects.frozen_root(user, &project.id).await else {
                continue;
            };
            let Ok(Some(tally)) = tally_of(&copy, &root).await else {
                continue;
            };
            let chat_id =
                queries::bots::newest_project_chat(database, user, &bot.id, &project.id).await?;
            let worktree = copies::is_worktree(&copy);
            let mut revision = tally.revision;
            revision.update(serde_json::to_vec(&(&bot.id, &project.id))?);
            let mut revision_hex = String::with_capacity(64);
            for byte in revision.finalize() {
                write!(&mut revision_hex, "{byte:02x}").expect("writing to a string");
            }
            found.push((
                BotChange {
                    bot_id: bot.id.clone(),
                    project_id: project.id.clone(),
                    path: copy.to_string_lossy().into_owned(),
                    method: if worktree {
                        CopyMethod::Worktree
                    } else {
                        CopyMethod::PlainCopy
                    },
                    branch: if worktree {
                        branch_of(&copy).await.ok()
                    } else {
                        None
                    },
                    files: tally.files,
                    added: tally.added,
                    removed: tally.removed,
                    paths: tally.paths,
                    chat_id,
                    updated_at: tally.newest,
                },
                revision_hex,
            ));
        }
    }
    found.sort_by(|(a, _), (b, _)| b.updated_at.cmp(&a.updated_at));
    Ok(found)
}

/// Throw away everything the bot changed, so its copy matches the project again.
pub async fn discard(
    database: &Database,
    principal: &Principal,
    target: &BotChangeTarget,
) -> Result<()> {
    let found = open(database, principal, target).await?;
    let _quiet = copies::CREATION.lock().await;
    if copies::is_worktree(&found.copy) {
        let head = head_of(&found.root).await?;
        write_git(&found.copy, &["reset", "--hard", "-q", &head]).await?;
        write_git(&found.copy, &["clean", "-fdq"]).await?;
    } else {
        recopy(database, principal.user_id(), &found).await?;
    }
    database.signals().touch(principal.user_id());
    Ok(())
}

/// Land the bot's changes in the project as one merge commit.
/// Returns a plain sentence saying what was merged.
pub async fn merge(
    database: &Database,
    principal: &Principal,
    target: &BotChangeTarget,
) -> Result<String> {
    let found = open(database, principal, target).await?;
    ensure!(
        copies::is_worktree(&found.copy),
        "Merge needs a Git worktree copy."
    );
    let _quiet = copies::CREATION.lock().await;
    let (copy, root) = (&found.copy, &found.root);
    ensure!(
        copies::is_git_root(root).await,
        "Merge needs the project to be a Git checkout."
    );
    let project_branch = branch_of(root).await?;
    ensure!(
        project_branch != "HEAD",
        "Check out a branch in the project before merging."
    );
    ensure!(
        read_git(root, &["status", "--porcelain"])
            .await?
            .trim()
            .is_empty(),
        "The project has uncommitted changes. Commit or stash them, then merge."
    );
    let branch = branch_of(copy).await?;
    ensure!(
        branch != "HEAD",
        "This copy is not on a branch, so it can't be merged."
    );
    let Some(tally) = worktree_tally(copy, root).await? else {
        bail!("This copy has no changes to merge.");
    };
    let dirty = read_git(copy, &["status", "--porcelain"])
        .await?
        .lines()
        .count();
    if dirty > 0 {
        write_git(copy, &["add", "-A"]).await?;
        let message = format!("Bot {}: {dirty} files", found.bot.name);
        write_git(copy, &["commit", "-q", "--no-verify", "-m", &message]).await?;
    }
    let output = write_git_raw(root, &["merge", "--no-ff", "--no-edit", &branch]).await?;
    if !output.status.success() {
        let conflicts = read_git(root, &["diff", "--name-only", "--diff-filter=U"])
            .await
            .unwrap_or_default();
        let _ = write_git_raw(root, &["merge", "--abort"]).await;
        if conflicts.trim().is_empty() {
            bail!(
                "The merge didn't go through, and the project is unchanged. {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        bail!(
            "The merge has conflicts in {}. The project is unchanged and the bot's work is kept on its branch.",
            conflicts.lines().collect::<Vec<_>>().join(", ")
        );
    }
    // Bring the copy up to the project so the bot's next run starts from what was merged.
    if let Ok(head) = head_of(root).await {
        let _ = write_git(copy, &["merge", "--ff-only", "-q", &head]).await;
    }
    database.signals().touch(principal.user_id());
    Ok(format!(
        "Merged {} files from {} into {project_branch}.",
        tally.files, found.bot.name
    ))
}

/// A bot's copy of one project, checked against the grant and the recorded folder.
struct Found {
    bot: Bot,
    project: ProjectDirectory,
    copy: PathBuf,
    root: PathBuf,
}

async fn open(
    database: &Database,
    principal: &Principal,
    target: &BotChangeTarget,
) -> Result<Found> {
    let user = principal.user_id();
    let bot = queries::bots::by_id(database, user, &target.bot_id)
        .await?
        .context("This bot is not available.")?;
    let projects = Projects::new(database.clone());
    let (project, mode) =
        grants::find_grant(&projects, principal, &bot, &target.project_id).await?;
    ensure!(
        mode == GrantMode::Copy,
        "This bot works in {} directly, so it has no copy.",
        project.label
    );
    let copy = grants::verified_copy(database, &bot.id, &project.id)
        .await?
        .context("This bot has not made its copy yet.")?;
    ensure!(
        !queries::bots::has_active_run(database, &bot.id, &project.id).await?,
        "The bot is still working here. Try again when it finishes."
    );
    let root = projects.frozen_root(user, &project.id).await?;
    Ok(Found {
        bot,
        project,
        copy,
        root,
    })
}

/// The files a copy changed.
struct Tally {
    files: u32,
    added: u32,
    removed: u32,
    paths: Vec<String>,
    newest: i64,
    revision: Sha256,
}

impl Tally {
    fn new() -> Self {
        Self {
            files: 0,
            added: 0,
            removed: 0,
            paths: Vec::new(),
            newest: 0,
            revision: Sha256::new(),
        }
    }

    fn file(&mut self, path: &str, added: u32, removed: u32) {
        self.revision.update((path.len() as u64).to_le_bytes());
        self.revision.update(path.as_bytes());
        self.revision.update(added.to_le_bytes());
        self.revision.update(removed.to_le_bytes());
        self.files = self.files.saturating_add(1);
        self.added = self.added.saturating_add(added);
        self.removed = self.removed.saturating_add(removed);
        if self.paths.len() < LISTED_PATHS {
            self.paths.push(path.to_owned());
        }
    }

    fn touched(&mut self, path: &Path) {
        let metadata = std::fs::symlink_metadata(path).ok();
        let stamp = metadata
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok());
        self.revision.update([u8::from(metadata.is_some())]);
        if let Some(stamp) = stamp {
            self.revision.update(stamp.as_nanos().to_le_bytes());
            self.newest = self.newest.max(i64::try_from(stamp.as_secs()).unwrap_or(0));
        }
        if let Some(metadata) = metadata {
            self.revision.update(metadata.len().to_le_bytes());
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                self.revision.update(metadata.ctime().to_le_bytes());
                self.revision.update(metadata.ctime_nsec().to_le_bytes());
            }
        }
    }

    fn done(mut self, copy: &Path) -> Option<Self> {
        if self.files == 0 {
            return None;
        }
        if self.newest == 0 {
            self.touched(copy);
        }
        Some(self)
    }
}

async fn tally_of(copy: &Path, root: &Path) -> Result<Option<Tally>> {
    if copies::is_worktree(copy) {
        worktree_tally(copy, root).await
    } else {
        plain_tally(copy, root).await
    }
}

/// The worktree's files that differ from where it left the project: the bot's
/// commits, its uncommitted edits and the files it added.
async fn worktree_tally(copy: &Path, root: &Path) -> Result<Option<Tally>> {
    let project_head = head_of(root).await?;
    let base = read_git(copy, &["merge-base", "HEAD", &project_head])
        .await
        .map_or_else(|_| "HEAD".to_owned(), |text| text.trim().to_owned());
    let mut tally = Tally::new();
    let numbers = read_git(
        copy,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
            "--numstat",
            "-z",
            &base,
            "--",
        ],
    )
    .await?;
    for entry in numbers.split('\0').filter(|entry| !entry.is_empty()) {
        let mut columns = entry.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) =
            (columns.next(), columns.next(), columns.next())
        else {
            continue;
        };
        tally.file(path, count(added), count(removed));
        tally.touched(&copy.join(path));
    }
    let untracked = read_git(copy, &["ls-files", "-z", "--others", "--exclude-standard"]).await?;
    for path in untracked.split('\0').filter(|path| !path.is_empty()) {
        tally.file(path, lines_of(&copy.join(path)).await, 0);
        tally.touched(&copy.join(path));
    }
    let own_head = head_of(copy).await?;
    tally.revision.update(base.as_bytes());
    tally.revision.update(own_head.as_bytes());
    if tally.files > 0 && own_head != base {
        if let Some(seconds) = read_git(copy, &["log", "-1", "--format=%ct"])
            .await
            .ok()
            .and_then(|text| text.trim().parse::<i64>().ok())
        {
            tally.newest = tally.newest.max(seconds);
        }
    }
    Ok(tally.done(copy))
}

/// A plain copy has no history, so each file is compared with the project's now.
async fn plain_tally(copy: &Path, root: &Path) -> Result<Option<Tally>> {
    let rules = |side: &Path| {
        side.with_file_name(format!(
            "{}.rules-{}",
            side.file_name().unwrap_or_default().to_string_lossy(),
            uuid::Uuid::new_v4().simple()
        ))
    };
    let from_project: BTreeSet<PathBuf> = copies::listed_files(root, &rules(copy))
        .await?
        .into_iter()
        .collect();
    let from_copy: BTreeSet<PathBuf> = copies::listed_files(copy, &rules(copy))
        .await?
        .into_iter()
        .collect();
    let mut tally = Tally::new();
    for relative in from_project.union(&from_copy) {
        let (theirs, ours) = (root.join(relative), copy.join(relative));
        let name = relative.to_string_lossy();
        match (is_file(&theirs).await, is_file(&ours).await) {
            (true, true) => {
                if !same_bytes(&theirs, &ours).await {
                    let (added, removed) = line_changes(copy, &theirs, &ours).await;
                    tally.file(&name, added, removed);
                    tally.touched(&theirs);
                    tally.touched(&ours);
                }
            }
            (false, true) => {
                tally.file(&name, lines_of(&ours).await, 0);
                tally.touched(&ours);
            }
            (true, false) => {
                tally.file(&name, 0, lines_of(&theirs).await);
                tally.touched(&theirs);
            }
            (false, false) => {}
        }
    }
    Ok(tally.done(copy))
}

async fn is_file(path: &Path) -> bool {
    tokio::fs::symlink_metadata(path)
        .await
        .is_ok_and(|metadata| metadata.is_file())
}

async fn same_bytes(left: &Path, right: &Path) -> bool {
    let (Ok(a), Ok(b)) = (
        tokio::fs::metadata(left).await,
        tokio::fs::metadata(right).await,
    ) else {
        return false;
    };
    if a.len() != b.len() {
        return false;
    }
    match (tokio::fs::read(left).await, tokio::fs::read(right).await) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Added and removed lines between two files, from git's own counting.
async fn line_changes(dir: &Path, old: &Path, new: &Path) -> (u32, u32) {
    let (Some(old), Some(new)) = (old.to_str(), new.to_str()) else {
        return (0, 0);
    };
    // Exit code 1 only means the files differ.
    let Ok(output) = copies::git_raw(
        dir,
        &[
            "-c",
            "core.fsmonitor=false",
            "diff",
            "--no-index",
            "--no-ext-diff",
            "--no-textconv",
            "--numstat",
            "--",
            old,
            new,
        ],
    )
    .await
    else {
        return (0, 0);
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let mut columns = text.split('\t');
    let added = columns.next().map_or(0, count);
    let removed = columns.next().map_or(0, count);
    (added, removed)
}

/// A numstat column; a binary file shows `-` and counts no lines.
fn count(column: &str) -> u32 {
    column.trim().parse().unwrap_or(0)
}

/// Lines in a text file. A binary or very large file counts none.
async fn lines_of(path: &Path) -> u32 {
    let Ok(metadata) = tokio::fs::metadata(path).await else {
        return 0;
    };
    if !metadata.is_file() || metadata.len() > MAX_COUNTED_BYTES {
        return 0;
    }
    let Ok(bytes) = tokio::fs::read(path).await else {
        return 0;
    };
    if bytes.iter().take(8000).any(|byte| *byte == 0) {
        return 0;
    }
    let newlines = bytes.iter().filter(|byte| **byte == b'\n').count();
    let open_line = usize::from(bytes.last().is_some_and(|byte| *byte != b'\n'));
    u32::try_from(newlines + open_line).unwrap_or(u32::MAX)
}

/// Make the plain copy again from the project. The old folder is kept aside
/// until the new one is in place and recorded.
#[cfg(unix)]
async fn recopy(database: &Database, user: &str, found: &Found) -> Result<()> {
    let aside = PathBuf::from(format!("{}.discarded", found.copy.display()));
    let _ = tokio::fs::remove_dir_all(&aside).await;
    tokio::fs::rename(&found.copy, &aside).await?;
    let made = async {
        copies::plain_copy(&found.root, &found.copy).await?;
        let path = copies::utf8(&found.copy)?;
        let (device, inode) = crate::projects::Directory::identity(path)?;
        queries::bots::save_copy(
            database,
            user,
            &found.bot.id,
            &found.project.id,
            (path, device.as_str(), inode.as_str()),
        )
        .await
    }
    .await;
    if let Err(error) = made {
        let _ = tokio::fs::remove_dir_all(&found.copy).await;
        let _ = tokio::fs::rename(&aside, &found.copy).await;
        return Err(error);
    }
    let _ = tokio::fs::remove_dir_all(&aside).await;
    Ok(())
}

#[cfg(not(unix))]
async fn recopy(_database: &Database, _user: &str, _found: &Found) -> Result<()> {
    bail!("Bot copies are unavailable on this platform.")
}

async fn head_of(dir: &Path) -> Result<String> {
    Ok(read_git(dir, &["rev-parse", "HEAD"])
        .await?
        .trim()
        .to_owned())
}

/// The branch a folder has checked out, or `HEAD` when it has none.
async fn branch_of(dir: &Path) -> Result<String> {
    Ok(read_git(dir, &["rev-parse", "--abbrev-ref", "HEAD"])
        .await?
        .trim()
        .to_owned())
}

/// A read-only git call. Repository configuration can name programs, so the
/// file system monitor is off.
async fn read_git(dir: &Path, args: &[&str]) -> Result<String> {
    let mut full = vec!["-c", "core.fsmonitor=false"];
    full.extend_from_slice(args);
    copies::git(dir, &full).await
}

async fn write_git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = write_git_raw(dir, args).await?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A git call that changes files or history. Hooks and signing are off, and a
/// machine with no git identity still gets a name for the commits.
async fn write_git_raw(dir: &Path, args: &[&str]) -> Result<std::process::Output> {
    let mut full = vec![
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "commit.gpgsign=false",
    ];
    let named = read_git(dir, &["config", "user.email"])
        .await
        .is_ok_and(|email| !email.trim().is_empty());
    if !named {
        full.extend(["-c", "user.name=Kanto", "-c", "user.email=kanto@localhost"]);
    }
    full.extend_from_slice(args);
    copies::git_raw(dir, &full).await
}
