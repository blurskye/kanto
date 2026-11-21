//! This terminal's own display choices, read once from `terminal-preferences.json`
//! in the Kanto data folder. A missing or unreadable file means the defaults.
use kanto_contracts::device_preferences::{
    CodemodeCallView, DevicePreferences, ThinkingView, ToolCallView,
};

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct TerminalPreferences {
    model_favorites: Vec<ModelFavorite>,
    #[serde(flatten)]
    display: serde_json::Map<String, serde_json::Value>,
}

fn read_terminal(data_dir: &std::path::Path) -> anyhow::Result<TerminalPreferences> {
    match std::fs::read(data_dir.join("terminal-preferences.json")) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(TerminalPreferences::default())
        }
        Err(error) => Err(error.into()),
    }
}

fn read(data_dir: &std::path::Path) -> DevicePreferences {
    read_terminal(data_dir)
        .ok()
        .and_then(|record| serde_json::from_value(serde_json::Value::Object(record.display)).ok())
        .unwrap_or_default()
}

/// A display preference, never a saved execution pin or catalog revision.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct ModelFavorite {
    pub machine: String,
    pub provider: String,
    pub account: String,
    pub model: String,
}

pub(super) struct ModelFavorites {
    data_dir: Option<std::path::PathBuf>,
    entries: Vec<ModelFavorite>,
}
impl Default for ModelFavorites {
    fn default() -> Self {
        Self::load(if cfg!(test) {
            None
        } else {
            kanto_platform::paths::default_data_dir().ok()
        })
    }
}
impl ModelFavorites {
    pub(super) fn load(data_dir: Option<std::path::PathBuf>) -> Self {
        let entries = data_dir
            .as_deref()
            .and_then(|dir| read_terminal(dir).ok())
            .map(|record| record.model_favorites)
            .unwrap_or_default();
        Self { data_dir, entries }
    }

    pub(super) fn contains(&self, favorite: &ModelFavorite) -> bool {
        self.entries.contains(favorite)
    }

    pub(super) fn toggle(&mut self, favorite: ModelFavorite) -> anyhow::Result<()> {
        let _lock;
        let mut record = if let Some(dir) = &self.data_dir {
            std::fs::create_dir_all(dir)?;
            _lock =
                kanto_platform::private_file::lock_private(&dir.join("terminal-preferences.lock"))?;
            read_terminal(dir)?
        } else {
            // Tests use isolated in-memory preferences unless given a temporary folder.
            anyhow::ensure!(cfg!(test), "terminal preferences folder is missing");
            TerminalPreferences {
                model_favorites: self.entries.clone(),
                ..Default::default()
            }
        };
        if record.model_favorites.contains(&favorite) {
            record.model_favorites.retain(|entry| entry != &favorite);
        } else {
            record.model_favorites.push(favorite);
        }
        if let Some(dir) = &self.data_dir {
            kanto_platform::private_file::write_private(
                &dir.join("terminal-preferences.json"),
                &serde_json::to_vec(&record)?,
            )?;
        }
        self.entries = record.model_favorites;
        Ok(())
    }
}

/// How tool calls are shown on this terminal.
pub(super) fn tool_calls() -> ToolCallView {
    if cfg!(test) {
        return ToolCallView::default();
    }
    kanto_platform::paths::default_data_dir()
        .map(|dir| read(&dir).chat.tool_calls)
        .unwrap_or_default()
}

/// How thinking is shown. Tests always get the default so a local file cannot change them.
pub(super) fn thinking() -> ThinkingView {
    if cfg!(test) {
        return ThinkingView::default();
    }
    kanto_platform::paths::default_data_dir()
        .map(|dir| read(&dir).chat.thinking)
        .unwrap_or_default()
}

/// Script display never changes the execution Codemode setting.
pub(super) fn codemode_calls() -> CodemodeCallView {
    if cfg!(test) {
        return CodemodeCallView::default();
    }
    kanto_platform::paths::default_data_dir()
        .map(|dir| read(&dir).chat.codemode_calls)
        .unwrap_or_default()
}

pub(super) fn clipboard_copy() -> bool {
    if cfg!(test) {
        return true;
    }
    kanto_platform::paths::default_data_dir()
        .map(|dir| read(&dir).chat.clipboard_copy)
        .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_favorites_survive_restart_without_changing_display_choices() {
        let dir =
            std::env::temp_dir().join(format!("kanto-terminal-favorites-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("terminal-preferences.json"),
            r#"{"chat":{"thinking":"compact"}}"#,
        )
        .unwrap();
        let favorite = ModelFavorite {
            machine: "machine-a".into(),
            provider: "provider".into(),
            account: "account-a".into(),
            model: "model".into(),
        };
        let mut saved = ModelFavorites::load(Some(dir.clone()));
        saved.toggle(favorite.clone()).unwrap();
        let mut restored = ModelFavorites::load(Some(dir.clone()));
        assert!(restored.contains(&favorite));
        assert!(!restored.contains(&ModelFavorite {
            machine: "machine-b".into(),
            ..favorite.clone()
        }));
        assert!(!restored.contains(&ModelFavorite {
            provider: "other".into(),
            ..favorite.clone()
        }));
        assert!(!restored.contains(&ModelFavorite {
            account: "account-b".into(),
            ..favorite.clone()
        }));
        assert!(!restored.contains(&ModelFavorite {
            model: "other".into(),
            ..favorite.clone()
        }));
        assert_eq!(read(&dir).chat.thinking, ThinkingView::Compact);
        restored.toggle(favorite.clone()).unwrap();
        assert!(!ModelFavorites::load(Some(dir.clone())).contains(&favorite));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_saved_choice_is_read_and_anything_else_is_the_default() {
        let dir = std::env::temp_dir().join(format!("kanto-terminal-prefs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read(&dir).chat.thinking, ThinkingView::Full);
        assert_eq!(read(&dir).chat.tool_calls, ToolCallView::Minimal);
        std::fs::write(dir.join("terminal-preferences.json"), "not json").unwrap();
        assert_eq!(read(&dir).chat.thinking, ThinkingView::Full);
        std::fs::write(
            dir.join("terminal-preferences.json"),
            r#"{"chat":{"thinking":"compact","tool_calls":"compressed"}}"#,
        )
        .unwrap();
        assert_eq!(read(&dir).chat.thinking, ThinkingView::Compact);
        assert_eq!(read(&dir).chat.tool_calls, ToolCallView::Compressed);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
