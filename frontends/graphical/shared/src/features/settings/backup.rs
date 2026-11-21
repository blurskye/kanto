//! Bounded appearance-only transfer through the existing preference owner.
//! Canonical backup/restore must never be simulated by copying frontend caches.
use super::{appearance::AppearanceSaveError, catalog::SettingsTab, panels::NavigateRow};
use crate::{
    features::{
        appearance::{Appearance, DeviceAppearance, Motion, SaveFeedback, Setting, Theme},
        draft::Activity,
    },
    primitives::controls::{Button, Div, Textarea},
};
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct AppearanceTransfer {
    version: u8,
    theme: Theme,
    scale: u16,
    code_size: u16,
    motion: Motion,
    composer_motion: Option<bool>,
    composer_bottom: Option<bool>,
    compact_density: Option<bool>,
    wide_chat: Option<bool>,
}
impl AppearanceTransfer {
    fn from_value(value: DeviceAppearance) -> Self {
        Self {
            version: 1,
            theme: value.theme,
            scale: value.scale,
            code_size: value.code_size,
            motion: value.motion,
            composer_motion: value.composer_motion,
            composer_bottom: value.composer_bottom,
            compact_density: Some(value.compact_density()),
            wide_chat: Some(value.wide_chat()),
        }
    }
    fn preview(raw: &str, baseline: DeviceAppearance) -> Result<DeviceAppearance, &'static str> {
        if raw.len() > 4096 {
            return Err("This import is over 4 KiB.");
        }
        let value: Self =
            serde_json::from_str(raw).map_err(|_| "This isn't an appearance export.")?;
        if value.version != 1 {
            return Err("This export version isn't supported.");
        }
        let mut next = DeviceAppearance {
            theme: value.theme,
            scale: value.scale,
            code_size: value.code_size,
            motion: value.motion,
            composer_motion: value.composer_motion,
            composer_bottom: value.composer_bottom,
            ..baseline
        };
        if let Some(compact) = value.compact_density {
            next = next.with_density(compact);
        }
        if let Some(wide) = value.wide_chat {
            next = next.with_chat_width(wide);
        }
        next.validate()
            .map_err(|_| "Choose a supported scale and code size 10–18. No data was changed.")
    }
}
#[derive(Clone, PartialEq)]
struct Preview {
    before: DeviceAppearance,
    after: DeviceAppearance,
    edit: crate::features::draft::Edit,
}

#[component]
pub(super) fn BackupImportPanel(on_navigate: EventHandler<SettingsTab>) -> Element {
    let owner = try_consume_context::<Appearance>();
    let mut draft = use_signal(String::new);
    let mut activity = use_signal(Activity::default);
    let mut preview = use_signal(|| None::<Preview>);
    let mut error = use_signal(|| None::<&'static str>);
    let mut feedback: SaveFeedback = use_signal(|| None);
    let ready = owner.is_some_and(|o| (o.ready)() && !(o.saving)());
    let current = owner.map(Appearance::value);
    let exported = current.and_then(|value| {
        serde_json::to_string_pretty(&AppearanceTransfer::from_value(value)).ok()
    });
    let valid_preview = preview()
        .filter(|p| ready && current == Some(p.before) && activity.read().accepts(&p.edit));
    let changed = valid_preview.as_ref().is_some_and(|p| p.before != p.after);
    rsx! {
        h2 { "This-device appearance transfer" }
        p { class: "settings-release-help", "Exports appearance settings only. Importing replaces this device's appearance." }
        if ready { if let Some(content) = exported {
            crate::components::shared::copy_button::CopyButton { content, label: "Copy appearance export", copied_label: "Appearance export copied" }
        } }
        label { class: "settings-release-field", span { "Paste appearance import" }
            Textarea { class: "kanto-field", rows: "7", spellcheck: "false", value: draft(),
                oninput: move |e: FormEvent| { activity.write().edited(); draft.set(e.value()); },
                oncompositionstart: move |_| activity.write().composition(true),
                oncompositionupdate: move |_| activity.write().composition(true),
                oncompositionend: move |_| activity.write().composition(false) }
        }
        Div { class: "settings-release-actions",
            Button { class: "settings-release-action", disabled: !ready || activity.read().composing || draft().is_empty(), onclick: move |_| {
                if !ready || activity.peek().composing { return; }
                let Some(before) = owner.map(Appearance::value) else { return; };
                match AppearanceTransfer::preview(&draft.peek(), before) {
                    Ok(after) => { preview.set(Some(Preview { before, after, edit: activity.peek().edit.clone() })); error.set(None); }
                    Err(message) => { preview.set(None); error.set(Some(message)); }
                }
            }, "Preview import" }
            Button { class: "settings-release-action", disabled: preview().is_none(), onclick: move |_| { preview.set(None); error.set(None); feedback.set(None); }, "Discard preview" }
        }
        if let Some(p) = preview() {
            Div { class: "settings-release-import-preview",
                h3 { "Proposed appearance" }
                p { "Theme {p.after.theme.as_str()} · scale {p.after.scale}% · code {p.after.code_size}px · reduced motion {p.after.motion.as_str()}" }
                p { "Composer animation {p.after.composer_motion:?} · bottom position {p.after.composer_bottom:?} (desktop/web only)" }
                if valid_preview.is_none() { p { role: "status", "Something changed. Preview again." } }
                Button { class: "settings-release-action", disabled: !changed || activity.read().composing, onclick: move |_| {
                    let Some(owner) = owner else { return; };
                    let Some(p) = preview.peek().clone() else { return; };
                    if activity.peek().composing || !activity.peek().accepts(&p.edit) || owner.value() != p.before || !(owner.ready)() || (owner.saving)() { return; }
                    owner.change(p.after, feedback, Setting::Import);
                    // Retain the exact pasted draft through save/error. The
                    // application preference owner outlives this panel.
                }, "Apply appearance on this device" }
                AppearanceSaveError { failed: feedback() == Some(Setting::Import), compact: true }
            }
        }
        if let Some(error) = error() { p { class: "settings-release-error", role: "alert", "{error}" } }
        NavigateRow { title: "Selected-machine storage and data", target: SettingsTab::Storage, on_navigate }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn appearance_transfer_is_bounded_typed_and_has_no_secret_or_identity_fields() {
        let value = DeviceAppearance {
            scale: 125,
            composer_bottom: Some(true),
            ..Default::default()
        };
        let raw = serde_json::to_string(&AppearanceTransfer::from_value(value)).unwrap();
        assert_eq!(
            AppearanceTransfer::preview(&raw, DeviceAppearance::default()).unwrap(),
            value
        );
        for extra in ["credential", "runtime_id", "draft", "memory", "session_id"] {
            let mutated = raw.replacen('{', &format!("{{\"{extra}\":\"not accepted\","), 1);
            assert!(AppearanceTransfer::preview(&mutated, value).is_err());
        }
        assert!(AppearanceTransfer::preview(&" ".repeat(4097), value).is_err());
        assert!(AppearanceTransfer::preview(&raw.replace("125", "124"), value).is_err());
        assert!(
            AppearanceTransfer::preview(&raw.replace("\"version\":1", "\"version\":2"), value)
                .is_err()
        );
    }
    #[test]
    fn preview_does_not_normalize_or_write_pasted_unicode_and_crlf() {
        let mut raw = serde_json::to_string_pretty(&AppearanceTransfer::from_value(
            DeviceAppearance::default(),
        ))
        .unwrap()
        .replace('\n', "\r\n");
        raw.push_str("\r\n \t");
        let original = raw.clone();
        assert!(AppearanceTransfer::preview(&raw, DeviceAppearance::default()).is_ok());
        assert_eq!(raw.as_bytes(), original.as_bytes());
        let invalid = "📄\r\n日本語\n\r\n";
        assert!(AppearanceTransfer::preview(invalid, DeviceAppearance::default()).is_err());
        assert_eq!(invalid.as_bytes(), "📄\r\n日本語\n\r\n".as_bytes());
    }
    #[test]
    fn old_import_preserves_captured_layout_and_explicit_false_restores_reading_density() {
        let baseline = DeviceAppearance::default()
            .with_density(true)
            .with_chat_width(true);
        let old = r#"{"version":1,"theme":"dark","scale":100,"codeSize":12,"motion":"off","composerMotion":false,"composerBottom":true}"#;
        let kept = AppearanceTransfer::preview(old, baseline).unwrap();
        assert!(kept.compact_density());
        assert!(kept.wide_chat());
        assert_eq!(kept.motion, Motion::Off);
        assert_eq!(kept.composer_motion, Some(false));
        let explicit = old.replacen('{', "{\"compactDensity\":false,\"wideChat\":false,", 1);
        let changed = AppearanceTransfer::preview(&explicit, baseline).unwrap();
        assert!(!changed.compact_density());
        assert!(!changed.wide_chat());
        let exported = serde_json::to_string(&AppearanceTransfer::from_value(kept)).unwrap();
        assert_eq!(
            AppearanceTransfer::preview(&exported, changed).unwrap(),
            kept
        );
    }
}
