//! Installed extension state owned by the extensions feature.
//!
//! Bootstrap manifests remain separate from revisioned, authenticated installed settings.
pub(crate) mod settings;
pub(crate) use settings::ExtensionsSettingsPanel;
#[derive(Clone, PartialEq, Default)]
pub(crate) struct ExtensionStore {
    pub(crate) installed: Vec<kanto_contracts::extensions::InstalledExtensionSummary>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(id: &str) -> kanto_contracts::extensions::ExtensionManifest {
        kanto_contracts::extensions::ExtensionManifest {
            id: id.into(),
            name: id.into(),
            version: "1.0.0".into(),
            description: None,
            author: None,
            capabilities: Default::default(),
            wasm: Vec::new(),
            contributes: Default::default(),
        }
    }

    #[test]
    fn bootstrap_publishes_installed_manifests_into_the_feature_store() {
        let bootstrap = crate::features::bootstrap::AppBootstrap {
            extensions: vec![manifest("one").into(), manifest("two").into()],
            ..Default::default()
        };
        let state = bootstrap.into_app_state();
        assert_eq!(
            state
                .extensions
                .installed
                .iter()
                .map(|manifest| manifest.id.as_str())
                .collect::<Vec<_>>(),
            ["one", "two"]
        );
    }
}
