//! Device-local shortcut persistence, with the same binding validation as web.
use crate::machines::describe;
use kanto_client::shortcut_bindings::{editable, Bindings};
use kanto_frontend_shared::commands::shortcuts::{
    ShortcutAction, ShortcutPlatform, NAVIGATION_SHORTCUTS, SHORTCUTS,
};

const PLATFORM: ShortcutPlatform = ShortcutPlatform::WindowsLinux;

pub(crate) fn load() -> Result<String, String> {
    let path = kanto_client::machines_client::data_dir()
        .map_err(describe)?
        .join("shortcuts.json");
    let bindings = match std::fs::read_to_string(path) {
        Ok(raw) => Bindings::parse(&raw, PLATFORM)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Bindings::default(),
        Err(e) => return Err(format!("Couldn't read shortcuts: {e}")),
    };
    page(bindings)
}

pub(crate) fn save(raw: String) -> Result<String, String> {
    let bindings = Bindings::parse(&raw, PLATFORM)?;
    let path = kanto_client::machines_client::data_dir()
        .map_err(describe)?
        .join("shortcuts.json");
    let temporary = path.with_extension("json.tmp");
    std::fs::write(
        &temporary,
        serde_json::to_vec(&bindings).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("Couldn't save shortcuts: {e}"))?;
    std::fs::rename(temporary, path).map_err(|e| format!("Couldn't save shortcuts: {e}"))?;
    page(bindings)
}

fn page(bindings: Bindings) -> Result<String, String> {
    let rows = SHORTCUTS.iter().map(|spec| {
        serde_json::json!({
            "id": spec.action.id(), "title": spec.title,
            "description": spec.description, "editable": editable(spec.action),
            "custom": bindings.is_custom(spec.action),
            "chords": bindings.chords(spec.action, PLATFORM),
            "labels": bindings.chords(spec.action, PLATFORM).iter().map(|c| c.label(PLATFORM)).collect::<Vec<_>>(),
            "always": matches!(spec.action, ShortcutAction::CommandPalette | ShortcutAction::NewChat | ShortcutAction::ToggleSidebar | ShortcutAction::OpenSettings)
        })
    }).collect::<Vec<_>>();
    // Keep actions without a mounted phone dispatcher out of the editable rows.
    let navigation = NAVIGATION_SHORTCUTS
        .iter()
        .map(|spec| {
            serde_json::json!({
                "id": spec.action.id(), "title": spec.title, "category": spec.category,
                "leaderKey": spec.action.leader_key(),
                "chords": bindings.chords(spec.action, PLATFORM),
            })
        })
        .collect::<Vec<_>>();
    serde_json::to_string(
        &serde_json::json!({"overrides":bindings, "rows":rows, "navigation":navigation}),
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_use_shared_defaults_and_validation() {
        let value: serde_json::Value =
            serde_json::from_str(&page(Bindings::default()).unwrap()).unwrap();
        assert_eq!(value["rows"].as_array().unwrap().len(), SHORTCUTS.len());
        let palette = value["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == "app.commands.open")
            .unwrap();
        assert_eq!(palette["labels"][0], "Ctrl+Shift+P");
        assert!(Bindings::parse(r#"{"app.run.stop":[]}"#, PLATFORM).is_err());
    }
}
