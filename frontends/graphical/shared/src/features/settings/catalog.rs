//! Settings metadata only. Feature owners implement and authorize operations.
use crate::models::AppPlatform;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SettingsTab {
    App,
    Appearance,
    Notifications,
    Shortcuts,
    QuotaUsage,
    Providers,
    PoolsModels,
    ModelOverrides,
    Agents,
    Memory,
    MediaVoice,
    Tools,
    EditorTerminal,
    Browser,
    ExtensionsMcp,
    Skills,
    Connectors,
    Hooks,
    Schedules,
    Machines,
    Devices,
    Secrets,
    NetworkProxies,
    Storage,
    BackupImport,
    Diagnostics,
    AboutUpdates,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsScope {
    Device,
    Machine,
    Project,
    DeviceAndMachine,
}
impl SettingsScope {
    pub(crate) fn label(self, _platform: AppPlatform) -> &'static str {
        match self {
            Self::Device => "Kanto app",
            Self::Machine => "Selected machine",
            Self::Project => "Selected machine / project",
            Self::DeviceAndMachine => "Kanto app and machine",
        }
    }
}

pub(crate) struct Destination {
    pub(crate) tab: SettingsTab,
    pub(crate) title: &'static str,
    pub(crate) slug: &'static str,
    pub(crate) icon: &'static str,
    pub(crate) scope: SettingsScope,
    /// Control names, not hidden credential values or a second command palette.
    pub(crate) controls: &'static str,
}
pub(crate) struct SettingsGroup {
    pub(crate) title: &'static str,
    pub(crate) destinations: &'static [Destination],
}
use SettingsScope::{Device, DeviceAndMachine, Machine, Project};
use SettingsTab::*;
pub(crate) const GROUPS: &[SettingsGroup] = &[
    SettingsGroup { title: "You", destinations: &[
        Destination { tab: App, title: "General", slug: "app", icon: "settings", scope: Device, controls: "device name picture avatar profile startup default machine background language developer visibility advanced response stats context injection transcript reasoning send newline composer animation bottom attachment clipboard draft autosave" },
        Destination { tab: Appearance, title: "Appearance", slug: "appearance", icon: "panel", scope: Device, controls: "theme system light dark interface scale code size font reduced motion density layout" },
        Destination { tab: Notifications, title: "Notifications", slug: "notifications", icon: "notifications", scope: Device, controls: "completion bot question failure schedule low quota exhaustion expiring resets permission sound quiet hours background delivery" },
        Destination { tab: Shortcuts, title: "Keyboard shortcuts", slug: "shortcuts", icon: "keyboard", scope: Device, controls: "search actions custom keymap bindings conflicts reset import export hotkeys" },
    ] },
    SettingsGroup { title: "AI & usage", destinations: &[
        Destination { tab: QuotaUsage, title: "Quota & usage", slug: "quota-usage", icon: "usage", scope: Machine, controls: "overview accounts reports requests statistics trends tokens cost latency first token time reset benefit capacity freshness filters export" },
        Destination { tab: Providers, title: "Providers & accounts", slug: "providers", icon: "providers", scope: Machine, controls: "add connection provider account oauth api key credentials reconnect pause resume label remove user agent endpoint memberships" },
        Destination { tab: PoolsModels, title: "Pools & models", slug: "pools-models", icon: "pools", scope: Machine, controls: "pool alias target mapping routing strategy priority weight capabilities catalog model defaults reasoning effort direct pin failover limits reset policy" },
        Destination { tab: ModelOverrides, title: "Model overrides", slug: "model-overrides", icon: "code", scope: Machine, controls: "per model defaults output limit temperature top p presence frequency penalty stop verbosity format schema" },
        Destination { tab: Agents, title: "Agents", slug: "agents", icon: "agents", scope: Machine, controls: "create duplicate delete avatar name instructions prompt custom delegation subagents profile harness tools limits model pool effort save discard" },
        Destination { tab: Memory, title: "Context & memory", slug: "memory", icon: "memory", scope: Machine, controls: "common instructions role tails cadence compaction native harness threshold context memory mode file agent pinned folder memory budget embedding inspect correct delete export index" },
        Destination { tab: MediaVoice, title: "Media & voice", slug: "media-voice", icon: "media", scope: Machine, controls: "image video transcription speech realtime pool models acquisition privacy devices voices languages native support" },
    ] },
    SettingsGroup { title: "Tools & integrations", destinations: &[
        Destination { tab: Tools, title: "Tools & permissions", slug: "tools", icon: "tools", scope: Project, controls: "builtin provider tools approval policy enabled granted scope path program network sandbox enforcement binding pool pinned account connect" },
        Destination { tab: EditorTerminal, title: "Editor & terminal", slug: "editor-terminal", icon: "terminal", scope: Project, controls: "plain manual vim editor choice command KANTO_EDITOR shell keymap language servers formatter diagnostics lifecycle" },
        Destination { tab: Browser, title: "Browser", slug: "browser", icon: "window", scope: Machine, controls: "profiles add profile default profile agent profile browser access" },
        Destination { tab: ExtensionsMcp, title: "Extensions & MCP", slug: "extensions", icon: "extensions", scope: Project, controls: "installed plugins instruction bundles mcp directory search add import configure enable disable permissions secrets version update uninstall discovery failures" },
        Destination { tab: Skills, title: "Skills", slug: "skills", icon: "skills", scope: Project, controls: "installed global this project both install git url folder preview update remove move copy enable disable claude agents skill.md instructions" },
        Destination { tab: Connectors, title: "Connectors", slug: "connectors", icon: "connectors", scope: Machine, controls: "discord telegram slack external service bot identity destination sender grants action access activity pause reconnect disconnect credentials" },
        Destination { tab: Hooks, title: "Hooks", slug: "hooks", icon: "hooks", scope: Project, controls: "event trigger scripts checks notifications scope filters action permissions timeout order failure policy activity test disabled import" },
        Destination { tab: Schedules, title: "Schedules", slug: "schedules", icon: "schedule", scope: Machine, controls: "prompt project machine agent bot pool timezone time pause edit delete overlap missed occurrence approval limits result run" },
    ] },
    SettingsGroup { title: "Machine & security", destinations: &[
        Destination { tab: Machines, title: "Connected machines", slug: "machines", icon: "server", scope: Machine, controls: "local hosting paired runtime picker status default pair connect disconnect rename machine draft uploads" },
        Destination { tab: Devices, title: "Access & devices", slug: "devices", icon: "security", scope: Machine, controls: "current sessions paired clients grants revoke roles pool secret resource login security audit pairing phones qr ticket" },
        Destination { tab: Secrets, title: "Secrets", slug: "secrets", icon: "secrets", scope: Project, controls: "metadata named secret provider connector mcp service tool hook environment add replace revoke delete expiry consumer reference write only protected" },
        Destination { tab: NetworkProxies, title: "Network & proxies", slug: "network-proxies", icon: "network", scope: Machine, controls: "egress proxy groups endpoints provider account binding bypass inheritance diagnostics transport tls trust verification" },
    ] },
    SettingsGroup { title: "Data & maintenance", destinations: &[
        Destination { tab: Storage, title: "Storage & data", slug: "storage", icon: "data", scope: Machine, controls: "sqlite database local files size attachments saved caches retention cleanup preview vector service" },
        Destination { tab: BackupImport, title: "Import & export", slug: "backup-import", icon: "backup", scope: Machine, controls: "preview data configuration export import collision drafts protected secret backup restore verification recovery" },
        Destination { tab: Diagnostics, title: "Diagnostics", slug: "diagnostics", icon: "diagnostics", scope: DeviceAndMachine, controls: "connection runtime provider status redacted logs export permissions capability metadata refresh billable test" },
        Destination { tab: AboutUpdates, title: "About & updates", slug: "about-updates", icon: "about", scope: DeviceAndMachine, controls: "installed daemon frontend version build update policy check install restart licences licenses" },
    ] },
];
impl SettingsTab {
    pub(crate) fn all() -> impl Iterator<Item = Self> {
        GROUPS
            .iter()
            .flat_map(|group| group.destinations.iter().map(|d| d.tab))
    }
    pub(crate) fn metadata(self) -> &'static Destination {
        GROUPS
            .iter()
            .flat_map(|group| group.destinations)
            .find(|d| d.tab == self)
            .expect("every Settings destination has metadata")
    }
    pub(crate) fn title(self) -> &'static str {
        self.metadata().title
    }
    pub(crate) fn slug(self) -> &'static str {
        self.metadata().slug
    }
    /// The phone's section for a link. A desktop page link opens its first section.
    pub(crate) fn parse(value: &str) -> Option<Self> {
        if value.is_empty() {
            return Some(Self::App);
        }
        Self::all().find(|tab| tab.slug() == value).or_else(|| {
            // The phone keeps its chat choices on its General section.
            let page = DesktopPage::from_slug(value)?;
            page.sections()
                .first()
                .copied()
                .or((page == DesktopPage::Chat).then_some(Self::App))
        })
    }
}

pub(crate) fn matches(query: &str, destination: &Destination) -> bool {
    let haystack = format!("{} {}", destination.title, destination.controls).to_lowercase();
    query
        .split_whitespace()
        .all(|word| haystack.contains(&word.to_lowercase()))
}

/// Desktop settings pages. The wide layout groups the phone's sections into
/// fewer pages; each page lists the sections it holds, so a link to any
/// section opens the page that shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DesktopPage {
    General,
    Chat,
    Appearance,
    Notifications,
    Shortcuts,
    Providers,
    Models,
    Agents,
    Bots,
    Memory,
    Media,
    Usage,
    Tools,
    Extensions,
    Skills,
    Hooks,
    EditorTerminal,
    Browser,
    Machines,
    Projects,
    Secrets,
    Network,
    Data,
}

pub(crate) struct DesktopEntry {
    pub(crate) page: DesktopPage,
    pub(crate) slug: &'static str,
    pub(crate) title: &'static str,
    pub(crate) icon: &'static str,
    /// Machine pages show the machine switcher; App pages always use this device.
    pub(crate) machine: bool,
    /// Phone sections this page shows, in order.
    pub(crate) sections: &'static [SettingsTab],
    /// Search words besides the title and the sections' own words.
    pub(crate) keywords: &'static str,
}

pub(crate) struct DesktopGroup {
    pub(crate) label: &'static str,
    pub(crate) pages: &'static [DesktopEntry],
}

const fn entry(
    page: DesktopPage,
    slug: &'static str,
    title: &'static str,
    icon: &'static str,
    machine: bool,
    sections: &'static [SettingsTab],
    keywords: &'static str,
) -> DesktopEntry {
    DesktopEntry {
        page,
        slug,
        title,
        icon,
        machine,
        sections,
        keywords,
    }
}

pub(crate) const DESKTOP_GROUPS: &[DesktopGroup] = &[
    DesktopGroup { label: "App", pages: &[
        entry(DesktopPage::General, "general", "General", "settings", false, &[App], "your name startup machine open with access developer response stats context confirm delete device"),
        entry(DesktopPage::Chat, "chat", "Chat", "chat", false, &[], "send enter paste attachments copy buttons composer bottom motion tool calls thinking reasoning codemode script transcript"),
        entry(DesktopPage::Appearance, "appearance", "Appearance", "panel", false, &[Appearance], ""),
        entry(DesktopPage::Notifications, "notifications", "Notifications", "bell", false, &[Notifications], ""),
        entry(DesktopPage::Shortcuts, "shortcuts", "Shortcuts", "keyboard", false, &[Shortcuts], ""),
    ] },
    DesktopGroup { label: "AI", pages: &[
        entry(DesktopPage::Providers, "providers", "Providers", "plug", true, &[Providers], ""),
        entry(DesktopPage::Models, "models", "Models", "layers", true, &[PoolsModels, ModelOverrides], ""),
        entry(DesktopPage::Agents, "agents", "Agents", "bot", true, &[Agents], ""),
        entry(DesktopPage::Bots, "bots", "Bots", "messages", true, &[Connectors], "bot defaults copy worktree plain copy engine sandbox container virtual machine remote projects live copy secrets approvals connections telegram discord slack"),
        entry(DesktopPage::Memory, "memory", "Context & memory", "brain", true, &[Memory], ""),
        entry(DesktopPage::Media, "media", "Media & voice", "image", true, &[MediaVoice], ""),
        entry(DesktopPage::Usage, "usage", "Usage", "chart", true, &[QuotaUsage], ""),
    ] },
    DesktopGroup { label: "Tools", pages: &[
        entry(DesktopPage::Tools, "tools", "Tools & permissions", "wrench", true, &[Tools], ""),
        entry(DesktopPage::Extensions, "extensions", "Extensions & MCP", "puzzle", true, &[ExtensionsMcp], ""),
        entry(DesktopPage::Skills, "skills", "Skills", "book", true, &[Skills], "skill SKILL.md agent skills install git url repository folder preview files personal project copy move update remove on off"),
        entry(DesktopPage::Hooks, "hooks", "Hooks", "bolt", true, &[Hooks], ""),
        entry(DesktopPage::EditorTerminal, "editor-terminal", "Editor & terminal", "terminal", true, &[EditorTerminal], ""),
        entry(DesktopPage::Browser, "browser", "Browser", "window", true, &[Browser], "web agent browser access grant read only full none"),
    ] },
    DesktopGroup { label: "Machine", pages: &[
        entry(DesktopPage::Machines, "machines", "Machines", "monitor", true, &[Machines], ""),
        entry(DesktopPage::Projects, "projects", "Projects", "folder", true, &[], "project folder path label bot copy worktree plain copy"),
        entry(DesktopPage::Secrets, "secrets", "Secrets", "key", true, &[Secrets], "token api key password credentials"),
        entry(DesktopPage::Network, "network", "Network", "network", true, &[NetworkProxies], ""),
    ] },
    DesktopGroup { label: "Data & updates", pages: &[
        entry(DesktopPage::Data, "data", "Data & updates", "database", true, &[Storage, BackupImport, AboutUpdates], ""),
    ] },
];

impl DesktopPage {
    pub(crate) fn all() -> impl Iterator<Item = Self> {
        DESKTOP_GROUPS
            .iter()
            .flat_map(|group| group.pages.iter().map(|entry| entry.page))
    }
    pub(crate) fn entry(self) -> &'static DesktopEntry {
        DESKTOP_GROUPS
            .iter()
            .flat_map(|group| group.pages)
            .find(|entry| entry.page == self)
            .expect("every desktop settings page has an entry")
    }
    pub(crate) fn slug(self) -> &'static str {
        self.entry().slug
    }
    pub(crate) fn title(self) -> &'static str {
        self.entry().title
    }
    pub(crate) fn sections(self) -> &'static [SettingsTab] {
        self.entry().sections
    }
    pub(crate) fn from_slug(value: &str) -> Option<Self> {
        Self::all().find(|page| page.slug() == value)
    }
    /// The page that shows a phone section. Machines draws paired devices and
    /// Data & updates draws diagnostics inside another section; Schedules has
    /// no settings page.
    pub(crate) fn holding(tab: SettingsTab) -> Option<Self> {
        match tab {
            SettingsTab::Devices => return Some(Self::Machines),
            SettingsTab::Diagnostics => return Some(Self::Data),
            _ => {}
        }
        Self::all().find(|page| page.sections().contains(&tab))
    }
    /// A desktop slug, or a phone section's slug for the page that holds it.
    pub(crate) fn parse(value: &str) -> Option<Self> {
        if value.is_empty() {
            return Some(Self::General);
        }
        Self::from_slug(value).or_else(|| {
            SettingsTab::all()
                .find(|tab| tab.slug() == value)
                .and_then(Self::holding)
        })
    }
    /// Usage tables need more room than the reading column.
    pub(crate) fn wide(self) -> bool {
        self == Self::Usage
    }
}

pub(crate) fn page_matches(query: &str, entry: &DesktopEntry) -> bool {
    let mut haystack = format!("{} {}", entry.title, entry.keywords);
    for tab in entry.sections {
        let section = tab.metadata();
        haystack.push(' ');
        haystack.push_str(section.title);
        haystack.push(' ');
        haystack.push_str(section.controls);
    }
    words_match(query, &haystack)
}

fn words_match(query: &str, haystack: &str) -> bool {
    let haystack = haystack.to_lowercase();
    query
        .split_whitespace()
        .all(|word| haystack.contains(&word.to_lowercase()))
}

/// A row desktop search can find, with the page it sits on. Titles are
/// exactly as the rows show them.
pub(crate) struct DesktopRow {
    pub(crate) title: &'static str,
    pub(crate) page: DesktopPage,
    pub(crate) keywords: &'static str,
}

const fn row(title: &'static str, page: DesktopPage, keywords: &'static str) -> DesktopRow {
    DesktopRow {
        title,
        page,
        keywords,
    }
}

pub(crate) const DESKTOP_ROWS: &[DesktopRow] = &[
    row("Run commands", DesktopPage::Tools, ""),
    row("Edit files", DesktopPage::Tools, ""),
    row("Web search", DesktopPage::Tools, ""),
    row("Subagents", DesktopPage::Tools, ""),
    row("Todo list", DesktopPage::Tools, ""),
    row("Tool rules", DesktopPage::Tools, ""),
    row("Extensions", DesktopPage::Extensions, ""),
    row("Language tools", DesktopPage::Extensions, ""),
    row("MCP servers", DesktopPage::Extensions, "mcp"),
    row("Global", DesktopPage::Skills, "skills every project global"),
    row(
        "Install from git URL",
        DesktopPage::Skills,
        "skill repository github clone",
    ),
    row(
        "Install from folder",
        DesktopPage::Skills,
        "skill local path",
    ),
    row("Editor", DesktopPage::EditorTerminal, ""),
    row("Vim keys", DesktopPage::EditorTerminal, ""),
    row("Shell", DesktopPage::EditorTerminal, ""),
    row("Language servers", DesktopPage::EditorTerminal, "lsp"),
    row("Use the microphone", DesktopPage::Media, "mic"),
    row("Microphone", DesktopPage::Media, "mic input"),
    row("Speaker", DesktopPage::Media, "output audio"),
    row("Read replies aloud", DesktopPage::Media, ""),
    row("Image generation", DesktopPage::Media, ""),
    row("Video generation", DesktopPage::Media, ""),
    row("Transcription", DesktopPage::Media, ""),
    row("Speech", DesktopPage::Media, ""),
    row("Realtime voice", DesktopPage::Media, ""),
    row("Send media to the provider", DesktopPage::Media, ""),
    row("Machines", DesktopPage::Machines, "pair"),
    row("Projects", DesktopPage::Projects, "folder path"),
    row(
        "Copies made as",
        DesktopPage::Projects,
        "bot copy worktree plain",
    ),
    row("Paired devices", DesktopPage::Machines, "phone pair"),
    row("Proxy", DesktopPage::Network, "http socks"),
    row("Per-service proxies", DesktopPage::Network, ""),
    row("Database", DesktopPage::Data, "storage sqlite"),
    row("Files", DesktopPage::Data, ""),
    row("Saved items", DesktopPage::Data, ""),
    row("Attachments", DesktopPage::Data, ""),
    row("Memory index", DesktopPage::Data, ""),
    row("Usage history", DesktopPage::Data, ""),
    row("Export", DesktopPage::Data, ""),
    row("Import", DesktopPage::Data, ""),
    row("Version", DesktopPage::Data, "update"),
    row("Diagnostics", DesktopPage::Data, "logs debug"),
    row("Licenses", DesktopPage::Data, ""),
    row("Add provider", DesktopPage::Providers, ""),
    row("API key", DesktopPage::Providers, "token secret"),
    row("5-hour limit", DesktopPage::Providers, ""),
    row("Weekly limit", DesktopPage::Providers, ""),
    row("Balance", DesktopPage::Providers, ""),
    row(
        "Filters",
        DesktopPage::Usage,
        "account model project agent result",
    ),
    row("Export", DesktopPage::Usage, "csv json download"),
    row("Totals", DesktopPage::Usage, ""),
    row("Breakdown", DesktopPage::Usage, ""),
    row("Activity", DesktopPage::Usage, ""),
    row("Recent requests", DesktopPage::Usage, ""),
    row("Profiles", DesktopPage::Browser, "add profile default"),
    row("Agent profile", DesktopPage::Browser, "where agents browse"),
    row(
        "Agent access",
        DesktopPage::Browser,
        "read only full none grant",
    ),
    row("Templates", DesktopPage::Hooks, ""),
    row("Lint after edits", DesktopPage::Hooks, ""),
    row("Run tests before finishing", DesktopPage::Hooks, ""),
    row("Message me when a run ends", DesktopPage::Hooks, ""),
    row("Run tests before git push", DesktopPage::Hooks, ""),
    row("Add hook", DesktopPage::Hooks, ""),
    row("Import hooks", DesktopPage::Hooks, ""),
    row("Telegram", DesktopPage::Bots, ""),
    row("Discord", DesktopPage::Bots, ""),
    row("Slack", DesktopPage::Bots, ""),
    row(
        "Project copies",
        DesktopPage::Bots,
        "bot defaults worktree plain copy",
    ),
    row("New bot", DesktopPage::Bots, ""),
    row("Open with", DesktopPage::General, ""),
    row("Startup machine", DesktopPage::General, ""),
    row("Your name", DesktopPage::General, "display name"),
    row(
        "New chats start with",
        DesktopPage::General,
        "access read only workspace write unrestricted",
    ),
    row("Send with", DesktopPage::Chat, ""),
    row("Paste files as attachments", DesktopPage::Chat, ""),
    row("Composer at the bottom", DesktopPage::Chat, ""),
    row("Composer motion", DesktopPage::Chat, "animation"),
    row("Copy buttons", DesktopPage::Chat, "clipboard"),
    row("Response stats", DesktopPage::General, ""),
    row("Show context sent to the model", DesktopPage::General, ""),
    row("Confirm before delete", DesktopPage::General, ""),
    row("Developer mode", DesktopPage::General, ""),
    row("Color scheme", DesktopPage::Appearance, ""),
    row("Themes", DesktopPage::Appearance, ""),
    row("Accent color", DesktopPage::Appearance, ""),
    row("Diff colors", DesktopPage::Appearance, ""),
    row("Chat background", DesktopPage::Appearance, ""),
    row("Background effect", DesktopPage::Appearance, ""),
    row("Density", DesktopPage::Appearance, "compact spacing"),
    row("Chat width", DesktopPage::Appearance, ""),
    row("Reduce motion", DesktopPage::Appearance, "animation"),
    row("Code font", DesktopPage::Appearance, ""),
    row("Wrap long lines", DesktopPage::Appearance, ""),
    row("Tool calls", DesktopPage::Chat, ""),
    row(
        "Thinking",
        DesktopPage::Chat,
        "reasoning thought compressed compact full",
    ),
    row("Codemode calls", DesktopPage::Chat, "script"),
    row("Run finished", DesktopPage::Notifications, ""),
    row("A bot needs your OK", DesktopPage::Notifications, ""),
    row("Run failed", DesktopPage::Notifications, ""),
    row("Quota low", DesktopPage::Notifications, ""),
    row("Scheduled results", DesktopPage::Notifications, "schedule"),
    row(
        "Expiring reset benefits",
        DesktopPage::Notifications,
        "quota reset",
    ),
    row("Sound when a chat ends", DesktopPage::Notifications, ""),
    row("Mute on a schedule", DesktopPage::Notifications, ""),
    row("Leader key", DesktopPage::Shortcuts, "keybinding"),
    row("Add keybinding", DesktopPage::Shortcuts, ""),
    row("Default for new chats", DesktopPage::Models, ""),
    row("Pools", DesktopPage::Models, ""),
    row("Add pool", DesktopPage::Models, ""),
    row(
        "All models",
        DesktopPage::Models,
        "scripts quickjs codemode",
    ),
    row(
        "Models",
        DesktopPage::Models,
        "overrides temperature top p output limit stop sequences",
    ),
    row("Add agent", DesktopPage::Agents, ""),
    row("Reminder file", DesktopPage::Agents, ""),
    row("Instructions for every agent", DesktopPage::Memory, ""),
    row("Memory", DesktopPage::Memory, "remember"),
    row("Memory size", DesktopPage::Memory, ""),
    row("Saved memories", DesktopPage::Memory, ""),
    row("Compact at", DesktopPage::Memory, "compaction context"),
    row("Prefer native compaction", DesktopPage::Memory, ""),
    row("Goal turn limit", DesktopPage::Memory, ""),
    row("Limit each chat", DesktopPage::Memory, "budget"),
    row("Mode", DesktopPage::Memory, ""),
    row("Agent model", DesktopPage::Memory, ""),
    row("Embeddings", DesktopPage::Memory, ""),
    row("Send memories to this account", DesktopPage::Memory, ""),
    row("Search model", DesktopPage::Memory, ""),
];

/// Rows whose title and words hold every word of the query, at most twelve.
pub(crate) fn row_hits(query: &str) -> Vec<&'static DesktopRow> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    DESKTOP_ROWS
        .iter()
        .filter(|row| words_match(query, &format!("{} {}", row.title, row.keywords)))
        .take(12)
        .collect()
}
