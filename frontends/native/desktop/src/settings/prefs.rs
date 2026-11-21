//! Device-local desktop preferences, loaded at startup and applied to all windows.
use kanto_contracts::{
    device_preferences::{
        CodemodeCallView, NotificationPreferences, SendShortcut, StartupMachine, ThinkingView,
        ToolCallView,
    },
    runs::access::AccessScope,
};
use kanto_frontend_shared::presentation::appearance::{
    is_scale, CODE_SIZES, DEFAULT_CODE_SIZE, DEFAULT_SCALE,
};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        OnceLock, RwLock,
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MotionChoice {
    #[default]
    System,
    On,
    Off,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenWith {
    #[default]
    LastChat,
    NewChat,
    Dashboard,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Palette {
    #[default]
    Kanto,
    Ocean,
    Grove,
    Ember,
    Iris,
    Rose,
}
impl Palette {
    pub const ALL: [Self; 6] = [
        Self::Kanto,
        Self::Ocean,
        Self::Grove,
        Self::Ember,
        Self::Iris,
        Self::Rose,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Kanto => "Kanto",
            Self::Ocean => "Ocean",
            Self::Grove => "Grove",
            Self::Ember => "Ember",
            Self::Iris => "Iris",
            Self::Rose => "Rose",
        }
    }
    pub fn accent(self, dark: bool) -> u32 {
        match (self, dark) {
            (Self::Kanto, _) => 0x2f80ed,
            (Self::Ocean, false) => 0x0a84c6,
            (Self::Ocean, true) => 0x4db7e8,
            (Self::Grove, false) => 0x1f8a5b,
            (Self::Grove, true) => 0x4cc38a,
            (Self::Ember, false) => 0xc8571f,
            (Self::Ember, true) => 0xf08a4b,
            (Self::Iris, false) => 0x7a4fd6,
            (Self::Iris, true) => 0xa98bf0,
            (Self::Rose, false) => 0xc9356f,
            (Self::Rose, true) => 0xef6fa0,
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiffColors {
    #[default]
    Default,
    Colorblind,
    HighContrast,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub theme: ThemeChoice,
    pub interface_scale: u16,
    pub code_size: u16,
    pub reduced_motion: MotionChoice,
    pub send_shortcut: SendShortcut,
    pub composer_bottom: bool,
    pub composer_motion: bool,
    pub allow_copy: bool,
    pub paste_files: bool,
    pub open_with: OpenWith,
    pub access: AccessScope,
    pub confirm_delete: bool,
    pub tool_calls: ToolCallView,
    pub thinking: ThinkingView,
    pub codemode_calls: CodemodeCallView,
    pub response_stats: bool,
    pub show_context: bool,
    pub notifications: NotificationPreferences,
    pub notifications_allowed: bool,
    pub theme_light: Palette,
    pub theme_dark: Palette,
    pub accent: Option<u32>,
    pub diff_colors: DiffColors,
    pub compact_density: bool,
    pub wide_chat: bool,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            interface_scale: DEFAULT_SCALE,
            code_size: DEFAULT_CODE_SIZE,
            reduced_motion: MotionChoice::System,
            send_shortcut: SendShortcut::Enter,
            composer_bottom: false,
            composer_motion: true,
            allow_copy: true,
            paste_files: true,
            open_with: OpenWith::LastChat,
            access: AccessScope::WorkspaceWrite,
            confirm_delete: true,
            tool_calls: ToolCallView::default(),
            thinking: ThinkingView::default(),
            codemode_calls: CodemodeCallView::default(),
            response_stats: false,
            show_context: false,
            notifications: NotificationPreferences::default(),
            notifications_allowed: false,
            theme_light: Palette::Kanto,
            theme_dark: Palette::Kanto,
            accent: None,
            diff_colors: DiffColors::Default,
            compact_density: false,
            wide_chat: false,
        }
    }
}
static PREFS: OnceLock<RwLock<Prefs>> = OnceLock::new();
static GENERATION: AtomicU64 = AtomicU64::new(0);
static SYSTEM_REDUCES_MOTION: AtomicBool = AtomicBool::new(false);
fn store() -> &'static RwLock<Prefs> {
    PREFS.get_or_init(|| RwLock::new(Prefs::default()))
}
pub fn current() -> Prefs {
    *store().read().unwrap()
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SaveError;

#[derive(Default)]
pub(super) struct Feedback(Option<(&'static str, &'static str)>);

impl Feedback {
    pub(super) fn record(&mut self, action: &'static str, result: Result<(), &'static str>) {
        self.0 = result.err().map(|message| (action, message));
    }

    pub(super) fn message(&self, action: &str) -> Option<&'static str> {
        self.0
            .filter(|(key, _)| *key == action)
            .map(|(_, message)| message)
    }
}
pub fn send_shortcut() -> SendShortcut {
    current().send_shortcut
}
pub fn copy_allowed() -> bool {
    current().allow_copy
}
pub fn scale_factor() -> f32 {
    f32::from(current().interface_scale) / 100.
}
pub fn reduces_motion() -> bool {
    match current().reduced_motion {
        MotionChoice::On => true,
        MotionChoice::Off => false,
        MotionChoice::System => SYSTEM_REDUCES_MOTION.load(Ordering::Relaxed),
    }
}
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}
/// Publish only after the settings file was saved successfully.
pub fn set(prefs: Prefs) -> Result<(), SaveError> {
    write_and_publish(store(), &file().ok_or(SaveError)?, prefs)?;
    GENERATION.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

fn write_and_publish(
    store: &RwLock<Prefs>,
    path: &std::path::Path,
    prefs: Prefs,
) -> Result<(), SaveError> {
    let mut current = store.write().unwrap();
    std::fs::create_dir_all(path.parent().ok_or(SaveError)?).map_err(|_| SaveError)?;
    let raw = serde_json::to_vec(&document(prefs)).map_err(|_| SaveError)?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, raw)
        .and_then(|_| std::fs::rename(&temporary, path))
        .map_err(|_| SaveError)?;
    *current = prefs;
    Ok(())
}
pub fn init() {
    let saved = file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|raw| parse(&raw).ok())
        .unwrap_or_default();
    *store().write().unwrap() = saved;
    super::appearance::background::init();
    let reduced = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "enable-animations"])
        .output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "false");
    SYSTEM_REDUCES_MOTION.store(reduced, Ordering::Relaxed);
}
fn parse(raw: &str) -> Result<Prefs, serde_json::Error> {
    let mut value: Value = serde_json::from_str(raw)?;
    kanto_contracts::device_preferences::upgrade_saved_notifications(&mut value);
    let mut prefs = Prefs::default();
    prefs.theme = match value["theme"].as_str() {
        Some("light") => ThemeChoice::Light,
        Some("dark") => ThemeChoice::Dark,
        _ => ThemeChoice::System,
    };
    prefs.reduced_motion = match value["reduced_motion"].as_str() {
        Some("on") => MotionChoice::On,
        Some("off") => MotionChoice::Off,
        _ => MotionChoice::System,
    };
    prefs.open_with = match value["open_with"].as_str() {
        Some("NewChat") => OpenWith::NewChat,
        Some("Dashboard") => OpenWith::Dashboard,
        _ => OpenWith::LastChat,
    };
    prefs.theme_light = palette(&value["theme_light"]);
    prefs.theme_dark = palette(&value["theme_dark"]);
    prefs.diff_colors = match value["diff_colors"].as_str() {
        Some("Colorblind") => DiffColors::Colorblind,
        Some("HighContrast") => DiffColors::HighContrast,
        _ => DiffColors::Default,
    };
    prefs.accent = value["accent"].as_u64().and_then(|v| u32::try_from(v).ok());
    prefs.interface_scale = value["interface_scale"]
        .as_u64()
        .and_then(|v| u16::try_from(v).ok())
        .unwrap_or(DEFAULT_SCALE);
    prefs.code_size = value["code_size"]
        .as_u64()
        .and_then(|v| u16::try_from(v).ok())
        .unwrap_or(DEFAULT_CODE_SIZE);
    prefs.send_shortcut =
        serde_json::from_value(value["send_shortcut"].clone()).unwrap_or_default();
    prefs.tool_calls = serde_json::from_value(value["tool_calls"].clone()).unwrap_or_default();
    prefs.thinking = serde_json::from_value(value["thinking"].clone()).unwrap_or_default();
    prefs.codemode_calls =
        serde_json::from_value(value["codemode_calls"].clone()).unwrap_or_default();
    prefs.access =
        serde_json::from_value(value["access"].clone()).unwrap_or(AccessScope::WorkspaceWrite);
    prefs.notifications =
        serde_json::from_value(value["notifications"].clone()).unwrap_or_default();
    for (field, target) in [
        ("allow_copy", &mut prefs.allow_copy),
        ("composer_bottom", &mut prefs.composer_bottom),
        ("composer_motion", &mut prefs.composer_motion),
        ("paste_files", &mut prefs.paste_files),
        ("notifications_allowed", &mut prefs.notifications_allowed),
        ("confirm_delete", &mut prefs.confirm_delete),
        ("response_stats", &mut prefs.response_stats),
        ("show_context", &mut prefs.show_context),
        ("compact_density", &mut prefs.compact_density),
        ("wide_chat", &mut prefs.wide_chat),
    ] {
        if let Some(value) = value[field].as_bool() {
            *target = value;
        }
    }
    if !is_scale(prefs.interface_scale) {
        prefs.interface_scale = DEFAULT_SCALE;
    }
    if !CODE_SIZES.contains(&prefs.code_size) {
        prefs.code_size = DEFAULT_CODE_SIZE;
    }
    if prefs.accent.is_some_and(|v| v > 0xffffff) {
        prefs.accent = None;
    }
    if prefs.notifications.quiet_hours.is_some_and(|v| !v.valid()) {
        prefs.notifications.quiet_hours = None;
    }
    Ok(prefs)
}
fn palette(value: &Value) -> Palette {
    Palette::ALL
        .into_iter()
        .find(|p| Some(p.name()) == value.as_str())
        .unwrap_or_default()
}
fn document(p: Prefs) -> Value {
    json!({ "theme": match p.theme { ThemeChoice::System => "system", ThemeChoice::Light => "light", ThemeChoice::Dark => "dark" },
        "reduced_motion": match p.reduced_motion { MotionChoice::System => "system", MotionChoice::On => "on", MotionChoice::Off => "off" },
        "interface_scale": p.interface_scale, "code_size": p.code_size, "send_shortcut": p.send_shortcut, "allow_copy": p.allow_copy, "paste_files": p.paste_files,
        "composer_bottom": p.composer_bottom, "composer_motion": p.composer_motion,
        "open_with": format!("{:?}", p.open_with), "access": p.access, "confirm_delete": p.confirm_delete,
        "tool_calls": p.tool_calls, "thinking": p.thinking, "codemode_calls": p.codemode_calls, "response_stats": p.response_stats, "show_context": p.show_context,
        "notifications": p.notifications, "notifications_allowed": p.notifications_allowed, "theme_light": p.theme_light.name(), "theme_dark": p.theme_dark.name(),
        "accent": p.accent, "diff_colors": format!("{:?}", p.diff_colors), "compact_density": p.compact_density, "wide_chat": p.wide_chat })
}
pub(super) fn file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("kanto/desktop-settings.json"))
}

/// The desktop pin is device-local and independent of the shell's default machine.
pub(crate) fn startup_machine() -> StartupMachine {
    file()
        .and_then(|path| std::fs::read(path.with_file_name("startup-machine.json")).ok())
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

pub(super) fn set_startup_machine(machine: &StartupMachine) -> Result<(), SaveError> {
    let path = file()
        .ok_or(SaveError)?
        .with_file_name("startup-machine.json");
    let parent = path.parent().ok_or(SaveError)?;
    std::fs::create_dir_all(parent).map_err(|_| SaveError)?;
    let raw = serde_json::to_vec(machine).map_err(|_| SaveError)?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, raw)
        .and_then(|_| std::fs::rename(temporary, path))
        .map_err(|_| SaveError)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_write_preserves_preferences() {
        let old = Prefs::default();
        let store = RwLock::new(old);
        let next = Prefs {
            theme: ThemeChoice::Dark,
            ..old
        };
        let path = std::env::current_exe()
            .unwrap()
            .join("desktop-settings.json");
        assert_eq!(write_and_publish(&store, &path, next), Err(SaveError));
        assert_eq!(*store.read().unwrap(), old);
    }

    #[test]
    fn feedback_belongs_to_the_action_that_failed() {
        let mut page = Feedback::default();
        let message = "Couldn't save the general settings. Try again.";
        page.record("open-with", Err(message));
        assert_eq!(page.message("open-with"), Some(message));
        assert_eq!(page.message("density"), None);
        page.record("open-with", Ok(()));
        assert_eq!(page.message("open-with"), None);
    }

    #[test]
    fn saved_choices_round_trip_and_unknown_values_fall_back() {
        let saved = Prefs {
            theme: ThemeChoice::Dark,
            interface_scale: 125,
            code_size: 14,
            reduced_motion: MotionChoice::Off,
            send_shortcut: SendShortcut::ControlEnter,
            composer_bottom: true,
            composer_motion: false,
            allow_copy: false,
            open_with: OpenWith::Dashboard,
            access: AccessScope::FullAccess,
            confirm_delete: false,
            theme_light: Palette::Ocean,
            theme_dark: Palette::Rose,
            accent: Some(0x8b5cf6),
            diff_colors: DiffColors::Colorblind,
            compact_density: true,
            wide_chat: true,
            ..Prefs::default()
        };
        assert_eq!(parse(&document(saved).to_string()).unwrap(), saved);
        assert_eq!(
            parse(r#"{"theme":"neon","interface_scale":37,"code_size":99}"#).unwrap(),
            Prefs::default()
        );
    }
    #[test]
    fn notification_and_general_choices_round_trip() {
        let mut saved = Prefs::default();
        saved.tool_calls = ToolCallView::Compressed;
        saved.thinking = ThinkingView::Compact;
        saved.codemode_calls = CodemodeCallView::Script;
        saved.response_stats = true;
        saved.show_context = true;
        saved.notifications.completion = true;
        saved.notifications.sound = true;
        saved.notifications.quiet_hours = Some(kanto_contracts::device_preferences::QuietHours {
            start_minute: 1320,
            end_minute: 420,
        });
        assert_eq!(parse(&document(saved).to_string()).unwrap(), saved);
        let normalized = parse(r#"{"accent":16777216,"notifications":{"quiet_hours":{"start_minute":0,"end_minute":0}},"allow_copy":false}"#).unwrap();
        assert_eq!(normalized.accent, None);
        assert_eq!(normalized.notifications.quiet_hours, None);
        assert!(!normalized.allow_copy);
    }
}
