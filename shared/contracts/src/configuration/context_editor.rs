//! Saved context/editor intent, not execution authority or installation requests.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ContextPreferences {
    pub compaction_trigger_percent: u8,
    /// Most model turns one run takes while a goal keeps sending the agent back to its todos.
    pub goal_turn_limit: u32,
}
impl Default for ContextPreferences {
    fn default() -> Self {
        Self {
            compaction_trigger_percent: 80,
            goal_turn_limit: 200,
        }
    }
}
impl ContextPreferences {
    pub fn valid(&self) -> bool {
        (50..=95).contains(&self.compaction_trigger_percent)
            && (1..=10_000).contains(&self.goal_turn_limit)
    }
}

/// Bound references are selection intent only. Admission checks enabled/granted
/// exact revisions in its SAME writer before capturing backend-only text.
pub fn valid_instruction_selection(selected: &[crate::extension_settings::ExtensionRef]) -> bool {
    let mut ids = std::collections::BTreeSet::new();
    selected.len() <= 32
        && selected.iter().all(|r| {
            r.revision > 0
                && !r.id.is_empty()
                && r.id.len() <= 256
                && !r.id.chars().any(char::is_control)
                && ids.insert(&r.id)
        })
}

/// No shell parsing/interpolation. Arguments exclude the file; platform appends
/// a captured absolute local path as ONE argument after these arguments.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EditorCommand {
    pub executable: String,
    pub arguments: Vec<String>,
}
impl EditorCommand {
    pub fn valid(&self) -> bool {
        !self.executable.is_empty()
            && self.executable.len() <= 4096
            && !self.executable.chars().any(char::is_control)
            && self.arguments.len() <= 32
            && self
                .arguments
                .iter()
                .all(|arg| arg.len() <= 4096 && !arg.contains('\0'))
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LanguageServerChoice {
    pub language: String,
    /// None explicitly disables LSP for this language. Missing row inherits registry.
    pub server_id: Option<String>,
    pub formatting: bool,
    pub diagnostics: bool,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct EditorPreferences {
    pub vim_mode: bool,
    pub external_editor: Option<EditorCommand>,
    pub shell: Option<EditorCommand>,
    pub language_servers: Vec<LanguageServerChoice>,
    /// Lets the agent use the editor's language servers: errors after its edits
    /// and the `lsp` tool. Off by default.
    pub code_tools: bool,
    /// Runs the file type's formatter (rustfmt, prettier, black) on files the agent edits, when
    /// it is installed. Off by default.
    pub format_after_edits: bool,
}
impl EditorPreferences {
    pub fn valid(&self) -> bool {
        let mut languages = std::collections::BTreeSet::new();
        self.external_editor
            .as_ref()
            .is_none_or(EditorCommand::valid)
            && self.shell.as_ref().is_none_or(EditorCommand::valid)
            && self.language_servers.len() <= 32
            && self.language_servers.iter().all(|v| {
                !v.language.is_empty()
                    && v.language.len() <= 80
                    && !v.language.chars().any(char::is_control)
                    && languages.insert(&v.language)
                    && v.server_id.as_ref().is_none_or(|id| {
                        !id.is_empty() && id.len() <= 80 && !id.chars().any(char::is_control)
                    })
            })
    }
}

/// Settings wins, then KANTO_EDITOR (an executable path, not a shell script),
/// then the built-in editor. Empty environment input means inherit built-in.
pub fn effective_editor(
    saved: &EditorPreferences,
    environment: Option<&str>,
) -> Result<Option<EditorCommand>, &'static str> {
    let value = saved.external_editor.clone().or_else(|| {
        environment
            .filter(|v| !v.is_empty())
            .map(|v| EditorCommand {
                executable: v.into(),
                arguments: Vec::new(),
            })
    });
    if value.as_ref().is_some_and(|v| !v.valid()) {
        return Err("Editor executable/arguments are invalid.");
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_and_editor_precedence_are_deliberate() {
        let mut saved = EditorPreferences::default();
        assert!(!saved.vim_mode);
        assert_eq!(effective_editor(&saved, None).unwrap(), None);
        assert_eq!(
            effective_editor(&saved, Some("/usr/bin/editor with space"))
                .unwrap()
                .unwrap()
                .executable,
            "/usr/bin/editor with space"
        );
        saved.external_editor = Some(EditorCommand {
            executable: "code".into(),
            arguments: vec!["--wait".into()],
        });
        assert_eq!(
            effective_editor(&saved, Some("vim")).unwrap(),
            saved.external_editor
        );
        assert!(effective_editor(&EditorPreferences::default(), Some("bad\0path")).is_err());
    }
    #[test]
    fn explicit_instruction_selection_defaults_empty_and_rejects_duplicate_revisions() {
        let prefs = crate::configuration::AppPreferences::default();
        assert!(prefs.instruction_bundles.is_empty());
        let a = crate::extension_settings::ExtensionRef {
            id: "installed".into(),
            revision: 1,
        };
        assert!(valid_instruction_selection(&[a.clone()]));
        assert!(!valid_instruction_selection(&[
            a.clone(),
            crate::extension_settings::ExtensionRef { revision: 2, ..a }
        ]));
    }
    #[test]
    fn context_defaults_and_bounds() {
        let mut value = ContextPreferences::default();
        assert!(value.valid());
        value.compaction_trigger_percent = 0;
        assert!(!value.valid());
        let value = ContextPreferences {
            goal_turn_limit: 0,
            ..Default::default()
        };
        assert!(!value.valid());
        assert!(EditorPreferences::default().valid());
    }
}
