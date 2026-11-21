//! Where skills, agent files and instruction files are looked for.
use super::files::Root;
use anyhow::Context;
use kanto_contracts::skills::SkillScope;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Locations {
    /// Kanto's own data folder; holds its personal skills, agents and instructions.
    pub data_dir: PathBuf,
    pub home: Option<PathBuf>,
    /// The project's folder, when the chat has one.
    pub project: Option<PathBuf>,
    pub(crate) opened_project: Option<Root>,
}

impl Locations {
    /// The locations of the person running the daemon.
    pub fn current(data_dir: &Path, project: Option<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.to_owned(),
            home: std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|home| home.is_absolute()),
            project,
            opened_project: None,
        }
    }

    /// The project's folder, resolved once.
    pub fn project_root(&self) -> Option<Root> {
        self.opened_project
            .clone()
            .or_else(|| self.project.as_deref().and_then(Root::new))
    }

    /// Existing folders holding skills, best first. The first one is where
    /// Kanto installs. A folder inside a project that is a link is left out.
    pub fn skill_roots(&self, scope: SkillScope) -> Vec<Root> {
        match scope {
            SkillScope::Personal => {
                let mut paths = vec![self.data_dir.join("skills")];
                if let Some(home) = &self.home {
                    paths.push(home.join(".claude/skills"));
                    paths.push(home.join(".agents/skills"));
                }
                paths.iter().filter_map(|path| Root::new(path)).collect()
            }
            SkillScope::Project => self.project_folders([".agents/skills", ".claude/skills"]),
        }
    }

    pub fn agent_roots(&self, scope: SkillScope) -> Vec<Root> {
        match scope {
            SkillScope::Personal => {
                let mut paths = vec![self.data_dir.join("agents")];
                if let Some(home) = &self.home {
                    paths.push(home.join(".claude/agents"));
                }
                paths.iter().filter_map(|path| Root::new(path)).collect()
            }
            SkillScope::Project => self.project_folders([".claude/agents"]),
        }
    }

    fn project_folders<const N: usize>(&self, folders: [&str; N]) -> Vec<Root> {
        let Some(project) = self.project_root() else {
            return Vec::new();
        };
        folders
            .into_iter()
            .filter_map(|folder| project.child(folder))
            .collect()
    }

    /// The folder new skills of this scope are written to, created when missing.
    pub fn install_root(&self, scope: SkillScope) -> anyhow::Result<Root> {
        match scope {
            SkillScope::Personal => {
                let folder = self.data_dir.join("skills");
                std::fs::create_dir_all(&folder)?;
                Root::new(&folder).context("Kanto's skills folder is not available.")
            }
            SkillScope::Project => self
                .project_root()
                .context("Choose a project first to use This project.")?
                .ensure_child(".agents/skills"),
        }
    }

    /// The personal instructions file. It lives in Kanto's own data folder; other
    /// tools' personal files (such as `~/.claude/CLAUDE.md`) are not read.
    pub fn personal_instruction_files(&self) -> Vec<PathBuf> {
        vec![self.data_dir.join("AGENTS.md")]
    }
}
