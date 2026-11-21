//! Search settings. The rows read `preferences.search` from the saved configuration
//! and each change is one configuration write, like the other settings rows.
//! This module only converts between the saved shape and the rows' text.
use super::{Id, SearchRow};
use kanto_contracts::configuration::{SearchMode, SearchModel};
use std::collections::BTreeMap;

/// The same bounds `SearchSettings::valid` enforces, so the window refuses before a write.
const PROVIDER_LIMIT: usize = 32;
const OVERRIDE_LIMIT: usize = 128;
const TEXT_LIMIT: usize = 128;

/// One saved change to `preferences.search`. The window applies it to the latest snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::tui) enum Change {
    Mode(SearchMode),
    Providers(Vec<String>),
    Combine(Option<SearchModel>),
    Overrides(BTreeMap<String, String>),
}

pub(super) const MODES: [SearchMode; 3] =
    [SearchMode::Single, SearchMode::Combined, SearchMode::Raw];

pub(super) fn mode_key(mode: SearchMode) -> &'static str {
    match mode {
        SearchMode::Single => "single",
        SearchMode::Combined => "combined",
        SearchMode::Raw => "raw",
    }
}

pub(super) fn mode_label(mode: SearchMode) -> &'static str {
    match mode {
        SearchMode::Single => "Single",
        SearchMode::Combined => "Combined",
        SearchMode::Raw => "Raw",
    }
}

pub(super) fn mode_from_key(key: &str) -> Option<SearchMode> {
    MODES.into_iter().find(|mode| mode_key(*mode) == key)
}

/// `provider/model` as the row shows it; empty when no combine model is set.
pub(super) fn combine_text(model: Option<&SearchModel>) -> String {
    model.map_or_else(String::new, |model| {
        format!("{}/{}", model.provider_id, model.model_id)
    })
}

/// Reads the combine model. Empty clears it. Otherwise the text is `provider/model`,
/// split at the first slash because model ids can contain slashes themselves.
pub(super) fn combine_from_text(text: &str) -> Result<Option<SearchModel>, String> {
    let text = text.trim();
    if text.chars().count() > TEXT_LIMIT {
        return Err(format!("Keep it to {TEXT_LIMIT} characters"));
    }
    if text.chars().any(char::is_control) {
        return Err("Use one line with no control characters".into());
    }
    if text.is_empty() {
        return Ok(None);
    }
    let (provider, model) = text
        .split_once('/')
        .map(|(provider, model)| (provider.trim(), model.trim()))
        .filter(|(provider, model)| !provider.is_empty() && !model.is_empty())
        .ok_or_else(|| "Use the form provider/model".to_owned())?;
    Ok(Some(SearchModel {
        provider_id: provider.to_owned(),
        model_id: model.to_owned(),
    }))
}

/// The saved overrides as the list shows them: `model = provider`, in model order.
pub(super) fn override_items(overrides: &BTreeMap<String, String>) -> Vec<String> {
    overrides
        .iter()
        .map(|(model, provider)| format!("{model} = {provider}"))
        .collect()
}

/// Reads the list back into the saved map. A model may appear only once.
pub(super) fn overrides_from_items(items: &[String]) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    for item in items {
        let (model, provider) = item
            .split_once('=')
            .map(|(model, provider)| (model.trim(), provider.trim()))
            .filter(|(model, provider)| !model.is_empty() && !provider.is_empty())
            .ok_or_else(|| "Use the form model = provider".to_owned())?;
        if map.insert(model.to_owned(), provider.to_owned()).is_some() {
            return Err(format!("{model} already has an override"));
        }
    }
    Ok(map)
}

/// Checks one entry before a list adds it. `items` are the entries already there.
/// Returns the entry as it should be stored.
pub(super) fn check_entry(list: &Id, items: &[String], value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("Enter a value first".into());
    }
    match list {
        Id::Search(SearchRow::Overrides) => {
            if items.len() >= OVERRIDE_LIMIT {
                return Err("The list is full".into());
            }
            let (model, provider) = value
                .split_once('=')
                .map(|(model, provider)| (model.trim(), provider.trim()))
                .filter(|(model, provider)| !model.is_empty() && !provider.is_empty())
                .ok_or_else(|| "Use the form model = provider".to_owned())?;
            let taken = items.iter().any(|item| {
                item.split_once('=')
                    .is_some_and(|(other, _)| other.trim() == model)
            });
            if taken {
                return Err(format!("{model} already has an override"));
            }
            Ok(format!("{model} = {provider}"))
        }
        _ => {
            if items.len() >= PROVIDER_LIMIT {
                return Err("The list is full".into());
            }
            if items.iter().any(|item| item == value) {
                return Err(format!("{value} is already in the list"));
            }
            Ok(value.to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::settings::hub::{Id, SearchRow};

    fn providers() -> Id {
        Id::Search(SearchRow::Providers)
    }
    fn overrides() -> Id {
        Id::Search(SearchRow::Overrides)
    }

    #[test]
    fn providers_refuse_blank_and_repeated_names() {
        let none: Vec<String> = Vec::new();
        assert!(check_entry(&providers(), &none, "  ").is_err());
        assert_eq!(
            check_entry(&providers(), &none, " alpha ").unwrap(),
            "alpha"
        );
        assert!(check_entry(&providers(), &["alpha".to_owned()], "alpha").is_err());
    }

    #[test]
    fn overrides_need_a_model_and_a_provider_once() {
        let none: Vec<String> = Vec::new();
        assert!(check_entry(&overrides(), &none, "model-only").is_err());
        assert!(check_entry(&overrides(), &none, " = provider").is_err());
        assert_eq!(
            check_entry(&overrides(), &none, "gpt=alpha").unwrap(),
            "gpt = alpha"
        );
        assert!(check_entry(&overrides(), &["gpt = alpha".to_owned()], "gpt = beta").is_err());
    }

    #[test]
    fn full_lists_refuse_more_entries_at_the_saved_bounds() {
        let providers_full: Vec<String> = (0..PROVIDER_LIMIT).map(|n| format!("p{n}")).collect();
        assert!(check_entry(&providers(), &providers_full, "extra").is_err());
        let overrides_full: Vec<String> =
            (0..OVERRIDE_LIMIT).map(|n| format!("m{n} = p")).collect();
        assert!(check_entry(&overrides(), &overrides_full, "extra=p").is_err());
    }

    #[test]
    fn combine_model_is_provider_slash_model_on_one_line() {
        assert_eq!(combine_from_text("  ").unwrap(), None);
        assert!(combine_from_text("a\nb").is_err());
        assert!(combine_from_text(&"x".repeat(TEXT_LIMIT + 1)).is_err());
        assert!(combine_from_text("no-slash").is_err());
        assert!(combine_from_text("/model").is_err());
        assert_eq!(
            combine_from_text(" opencode / Muse-2 ").unwrap(),
            Some(SearchModel {
                provider_id: "opencode".into(),
                model_id: "Muse-2".into(),
            })
        );
        // Only the first slash separates the provider; the model keeps its own.
        let kept = combine_from_text("zen/vendor/model").unwrap().unwrap();
        assert_eq!(
            (kept.provider_id.as_str(), kept.model_id.as_str()),
            ("zen", "vendor/model")
        );
    }

    #[test]
    fn combine_text_round_trips_through_the_saved_shape() {
        let model = SearchModel {
            provider_id: "openai".into(),
            model_id: "gpt-x".into(),
        };
        assert_eq!(combine_text(Some(&model)), "openai/gpt-x");
        assert_eq!(combine_text(None), "");
        assert_eq!(
            combine_from_text(&combine_text(Some(&model))).unwrap(),
            Some(model)
        );
    }

    #[test]
    fn overrides_round_trip_and_refuse_a_repeated_model() {
        let saved: BTreeMap<String, String> = [
            ("claude-*".to_owned(), "claude".to_owned()),
            ("gpt-x".to_owned(), "openai".to_owned()),
        ]
        .into();
        let items = override_items(&saved);
        assert_eq!(items, ["claude-* = claude", "gpt-x = openai"]);
        assert_eq!(overrides_from_items(&items).unwrap(), saved);
        assert!(overrides_from_items(&["gpt-x = a".to_owned(), "gpt-x = b".to_owned()]).is_err());
    }

    #[test]
    fn mode_keys_round_trip() {
        for mode in MODES {
            assert_eq!(mode_from_key(mode_key(mode)), Some(mode));
        }
        assert_eq!(mode_from_key("bogus"), None);
    }
}
