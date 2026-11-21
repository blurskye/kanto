//! Model favorites are a device choice, like the desktop's appearance settings.
use std::path::PathBuf;

fn file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("kanto").join("desktop-favorite-models.json"))
}

pub fn load() -> Vec<String> {
    file()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save(models: &[String]) -> Result<(), &'static str> {
    save_to(file(), models)
}

fn save_to(path: Option<PathBuf>, models: &[String]) -> Result<(), &'static str> {
    let write = || -> Option<()> {
        let path = path?;
        let bytes = serde_json::to_vec(models).ok()?;
        std::fs::create_dir_all(path.parent()?).ok()?;
        let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let result =
            std::fs::write(&temporary, bytes).and_then(|_| std::fs::rename(&temporary, path));
        if result.is_err() {
            let _ = std::fs::remove_file(temporary);
        }
        result.ok()
    };
    write().ok_or("Couldn't save the favorite. Try again.")
}

pub fn toggle(models: &mut Vec<String>, key: String) {
    if let Some(index) = models.iter().position(|model| model == &key) {
        models.remove(index);
    } else {
        models.push(key);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn save_failures_use_the_picker_action_message() {
        let blocked = std::env::current_exe().unwrap().join("favorites.json");
        for path in [None, Some(blocked)] {
            assert_eq!(
                super::save_to(path, &[]),
                Err("Couldn't save the favorite. Try again.")
            );
        }
    }

    #[test]
    fn favorites_keep_exact_provider_and_pool_identity() {
        let mut models = vec!["provider/model".into()];
        super::toggle(&mut models, "other/model".into());
        super::toggle(&mut models, "Pools/pool/alias".into());
        super::toggle(&mut models, "provider/model".into());
        assert_eq!(models, ["other/model", "Pools/pool/alias"]);
    }
}
