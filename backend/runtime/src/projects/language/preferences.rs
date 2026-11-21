//! Saved language choices gate the existing trusted process owner, not installs.
use anyhow::{ensure, Result};
use kanto_contracts::{configuration::EditorPreferences, projects::language::LanguageOperation};
pub(super) fn application_language(language: &str) -> &str {
    match language {
        "jsx" | "javascriptreact" => "javascript",
        "typescriptreact" => "tsx",
        other => other,
    }
}
pub(super) fn server_id(
    preferences: &EditorPreferences,
    language: &str,
    requested: &str,
    operation: &LanguageOperation,
) -> Result<String> {
    let Some(choice) = preferences
        .language_servers
        .iter()
        .find(|v| application_language(&v.language) == application_language(language))
    else {
        return Ok(requested.into());
    };
    let id = choice.server_id.as_deref().ok_or_else(|| {
        anyhow::anyhow!("Language server is explicitly disabled in Editor & terminal settings.")
    })?;
    ensure!(
        requested.is_empty() || requested == id,
        "Requested server conflicts with the saved language choice."
    );
    ensure!(
        choice.formatting || !matches!(operation, LanguageOperation::Formatting { .. }),
        "Formatting is disabled for this language in Settings."
    );
    ensure!(
        choice.diagnostics || !matches!(operation, LanguageOperation::Diagnostics),
        "Diagnostics are disabled for this language in Settings."
    );
    Ok(id.into())
}
#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::configuration::LanguageServerChoice;
    #[test]
    fn react_aliases_use_the_same_saved_choices() {
        for (saved, wire) in [
            ("tsx", "typescriptreact"),
            ("javascript", "javascriptreact"),
        ] {
            let mut preferences = EditorPreferences::default();
            preferences.language_servers.push(LanguageServerChoice {
                language: saved.into(),
                server_id: None,
                formatting: false,
                diagnostics: false,
            });
            assert!(server_id(&preferences, wire, "", &LanguageOperation::Diagnostics).is_err());
            preferences.language_servers[0].server_id = Some("exact".into());
            assert_eq!(
                server_id(
                    &preferences,
                    wire,
                    "",
                    &LanguageOperation::Hover { offset: 0 }
                )
                .unwrap(),
                "exact"
            );
            assert!(server_id(&preferences, wire, "", &LanguageOperation::Diagnostics).is_err());
            preferences.language_servers[0].language = wire.into();
            assert_eq!(
                server_id(
                    &preferences,
                    saved,
                    "",
                    &LanguageOperation::Hover { offset: 0 }
                )
                .unwrap(),
                "exact"
            );
        }
    }
    #[test]
    fn saved_choice_disables_or_selects_exact_registration_without_installing() {
        let mut preferences = EditorPreferences::default();
        preferences.language_servers.push(LanguageServerChoice {
            language: "rust".into(),
            server_id: None,
            formatting: false,
            diagnostics: false,
        });
        assert!(server_id(
            &preferences,
            "rust",
            "rust-analyzer",
            &LanguageOperation::Diagnostics
        )
        .is_err());
        preferences.language_servers[0].server_id = Some("trusted".into());
        assert_eq!(
            server_id(
                &preferences,
                "rust",
                "",
                &LanguageOperation::Hover { offset: 0 }
            )
            .unwrap(),
            "trusted"
        );
        assert!(server_id(
            &preferences,
            "rust",
            "another",
            &LanguageOperation::Hover { offset: 0 }
        )
        .is_err());
        assert!(server_id(&preferences, "rust", "", &LanguageOperation::Diagnostics).is_err());
        assert!(server_id(
            &preferences,
            "rust",
            "",
            &LanguageOperation::Formatting {
                tab_size: 4,
                insert_spaces: true
            }
        )
        .is_err());
    }
}
