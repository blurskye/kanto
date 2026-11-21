//! The web app's outline icons (`components/shared/icons.rs`). GPUI draws each
//! one from its SVG markup and tints it with the text color it is painted in.

use gpui::{prelude::*, svg, AssetSource, Hsla, Pixels, Result, SharedString};
use kanto_contracts::providers::inventory::find_provider;
use std::borrow::Cow;

pub const PLUS: &str = "icons/plus.svg";
pub const MORE: &str = "icons/more.svg";
pub const FORWARD: &str = "icons/forward.svg";
pub const RELOAD: &str = "icons/reload.svg";
pub const CODE: &str = "icons/code.svg";
pub const GITHUB: &str = "icons/github.svg";
pub const YOUTUBE: &str = "icons/youtube.svg";
pub const STAR: &str = "icons/star.svg";
pub const LAYERS: &str = "icons/layers.svg";
pub const ARROW_DOWN: &str = "icons/arrow-down.svg";
pub const CHEVRON_DOWN: &str = "icons/chevron-down.svg";
pub const CHEVRON_RIGHT: &str = "icons/chevron-right.svg";
pub const CHECK: &str = "icons/check.svg";
pub const SEARCH: &str = "icons/search.svg";
pub const SEND: &str = "icons/send.svg";
pub const FOLDER: &str = "icons/folder.svg";
pub const FILE: &str = "icons/file.svg";
pub const COPY: &str = "icons/copy.svg";
pub const FORK: &str = "icons/fork.svg";
/// The composer's context ring, dashed while the chat has no usage to show.
pub const CONTEXT_RING: &str = "icons/context-ring.svg";
pub const MIC: &str = "icons/mic.svg";
pub const NEW_CHAT: &str = "icons/new-chat.svg";
pub const AGENT: &str = "icons/agent.svg";
pub const CHAT: &str = "icons/chat.svg";
pub const PANEL: &str = "icons/panel.svg";
pub const PANEL_RIGHT: &str = "icons/panel-right.svg";
pub const EYE: &str = "icons/eye.svg";
/// Run access, beside the composer's access level.
pub const SHIELD: &str = "icons/shield.svg";
pub const BRANCH: &str = "icons/branch.svg";
/// The web's running `.status-glyph`: a faint ring with a lit top arc, on a 14px box.
pub const STATUS_RUNNING: &str = "icons/status-running.svg";
pub const DASHBOARD: &str = "icons/dashboard.svg";
pub const MONITOR: &str = "icons/monitor.svg";
pub const CLOCK: &str = "icons/clock.svg";
pub const CLOSE: &str = "icons/close.svg";
pub const ALERT: &str = "icons/alert.svg";
pub const SETTINGS: &str = "icons/settings.svg";
pub const KANTO_MARK: &str = "icons/kanto-mark.svg";
pub const FIND: &str = "icons/find.svg";
pub const TOOL_READ: &str = "icons/tool-read.svg";
pub const TOOL_LIST: &str = "icons/tool-list.svg";
pub const TOOL_EDIT: &str = "icons/tool-edit.svg";
pub const TOOL_WRITE: &str = "icons/tool-write.svg";
pub const TOOL_COMMAND: &str = "icons/tool-command.svg";
pub const TOOL_SEARCH: &str = "icons/tool-search.svg";
pub const TOOL_FETCH: &str = "icons/tool-fetch.svg";
pub const TOOL_DELEGATE: &str = "icons/tool-delegate.svg";
pub const TOOL_MEMORY: &str = "icons/tool-memory.svg";
pub const TOOL_TODO: &str = "icons/tool-todo.svg";
pub const TOOL_OTHER: &str = "icons/tool-other.svg";
/// The mock's lucide icons for transcript rows, drawn with its 1.65 stroke.
pub const LU_FILE_CODE: &str = "icons/lucide-file-code.svg";
pub const LU_TERMINAL: &str = "icons/lucide-terminal.svg";
pub const LU_PENCIL: &str = "icons/lucide-pencil.svg";
pub const LU_SEARCH: &str = "icons/lucide-search.svg";
pub const LU_BOT: &str = "icons/lucide-bot.svg";
pub const LU_CHECKS: &str = "icons/lucide-check-check.svg";
pub const LU_ALERT: &str = "icons/lucide-circle-alert.svg";
pub const LU_LOADER: &str = "icons/lucide-loader-circle.svg";
pub const AVATAR_CAMERA: &str = "icons/avatar-camera.svg";
pub const LU_DICES: &str = "icons/lucide-dices.svg";
pub const LU_CHECK: &str = "icons/lucide-check.svg";
pub const LU_X: &str = "icons/lucide-x.svg";
pub const LU_CHEVRON_DOWN: &str = "icons/lucide-chevron-down.svg";
pub const LU_CHEVRON_RIGHT: &str = "icons/lucide-chevron-right.svg";
pub const LU_COPY: &str = "icons/lucide-copy.svg";
pub const LU_PANEL_RIGHT: &str = "icons/lucide-panel-right.svg";
pub const LU_CODE: &str = "icons/lucide-code.svg";
/// The settings navigation's icons, as the web's settings pages draw them.
pub const SET_USERS: &str = "icons/settings-users.svg";
pub const SET_GENERAL: &str = "icons/settings-general.svg";
pub const SET_CODE: &str = "icons/settings-code.svg";
pub const SET_PROMPT: &str = "icons/settings-prompt.svg";
pub const SET_PANEL: &str = "icons/settings-panel.svg";
pub const SET_NOTIFICATIONS: &str = "icons/settings-notifications.svg";
pub const SET_KEYBOARD: &str = "icons/settings-keyboard.svg";
pub const SET_CHAT: &str = "icons/settings-chat.svg";
pub const SET_USAGE: &str = "icons/settings-usage.svg";
pub const SET_PROVIDERS: &str = "icons/settings-providers.svg";
pub const SET_POOLS: &str = "icons/settings-pools.svg";
pub const SET_AGENTS: &str = "icons/settings-agents.svg";
pub const SET_MEMORY: &str = "icons/settings-memory.svg";
pub const SET_MEDIA: &str = "icons/settings-media.svg";
pub const SET_TOOLS: &str = "icons/settings-tools.svg";
pub const SET_TERMINAL: &str = "icons/settings-terminal.svg";
pub const SET_EXTENSIONS: &str = "icons/settings-extensions.svg";
pub const SET_SKILLS: &str = "icons/settings-skills.svg";
pub const SET_CONNECTORS: &str = "icons/settings-connectors.svg";
pub const SET_HOOKS: &str = "icons/settings-hooks.svg";
pub const SET_SCHEDULE: &str = "icons/settings-schedule.svg";
pub const SET_SERVER: &str = "icons/settings-server.svg";
pub const SET_SECURITY: &str = "icons/settings-security.svg";
pub const SET_SECRETS: &str = "icons/settings-secrets.svg";
pub const SET_NETWORK: &str = "icons/settings-network.svg";
pub const SET_DATA: &str = "icons/settings-data.svg";
pub const SET_BACKUP: &str = "icons/settings-backup.svg";
pub const SET_DIAGNOSTICS: &str = "icons/settings-diagnostics.svg";
pub const SET_ABOUT: &str = "icons/settings-about.svg";
pub const SET_BACK: &str = "icons/settings-back.svg";
/// The wide sidebar's icons and the tab strip's chat icon: Lucide, drawn at the desktop's
/// lighter `--icon-stroke: 1.5`, as the web's sidebar draws them.
pub const SB_EDIT: &str = "sidebar/edit.svg";
pub const SB_SEARCH: &str = "sidebar/search.svg";
pub const SB_CALENDAR: &str = "sidebar/calendar.svg";
pub const SB_FOLDER: &str = "sidebar/folder.svg";
pub const SB_PLUS: &str = "sidebar/plus.svg";
pub const SB_SETTINGS: &str = "sidebar/settings.svg";
pub const SB_X: &str = "sidebar/x.svg";
pub const SB_BACK: &str = "sidebar/back.svg";
pub const SB_LAPTOP: &str = "sidebar/laptop.svg";
pub const SB_MONITOR: &str = "sidebar/monitor.svg";
pub const SB_UPDOWN: &str = "sidebar/updown.svg";
pub const SB_DASHBOARD: &str = "sidebar/dashboard.svg";
pub const SB_USAGE: &str = "sidebar/usage.svg";
pub const MESSAGE_SQUARE: &str = "sidebar/message-square.svg";

/// The settings kit's icons: the web's `SkIcon` Lucide paths, at the desktop's 1.5 stroke.
pub const KIT_SETTINGS: &str = "kit/settings.svg";
pub const KIT_CHAT: &str = "kit/chat.svg";
pub const KIT_PANEL: &str = "kit/panel.svg";
pub const KIT_BELL: &str = "kit/bell.svg";
pub const KIT_KEYBOARD: &str = "kit/keyboard.svg";
pub const KIT_PLUG: &str = "kit/plug.svg";
pub const KIT_LAYERS: &str = "kit/layers.svg";
pub const KIT_BOT: &str = "kit/bot.svg";
pub const KIT_MESSAGES: &str = "kit/messages.svg";
pub const KIT_BRAIN: &str = "kit/brain.svg";
pub const KIT_IMAGE: &str = "kit/image.svg";
pub const KIT_CHART: &str = "kit/chart.svg";
pub const KIT_WRENCH: &str = "kit/wrench.svg";
pub const KIT_PUZZLE: &str = "kit/puzzle.svg";
pub const KIT_BOOK: &str = "kit/book.svg";
pub const KIT_BOLT: &str = "kit/bolt.svg";
pub const KIT_TERMINAL: &str = "kit/terminal.svg";
pub const KIT_WINDOW: &str = "kit/window.svg";
pub const KIT_MONITOR: &str = "kit/monitor.svg";
pub const KIT_FOLDER: &str = "kit/folder.svg";
pub const KIT_KEY: &str = "kit/key.svg";
pub const KIT_NETWORK: &str = "kit/network.svg";
pub const KIT_DATABASE: &str = "kit/database.svg";
pub const KIT_SEARCH: &str = "kit/search.svg";
pub const KIT_BACK: &str = "kit/back.svg";
pub const KIT_RIGHT: &str = "kit/right.svg";
pub const KIT_CHEVRON: &str = "kit/chevron.svg";
pub const KIT_PLUS: &str = "kit/plus.svg";
pub const KIT_X: &str = "kit/x.svg";
pub const KIT_REFRESH: &str = "kit/refresh.svg";
pub const KIT_CHECK: &str = "kit/check.svg";
pub const KIT_EDIT: &str = "kit/edit.svg";
pub const KIT_SUN: &str = "kit/sun.svg";
pub const KIT_MOON: &str = "kit/moon.svg";

/// One icon drawn `size` square and tinted `color`, as the web draws its icons.
pub fn icon(path: &'static str, size: Pixels, color: Hsla) -> impl IntoElement {
    svg()
        .path(path)
        .w(size)
        .h(size)
        .flex_none()
        .text_color(color)
}

/// The asset source the app registers, so `svg().path(...)` finds these icons.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(value) = path
            .strip_prefix("context/")
            .and_then(|path| path.strip_suffix(".svg"))
        {
            // The ring's two layers, so each takes its own colour: the full track, and the arc
            // for a whole percent.
            let arc = if value == "track" {
                r#"<circle cx="10" cy="10" r="8" fill="none" stroke="black" stroke-width="2"/>"#
                    .to_owned()
            } else if let Ok(percent) = value.parse::<u8>() {
                let circumference = std::f64::consts::TAU * 8.;
                let offset = circumference * (1. - f64::from(percent.min(100)) / 100.);
                format!(
                    r#"<circle cx="10" cy="10" r="8" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-dasharray="{circumference}" stroke-dashoffset="{offset}" transform="rotate(-90 10 10)"/>"#
                )
            } else {
                return Ok(None);
            };
            return Ok(Some(Cow::Owned(
                format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20">{arc}</svg>"#
                )
                .into_bytes(),
            )));
        }
        if path == AVATAR_CAMERA {
            return Ok(Some(Cow::Borrowed(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M8 5 9.5 3h5L16 5h4a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1h4Z"/><circle cx="12" cy="12" r="4"/></svg>"#)));
        }
        if let Some(shapes) = sidebar_shapes(path) {
            return Ok(Some(Cow::Owned(sidebar_svg(shapes).into_bytes())));
        }
        if let Some(d) = kit_path(path) {
            return Ok(Some(Cow::Owned(
                sidebar_svg(&format!(r#"<path d="{d}"/>"#)).into_bytes(),
            )));
        }
        if let Some(logo) = provider_logo(path) {
            return Ok(Some(Cow::Borrowed(logo.as_bytes())));
        }
        Ok(markup(path).map(|svg| Cow::Owned(svg.into_bytes())))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// A provider's logo, served under `providers/<id>.svg` from the provider's own adapter.
fn provider_logo(path: &str) -> Option<&'static str> {
    let id = path.strip_prefix("providers/")?.strip_suffix(".svg")?;
    find_provider(id).map(|provider| provider.logo_svg)
}

/// Stroke width and caps match the web's `OUTLINE_ICON_STYLE`. The stroke color
/// is ignored: GPUI paints the icon's alpha in the element's text color.
fn markup(path: &str) -> Option<String> {
    if path == CONTEXT_RING {
        // The web draws this one on a 20-unit box, with a thinner stroke.
        return Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" fill="none" stroke="black" stroke-width="2.2"><circle cx="10" cy="10" r="8"/></svg>"#
                .to_owned(),
        );
    }
    if path == STATUS_RUNNING {
        return Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 14 14" fill="none" stroke="black" stroke-width="1.5"><circle cx="7" cy="7" r="4.25" opacity=".3"/><path d="M3.995 3.995A4.25 4.25 0 0 1 10.005 3.995"/></svg>"#
                .to_owned(),
        );
    }
    // The web's mark is filled, and its chat bubble is drawn at 1.7 units.
    if path == KANTO_MARK {
        return Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" fill="black"><path d="M16 14C16 10 20 8 24 11L43 23V77L24 89C20 92 16 90 16 86Z"/><path d="M46 45 80 15C85 11 89 14 89 19V38C89 42 87 44 84 46L61 59Z"/><path d="M47 56 82 84C87 88 88 92 85 96C82 99 78 97 75 95L45 68C41 64 42 60 47 56Z"/></svg>"#
                .to_owned(),
        );
    }
    if path == CHAT {
        return Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M20 12a7.5 7.5 0 0 1-10.9 6.7L5 20l1.3-4.1A7.5 7.5 0 1 1 20 12Z"/></svg>"#
                .to_owned(),
        );
    }
    if let Some(shapes) = lucide(path) {
        return Some(format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round">{shapes}</svg>"#
        ));
    }
    if let Some(d) = settings_nav_path(path) {
        // The settings navigation draws its icons with a 1.7 stroke, as the web does.
        return Some(format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="{d}"/></svg>"#
        ));
    }
    let shapes = match path {
        PLUS => r#"<path d="M12 5V19M5 12H19"/>"#,
        FORWARD => r#"<path d="M5 12h14m-7-7 7 7-7 7"/>"#,
        RELOAD => r#"<path d="M20 7v5h-5M20 12a8 8 0 1 0-2.3 5.7M20 7l-2.3-2.3"/>"#,
        CODE => r#"<path d="m8 6-6 6 6 6m8-12 6 6-6 6"/>"#,
        GITHUB => {
            r#"<path fill="black" stroke="none" d="M12 1a11 11 0 0 0-3.48 21.44c.55.1.75-.24.75-.53v-2.05c-3.06.66-3.71-1.3-3.71-1.3-.5-1.27-1.22-1.61-1.22-1.61-1-.68.08-.67.08-.67 1.1.08 1.68 1.13 1.68 1.13.98 1.68 2.57 1.2 3.2.92.1-.71.39-1.2.7-1.47-2.44-.28-5.01-1.22-5.01-5.44 0-1.2.43-2.18 1.13-2.95-.11-.28-.49-1.4.11-2.91 0 0 .92-.3 3.02 1.13A10.5 10.5 0 0 1 12 6.32c.94 0 1.88.13 2.76.37 2.1-1.43 3.02-1.13 3.02-1.13.6 1.51.22 2.63.11 2.91.7.77 1.13 1.75 1.13 2.95 0 4.23-2.57 5.16-5.02 5.44.4.34.75 1.01.75 2.04v3.01c0 .3.2.64.76.53A11 11 0 0 0 12 1"/>"#
        }
        YOUTUBE => {
            r#"<path fill="black" stroke="none" fill-rule="evenodd" d="M20 4H4a3 3 0 0 0-3 3v10a3 3 0 0 0 3 3h16a3 3 0 0 0 3-3V7a3 3 0 0 0-3-3ZM10 8v8l7-4Z"/>"#
        }
        STAR => {
            r#"<path d="m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-3-5.6 3 1.1-6.2L3 9.6l6.2-.9z"/>"#
        }
        LAYERS => r#"<path d="m12 3 10 5-10 5L2 8z M2 12l10 5 10-5 M2 16l10 5 10-5"/>"#,
        NEW_CHAT => {
            r#"<path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z"/>"#
        }
        AGENT => {
            r#"<rect x="4" y="7" width="16" height="12" rx="3"/><path d="M9 7V4h6v3"/><circle cx="9" cy="13" r="1"/><circle cx="15" cy="13" r="1"/><path d="M10 17h4"/>"#
        }
        PANEL => {
            r#"<rect x="3" y="3" width="18" height="18" rx="2" ry="2"/><line x1="9" y1="3" x2="9" y2="21"/>"#
        }
        PANEL_RIGHT => r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M15 3v18"/>"#,
        BRANCH => {
            r#"<path d="M6 3v12"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/>"#
        }
        SHIELD => {
            r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/>"#
        }
        EYE => {
            r#"<path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"/><circle cx="12" cy="12" r="3"/>"#
        }
        DASHBOARD => {
            r#"<rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/>"#
        }
        MONITOR => r#"<rect x="2" y="3" width="20" height="14" rx="2"/><path d="M8 21h8m-4-4v4"/>"#,
        CLOCK => r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"#,
        CLOSE => r#"<path d="M18 6L6 18"/><path d="M6 6l12 12"/>"#,
        MORE => {
            r#"<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>"#
        }
        ALERT => r#"<circle cx="12" cy="12" r="9"/><path d="M12 8v4M12 16h.01"/>"#,
        FIND => r#"<circle cx="11" cy="11" r="8"/><path d="M21 21l-4.35-4.35"/>"#,
        TOOL_READ => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16h16V8z M14 2v6h6 M8 12h8 M8 16h5"/>"#,
        TOOL_LIST => r#"<path d="M3 6h18 M3 12h18 M3 18h18"/>"#,
        TOOL_EDIT => r#"<path d="m16 3 5 5-12 12H4v-5z M13 6l5 5"/>"#,
        TOOL_WRITE => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16h16V8z M14 2v6h6 M8 14h8 M12 10v8"/>"#,
        TOOL_COMMAND => r#"<path d="m4 5 6 7-6 7 M13 19h7"/>"#,
        TOOL_SEARCH => r#"<path d="M21 21l-5-5 M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0"/>"#,
        TOOL_FETCH => {
            r#"<path d="M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0 M3 12h18 M12 3c5 5 5 13 0 18-5-5-5-13 0-18"/>"#
        }
        TOOL_DELEGATE => r#"<path d="M4 20V4h7 M4 13h12 M13 10l3 3-3 3 M8 1l3 3-3 3"/>"#,
        TOOL_MEMORY => r#"<path d="M8 3h8v4h4v10h-4v4H8v-4H4V7h4z M9 9h6v6H9z"/>"#,
        TOOL_TODO => r#"<path d="m3 6 2 2 4-4 M12 6h9 m-18 9 2 2 4-4 M12 15h9"/>"#,
        TOOL_OTHER => r#"<path d="m12 3 9 5v8l-9 5-9-5V8z M3 8l9 5 9-5 M12 13v8"/>"#,
        SETTINGS => {
            r#"<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z"/>"#
        }

        ARROW_DOWN => r#"<path d="M12 5v14m-7-7 7 7 7-7"/>"#,
        CHEVRON_DOWN => r#"<path d="M6 9L12 15L18 9"/>"#,
        CHEVRON_RIGHT => r#"<path d="M9 6L15 12L9 18"/>"#,
        CHECK => r#"<path d="m5 12 4 4L19 6"/>"#,
        SEARCH => r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-3.4-3.4"/>"#,
        SEND => r#"<path d="M12 4L12 20M12 4L6 10M12 4L18 10"/>"#,
        MIC => {
            r#"<path d="M9 5a3 3 0 0 1 3-3h0a3 3 0 0 1 3 3v5a3 3 0 0 1-3 3h0a3 3 0 0 1-3-3z"/><path d="M5 10a7 7 0 0 0 14 0M8 21h8m-4-4v4"/>"#
        }
        FOLDER => {
            r#"<path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/>"#
        }
        FILE => {
            r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6"/>"#
        }
        COPY => {
            r#"<rect x="8" y="8" width="11" height="11" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/>"#
        }
        FORK => {
            r#"<circle cx="6" cy="5" r="2"/><circle cx="18" cy="5" r="2"/><circle cx="12" cy="19" r="2"/><path d="M6 7v2c0 3 2 5 6 5s6-2 6-5V7M12 14v3"/>"#
        }
        SET_BACK => r#"<path d="M19 12H5m7 7-7-7 7-7"/>"#,
        _ => return None,
    };
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{shapes}</svg>"#
    ))
}

/// The sidebar's Lucide shapes, as `components/desktop/sidebar/icons.rs` draws them.
fn sidebar_shapes(path: &str) -> Option<&'static str> {
    Some(match path {
        SB_EDIT => {
            r#"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/>"#
        }
        SB_SEARCH => r#"<path d="m21 21-4.34-4.34"/><circle cx="11" cy="11" r="8"/>"#,
        SB_CALENDAR => {
            r#"<path d="M8 2v4"/><path d="M16 2v4"/><rect width="18" height="18" x="3" y="4" rx="2"/><path d="M3 10h18"/>"#
        }
        SB_FOLDER => {
            r#"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"#
        }
        SB_PLUS => r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#,
        SB_SETTINGS => {
            r#"<path d="M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915"/><circle cx="12" cy="12" r="3"/>"#
        }
        SB_X => r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#,
        SB_BACK => r#"<path d="m12 19-7-7 7-7"/><path d="M19 12H5"/>"#,
        SB_LAPTOP => {
            r#"<path d="M18 5a2 2 0 0 1 2 2v8.526a2 2 0 0 0 .212.897l1.068 2.127a1 1 0 0 1-.9 1.45H3.62a1 1 0 0 1-.9-1.45l1.068-2.127A2 2 0 0 0 4 15.526V7a2 2 0 0 1 2-2z"/><path d="M20.054 15.987H3.946"/>"#
        }
        SB_MONITOR => {
            r#"<rect width="20" height="14" x="2" y="3" rx="2"/><path d="M8 21h8"/><path d="M12 17v4"/>"#
        }
        SB_UPDOWN => r#"<path d="m7 15 5 5 5-5"/><path d="m7 9 5-5 5 5"/>"#,
        SB_DASHBOARD => {
            r#"<rect width="7" height="9" x="3" y="3" rx="1"/><rect width="7" height="5" x="14" y="3" rx="1"/><rect width="7" height="9" x="14" y="12" rx="1"/><rect width="7" height="5" x="3" y="16" rx="1"/>"#
        }
        SB_USAGE => r#"<path d="M18 20V10M12 20V4M6 20v-6"/>"#,
        MESSAGE_SQUARE => {
            r#"<path d="M21 15a2 2 0 0 1-2 2H7l-5 4V5a2 2 0 0 1 2-2h15a2 2 0 0 1 2 2Z"/>"#
        }
        _ => return None,
    })
}

/// The lucide shapes the mock's `Icon.svelte` draws for transcript rows.
fn lucide(path: &str) -> Option<&'static str> {
    Some(match path {
        LU_FILE_CODE => {
            r#"<path d="M10 12.5 8 15l2 2.5"/><path d="m14 12.5 2 2.5-2 2.5"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/><path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7z"/>"#
        }
        LU_TERMINAL => r#"<path d="m4 17 6-6-6-6"/><path d="M12 19h8"/>"#,
        LU_PENCIL => {
            r#"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/>"#
        }
        LU_SEARCH => r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>"#,
        LU_BOT => {
            r#"<path d="M12 8V4H8"/><rect width="16" height="12" x="4" y="8" rx="2"/><path d="M2 14h2"/><path d="M20 14h2"/><path d="M15 13v2"/><path d="M9 13v2"/>"#
        }
        LU_CHECKS => r#"<path d="M18 6 7 17l-5-5"/><path d="m22 10-7.5 7.5L13 16"/>"#,
        LU_ALERT => r#"<circle cx="12" cy="12" r="10"/><path d="M12 8v4"/><path d="M12 16h.01"/>"#,
        LU_LOADER => r#"<path d="M21 12a9 9 0 1 1-6.219-8.56"/>"#,
        LU_DICES => {
            r#"<rect width="12" height="12" x="2" y="10" rx="2" ry="2"/><path d="m17.92 14 3.5-3.5a2.24 2.24 0 0 0 0-3l-5-4.92a2.24 2.24 0 0 0-3 0L10 6"/><path d="M6 18h.01M10 14h.01M15 6h.01M18 9h.01"/>"#
        }
        LU_CHECK => r#"<path d="M20 6 9 17l-5-5"/>"#,
        LU_X => r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#,
        LU_CHEVRON_DOWN => r#"<path d="m6 9 6 6 6-6"/>"#,
        LU_CHEVRON_RIGHT => r#"<path d="m9 18 6-6-6-6"/>"#,
        LU_COPY => {
            r#"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#
        }
        LU_PANEL_RIGHT => {
            r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M15 3v18"/>"#
        }
        LU_CODE => r#"<path d="m16 18 6-6-6-6"/><path d="m8 6-6 6 6 6"/>"#,
        _ => return None,
    })
}

fn sidebar_svg(shapes: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">{shapes}</svg>"#
    )
}

/// The settings kit's Lucide paths, as the web's `SkIcon` draws them.
fn kit_path(path: &str) -> Option<&'static str> {
    Some(match path {
        KIT_SETTINGS => "M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915M9 12a3 3 0 1 0 6 0a3 3 0 1 0 -6 0",
        KIT_CHAT => "M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z",
        KIT_PANEL => "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-14a2 2 0 0 1 2 -2zM9 3v18",
        KIT_BELL => "M10.268 21a2 2 0 0 0 3.464 0M3.262 15.326A1 1 0 0 0 4 17h16a1 1 0 0 0 .74-1.673C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8c0 4.499-1.411 5.956-2.738 7.326",
        KIT_KEYBOARD => "M10 8h.01M12 12h.01M14 8h.01M16 12h.01M18 8h.01M6 8h.01M7 16h10M8 12h.01M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-16a2 2 0 0 1 -2 -2v-12a2 2 0 0 1 2 -2z",
        KIT_PLUG => "M12 22v-5M15 8V2M17 8a1 1 0 0 1 1 1v4a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V9a1 1 0 0 1 1-1zM9 8V2",
        KIT_LAYERS => "M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83zM2 12a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 12M2 17a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 17",
        KIT_BOT => "M12 8V4H8M6 8h12a2 2 0 0 1 2 2v8a2 2 0 0 1 -2 2h-12a2 2 0 0 1 -2 -2v-8a2 2 0 0 1 2 -2zM2 14h2M20 14h2M15 13v2M9 13v2",
        KIT_MESSAGES => "M16 10a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 14.286V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2zM20 9a2 2 0 0 1 2 2v10.286a.71.71 0 0 1-1.212.502l-2.202-2.202A2 2 0 0 0 17.172 19H10a2 2 0 0 1-2-2v-1",
        KIT_BRAIN => "M12 18V5M15 13a4.17 4.17 0 0 1-3-4 4.17 4.17 0 0 1-3 4M17.598 6.5A3 3 0 1 0 12 5a3 3 0 1 0-5.598 1.5M17.997 5.125a4 4 0 0 1 2.526 5.77M18 18a4 4 0 0 0 2-7.464M19.967 17.483A4 4 0 1 1 12 18a4 4 0 1 1-7.967-.517M6 18a4 4 0 0 1-2-7.464M6.003 5.125a4 4 0 0 0-2.526 5.77",
        KIT_IMAGE => "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-14a2 2 0 0 1 2 -2zM7 9a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M21 15l-3.086-3.086a2 2 0 0 0-2.828 0L6 21",
        KIT_CHART => "M12 16v5M16 14v7M20 10v11M22 3l-8.646 8.646a.5.5 0 0 1-.708 0L9.354 8.354a.5.5 0 0 0-.707 0L2 15M4 18v3M8 14v7",
        KIT_WRENCH => "M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.106-3.105c.32-.322.863-.22.983.218a6 6 0 0 1-8.259 7.057l-7.91 7.91a1 1 0 0 1-2.999-3l7.91-7.91a6 6 0 0 1 7.057-8.259c.438.12.54.662.219.984z",
        KIT_PUZZLE => "M15.39 4.39a1 1 0 0 0 1.68-.474 2.5 2.5 0 1 1 3.014 3.015 1 1 0 0 0-.474 1.68l1.683 1.682a2.414 2.414 0 0 1 0 3.414L19.61 15.39a1 1 0 0 1-1.68-.474 2.5 2.5 0 1 0-3.014 3.015 1 1 0 0 1 .474 1.68l-1.683 1.682a2.414 2.414 0 0 1-3.414 0L8.61 19.61a1 1 0 0 0-1.68.474 2.5 2.5 0 1 1-3.014-3.015 1 1 0 0 0 .474-1.68l-1.683-1.682a2.414 2.414 0 0 1 0-3.414L4.39 8.61a1 1 0 0 1 1.68.474 2.5 2.5 0 1 0 3.014-3.015 1 1 0 0 1-.474-1.68l1.683-1.682a2.414 2.414 0 0 1 3.414 0z",
        KIT_BOOK => "M12 7v14M3 18a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h5a4 4 0 0 1 4 4 4 4 0 0 1 4-4h5a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1h-6a3 3 0 0 0-3 3 3 3 0 0 0-3-3z",
        KIT_BOLT => "M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z",
        KIT_TERMINAL => "M12 19h8M4 17l6-6-6-6",
        KIT_WINDOW => "M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-16a2 2 0 0 1 -2 -2v-12a2 2 0 0 1 2 -2zM10 4v4M2 8h20M6 4v4",
        KIT_MONITOR => "M4 3h16a2 2 0 0 1 2 2v10a2 2 0 0 1 -2 2h-16a2 2 0 0 1 -2 -2v-10a2 2 0 0 1 2 -2zM8 21L16 21M12 17L12 21",
        KIT_FOLDER => "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z",
        KIT_KEY => "M2.586 17.414A2 2 0 0 0 2 18.828V21a1 1 0 0 0 1 1h3a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h1a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h.172a2 2 0 0 0 1.414-.586l.814-.814a6.5 6.5 0 1 0-4-4zM16 7.5a0.5 0.5 0 1 0 1 0a0.5 0.5 0 1 0 -1 0",
        KIT_NETWORK => "M17 16h4a1 1 0 0 1 1 1v4a1 1 0 0 1 -1 1h-4a1 1 0 0 1 -1 -1v-4a1 1 0 0 1 1 -1zM3 16h4a1 1 0 0 1 1 1v4a1 1 0 0 1 -1 1h-4a1 1 0 0 1 -1 -1v-4a1 1 0 0 1 1 -1zM10 2h4a1 1 0 0 1 1 1v4a1 1 0 0 1 -1 1h-4a1 1 0 0 1 -1 -1v-4a1 1 0 0 1 1 -1zM5 16v-3a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v3M12 12V8",
        KIT_DATABASE => "M3 5a9 3 0 1 0 18 0a9 3 0 1 0 -18 0M3 5V19A9 3 0 0 0 21 19V5M3 12A9 3 0 0 0 21 12",
        KIT_SEARCH => "M21 21l-4.34-4.34M3 11a8 8 0 1 0 16 0a8 8 0 1 0 -16 0",
        KIT_BACK => "M12 19l-7-7 7-7M19 12H5",
        KIT_RIGHT => "M9 18l6-6-6-6",
        KIT_CHEVRON => "M6 9l6 6 6-6",
        KIT_PLUS => "M5 12h14M12 5v14",
        KIT_X => "M18 6 6 18M6 6l12 12",
        KIT_REFRESH => "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5",
        KIT_CHECK => "M20 6 9 17l-5-5",
        KIT_EDIT => "M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497zM15 5l4 4",
        KIT_SUN => "M8 12a4 4 0 1 0 8 0a4 4 0 1 0 -8 0M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41",
        KIT_MOON => "M20.985 12.486a9 9 0 1 1-9.473-9.472c.405-.022.617.46.402.803a6 6 0 0 0 8.268 8.268c.344-.215.825-.004.803.401",
        _ => return None,
    })
}

/// The settings navigation's icon paths, as the web's `SettingsMenuIcon` draws them.
fn settings_nav_path(path: &str) -> Option<&'static str> {
    let d = match path {
        SET_USERS => {
            "M16 20v-2a4 4 0 0 0-4-4H7a4 4 0 0 0-4 4v2M9.5 10a4 4 0 1 0 0-8 4 4 0 0 0 0 8ZM17 11a3 3 0 0 0 0-6M21 20v-2a4 4 0 0 0-3-3.9"
        },
        SET_GENERAL => "m9 3-.7 2.4-2 .9L4 5.7 2 9l1.8 1.7v2.6L2 15l2 3.3 2.3-.6 2 .9L9 21h4l.7-2.4 2-.9 2.3.6 2-3.3-1.8-1.7v-2.6L20 9l-2-3.3-2.3.6-2-.9L13 3H9Zm2 6a3 3 0 1 0 0 6 3 3 0 0 0 0-6",
        SET_CODE => "m8 5-7 7 7 7m8-14 7 7-7 7",
        SET_PROMPT => "m4 5 7 7-7 7M13 19h7",
        SET_PANEL => "M3 3h18v18H3V3Zm6 0v18",
        SET_NOTIFICATIONS => "M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h18c0-2-3-2-3-9ZM10 21h4",
        SET_KEYBOARD => "M3 6h18v12H3V6Zm4 4h.01M11 10h.01M15 10h.01M19 10h.01M7 14h10",
        SET_CHAT => "M5 5h14v10H9l-4 4V5Z",
        SET_USAGE => "M4 20V4M4 20h16M8 16v-4M12 16V8M16 16V5M20 16v-6",
        SET_PROVIDERS => "M8 2v6m8-6v6M5 8h14v4a7 7 0 0 1-14 0V8Zm7 11v3",
        SET_POOLS => "m12 3 10 5-10 5L2 8l10-5Zm-10 9 10 5 10-5M2 16l10 5 10-5",
        SET_AGENTS => "M5 8h14v11H5V8Zm4 4h.01M15 12h.01M9 16h6M12 8V4M9 4h6",
        SET_MEMORY => {
            "M12 3a4 4 0 0 0-4 4v1a4 4 0 0 0-2 7.5A4 4 0 0 0 10 21h2V3Zm0 5h3a3 3 0 0 1 1 5.8V16a3 3 0 0 1-3 3h-1"
        },
        SET_MEDIA => "M3 3h18v18H3V3Zm0 14 6-6 4 4 3-3 5 5M8 7h.01",
        SET_TOOLS => "M14.7 6.3a4 4 0 0 0-5 5L4 17l3 3 5.7-5.7a4 4 0 0 0 5-5l-2.4 2.4-3-3 2.4-2.4Z",
        SET_TERMINAL => "M3 5h18v14H3V5Zm4 4 3 3-3 3M13 15h4",
        SET_EXTENSIONS => "M4 4h6V2h4v2h6v6h2v4h-2v6h-6v2h-4v-2H4v-6H2v-4h2V4Z",
        SET_SKILLS => "M5 4h10a4 4 0 0 1 4 4v12H9a4 4 0 0 1-4-4V4Zm0 12a4 4 0 0 1 4-4h10",
        SET_CONNECTORS => "M8 3v5M16 3v5M5 8h14v4a7 7 0 0 1-14 0V8ZM12 19v3",
        SET_HOOKS => "m13 2-10 12h8l-1 8 11-12h-8l1-8Z",
        SET_SCHEDULE => "M8 2v4M16 2v4M3 10h18M3 5h18v16H3V5ZM8 14h3v3H8v-3",
        SET_SERVER => "M3 4h18v14H3V4ZM12 18v4M8 22h8",
        SET_SECURITY => "M12 3l7 3v5c0 4.8-2.8 8-7 10-4.2-2-7-5.2-7-10V6l7-3Zm-3 9 2 2 4-4",
        SET_SECRETS => "M14 4a5 5 0 1 1-4 8L3 19v3h3v-3h3v-3l3-3M17 7h.01",
        SET_NETWORK => "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0ZM3 12h18M12 3a18 18 0 0 1 0 18 18 18 0 0 1 0-18Z",
        SET_DATA => "M4 6c0-2 16-2 16 0s-16 2-16 0Zm0 0v6c0 2 16 2 16 0V6M4 12v6c0 2 16 2 16 0v-6",
        SET_BACKUP => "M4 4h16v16H4V4ZM8 4v6h8V4M8 20v-6h8v6",
        SET_DIAGNOSTICS => "M2 12h5l3-8 4 16 3-8h5",
        SET_ABOUT => "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20Zm0-11v6M12 7h.01",
        _ => return None,
    };
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_named_icon_has_markup() {
        for path in [
            PLUS,
            FORWARD,
            RELOAD,
            CODE,
            GITHUB,
            YOUTUBE,
            STAR,
            LAYERS,
            ALERT,
            CHEVRON_DOWN,
            CHEVRON_RIGHT,
            CHECK,
            SEARCH,
            SEND,
            FOLDER,
            CONTEXT_RING,
            MIC,
            NEW_CHAT,
            AGENT,
            CHAT,
            PANEL,
            PANEL_RIGHT,
            EYE,
            BRANCH,
            STATUS_RUNNING,
            DASHBOARD,
            MONITOR,
            CLOCK,
            CLOSE,
            SETTINGS,
            KANTO_MARK,
            FIND,
            TOOL_READ,
            TOOL_LIST,
            TOOL_EDIT,
            TOOL_WRITE,
            TOOL_COMMAND,
            TOOL_SEARCH,
            TOOL_FETCH,
            TOOL_DELEGATE,
            TOOL_MEMORY,
            TOOL_TODO,
            TOOL_OTHER,
            LU_FILE_CODE,
            LU_TERMINAL,
            LU_PENCIL,
            LU_SEARCH,
            LU_BOT,
            LU_CHECKS,
            LU_ALERT,
            LU_LOADER,
            LU_CHECK,
            LU_X,
            LU_CHEVRON_DOWN,
            LU_CHEVRON_RIGHT,
            LU_COPY,
            LU_PANEL_RIGHT,
            LU_CODE,
            COPY,
            FORK,
            SHIELD,
            SET_USERS,
            SET_GENERAL,
            SET_CODE,
            SET_PROMPT,
            SET_PANEL,
            SET_NOTIFICATIONS,
            SET_KEYBOARD,
            SET_CHAT,
            SET_USAGE,
            SET_PROVIDERS,
            SET_POOLS,
            SET_AGENTS,
            SET_MEMORY,
            SET_MEDIA,
            SET_TOOLS,
            SET_TERMINAL,
            SET_EXTENSIONS,
            SET_SKILLS,
            SET_CONNECTORS,
            SET_HOOKS,
            SET_SCHEDULE,
            SET_SERVER,
            SET_SECURITY,
            SET_SECRETS,
            SET_NETWORK,
            SET_DATA,
            SET_BACKUP,
            SET_DIAGNOSTICS,
            SET_ABOUT,
            SET_BACK,
        ] {
            let svg = markup(path).expect("the icon is defined");
            assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"), "{path}");
        }
        assert!(markup("icons/missing.svg").is_none());
    }

    #[test]
    fn sidebar_icons_load_at_the_desktop_stroke() {
        for path in [
            SB_EDIT,
            SB_SEARCH,
            SB_CALENDAR,
            SB_FOLDER,
            SB_PLUS,
            SB_SETTINGS,
            SB_X,
            SB_BACK,
            SB_LAPTOP,
            SB_MONITOR,
            SB_UPDOWN,
            SB_DASHBOARD,
            SB_USAGE,
            MESSAGE_SQUARE,
        ] {
            let svg = Assets
                .load(path)
                .unwrap()
                .expect("the sidebar icon is defined");
            let svg = String::from_utf8(svg.into_owned()).unwrap();
            assert!(svg.contains(r#"stroke-width="1.5""#), "{path}");
        }
        assert!(Assets.load("sidebar/missing.svg").unwrap().is_none());
    }

    #[test]
    fn settings_kit_icons_load_at_the_desktop_stroke() {
        for path in [
            KIT_SETTINGS,
            KIT_CHAT,
            KIT_PANEL,
            KIT_BELL,
            KIT_KEYBOARD,
            KIT_PLUG,
            KIT_LAYERS,
            KIT_BOT,
            KIT_MESSAGES,
            KIT_BRAIN,
            KIT_IMAGE,
            KIT_CHART,
            KIT_WRENCH,
            KIT_PUZZLE,
            KIT_BOOK,
            KIT_BOLT,
            KIT_TERMINAL,
            KIT_WINDOW,
            KIT_MONITOR,
            KIT_FOLDER,
            KIT_KEY,
            KIT_NETWORK,
            KIT_DATABASE,
            KIT_SEARCH,
            KIT_BACK,
            KIT_RIGHT,
            KIT_CHEVRON,
            KIT_PLUS,
            KIT_X,
            KIT_REFRESH,
            KIT_CHECK,
            KIT_EDIT,
            KIT_SUN,
            KIT_MOON,
        ] {
            let svg = Assets.load(path).unwrap().expect("the kit icon is defined");
            let svg = String::from_utf8(svg.into_owned()).unwrap();
            assert!(svg.contains(r#"stroke-width="1.5""#), "{path}");
        }
        assert!(Assets.load("kit/missing.svg").unwrap().is_none());
    }
}
