//! Installing, updating, moving, copying and removing skill folders. Nothing
//! here runs a skill: files are only copied, and a git source is only cloned.
use super::files::Root;
use super::{valid_name, Locations, SOURCE_FILE};
use anyhow::{bail, ensure, Context};
use kanto_contracts::skills::{SkillFilePreview, SkillPreview, SkillScope};
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

const MAX_FILES: usize = 2000;
const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 20 * 1024 * 1024;
const PREVIEW_FILES: usize = 200;
const PREVIEW_TEXT: usize = 8 * 1024;
const CLONE_TIMEOUT: Duration = Duration::from_secs(120);
// Serialize filesystem mutations, never network fetches.
static MUTATIONS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A skill source made ready to read: a local folder, or a fresh shallow clone
/// that is deleted when this value is dropped.
struct Fetched {
    dir: PathBuf,
    name: String,
    scratch: Option<PathBuf>,
}

impl Drop for Fetched {
    fn drop(&mut self) {
        if let Some(scratch) = &self.scratch {
            let _ = std::fs::remove_dir_all(scratch);
        }
    }
}

/// A password or token in the URL would be written into the skill's source file.
fn embeds_credentials(source: &str) -> bool {
    let Some((scheme, rest)) = source.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    match authority.rsplit_once('@') {
        // An ssh user name is not a secret, but an https user name is often a token.
        Some((user, _)) => scheme == "https" || user.contains(':'),
        None => false,
    }
}

/// The process group of a git clone. Dropping it stops git's ssh and credential
/// helper children too, so a timeout or a cancelled request leaves nothing running.
#[cfg(unix)]
struct ProcessGroup(Option<rustix::process::Pid>);

#[cfg(unix)]
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Some(group) = self.0.take() {
            // ESRCH means the group already ended; there is nothing left to kill.
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
    }
}

async fn fetch(locations: &Locations, source: &str) -> anyhow::Result<Fetched> {
    let source = source.trim();
    if source.starts_with('/') {
        let dir = PathBuf::from(source);
        ensure!(dir.is_dir(), "That folder does not exist on this machine.");
        let name = dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        return Ok(Fetched {
            dir,
            name,
            scratch: None,
        });
    }
    ensure!(
        (source.starts_with("https://")
            || source.starts_with("ssh://")
            || source.starts_with("git@"))
            && !source.chars().any(|c| c.is_whitespace() || c.is_control()),
        "Use an https or ssh git URL, or the absolute path of a folder on this machine."
    );
    ensure!(
        !embeds_credentials(source),
        "The URL contains a password or token. Use an ssh URL or a git credential helper instead."
    );
    let name = source
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .rsplit(['/', ':'])
        .next()
        .unwrap_or_default()
        .to_owned();
    let scratch = locations
        .data_dir
        .join("tmp")
        .join(format!("skill-{}", uuid::Uuid::new_v4()));
    let dir = scratch.join("clone");
    let fetched = Fetched {
        dir: dir.clone(),
        name,
        scratch: Some(scratch.clone()),
    };
    std::fs::create_dir_all(&scratch)?;
    let mut clone = tokio::process::Command::new("git");
    clone
        .args([
            "clone",
            "--quiet",
            "--depth",
            "1",
            "--no-tags",
            "--",
            source,
        ])
        .arg(&dir)
        // Prompts would hang the daemon, and other transports such as ext:: run commands.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "https:ssh")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    clone.process_group(0);
    let child = clone
        .spawn()
        .context("git could not be started on this machine.")?;
    #[cfg(unix)]
    let mut group = ProcessGroup(
        child
            .id()
            .and_then(|id| rustix::process::Pid::from_raw(id as i32)),
    );
    let output = tokio::time::timeout(CLONE_TIMEOUT, child.wait_with_output())
        .await
        .context("Fetching the repository took too long.")?;
    // Git finished on its own, so its group is left alone.
    #[cfg(unix)]
    {
        group.0 = None;
    }
    let output = output.context("git could not be started on this machine.")?;
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr);
        bail!(
            "git could not fetch that repository: {}",
            reason.lines().last().unwrap_or("unknown error").trim()
        );
    }
    Ok(fetched)
}

/// Skill folders inside a source: the source itself, or the folders that hold a
/// `SKILL.md` in `skills/`, `.agents/skills/`, `.claude/skills/` or at its top.
/// Links are never followed; how many were left out is returned with them.
fn candidates(fetched: &Fetched) -> (Vec<(String, Root)>, usize) {
    let Some(root) = Root::new(&fetched.dir) else {
        return (Vec::new(), 0);
    };
    if super::description(&root).is_some() {
        let found = if valid_name(&fetched.name) {
            vec![(fetched.name.clone(), root)]
        } else {
            Vec::new()
        };
        return (found, 0);
    }
    let mut found: Vec<(String, Root)> = Vec::new();
    let mut skipped = 0;
    for sub in ["skills", ".agents/skills", ".claude/skills", "."] {
        let Some(container) = root.child(sub) else {
            continue;
        };
        let listing = container.list();
        skipped += listing.skipped_links;
        for name in listing.dirs {
            if !valid_name(&name) || found.iter().any(|(other, _)| *other == name) {
                continue;
            }
            if let Some(dir) = container.child(&name) {
                if super::description(&dir).is_some() {
                    found.push((name, dir));
                }
            }
        }
    }
    (found, skipped)
}

fn nothing_found(skipped: usize) -> anyhow::Error {
    let note = match skipped {
        0 => String::new(),
        1 => " (skipped a linked file)".to_owned(),
        count => format!(" (skipped {count} linked files)"),
    };
    anyhow::anyhow!("No skill (a folder with a SKILL.md) was found there.{note}")
}

/// What each skill in a source contains, shown before anything is installed.
pub async fn preview(locations: &Locations, source: &str) -> anyhow::Result<Vec<SkillPreview>> {
    let fetched = fetch(locations, source).await?;
    tokio::task::spawn_blocking(move || {
        let (found, skipped) = candidates(&fetched);
        ensure!(!found.is_empty(), nothing_found(skipped));
        found
            .into_iter()
            .map(|(name, dir)| describe(name, &dir))
            .collect()
    })
    .await?
}

fn describe(name: String, dir: &Root) -> anyhow::Result<SkillPreview> {
    let mut files = Vec::new();
    let mut budget = (0, 0);
    let mut total_files = 0;
    let mut has_scripts = false;
    list_files(
        dir,
        "",
        &mut files,
        &mut budget,
        &mut total_files,
        &mut has_scripts,
    )?;
    let (text, _) = dir
        .read_limited("SKILL.md", PREVIEW_TEXT)
        .context("SKILL.md could not be read.")?;
    Ok(SkillPreview {
        description: super::description(dir).unwrap_or_default(),
        name,
        instructions: String::from_utf8_lossy(&text).into_owned(),
        files,
        total_files,
        has_scripts,
    })
}

fn is_plain_text(path: &str) -> bool {
    matches!(
        path.rsplit('.').next().filter(|_| path.contains('.')),
        Some("md" | "txt" | "json" | "yaml" | "yml" | "toml" | "csv")
    )
}

fn list_files(
    dir: &Root,
    prefix: &str,
    files: &mut Vec<SkillFilePreview>,
    budget: &mut (usize, u64),
    total_files: &mut usize,
    has_scripts: &mut bool,
) -> anyhow::Result<()> {
    let listing = dir.list_limited(MAX_FILES + 1);
    for name in &listing.files {
        count_entry(budget)?;
        let meta = dir.open(name)?.metadata()?;
        let bytes = meta.len();
        budget.1 += bytes;
        ensure!(
            bytes <= MAX_FILE_BYTES && budget.1 <= MAX_TOTAL_BYTES,
            too_large()
        );
        let path = format!("{prefix}{name}");
        *total_files += 1;
        *has_scripts |= !is_plain_text(&path);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            *has_scripts |= meta.permissions().mode() & 0o111 != 0;
        }
        if files.len() < PREVIEW_FILES {
            files.push(SkillFilePreview { path, bytes });
        }
    }
    for name in listing.dirs.iter().filter(|name| *name != ".git") {
        count_entry(budget)?;
        let child = dir
            .child(name)
            .with_context(|| format!("{name} could not be read."))?;
        list_files(
            &child,
            &format!("{prefix}{name}/"),
            files,
            budget,
            total_files,
            has_scripts,
        )?;
    }
    Ok(())
}

/// Installs a new skill. An existing skill of that name is left alone: use
/// Update to replace it, or remove it first.
pub async fn install(
    locations: &Locations,
    source: &str,
    name: &str,
    scope: SkillScope,
) -> anyhow::Result<()> {
    let root = locations.install_root(scope)?;
    install_into(locations, source, name, root, None).await
}

async fn install_into(
    locations: &Locations,
    source: &str,
    name: &str,
    root: Root,
    expected: Option<Root>,
) -> anyhow::Result<()> {
    ensure!(valid_name(name), "That is not a valid skill name.");
    let fetched = fetch(locations, source).await?;
    let source = source.trim().to_owned();
    let name = name.to_owned();
    tokio::task::spawn_blocking(move || {
        let _lock = MUTATIONS.lock().unwrap();
        if let Some(expected) = &expected {
            let current = root
                .child(&name)
                .context("The skill was removed while updating. Reload before retrying.")?;
            let old = rustix::fs::fstat(expected.directory()?)?;
            let current = rustix::fs::fstat(current.directory()?)?;
            ensure!(
                old.st_dev == current.st_dev && old.st_ino == current.st_ino,
                "The skill changed while updating. Reload before retrying."
            );
        }
        let (found, skipped) = candidates(&fetched);
        let (_, from) = found
            .into_iter()
            .find(|(found, _)| *found == name)
            .ok_or_else(|| match skipped {
                0 => anyhow::anyhow!("The source has no skill named {name}."),
                _ => nothing_found(skipped),
            })?;
        place(&from, &root, &name, Some(&source), expected.is_some())
    })
    .await?
}

/// Copies `from` into `root/name` through a staging folder, so a failed copy
/// never leaves half a skill behind.
fn place(
    from: &Root,
    root: &Root,
    name: &str,
    source: Option<&str>,
    replace: bool,
) -> anyhow::Result<()> {
    ensure!(valid_name(name), "That is not a valid skill name.");
    ensure!(
        replace || root.state(name) == super::files::Entry::Missing,
        "{name} is already in that place. Update or remove it first."
    );
    // A copy made inside its own destination would never stop copying itself.
    ensure!(
        !root.path().starts_with(from.path()),
        "The skill folder contains the place it would be installed to. Copy it elsewhere first."
    );
    let stage = format!(".{name}-{}", uuid::Uuid::new_v4());
    rustix::fs::mkdirat(
        &root.directory()?,
        &stage,
        rustix::fs::Mode::from_raw_mode(0o700),
    )?;
    let copied = (|| {
        let staged = root
            .child(&stage)
            .context("The staging folder is not available.")?;
        let mut budget = (0usize, 0u64);
        copy_tree(from, &staged, &mut budget)?;
        if let Some(source) = source {
            use std::io::Write;
            create_file(&staged, SOURCE_FILE)?.write_all(source.as_bytes())?;
        }
        publish(root, &stage, name, replace)
    })();
    let _ = remove_entry(root, &stage);
    copied
}

/// Moves the staged copy into place. An update swaps it with the installed copy, so
/// the name always holds a complete skill, and the displaced copy is removed.
fn publish(root: &Root, stage: &str, name: &str, replace: bool) -> anyhow::Result<()> {
    if replace {
        return swap_in(root, stage, name);
    }
    let dir = root.directory()?;
    rustix::fs::renameat_with(&dir, stage, &dir, name, rustix::fs::RenameFlags::NOREPLACE)
        .with_context(|| format!("{name} is already in that place."))
}

/// One atomic rename exchanges the two folders. The displaced copy then sits at the
/// staging path, and a failed exchange leaves the installed copy untouched.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn swap_in(root: &Root, stage: &str, name: &str) -> anyhow::Result<()> {
    use rustix::fs::{renameat_with, RenameFlags};
    let dir = root.directory()?;
    renameat_with(&dir, stage, &dir, name, RenameFlags::EXCHANGE)
        .with_context(|| format!("{name} could not be updated."))?;
    if let Err(error) = remove_entry(root, stage) {
        tracing::warn!(%error, "The previous copy of {name} could not be removed.");
    }
    Ok(())
}

/// Elsewhere the installed copy moves aside first and moves back if the new one
/// cannot be placed, so a failure keeps the working skill.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn swap_in(root: &Root, stage: &str, name: &str) -> anyhow::Result<()> {
    let aside = format!(".{name}-old-{}", uuid::Uuid::new_v4());
    let dir = root.directory()?;
    rustix::fs::renameat(&dir, name, &dir, &aside)?;
    match rustix::fs::renameat(&dir, stage, &dir, name) {
        Ok(()) => {
            let _ = remove_entry(root, &aside);
            Ok(())
        }
        Err(error) => {
            let _ = rustix::fs::renameat(&dir, &aside, &dir, name);
            Err(error).with_context(|| format!("{name} could not be updated."))
        }
    }
}

/// Copies regular files only: links are never followed, `.git` is skipped, and
/// the entry count and the bytes actually read are bounded.
fn copy_tree(from: &Root, to: &Root, budget: &mut (usize, u64)) -> anyhow::Result<()> {
    let listing = from.list();
    for name in &listing.files {
        count_entry(budget)?;
        let mut file = from.open(name)?;
        let meta = file.metadata()?;
        let mut out = create_file(to, name)?;
        let copied = std::io::copy(&mut (&mut file).take(MAX_FILE_BYTES + 1), &mut out)?;
        budget.1 += copied;
        ensure!(
            copied <= MAX_FILE_BYTES && budget.1 <= MAX_TOTAL_BYTES,
            too_large()
        );
        copy_mode(&meta, &out)?;
    }
    for name in listing.dirs.iter().filter(|name| *name != ".git") {
        count_entry(budget)?;
        // A folder that cannot be opened must fail the install, not leave it incomplete.
        let child = from
            .child(name)
            .with_context(|| format!("{name} could not be read."))?;
        copy_tree(&child, &to.ensure_child(name)?, budget)?;
    }
    Ok(())
}

fn count_entry(budget: &mut (usize, u64)) -> anyhow::Result<()> {
    budget.0 += 1;
    ensure!(budget.0 <= MAX_FILES, too_large());
    Ok(())
}

fn too_large() -> anyhow::Error {
    anyhow::anyhow!("The skill is too large to install (limit: {MAX_FILES} files, 20 MiB).")
}

/// Gives a copied file the source's permission bits, without setuid, setgid or
/// sticky bits, so an installed script stays runnable.
fn copy_mode(from: &std::fs::Metadata, to: &std::fs::File) -> anyhow::Result<()> {
    #[cfg(unix)]
    let permissions = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::Permissions::from_mode(from.permissions().mode() & 0o777)
    };
    #[cfg(not(unix))]
    let permissions = from.permissions();
    to.set_permissions(permissions)?;
    Ok(())
}

fn create_file(root: &Root, name: &str) -> anyhow::Result<std::fs::File> {
    use rustix::fs::{openat, Mode, OFlags};
    Ok(std::fs::File::from(openat(
        &root.directory()?,
        name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?))
}

fn remove_entry(root: &Root, name: &str) -> anyhow::Result<()> {
    use super::files::Entry;
    let flags = match root.state(name) {
        Entry::Missing => return Ok(()),
        Entry::Dir => {
            let child = root
                .child(name)
                .context("The skill folder is not available.")?;
            // Include links in deletion, but never follow them.
            for (entry, _) in child.dir_entries()? {
                remove_entry(&child, &entry)?;
            }
            rustix::fs::AtFlags::REMOVEDIR
        }
        _ => rustix::fs::AtFlags::empty(),
    };
    rustix::fs::unlinkat(&root.directory()?, name, flags)?;
    Ok(())
}

fn find(locations: &Locations, name: &str, scope: SkillScope) -> anyhow::Result<(Root, Root)> {
    ensure!(valid_name(name), "That is not a valid skill name.");
    for root in locations.skill_roots(scope) {
        if let Some(skill) = root.child(name) {
            if super::description(&skill).is_some() {
                return Ok((root, skill));
            }
        }
    }
    bail!("{name} is not installed in that place.")
}

pub async fn remove(locations: &Locations, name: &str, scope: SkillScope) -> anyhow::Result<()> {
    let locations = locations.clone();
    let name = name.to_owned();
    tokio::task::spawn_blocking(move || {
        let _lock = MUTATIONS.lock().unwrap();
        let (root, _skill) = find(&locations, &name, scope)?;
        remove_entry(&root, &name)
    })
    .await?
}

/// Copies a skill to the other place, and removes the original when moving.
pub async fn transfer(
    locations: &Locations,
    name: &str,
    from: SkillScope,
    to: SkillScope,
    remove_original: bool,
) -> anyhow::Result<()> {
    ensure!(from != to, "Choose the other place.");
    let locations = locations.clone();
    let name = name.to_owned();
    tokio::task::spawn_blocking(move || {
        let _lock = MUTATIONS.lock().unwrap();
        // Resolve the source under the same lock as publication and removal, so
        // a concurrent update cannot be deleted after an older copy was read.
        let (source, from) = find(&locations, &name, from)?;
        let root = locations.install_root(to)?;
        place(&from, &root, &name, None, false)?;
        match remove_original {
            true => remove_entry(&source, &name),
            false => Ok(()),
        }
    })
    .await?
}

/// Fetches the recorded source again and replaces the installed copy where it is.
pub async fn update(locations: &Locations, name: &str, scope: SkillScope) -> anyhow::Result<()> {
    let (root, skill) = find(locations, name, scope)?;
    let source = skill
        .read_limited(SOURCE_FILE, 4096)
        .and_then(|(bytes, _)| String::from_utf8(bytes).ok())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "{name} was not installed from a source, so there is nothing to update from."
            )
        })?;
    install_into(locations, &source, name, root, Some(skill)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_removal_use_the_opened_root_after_an_ancestor_is_replaced() {
        let temp = std::env::temp_dir().join(format!("kanto-skill-write-{}", uuid::Uuid::new_v4()));
        let project = temp.join("project");
        let outside = temp.join("outside");
        std::fs::create_dir_all(project.join(".agents/skills/alpha")).unwrap();
        std::fs::create_dir_all(outside.join("skills/alpha")).unwrap();
        std::fs::write(outside.join("skills/alpha/keep"), "outside").unwrap();
        std::fs::create_dir_all(temp.join("source")).unwrap();
        std::fs::write(temp.join("source/SKILL.md"), "new skill").unwrap();
        let root = Root::new(&project.join(".agents/skills")).unwrap();
        let source = Root::new(&temp.join("source")).unwrap();
        std::fs::rename(project.join(".agents"), project.join("moved")).unwrap();
        std::os::unix::fs::symlink(&outside, project.join(".agents")).unwrap();
        place(&source, &root, "alpha", None, true).unwrap();
        place(&source, &root, "beta", None, false).unwrap();
        assert_eq!(
            std::fs::read_to_string(project.join("moved/skills/alpha/SKILL.md")).unwrap(),
            "new skill"
        );
        assert!(project.join("moved/skills/beta/SKILL.md").exists());
        remove_entry(&root, "alpha").unwrap();
        assert!(!project.join("moved/skills/alpha").exists());
        assert_eq!(
            std::fs::read_to_string(outside.join("skills/alpha/keep")).unwrap(),
            "outside"
        );
        assert!(!outside.join("skills/beta").exists());
        std::fs::remove_dir_all(temp).unwrap();
    }
}

#[cfg(test)]
mod update_tests {
    use super::*;
    #[tokio::test]
    async fn move_reads_the_source_only_after_pending_mutations_finish() {
        let dir = std::env::temp_dir().join(format!("kanto-move-skill-{}", uuid::Uuid::new_v4()));
        let personal = dir.join("data/skills");
        let project = dir.join("project");
        let updated = dir.join("updated");
        std::fs::create_dir_all(personal.join("demo")).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&updated).unwrap();
        for (path, version) in [(personal.join("demo"), "old"), (updated.clone(), "new")] {
            std::fs::write(
                path.join("SKILL.md"),
                format!("---\ndescription: Demo\n---\n{version}"),
            )
            .unwrap();
        }
        let locations = Locations {
            data_dir: dir.join("data"),
            home: None,
            project: Some(project.clone()),
            opened_project: None,
        };
        let lock = MUTATIONS.lock().unwrap();
        let moving = transfer(
            &locations,
            "demo",
            SkillScope::Personal,
            SkillScope::Project,
            true,
        );
        tokio::pin!(moving);
        assert!(futures_util::poll!(&mut moving).is_pending());
        // An update which already owns the mutation lock publishes before the move.
        place(
            &Root::new(&updated).unwrap(),
            &Root::new(&personal).unwrap(),
            "demo",
            None,
            true,
        )
        .unwrap();
        drop(lock);
        moving.await.unwrap();
        assert!(
            std::fs::read_to_string(project.join(".agents/skills/demo/SKILL.md"))
                .unwrap()
                .ends_with("new")
        );
        assert!(!personal.join("demo").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn removed_or_replaced_skill_cannot_be_published_by_a_stale_update() {
        for reinstall in [false, true] {
            let dir =
                std::env::temp_dir().join(format!("kanto-stale-skill-{}", uuid::Uuid::new_v4()));
            let source = dir.join("source");
            let installed = dir.join("installed");
            std::fs::create_dir_all(source.join("demo")).unwrap();
            std::fs::write(
                source.join("demo/SKILL.md"),
                "---\nname: demo\ndescription: Demo skill\n---\nold",
            )
            .unwrap();
            std::fs::create_dir_all(installed.join("demo")).unwrap();
            let expected = Root::new(&installed.join("demo")).unwrap();
            std::fs::remove_dir(installed.join("demo")).unwrap();
            if reinstall {
                std::fs::create_dir(installed.join("demo")).unwrap();
                std::fs::write(installed.join("demo/keep"), "replacement").unwrap();
            }
            let locations = Locations {
                data_dir: dir.clone(),
                home: None,
                project: None,
                opened_project: None,
            };
            assert!(install_into(
                &locations,
                source.to_str().unwrap(),
                "demo",
                Root::new(&installed).unwrap(),
                Some(expected)
            )
            .await
            .is_err());
            if reinstall {
                assert_eq!(
                    std::fs::read_to_string(installed.join("demo/keep")).unwrap(),
                    "replacement"
                );
            } else {
                assert!(!installed.join("demo").exists());
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}
