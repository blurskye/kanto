//! Project instruction files. The personal instructions file comes first, then
//! each folder from the project root down to the folder the agent works in
//! contributes its `AGENTS.md`, or its `CLAUDE.md` when it has no `AGENTS.md`.
//! Run admission captures these instructions and the skills list once. Kanto
//! supplies that shared context to provider adapters and passes it to workers.
use crate::skills::files::{self, Entry, Root};
use crate::skills::Locations;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Name of the chat row that shows which files were loaded.
pub const TOOL_NAME: &str = "instruction_files";
const FILE_LIMIT: usize = 32 * 1024;
const TOTAL_LIMIT: usize = 96 * 1024;

/// What admission told the agent about the project, kept with the run so
/// workers receive the same and reads inside skill folders can be allowed.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProjectContext {
    /// Prompt text: instruction files, then the skills list.
    pub text: String,
    /// One line per instruction file, shown in the chat.
    pub files: Vec<String>,
    /// `SKILL.md` paths of the skills in the prompt.
    pub skill_files: Vec<String>,
}

impl ProjectContext {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.files.is_empty() && self.skill_files.is_empty()
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    /// Text for the system prompt; empty when nothing was found.
    pub text: String,
    /// One line per file for the chat, noting any cut.
    pub files: Vec<String>,
}

/// Instruction files and the skills list for one run. `limit` bounds the text.
pub fn project_context(
    locations: &Locations,
    work: Option<&Path>,
    disabled: &HashSet<String>,
    limit: usize,
) -> ProjectContext {
    // Below this there is no room for even the notes; the prompt stays as it is.
    if limit < 1024 {
        return ProjectContext {
            files: vec![
                "Instruction files and skills were left out: no room in the prompt.".into(),
            ],
            ..ProjectContext::default()
        };
    }
    let mut skills = crate::skills::active(locations, disabled);
    let total = skills.len();
    skills.truncate(crate::skills::MAX_LISTED);
    // The skills list takes at most half the room, so instruction files keep the rest.
    let mut skill_text = crate::skills::prompt(&skills);
    while skill_text.len() > limit / 2 && !skills.is_empty() {
        skills.pop();
        skill_text = crate::skills::prompt(&skills);
    }
    if skills.len() < total {
        skill_text.push_str(&format!(
            "\n({} more skills are not listed; they are in Settings.)",
            total - skills.len()
        ));
    }
    let loaded = load(locations, work, limit.saturating_sub(skill_text.len() + 2));
    let mut text = [loaded.text, skill_text]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    // Omission notes are not charged to the budget above, so the cut is final.
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    ProjectContext {
        text,
        files: loaded.files,
        // The folders as found now; one swapped for a link later is not readable.
        skill_files: skills
            .iter()
            .map(|skill| skill.file().display().to_string())
            .collect(),
    }
}

/// `work` is the folder the agent works in; it must lie inside the project.
pub fn load(locations: &Locations, work: Option<&Path>, limit: usize) -> Loaded {
    let limit = limit.min(TOTAL_LIMIT);
    let mut sources = Vec::new();
    let mut skipped = Vec::new();
    if let Some(file) = locations
        .personal_instruction_files()
        .into_iter()
        .find(|file| files::read_configured(file, 0).is_some())
    {
        sources.push(Source::Personal(file));
    }
    if let Some(root) = locations.project_root() {
        for dir in folders_down(&root, locations.project.as_deref(), work) {
            let mut chosen = None;
            for name in ["AGENTS.md", "CLAUDE.md"] {
                match dir.state(name) {
                    Entry::File => {
                        chosen = Some(name);
                        break;
                    }
                    Entry::Link => skipped.push(format!(
                        "{} ({})",
                        dir.path().join(name).display(),
                        files::LINK_NOTE
                    )),
                    _ => {}
                }
            }
            sources.extend(chosen.map(|name| Source::Project(dir.clone(), name)));
        }
    }
    let mut loaded = Loaded::default();
    // The heading, path lines and notes count against the limit too.
    let mut used = 160usize;
    for source in sources {
        let path = source.path().display().to_string();
        let reserve = 256 + path.len();
        let available = FILE_LIMIT.min(limit.saturating_sub(used + reserve));
        if available == 0 {
            loaded
                .files
                .push(format!("{path} (Cut: no room left in the prompt)"));
            loaded.text.push_str(&format!(
                "\n\n[Not loaded, no room left: {path}. {}]",
                source.recovery_note()
            ));
            continue;
        }
        let Some((text, total)) = source.read(available) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        let shown = text.len();
        if loaded.text.is_empty() {
            loaded.text.push_str("Instruction files from this machine and project follow, most general first. Follow them.");
        }
        loaded.text.push_str(&format!("\n\n# {path}\n{text}"));
        if shown < total {
            let note = format!(
                "Cut: only the first {} KiB of {} KiB were loaded. {}",
                shown.div_ceil(1024),
                total.div_ceil(1024),
                source.recovery_note()
            );
            loaded.text.push_str(&format!("\n[{note}]"));
            loaded.files.push(format!("{path} ({note})"));
        } else {
            loaded.files.push(path.to_string());
        }
        used += shown + reserve;
    }
    loaded.files.extend(skipped);
    loaded
}

/// An instruction file: the personal one as configured, or a regular file in a
/// project folder.
enum Source {
    Personal(PathBuf),
    Project(Root, &'static str),
}

impl Source {
    fn recovery_note(&self) -> &'static str {
        match self {
            Self::Personal(_) => "Restricted file access cannot recover omitted personal instructions outside the project. Shorten this file or increase the instruction budget before starting the run.",
            Self::Project(..) => "Read the project file for the rest.",
        }
    }

    fn path(&self) -> PathBuf {
        match self {
            Source::Personal(file) => file.clone(),
            Source::Project(dir, name) => dir.path().join(name),
        }
    }

    /// The start of the file, cut on a character boundary, and its full size.
    fn read(&self, limit: usize) -> Option<(String, usize)> {
        let (bytes, total) = match self {
            Source::Personal(file) => files::read_configured(file, limit)?,
            Source::Project(dir, name) => dir.read_limited(name, limit)?,
        };
        let total = total as usize;
        let mut text = String::from_utf8_lossy(&bytes).into_owned();
        if bytes.len() < total {
            // A cut inside a character leaves a replacement mark at the end.
            while text.ends_with('\u{fffd}') {
                text.pop();
            }
        }
        Some((text, total))
    }
}

/// The project root, then each real folder down to `work`.
fn folders_down(root: &Root, project: Option<&Path>, work: Option<&Path>) -> Vec<Root> {
    let mut folders = vec![root.clone()];
    let inside = work
        .zip(project)
        .and_then(|(work, project)| work.strip_prefix(project).ok());
    if let Some(inside) = inside {
        let mut current = root.clone();
        for part in inside.components() {
            let Some(next) = current.child(part.as_os_str()) else {
                break;
            };
            folders.push(next.clone());
            current = next;
        }
    }
    folders
}

#[cfg(test)]
mod tests {
    use super::*;

    fn locations(root: &Path) -> Locations {
        Locations {
            data_dir: root.join("data"),
            home: Some(root.join("home")),
            project: Some(root.join("project")),
            opened_project: None,
        }
    }

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn other_tools_personal_files_are_not_read() {
        let root = std::env::temp_dir().join(format!("kanto-instr-{}", uuid::Uuid::new_v4()));
        write(root.join("home/.claude/AGENTS.md"), "claude agents");
        write(root.join("home/.claude/CLAUDE.md"), "claude personal");
        write(root.join("project/AGENTS.md"), "project rules");
        let loaded = load(&locations(&root), Some(&root.join("project")), TOTAL_LIMIT);
        assert!(loaded.text.contains("project rules"));
        assert!(!loaded.text.contains("claude agents"));
        assert!(!loaded.text.contains("claude personal"));
        assert_eq!(loaded.files.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn personal_file_then_each_folder_with_claude_md_as_fallback() {
        let root = std::env::temp_dir().join(format!("kanto-instr-{}", uuid::Uuid::new_v4()));
        write(root.join("data/AGENTS.md"), "personal rules");
        write(
            root.join("home/.claude/CLAUDE.md"),
            "ignored: not a Kanto file",
        );
        write(root.join("project/AGENTS.md"), "root agents");
        write(root.join("project/CLAUDE.md"), "root claude is ignored");
        write(root.join("project/app/CLAUDE.md"), "app claude");
        write(
            root.join("project/app/api/notes.md"),
            "not an instruction file",
        );
        let work = root.join("project/app/api");
        let loaded = load(&locations(&root), Some(&work), TOTAL_LIMIT);
        let headers: Vec<_> = loaded
            .text
            .lines()
            .filter(|line| line.starts_with("# "))
            .collect();
        assert_eq!(headers.len(), 3);
        assert!(headers[0].ends_with("data/AGENTS.md"));
        assert!(headers[1].ends_with("project/AGENTS.md"));
        assert!(headers[2].ends_with("project/app/CLAUDE.md"));
        assert!(loaded.text.contains("personal rules"));
        assert!(!loaded.text.contains("root claude is ignored"));
        assert!(!loaded.text.contains("ignored: not a Kanto file"));
        assert_eq!(loaded.files.len(), 3);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn huge_files_are_cut_with_a_plain_note() {
        let root = std::env::temp_dir().join(format!("kanto-instr-{}", uuid::Uuid::new_v4()));
        write(root.join("project/AGENTS.md"), &"é".repeat(100 * 1024));
        let loaded = load(&locations(&root), None, TOTAL_LIMIT);
        assert!(loaded.text.len() < TOTAL_LIMIT);
        assert!(loaded
            .text
            .contains("Cut: only the first 32 KiB of 200 KiB were loaded"));
        assert!(loaded.files[0].contains("Cut:"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_project_is_not_read() {
        let root = std::env::temp_dir().join(format!("kanto-instr-{}", uuid::Uuid::new_v4()));
        write(root.join("outside/secret.md"), "secret");
        std::fs::create_dir_all(root.join("project")).unwrap();
        std::os::unix::fs::symlink(
            root.join("outside/secret.md"),
            root.join("project/AGENTS.md"),
        )
        .unwrap();
        let loaded = load(&locations(&root), None, TOTAL_LIMIT);
        assert!(loaded.text.is_empty());
        assert_eq!(loaded.files.len(), 1);
        assert!(loaded.files[0].ends_with("(skipped a linked file)"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_full_prompt_gets_no_instruction_text() {
        let root = std::env::temp_dir().join(format!("kanto-instr-{}", uuid::Uuid::new_v4()));
        write(root.join("project/AGENTS.md"), "rules");
        write(
            root.join("data/skills/alpha/SKILL.md"),
            "---\nname: alpha\ndescription: Alpha.\n---\n",
        );
        let none = HashSet::new();
        let full = project_context(&locations(&root), None, &none, 10);
        assert!(full.text.is_empty() && full.skill_files.is_empty());
        assert_eq!(full.files.len(), 1);
        let room = project_context(&locations(&root), None, &none, 4096);
        assert!(room.text.contains("rules") && room.text.len() <= 4096);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_skill_file_is_not_a_skill() {
        let root = std::env::temp_dir().join(format!("kanto-instr-{}", uuid::Uuid::new_v4()));
        write(
            root.join("outside/note.md"),
            "---\nname: x\ndescription: Not mine.\n---\n",
        );
        let folder = root.join("project/.claude/skills/linked");
        std::fs::create_dir_all(&folder).unwrap();
        std::os::unix::fs::symlink(root.join("outside/note.md"), folder.join("SKILL.md")).unwrap();
        let context = project_context(&locations(&root), None, &HashSet::new(), 64 * 1024);
        assert!(context.skill_files.is_empty());
        assert!(!context.text.contains("linked"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
