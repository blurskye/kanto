//! Validate installation environment before creating any files. Old credential
//! files are not configuration inputs and are never opened.
use super::*;

pub(super) fn environment_value(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}
pub fn ensure_supported_installation_configuration(_data_dir: &Path) -> anyhow::Result<()> {
    if let Some(url) = environment_value("KANTO_DATABASE_URL") {
        crate::storage::installed::ensure_application_database_supported(&url)?;
    }
    if let Some(kind) = environment_value("KANTO_STORAGE_KIND") {
        anyhow::ensure!(
            kind == "embedded",
            "Only local attachment storage is supported."
        );
    }
    Ok(())
}
