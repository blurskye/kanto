//! Skills: folders with a `SKILL.md` (a name, a one-line description, then the
//! full instructions) in the open Agent Skills format that Claude Code, Codex
//! and Pi also read. Only each skill's name, description and file path go into
//! the agent's prompt; the agent reads `SKILL.md` with the normal read tool.
//! `store` installs, moves, copies and removes skill folders.
pub(crate) mod files;
mod locations;
pub mod settings;
pub mod store;

pub use locations::Locations;

use files::Root;

use kanto_contracts::skills::{SkillCopy, SkillScope, SkillView};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// File inside an installed skill that remembers where it came from.
pub(crate) const SOURCE_FILE: &str = ".kanto-source";
/// Most skills named in a prompt; the rest are still managed in Settings.
pub(crate) const MAX_LISTED: usize = 128;
const MAX_DISCOVERED: usize = 1024;
const MAX_DESCRIPTION: usize = 400;

/// One skill folder found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub description: String,
    pub dir: PathBuf,
    pub scope: SkillScope,
}

impl Found {
    pub fn file(&self) -> PathBuf {
        self.dir.join("SKILL.md")
    }
}

pub fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Skill folders of one scope. The first folder wins when a name repeats. A
/// linked folder or file is not a skill and is left out.
pub fn discover(locations: &Locations, scope: SkillScope) -> Vec<Found> {
    discover_with(locations, scope, |skill, _| skill)
}

fn discover_with<T>(
    locations: &Locations,
    scope: SkillScope,
    map: impl Fn(Found, &Root) -> T,
) -> Vec<T> {
    let mut found = Vec::new();
    let mut names = HashSet::new();
    let mut remaining = MAX_DISCOVERED;
    for root in locations.skill_roots(scope) {
        let listing = root.list_limited(remaining);
        remaining = remaining
            .saturating_sub(listing.dirs.len() + listing.files.len() + listing.skipped_links);
        for name in listing.dirs {
            if !valid_name(&name) || names.contains(&name) {
                continue;
            }
            let Some(dir) = root.child(&name) else {
                continue;
            };
            let Some(description) = description(&dir) else {
                continue;
            };
            names.insert(name.clone());
            found.push(map(
                Found {
                    name,
                    description,
                    dir: dir.path().to_owned(),
                    scope,
                },
                &dir,
            ));
        }
    }
    found
}

/// The description from a skill folder's `SKILL.md`; None when the file (a
/// regular file, not a link) or the description is missing.
pub(crate) fn description(dir: &Root) -> Option<String> {
    let (bytes, total) = dir.read_limited("SKILL.md", 64 * 1024)?;
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        // Only an incomplete character at the artificial read boundary is omitted.
        Err(error) if error.error_len().is_none() && total > bytes.len() as u64 => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    Some(
        crate::frontmatter::parse(&text)?
            .text("description")?
            .chars()
            .take(MAX_DESCRIPTION)
            .collect(),
    )
}

/// The skills an agent is told about: the project copy wins over the personal
/// one, and disabled skills are left out.
pub fn active(locations: &Locations, disabled: &HashSet<String>) -> Vec<Found> {
    let mut skills = Vec::new();
    let mut names = HashSet::new();
    for scope in [SkillScope::Project, SkillScope::Personal] {
        for skill in discover(locations, scope) {
            if names.insert(skill.name.clone()) && !disabled.contains(&skill.name) {
                skills.push(skill);
            }
        }
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

/// Every skill with where it is found, for the Skills panel.
pub fn list(locations: &Locations, disabled: &HashSet<String>) -> Vec<SkillView> {
    list_scopes(
        locations,
        disabled,
        &[SkillScope::Project, SkillScope::Personal],
    )
}

fn list_scopes(
    locations: &Locations,
    disabled: &HashSet<String>,
    scopes: &[SkillScope],
) -> Vec<SkillView> {
    let mut views: Vec<SkillView> = Vec::new();
    // Project first so its description is the one shown when both exist.
    for &scope in scopes {
        for (skill, updatable) in discover_with(locations, scope, |skill, dir| {
            (skill, dir.is_file(SOURCE_FILE))
        }) {
            let copy = SkillCopy {
                scope,
                path: skill.dir.display().to_string(),
                updatable,
            };
            match views.iter_mut().find(|view| view.name == skill.name) {
                Some(view) => view.copies.push(copy),
                None => views.push(SkillView {
                    enabled: !disabled.contains(&skill.name),
                    name: skill.name,
                    description: skill.description,
                    copies: vec![copy],
                }),
            }
        }
    }
    views.sort_by(|a, b| a.name.cmp(&b.name));
    views
}

/// The prompt text that lists the skills.
pub fn prompt(skills: &[Found]) -> String {
    if skills.is_empty() {
        return String::new();
    }
    let mut text = "Skills are folders of instructions for particular jobs. When the task matches a skill's description, read its SKILL.md with file_read using the absolute path below, then follow it. Paths written inside a skill are relative to its folder. Reading files inside a skill's folder is always allowed.".to_owned();
    for skill in skills.iter() {
        let description = skill
            .description
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let description: String = description.chars().take(400).collect();
        text.push_str(&format!(
            "\n- {}: {} ({})",
            skill.name,
            description,
            skill.file().display()
        ));
    }
    text
}

/// The skill folder and the path inside it to read when `path` lies inside one
/// of the run's skill folders. Skill folders may be read from any chat,
/// including read-only chats and chats without a project; nothing else outside
/// the project may be. `skill_files` hold the folders as they were found when
/// the run started; a folder that is now a link, or has a link on the way to
/// the file, grants nothing.
pub fn readable_skill_file(skill_files: &[String], path: &str) -> Option<(Root, PathBuf)> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return None;
    }
    skill_files.iter().find_map(|file| {
        let dir = Path::new(file).parent()?;
        let rel = path.strip_prefix(dir).ok()?;
        let root = Root::exact(dir)?;
        root.is_file(rel).then(|| (root, rel.to_owned()))
    })
}

#[cfg(test)]
mod tests;
