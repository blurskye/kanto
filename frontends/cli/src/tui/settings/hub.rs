//! `/settings`: one window with sections on the left and rows on the right.
//!
//! Rows save through the same writes the other settings screens use: one write
//! at a time, compare-and-set on the revision, and a failed write keeps the old
//! value and shows its error on that row. MCP, Skills, Memory and Context keep
//! their own owners and draw in the right pane.
pub(in crate::tui) mod backup;
pub(in crate::tui) mod browser;
mod keys;
mod leader;
mod mount;
pub(super) mod render;
mod rows;
mod search;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(in crate::tui) use tests::dump_settings_scenes;

use crate::tui::{editor::Editor, events::RequestOwner, sessions::ResourceBlockers};
use kanto_client::{
    bots::BotConnection,
    configuration::ConfigurationConnection,
    connection::ClientError,
    connectors::ConnectorConnection,
    extension_settings::ExtensionSettingsConnection,
    hooks::HooksConnection,
    machines::MachinesConnection,
    mcp_settings::McpSettingsConnection,
    native::NativeConnection,
    network_settings::NetworkSettingsConnection,
    permissions_settings::PermissionsSettingsConnection,
    projects::ProjectConnection,
    providers::{pools::PoolsConnection, ProviderAccountsConnection, ProviderCatalogConnection},
    secrets::SecretsConnection,
    update_metadata::UpdateMetadataConnection,
};
use kanto_contracts::connectors::*;
use kanto_contracts::data_maintenance::DiagnosticsView;
use kanto_contracts::device_preferences::{
    CodemodeCallView, DevicePreferences, ThinkingView, ToolCallView,
};
use kanto_contracts::extension_settings::*;
use kanto_contracts::hooks::*;
use kanto_contracts::providers::{catalog::ModelProtocol, pools::*};
use kanto_contracts::runs::access::AccessScope;
use kanto_contracts::update_metadata::{InstallationMetadata, UpdateCheck, UpdateSupport};
use kanto_contracts::{bots::Bot, projects::ProjectDirectory};
use kanto_contracts::{
    configuration::{Codemode, Configuration, SearchSettings, StoredAgent},
    conversations::sessions::DefaultRuntimeSelection,
    providers::{
        accounts::{
            AccountRefreshView, ConnectProviderAccountRequest, OAuthAttemptView, OAuthFlow,
            OAuthStartIntent, ProviderAccountView, RefreshProviderAccountRequest,
            UpdateProviderAccountRequest,
        },
        inventory::all_providers,
        metadata::AuthType,
        operations::ProviderOperation,
        usage::ProviderUsageView,
        ThinkingVariant,
    },
    tools::policy::{SaveToolPolicy, ToolPolicyView, ToolRule},
};
use kanto_contracts::{
    network_settings::*,
    secrets::{SecretConsumerKind, SecretState, SecretView},
};
use kanto_frontend_shared::presentation::provider_accounts::operation_id;

/// The sections, in the order the left list shows them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::tui) enum Section {
    #[default]
    General,
    Agents,
    Bots,
    Chat,
    Appearance,
    Shortcuts,
    Accounts,
    Pools,
    ModelDefaults,
    Search,
    Tools,
    Mcp,
    Extensions,
    Hooks,
    Skills,
    Memory,
    Context,
    Editor,
    Network,
    Machines,
    Browser,
    Diagnostics,
    Backup,
    Updates,
}
impl Section {
    pub(super) const ALL: [Section; 18] = [
        Self::General,
        Self::Chat,
        Self::Appearance,
        Self::Shortcuts,
        Self::Accounts,
        Self::Pools,
        Self::Agents,
        Self::Bots,
        Self::Context,
        Self::Tools,
        Self::Extensions,
        Self::Skills,
        Self::Hooks,
        Self::Editor,
        Self::Machines,
        Self::Network,
        Self::Browser,
        Self::Updates,
    ];

    fn group(self) -> &'static str {
        match self {
            Self::General | Self::Chat | Self::Appearance | Self::Shortcuts => "App",
            Self::Accounts
            | Self::Pools
            | Self::ModelDefaults
            | Self::Agents
            | Self::Bots
            | Self::Context
            | Self::Memory => "AI",
            Self::Tools
            | Self::Search
            | Self::Extensions
            | Self::Mcp
            | Self::Skills
            | Self::Hooks
            | Self::Editor => "Tools",
            Self::Machines | Self::Network | Self::Browser => "Machine",
            Self::Backup | Self::Diagnostics | Self::Updates => "Data",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Agents => "Agents",
            Self::Bots => "Bots",
            Self::Chat => "Chat",
            Self::Appearance => "Appearance",
            Self::Shortcuts => "Shortcuts",
            Self::Accounts => "Providers",
            Self::Pools => "Pools & models",
            Self::ModelDefaults => "Defaults",
            Self::Search => "Search",
            Self::Tools => "Tools & permissions",
            Self::Mcp => "MCP",
            Self::Extensions => "Extensions & MCP",
            Self::Hooks => "Hooks",
            Self::Skills => "Skills",
            Self::Memory => "Memory",
            Self::Context => "Context & memory",
            Self::Editor => "Editor & terminal",
            Self::Network => "Network",
            Self::Browser => "Browser",
            Self::Machines => "Machines",
            Self::Diagnostics => "Diagnostics",
            Self::Backup => "Backup",
            Self::Updates => "Data & updates",
        }
    }
    /// The screens that already own their state and draw themselves in the pane.
    pub(super) fn embedded(self) -> bool {
        matches!(
            self,
            Self::Mcp | Self::Skills | Self::Memory | Self::Context
        )
    }
    pub(super) fn rail(self) -> Self {
        match self {
            Self::ModelDefaults => Self::Pools,
            Self::Memory => Self::Context,
            Self::Search => Self::Tools,
            Self::Mcp => Self::Extensions,
            Self::Diagnostics | Self::Backup => Self::Updates,
            section => section,
        }
    }

    fn pages(self) -> &'static [(Self, &'static str)] {
        match self.rail() {
            Self::Pools => &[(Self::Pools, "Pools"), (Self::ModelDefaults, "Defaults")],
            Self::Context => &[(Self::Context, "Context"), (Self::Memory, "Memory")],
            Self::Tools => &[(Self::Tools, "Permissions"), (Self::Search, "Search")],
            Self::Extensions => &[(Self::Extensions, "Extensions"), (Self::Mcp, "MCP")],
            Self::Updates => &[
                (Self::Updates, "Updates"),
                (Self::Backup, "Backup"),
                (Self::Diagnostics, "Diagnostics"),
            ],
            _ => &[],
        }
    }

    pub(super) fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|s| *s == self.rail())
            .unwrap_or(0)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Pane {
    #[default]
    Sections,
    Rows,
}

/// What a row is. Errors, modals and actions all find their row through this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Id {
    DisplayName,
    ThisDevice,
    MachineName,
    PairedDevices,
    RevokeDevice(String),
    HooksImport,
    HooksJson,
    HooksPreview,
    HooksCommit,
    HooksCancel,
    Extension(String),
    ExtensionFile,
    ExtensionAdd,
    ExtensionBack,
    ExtensionUpdate,
    ExtensionCancel,
    ExtensionMore,
    ExtensionVersions,
    ExtensionOlder,
    ExtensionRestore(i64),
    ExtensionUninstall,
    Connection(String),
    ConnectionField(String, ConnectionField),
    PeopleBack,
    AddPerson,
    Person(String),
    MorePeople,
    PersonField(String, PersonField),
    AddAgent,
    Agent(String),
    AgentField(String, AgentField),
    CheckUpdate,
    LeaderKey,
    ImportFile,
    ImportBot,
    ImportCollision(u16),
    ImportApply,
    BrowserAdd,
    BrowserDefault,
    BrowserAgent,
    CheckDiagnostics,
    ExportDiagnostics,
    DiagnosticFact(usize),
    Proxy,
    AddProxy,
    AddService,
    ServiceRoute(NetworkScope),
    ProxyEndpoint(usize),
    ProxyField(ProxyField),
    CheckNetwork,
    Model,
    Transcript(TranscriptRow),
    ReduceMotion,
    Effort,
    Access,
    Codemode,
    ModelControls,
    Editor(EditorFlag),
    EditorChoice,
    EditorCommand,
    Shell,
    ProgramField(ProgramField),
    Language(usize),
    AddLanguage,
    LanguageField(LanguageField),
    Tool(String),
    ToolGroup(usize),
    AddToolRule,
    ToolRule(String),
    RuleApproval,
    RuleTarget(RuleTarget),
    RuleSave,
    RuleCancel,
    RuleRemove,
    AddPool,
    Pool(String),
    PoolName(String),
    PoolAdd(String),
    PoolRoute(String, usize, usize),
    PoolRouting(String, PoolRouting),
    PoolSave,
    PoolCancel,
    PoolDelete,
    AddAccount,
    Account {
        provider: String,
        id: String,
    },
    Connect {
        provider: String,
        id: String,
    },
    Attempt(AttemptRow),
    /// The one-line credential entry for a new or existing key account.
    Credential {
        provider: String,
        account: String,
    },
    Rename {
        provider: String,
        account: String,
    },
    Search(SearchRow),
    Refresh {
        provider: String,
        account: String,
    },
    Note,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RuleTarget {
    Projects,
    Paths,
    Programs,
    Hosts,
}
impl RuleTarget {
    const ALL: [Self; 4] = [Self::Projects, Self::Paths, Self::Programs, Self::Hosts];
    fn label(self) -> &'static str {
        match self {
            Self::Projects => "Applies to",
            Self::Paths => "Folders",
            Self::Programs => "Programs",
            Self::Hosts => "Websites",
        }
    }
    fn values(self, rule: &mut ToolRule) -> &mut Option<Vec<String>> {
        match self {
            Self::Projects => &mut rule.projects,
            Self::Paths => &mut rule.paths,
            Self::Programs => &mut rule.programs,
            Self::Hosts => &mut rule.hosts,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PoolRouting {
    Strategy,
    Alternates,
    Concurrency,
    QueueWait,
    Reset,
}

struct PoolEditor {
    key: String,
    request: SavePool,
    default_provider: Option<String>,
}
impl PoolEditor {
    fn remove_unused_member(&mut self, provider: &str, account: &str) {
        if !self
            .request
            .draft
            .aliases
            .iter()
            .flat_map(|a| &a.targets)
            .any(|t| t.provider_id == provider && t.account_id == account)
        {
            self.request
                .draft
                .members
                .retain(|m| m.provider_id != provider || m.account_id != account);
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct PoolRouteChoice {
    provider: String,
    account: String,
    label: String,
    model: String,
    protocol: ModelProtocol,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AgentField {
    Icon,
    Name,
    Main,
    Subagent,
    Description,
    Model,
    Effort,
    Instructions,
    Reminder,
    ReminderPath,
    ReminderEvery,
    Tools,
    ToolGroup(usize),
    Duplicate,
    Delete,
    Save,
    Cancel,
}

struct AgentDraft {
    key: String,
    profile: StoredAgent,
    baseline: Configuration,
    tool_mode: &'static str,
}

struct AgentModelChoice {
    selection: ModelSelection,
    label: String,
    efforts: Vec<ThinkingVariant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PersonField {
    Sender,
    Chat,
    Model,
    Project,
    Tool(ConnectorTool),
    ModelCalls,
    ToolCalls,
    Seconds,
    Save,
    Cancel,
    Revoke,
}

const PERSON_TOOLS: [(ConnectorTool, &str); 4] = [
    (ConnectorTool::Glob, "Find files"),
    (ConnectorTool::Grep, "Search files"),
    (ConnectorTool::FileRead, "Read files"),
    (ConnectorTool::FilePatch, "Edit files"),
];

fn destination_label(destination: &ExternalDestination) -> String {
    match &destination.thread_id {
        Some(thread) => format!("{} / {thread}", destination.conversation_id),
        None => destination.conversation_id.clone(),
    }
}

struct PersonDraft {
    key: String,
    id: Option<String>,
    confirmed: Option<SaveSenderGrant>,
    request: SaveSenderGrant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ConnectionField {
    Tab,
    Check,
    Destination,
    Message,
    Send,
    Cancel,
    More,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum ConnectionTab {
    General,
    #[default]
    People,
    Test,
    Activity,
}
impl ConnectionTab {
    const ALL: [Self; 4] = [Self::General, Self::People, Self::Test, Self::Activity];
    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::People => "People & chats",
            Self::Test => "Test",
            Self::Activity => "Activity",
        }
    }
}

#[derive(Default)]
struct Inspection {
    tab: ConnectionTab,
    destination: Option<ExternalDestination>,
    text: String,
    confirmed: Option<TestConnectorMessage>,
    submitted: Option<TestConnectorMessage>,
    delivery: Option<DeliveryView>,
    check: Option<CredentialCheck>,
    check_failed: bool,
    activity: Option<ConnectorActivityPage>,
    reading: bool,
}
impl Inspection {
    fn dirty(&self) -> bool {
        self.submitted.is_none() && (!self.text.is_empty() || self.destination.is_some())
    }
}

struct People {
    key: String,
    connection: ConnectorView,
    inspection: Inspection,
    grants: Option<SenderGrantPage>,
    loading: bool,
    routes: Vec<PoolRouteChoice>,
    projects: Vec<ProjectDirectory>,
    draft: Option<PersonDraft>,
}

struct RuleDraft {
    rule: ToolRule,
    baseline: ToolPolicyView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TranscriptRow {
    Tools,
    Thinking,
    Codemode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EditorFlag {
    Vim,
    CodeTools,
    FormatAfterEdits,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LanguageField {
    Language,
    Server,
    Formatting,
    Diagnostics,
    Save,
    Cancel,
    Remove,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProxyField {
    Name,
    Address,
    Username,
    Password,
    Bypass,
    Save,
    Cancel,
    Remove,
}
impl ProxyField {
    fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Address => "Address",
            Self::Username => "Username",
            Self::Password => "Password",
            Self::Bypass => "Skip for",
            Self::Save => "Save",
            Self::Cancel => "Cancel",
            Self::Remove => "Remove",
        }
    }
}
#[derive(Clone)]
struct NetworkTarget {
    scope: NetworkScope,
    label: String,
}

struct ProxyDraft {
    endpoint: ProxyEndpoint,
    index: Option<usize>,
    baseline: NetworkSettingsView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProgramField {
    Program,
    Arguments,
    Save,
    Cancel,
}

struct ProgramDraft {
    shell: bool,
    command: kanto_contracts::configuration::EditorCommand,
    baseline: Configuration,
}

struct LanguageDraft {
    choice: kanto_contracts::configuration::LanguageServerChoice,
    index: Option<usize>,
    baseline: Configuration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AttemptRow {
    Link,
    Check,
    Paste,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SearchRow {
    Mode,
    Providers,
    Combine,
    Overrides,
}

/// One value a choice can take. `value` is the key the actions match on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Opt {
    pub(super) value: String,
    pub(super) label: String,
    pub(super) hint: Option<String>,
}

pub(super) enum Modal {
    Choice {
        id: Id,
        title: String,
        options: Vec<Opt>,
        cursor: usize,
    },
    Text {
        id: Id,
        title: String,
        editor: Editor,
        secret: bool,
        error: Option<String>,
        error_scroll: usize,
    },
    Custom {
        id: Id,
        fields: [Editor; 3],
        cursor: usize,
        error: Option<String>,
        error_scroll: usize,
    },
    List {
        id: Id,
        title: String,
        items: Vec<String>,
        cursor: usize,
        adding: Option<Editor>,
        error: Option<String>,
    },
    Confirm {
        id: Id,
        question: String,
    },
    /// A read-only panel with wrapped lines; Enter or Esc closes it.
    Info {
        title: String,
        lines: Vec<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SignIn {
    Key,
    OAuth,
    /// Sign-in happens elsewhere (for example machine credentials).
    Other,
}

pub(super) struct AccountGroup {
    pub(super) provider: String,
    pub(super) label: String,
    pub(super) sign_in: SignIn,
    pub(super) requires_credential: bool,
    pub(super) accounts: Result<Vec<ProviderAccountView>, String>,
}

/// One sign-in attempt at a time. The browser or device code is shown until it settles.
pub(super) struct Attempt {
    pub(super) provider: String,
    /// The id the window chose for this attempt, sent with every status check.
    pub(super) id: String,
    pub(super) flow: OAuthFlow,
    pub(super) view: Option<OAuthAttemptView>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ModelChoice {
    pub(super) provider: String,
    pub(super) provider_label: String,
    pub(super) model: String,
    pub(super) label: String,
}

/// A change to the saved configuration, applied to the latest snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Change {
    DisplayName(String),
    Codemode(Codemode),
    Effort(ThinkingVariant),
    /// Index into the loaded model list.
    Model(usize),
    Editor(EditorFlag, bool),
    Search(search::Change),
}

#[derive(Default)]
struct HooksState {
    page: Option<Vec<HookDefinition>>,
    importing: bool,
    source: String,
    preview: Option<Vec<HookDraft>>,
    read: Option<String>,
    write: Option<(String, String)>,
}

#[derive(Clone)]
pub(super) enum HooksOperation {
    List,
    Import(String, Vec<HookDraft>),
}
impl HooksOperation {
    async fn execute(
        self,
        connection: &NativeConnection,
    ) -> Result<Vec<HookDefinition>, ClientError> {
        match self {
            Self::List => connection.hooks().await,
            Self::Import(_, drafts) => {
                let mut definitions = Vec::new();
                for draft in drafts {
                    definitions.push(HookSaveRequest {
                        id: connection.hook_identity().await?,
                        mutation_id: connection.hook_identity().await?,
                        expected_revision: 0,
                        draft,
                    });
                }
                connection
                    .import_hooks(HookImportRequest { definitions })
                    .await
            }
        }
    }
}

#[derive(Default)]
struct ExtensionState {
    page: Option<ExtensionPage>,
    selected: Option<ExtensionView>,
    versions: Option<ExtensionVersionPage>,
    source: String,
    preview: Option<ExtensionImport>,
    read: Option<(String, ExtensionAction)>,
    write: Option<(String, ExtensionAction)>,
    confirmed: Option<ExtensionAction>,
}
#[derive(Clone, PartialEq, Eq)]
pub(super) struct ExtensionImport {
    source: String,
    request: InstallExtension,
}
#[derive(Clone, PartialEq, Eq)]
pub(super) enum ExtensionAction {
    List(Option<String>),
    Preview(String, Option<ExtensionRef>),
    Versions(ExtensionRef, Option<i64>),
    Install(InstallExtension),
    Restore(RollbackExtension),
    Uninstall(ExtensionRef),
}
impl ExtensionAction {
    fn is_read(&self) -> bool {
        matches!(self, Self::List(_) | Self::Preview(..) | Self::Versions(..))
    }
    async fn execute(self, connection: &NativeConnection) -> Result<ExtensionReply, ClientError> {
        match self {
            Self::List(after) => connection
                .list_extensions(after)
                .await
                .map(ExtensionReply::Page),
            Self::Versions(reference, before) => connection
                .extension_versions(reference, before)
                .await
                .map(ExtensionReply::Versions),
            Self::Install(request) => connection
                .install_extension(request)
                .await
                .map(ExtensionReply::Saved),
            Self::Restore(request) => connection
                .rollback_extension(request)
                .await
                .map(ExtensionReply::Saved),
            Self::Uninstall(reference) => {
                connection.uninstall_extension(reference.clone()).await?;
                Ok(ExtensionReply::Removed(reference))
            }
            Self::Preview(source, replacing) => {
                let path = source.clone();
                let bundle = tokio::task::spawn_blocking(move || {
                    use std::io::Read;
                    let file =
                        std::fs::File::open(path).map_err(|_| ClientError::InvalidRequest)?;
                    if !file
                        .metadata()
                        .map_err(|_| ClientError::InvalidRequest)?
                        .is_file()
                    {
                        return Err(ClientError::InvalidRequest);
                    }
                    let mut bytes = Vec::new();
                    file.take(4 * 1024 * 1024 + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|_| ClientError::InvalidRequest)?;
                    if bytes.len() > 4 * 1024 * 1024 {
                        return Err(ClientError::InvalidRequest);
                    }
                    serde_json::from_slice::<ExtensionBundle>(&bytes)
                        .map_err(|_| ClientError::InvalidRequest)
                })
                .await
                .map_err(|_| ClientError::InvalidRequest)??;
                if replacing.as_ref().is_some_and(|r| r.id != bundle.id()) {
                    return Err(ClientError::InvalidRequest);
                }
                Ok(ExtensionReply::Preview(ExtensionImport {
                    source,
                    request: InstallExtension {
                        expected_revision: replacing.map(|r| r.revision),
                        bundle,
                    },
                }))
            }
        }
    }
}
pub(super) enum ExtensionReply {
    Page(ExtensionPage),
    Versions(ExtensionVersionPage),
    Preview(ExtensionImport),
    Saved(ExtensionView),
    Removed(ExtensionRef),
}

#[derive(Default)]
pub(in crate::tui) struct Owner {
    extensions: ExtensionState,
    hooks: HooksState,
    paired_devices: Option<Vec<kanto_contracts::machines::PairedDevice>>,
    paired_read: Option<String>,
    device_revoke: Option<String>,
    confirmed_device: Option<kanto_contracts::machines::PairedDevice>,
    machine_name_base: Option<Configuration>,
    machine_name_draft: Option<String>,
    pub(super) visible: bool,
    section: Section,
    pane: Pane,
    cursor: usize,
    filter: Option<Editor>,
    filtering: bool,
    modal: Option<Modal>,
    pending_credential: Option<Modal>,
    /// Sections entered since the last load check; the next input loads what is missing.
    needs_load: bool,
    motion: TerminalMotion,
    leader_label: String,
    leader_pending: bool,
    backup: backup::State,
    browser: browser::State,
    leader_candidate: Option<crate::tui::leader::Bindings>,
    device_path: Option<std::path::PathBuf>,
    device: Option<DevicePreferences>,
    device_request: Option<DevicePreferences>,
    device_loading: bool,
    device_writing: bool,
    diagnostics: Option<DiagnosticsView>,
    diagnostics_request: Option<String>,
    installation: Option<InstallationMetadata>,
    update_check: Option<UpdateCheck>,
    update_request: Option<String>,
    network: Option<NetworkSettingsView>,
    network_loading: bool,
    network_targets: Option<Vec<NetworkTarget>>,
    network_targets_read: Option<String>,
    network_choice: Option<NetworkSettingsView>,
    network_writing: bool,
    network_request: Option<SaveNetworkSettingsRequest>,
    network_check: Option<NetworkCheck>,
    network_checking: bool,
    proxy_draft: Option<ProxyDraft>,
    proxy_secrets: Vec<SecretView>,
    proxy_secrets_loading: bool,
    config: Option<Configuration>,
    config_request: Option<Configuration>,
    config_loading: bool,
    config_unknown: Option<Id>,
    config_retries: u8,
    config_writing: bool,
    tools: Option<ToolPolicyView>,
    rule_draft: Option<RuleDraft>,
    language_draft: Option<LanguageDraft>,
    program_draft: Option<ProgramDraft>,
    agent_draft: Option<AgentDraft>,
    agent_models_ready: bool,
    agent_models: Vec<AgentModelChoice>,
    agent_models_loading: Option<String>,
    tools_request: Option<SaveToolPolicy>,
    tools_loading: bool,
    tools_unknown: Option<Id>,
    tools_retries: u8,
    tools_writing: bool,
    connections: Option<Vec<ConnectorView>>,
    bots: Vec<Bot>,
    connections_loading: bool,
    people: Option<People>,
    people_write: Option<String>,
    connector_write: Option<String>,
    pools: Option<Vec<PoolView>>,
    pools_loading: bool,
    pool_read: Option<(String, String)>,
    pool_editor: Option<PoolEditor>,
    pool_routes: Vec<PoolRouteChoice>,
    pool_routes_loading: Option<String>,
    pool_save: Option<SavePool>,
    pool_retire: Option<PoolRevision>,
    groups: Option<Vec<AccountGroup>>,
    accounts_loading: bool,
    accounts_read: Vec<String>,
    accounts_retries: u8,
    usage_target: Option<(String, String)>,
    usage_load: Option<String>,
    usage: Option<ProviderUsageView>,
    refresh_request: Option<RefreshProviderAccountRequest>,
    accounts_writing: bool,
    /// An account write whose outcome is unknown; account changes wait for a fresh read.
    accounts_unknown: Option<String>,
    /// The provider of the account write in flight, if any.
    writing_provider: Option<String>,
    catalog: Option<Vec<ModelChoice>>,
    catalog_loading: bool,
    catalog_retries: u8,
    /// Opens the model list as soon as the catalog arrives.
    pending_model: bool,
    attempt: Option<Attempt>,
    attempt_row: Option<Id>,
    oauth_retries: u8,
    /// Selection generation the loads started under; a change means they are stale.
    loads_from: Option<u64>,
    /// The row a write in flight was started from, so its failure lands there.
    writing_row: Option<Id>,
    errors: Vec<(Id, String)>,
    /// An Unofficial method the person was warned about: (provider, account, method).
    /// Choosing the same method again confirms it.
    pending_confirm: Option<(String, String, String)>,
    status: String,
}

/// The operations the window starts. Each one maps to a `Kind` for its result.
pub(super) enum Operation {
    LoadPairedDevices(String),
    RevokeDevice(String),
    Hooks(String, HooksOperation),
    Extension(String, ExtensionAction),
    LoadConnections,
    InspectConnector(String, ConnectorView, i64, Option<String>),
    CheckConnector(String, ConnectorView),
    TestConnector(String, ConnectorView, TestConnectorMessage),
    LoadPeople(String, ConnectorRevision, Option<String>),
    SavePerson(String, ConnectorView, SaveSenderGrant),
    RevokePerson(String, ConnectorView, RevokeSenderGrant),
    LoadDiagnostics(String),
    LoadInstallation(String),
    CheckUpdate(u64, String),
    LoadNetwork,
    LoadNetworkTargets(String),
    SaveNetwork(SaveNetworkSettingsRequest),
    CheckNetwork(i64),
    LoadProxySecrets(String),
    LoadDevice(std::path::PathBuf),
    SaveDevice(std::path::PathBuf, DevicePreferences),
    LoadConfig,
    LoadAgentModels(String),
    SaveConfig(Configuration),
    LoadTools,
    SaveTools(SaveToolPolicy),
    LoadPools(Option<String>),
    LoadPool(String, String),
    LoadPoolRoutes(String),
    SavePool(String, SavePool),
    RetirePool(String, PoolRevision),
    LoadAccounts(Vec<String>),
    LoadCatalog,
    LoadUsage(String, String, String),
    RefreshUsage(RefreshProviderAccountRequest),
    Connect(ConnectProviderAccountRequest),
    Update(UpdateProviderAccountRequest),
    Claim(String, String),
    Delete(String, String),
    StartOAuth(String, String, String, OAuthFlow),
    OAuthStatus(String),
    OAuthRedirect(String, String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    LoadPairedDevices,
    RevokeDevice,
    Hooks,
    Extension,
    LoadConnections,
    InspectConnector,
    CheckConnector,
    TestConnector,
    LoadPeople,
    SavePerson,
    RevokePerson,
    LoadDiagnostics,
    LoadInstallation,
    CheckUpdate,
    LoadNetwork,
    LoadNetworkTargets,
    SaveNetwork,
    CheckNetwork,
    LoadProxySecrets,
    LoadDevice,
    SaveDevice,
    LoadConfig,
    LoadAgentModels,
    SaveConfig,
    LoadTools,
    SaveTools,
    LoadPools,
    LoadPool,
    LoadPoolRoutes,
    SavePool,
    RetirePool,
    LoadAccounts,
    LoadCatalog,
    LoadUsage,
    RefreshUsage,
    AccountWrite,
    StartOAuth,
    OAuthStatus,
    OAuthRedirect,
}
impl Operation {
    /// The OAuth attempt an operation belongs to, if any.
    fn key(&self) -> Option<String> {
        match self {
            Self::Hooks(key, _) | Self::Extension(key, _) => Some(key.clone()),
            Self::InspectConnector(key, ..)
            | Self::CheckConnector(key, ..)
            | Self::TestConnector(key, ..)
            | Self::LoadPeople(key, ..)
            | Self::SavePerson(key, ..)
            | Self::RevokePerson(key, ..) => Some(key.clone()),
            Self::LoadAgentModels(key)
            | Self::LoadPool(key, _)
            | Self::LoadPoolRoutes(key)
            | Self::SavePool(key, _)
            | Self::RetirePool(key, _) => Some(key.clone()),
            Self::LoadPairedDevices(key) | Self::RevokeDevice(key) => Some(key.clone()),
            Self::LoadPools(after) => after.clone(),
            Self::LoadInstallation(key) | Self::CheckUpdate(_, key) => Some(key.clone()),
            Self::LoadDiagnostics(key) => Some(key.clone()),
            Self::LoadProxySecrets(id) | Self::LoadNetworkTargets(id) => Some(id.clone()),
            Self::CheckNetwork(revision) => Some(revision.to_string()),
            Self::StartOAuth(_, _, attempt, _)
            | Self::OAuthStatus(attempt)
            | Self::OAuthRedirect(attempt, _) => Some(attempt.clone()),
            Self::LoadUsage(_, _, key) => Some(key.clone()),
            Self::RefreshUsage(request) => Some(request.operation_id.clone()),
            _ => None,
        }
    }
    fn kind(&self) -> Kind {
        match self {
            Self::LoadPairedDevices(_) => Kind::LoadPairedDevices,
            Self::RevokeDevice(_) => Kind::RevokeDevice,
            Self::Hooks(..) => Kind::Hooks,
            Self::Extension(..) => Kind::Extension,
            Self::LoadConnections => Kind::LoadConnections,
            Self::InspectConnector(..) => Kind::InspectConnector,
            Self::CheckConnector(..) => Kind::CheckConnector,
            Self::TestConnector(..) => Kind::TestConnector,
            Self::LoadPeople(..) => Kind::LoadPeople,
            Self::SavePerson(..) => Kind::SavePerson,
            Self::RevokePerson(..) => Kind::RevokePerson,
            Self::LoadDiagnostics(_) => Kind::LoadDiagnostics,
            Self::LoadInstallation(_) => Kind::LoadInstallation,
            Self::CheckUpdate(..) => Kind::CheckUpdate,
            Self::LoadNetwork => Kind::LoadNetwork,
            Self::LoadNetworkTargets(_) => Kind::LoadNetworkTargets,
            Self::SaveNetwork(_) => Kind::SaveNetwork,
            Self::CheckNetwork(_) => Kind::CheckNetwork,
            Self::LoadProxySecrets(_) => Kind::LoadProxySecrets,
            Self::LoadDevice(_) => Kind::LoadDevice,
            Self::SaveDevice(..) => Kind::SaveDevice,
            Self::LoadConfig => Kind::LoadConfig,
            Self::LoadAgentModels(_) => Kind::LoadAgentModels,
            Self::SaveConfig(_) => Kind::SaveConfig,
            Self::LoadTools => Kind::LoadTools,
            Self::SaveTools(_) => Kind::SaveTools,
            Self::LoadPools(_) => Kind::LoadPools,
            Self::LoadPool(..) => Kind::LoadPool,
            Self::LoadPoolRoutes(_) => Kind::LoadPoolRoutes,
            Self::SavePool(..) => Kind::SavePool,
            Self::RetirePool(..) => Kind::RetirePool,
            Self::LoadAccounts(_) => Kind::LoadAccounts,
            Self::LoadCatalog => Kind::LoadCatalog,
            Self::LoadUsage(..) => Kind::LoadUsage,
            Self::RefreshUsage(_) => Kind::RefreshUsage,
            Self::Connect(_) | Self::Update(_) | Self::Claim(..) | Self::Delete(..) => {
                Kind::AccountWrite
            }
            Self::StartOAuth(..) => Kind::StartOAuth,
            Self::OAuthStatus(_) => Kind::OAuthStatus,
            Self::OAuthRedirect(..) => Kind::OAuthRedirect,
        }
    }
    /// Reads retire with the selection they were captured under; writes keep their outcome.
    pub(super) fn is_read(&self) -> bool {
        if let Self::Hooks(_, action) = self {
            return matches!(action, HooksOperation::List);
        }
        if let Self::Extension(_, action) = self {
            return action.is_read();
        }
        matches!(
            self,
            Self::LoadPairedDevices(_)
                | Self::LoadConnections
                | Self::InspectConnector(..)
                | Self::LoadPeople(..)
                | Self::LoadDiagnostics(_)
                | Self::LoadInstallation(_)
                | Self::CheckUpdate(..)
                | Self::LoadNetwork
                | Self::LoadNetworkTargets(_)
                | Self::CheckNetwork(_)
                | Self::LoadProxySecrets(_)
                | Self::LoadDevice(_)
                | Self::LoadConfig
                | Self::LoadAgentModels(_)
                | Self::LoadTools
                | Self::LoadPools(_)
                | Self::LoadPool(..)
                | Self::LoadPoolRoutes(_)
                | Self::LoadAccounts(_)
                | Self::LoadCatalog
                | Self::LoadUsage(..)
                | Self::OAuthStatus(_)
        )
    }
}

pub(super) enum Data {
    PairedDevices(Vec<kanto_contracts::machines::PairedDevice>),
    DeviceRevoked(String, bool),
    Hooks(Vec<HookDefinition>),
    Extension(ExtensionReply),
    Connections(Vec<ConnectorView>, Vec<Bot>),
    Inspection(i64, ConnectorActivityPage, Option<DeliveryView>),
    ConnectorChecked(CredentialCheck),
    ConnectorTested(TestConnectorMessage, DeliveryView),
    People(
        ConnectorView,
        SenderGrantPage,
        Vec<PoolRouteChoice>,
        Vec<ProjectDirectory>,
        bool,
    ),
    PersonSaved(SaveSenderGrant, SenderGrantReceipt),
    PersonRevoked(RevokeSenderGrant),
    Diagnostics(DiagnosticsView),
    Installation(InstallationMetadata),
    UpdateChecked(UpdateCheck),
    Network(NetworkSettingsView),
    NetworkTargets(Vec<NetworkTarget>),
    NetworkChecked(NetworkCheck),
    ProxySecrets(Vec<SecretView>),
    Device(DevicePreferences),
    Config(Configuration),
    AgentModels(Vec<AgentModelChoice>),
    Tools(ToolPolicyView),
    Pools(PoolPage),
    Pool(PoolView),
    PoolRoutes(Vec<PoolRouteChoice>),
    Accounts(Vec<(String, Result<Vec<ProviderAccountView>, ClientError>)>),
    Catalog(Vec<ModelChoice>),
    Usage(ProviderUsageView),
    Refreshed(AccountRefreshView),
    /// A connect, update, claim or delete landed; the provider's list must be re-read.
    Done(String),
    Connected(ProviderAccountView),
    Attempt(OAuthAttemptView),
    Redirected,
}

pub(in crate::tui) struct Job {
    pub(super) owner: RequestOwner,
    pub(super) operation: Operation,
}
pub(in crate::tui) struct Outcome {
    pub(super) owner: RequestOwner,
    kind: Kind,
    /// The OAuth attempt the outcome belongs to, so a late reply cannot touch a newer one.
    key: Option<String>,
    result: Result<Data, ClientError>,
}
impl Job {
    pub(super) async fn execute(self) -> Outcome {
        let kind = self.operation.kind();
        let key = self.operation.key();
        let connection = self.owner.session.connection();
        let result = match self.operation {
            Operation::Hooks(_, action) => action.execute(connection).await.map(Data::Hooks),
            Operation::Extension(_, action) => {
                action.execute(connection).await.map(Data::Extension)
            }
            Operation::LoadConnections => {
                async {
                    Ok(Data::Connections(
                        connection.connectors().await?,
                        connection.bots().await?,
                    ))
                }
                .await
            }
            Operation::InspectConnector(_, captured, after, operation_id) => {
                async {
                    let current =
                        current_connector(connection, &connector_revision(&captured)).await?;
                    if current.definition != captured.definition
                        || current.binding != captured.binding
                    {
                        return Err(ClientError::Conflict);
                    }
                    let page = connection
                        .connector_activity(ConnectorActivityRequest {
                            id: captured.definition.id,
                            after,
                            limit: 10,
                        })
                        .await?;
                    let delivery = if let Some(operation_id) = operation_id {
                        connection
                            .connector_delivery(ConnectorDeliveryRequest { operation_id })
                            .await?
                    } else {
                        None
                    };
                    Ok(Data::Inspection(after, page, delivery))
                }
                .await
            }
            Operation::CheckConnector(_, captured) => connection
                .check_connector(connector_revision(&captured))
                .await
                .map(Data::ConnectorChecked),
            Operation::TestConnector(_, captured, request) => {
                async {
                    let current = current_connector(connection, &request.connection).await?;
                    if current.definition != captured.definition
                        || current.binding != captured.binding
                    {
                        return Err(ClientError::Conflict);
                    }
                    let delivery = connection.test_connector_message(request.clone()).await?;
                    Ok(Data::ConnectorTested(request, delivery))
                }
                .await
            }
            Operation::LoadPeople(_, target, after) => {
                async {
                    let current = current_connector(connection, &target).await?;
                    let append = after.is_some();
                    let page = connection
                        .sender_grants(SenderGrantRequest {
                            connection_id: target.id,
                            after,
                            limit: 50,
                        })
                        .await?;
                    Ok(Data::People(
                        current,
                        page,
                        load_pool_routes(connection).await?,
                        connection.projects().await?,
                        append,
                    ))
                }
                .await
            }
            Operation::SavePerson(_, captured, request) => {
                async {
                    let current = current_connector(connection, &request.connection).await?;
                    if current.definition != captured.definition
                        || current.binding != captured.binding
                    {
                        return Err(ClientError::Conflict);
                    }
                    let receipt = connection.save_sender_grant(request.clone()).await?;
                    Ok(Data::PersonSaved(request, receipt))
                }
                .await
            }
            Operation::RevokePerson(_, captured, request) => {
                async {
                    let current =
                        current_connector(connection, &connector_revision(&captured)).await?;
                    if current.definition != captured.definition
                        || current.binding != captured.binding
                    {
                        return Err(ClientError::Conflict);
                    }
                    connection.revoke_sender_grant(request.clone()).await?;
                    Ok(Data::PersonRevoked(request))
                }
                .await
            }
            Operation::LoadDiagnostics(_) => {
                connection.diagnostics_bundle().await.map(Data::Diagnostics)
            }
            Operation::LoadInstallation(_) => {
                connection
                    .installation_metadata()
                    .await
                    .and_then(|metadata| {
                        if metadata.runtime_id == self.owner.session.context().runtime_id {
                            Ok(Data::Installation(metadata))
                        } else {
                            Err(ClientError::InvalidResponse)
                        }
                    })
            }
            Operation::CheckUpdate(revision, _) => connection
                .check_update(revision)
                .await
                .map(Data::UpdateChecked),
            Operation::LoadNetwork => connection.load_network_settings().await.map(Data::Network),
            Operation::LoadNetworkTargets(_) => load_network_targets(connection)
                .await
                .map(Data::NetworkTargets),
            Operation::SaveNetwork(request) => connection
                .save_network_settings(request)
                .await
                .map(Data::Network),
            Operation::CheckNetwork(revision) => connection
                .check_network_settings(revision)
                .await
                .map(Data::NetworkChecked),
            Operation::LoadProxySecrets(_) => connection
                .list_secrets(None, None)
                .await
                .map(|page| Data::ProxySecrets(page.items)),
            Operation::LoadDevice(path) => read_terminal_preferences(&path).map(Data::Device),
            Operation::SaveDevice(path, request) => {
                save_terminal_preferences(&path, request).map(Data::Device)
            }
            Operation::LoadPairedDevices(_) => {
                connection.paired_devices().await.map(Data::PairedDevices)
            }
            Operation::RevokeDevice(id) => connection
                .revoke_device(id.clone())
                .await
                .map(|revoked| Data::DeviceRevoked(id, revoked)),
            Operation::LoadConfig => connection.load_configuration().await.map(Data::Config),
            Operation::LoadAgentModels(_) => {
                load_agent_models(connection).await.map(Data::AgentModels)
            }
            Operation::SaveConfig(request) => connection
                .save_configuration(request)
                .await
                .map(Data::Config),
            Operation::LoadTools => connection.load_tool_policy().await.map(Data::Tools),
            Operation::SaveTools(request) => {
                connection.save_tool_policy(request).await.map(Data::Tools)
            }
            Operation::LoadPools(after) => connection
                .list_pools(ListPools { after, limit: 100 })
                .await
                .map(Data::Pools),
            Operation::LoadPool(_, id) => connection.load_pool(id).await.map(Data::Pool),
            Operation::LoadPoolRoutes(_) => {
                load_pool_routes(connection).await.map(Data::PoolRoutes)
            }
            Operation::SavePool(_, request) => connection.save_pool(request).await.map(Data::Pool),
            Operation::RetirePool(_, request) => {
                connection.retire_pool(request).await.map(Data::Pool)
            }
            Operation::LoadAccounts(providers) => {
                let mut rows = Vec::new();
                for provider in providers {
                    let list = connection.list_provider_accounts(provider.clone()).await;
                    rows.push((provider, list));
                }
                Ok(Data::Accounts(rows))
            }
            Operation::LoadCatalog => load_catalog(connection).await.map(Data::Catalog),
            Operation::LoadUsage(provider, account, _) => connection
                .load_provider_usage(provider, account)
                .await
                .map(Data::Usage),
            Operation::RefreshUsage(request) => connection
                .refresh_provider_account(request)
                .await
                .map(Data::Refreshed),
            Operation::Connect(request) => {
                let provider = request.provider_id.clone();
                connection
                    .connect_provider_account(request)
                    .await
                    .map(|view| {
                        if provider == "custom" {
                            Data::Connected(view)
                        } else {
                            Data::Done(provider)
                        }
                    })
            }
            Operation::Update(request) => {
                let provider = request.provider_id.clone();
                connection
                    .update_provider_account(request)
                    .await
                    .map(|_| Data::Done(provider))
            }
            Operation::Claim(provider, account) => connection
                .claim_provider_account(provider.clone(), account)
                .await
                .map(|()| Data::Done(provider)),
            Operation::Delete(provider, account) => connection
                .delete_provider_account(provider.clone(), account)
                .await
                .map(|()| Data::Done(provider)),
            Operation::StartOAuth(provider, method, attempt, flow) => connection
                .start_provider_oauth(OAuthStartIntent {
                    provider_id: provider,
                    method,
                    attempt_id: attempt,
                    flow,
                    target: None,
                })
                .await
                .map(Data::Attempt),
            Operation::OAuthStatus(attempt) => connection
                .provider_oauth_status(attempt)
                .await
                .map(Data::Attempt),
            Operation::OAuthRedirect(attempt, redirect) => connection
                .submit_provider_oauth_redirect(attempt, redirect)
                .await
                .map(|()| Data::Redirected),
        };
        Outcome {
            owner: self.owner,
            kind,
            key,
            result,
        }
    }
    pub(super) fn offline(self) -> Outcome {
        Outcome {
            kind: self.operation.kind(),
            key: self.operation.key(),
            owner: self.owner,
            result: Err(ClientError::Offline),
        }
    }
}

async fn current_connector(
    connection: &NativeConnection,
    target: &ConnectorRevision,
) -> Result<ConnectorView, ClientError> {
    connection
        .connectors()
        .await?
        .into_iter()
        .find(|view| {
            view.definition.id == target.id && view.definition.revision == target.expected_revision
        })
        .ok_or(ClientError::Conflict)
}

fn connector_revision(view: &ConnectorView) -> ConnectorRevision {
    ConnectorRevision {
        id: view.definition.id.clone(),
        expected_revision: view.definition.revision,
    }
}

/// Models from every provider account that can answer now: one enabled account
/// per provider, conversation models only.
async fn load_catalog(connection: &NativeConnection) -> Result<Vec<ModelChoice>, ClientError> {
    let mut models = Vec::new();
    for provider in all_providers() {
        let Ok(accounts) = connection
            .list_provider_accounts(provider.id.to_owned())
            .await
        else {
            continue;
        };
        let Some(account) = accounts
            .iter()
            .find(|a| a.enabled && a.credential_present && !a.claim_required)
        else {
            continue;
        };
        let Ok(catalog) = connection
            .list_provider_models(provider.id.to_owned(), account.id.clone())
            .await
        else {
            continue;
        };
        for model in catalog.models.into_iter().filter(|m| {
            m.operations
                .iter()
                .any(|op| matches!(op, ProviderOperation::Conversation))
        }) {
            models.push(ModelChoice {
                provider: provider.id.to_owned(),
                provider_label: provider.label.to_owned(),
                model: model.id,
                label: model.label,
            });
        }
    }
    Ok(models)
}

// Route choices retain the account and exact protocol from that account's catalog.
async fn load_pool_routes(
    connection: &NativeConnection,
) -> Result<Vec<PoolRouteChoice>, ClientError> {
    let mut choices = Vec::new();
    for provider in all_providers() {
        let Ok(accounts) = connection.list_provider_accounts(provider.id.into()).await else {
            continue;
        };
        for account in accounts
            .into_iter()
            .filter(|a| a.enabled && a.credential_present && !a.claim_required)
        {
            let Ok(catalog) = connection
                .list_provider_models(provider.id.into(), account.id.clone())
                .await
            else {
                continue;
            };
            for model in catalog.models.into_iter().filter(|m| m.is_conversation()) {
                choices.push(PoolRouteChoice {
                    provider: provider.id.into(),
                    account: account.id.clone(),
                    label: format!("{} · {} · {}", provider.label, account.label, model.id),
                    model: model.id,
                    protocol: model.protocol,
                });
            }
        }
    }
    Ok(choices)
}

async fn load_agent_models(
    connection: &NativeConnection,
) -> Result<Vec<AgentModelChoice>, ClientError> {
    let mut choices = Vec::new();
    for provider in all_providers() {
        let accounts = connection
            .list_provider_accounts(provider.id.into())
            .await?;
        for account in accounts
            .into_iter()
            .filter(|a| a.enabled && a.credential_present && !a.claim_required)
        {
            let catalog = connection
                .list_provider_models(provider.id.into(), account.id.clone())
                .await?;
            for model in catalog.models.into_iter().filter(|m| {
                m.is_conversation()
                    && m.capabilities
                        .lifecycle_status
                        .value()
                        .is_none_or(|s| s.is_selectable())
            }) {
                let mut efforts = vec![ThinkingVariant::Default];
                if let Some(reasoning) =
                    model.capabilities.reasoning.value().filter(|r| r.supported)
                {
                    for variant in &reasoning.variants {
                        if !efforts.contains(variant) {
                            efforts.push(*variant);
                        }
                    }
                }
                choices.push(AgentModelChoice {
                    selection: ModelSelection::Direct {
                        provider_id: provider.id.into(),
                        account_id: account.id.clone(),
                        model_id: model.id.clone(),
                        protocol: model.protocol,
                    },
                    label: format!("{} · {} · {}", model.label, provider.label, account.label),
                    efforts,
                });
            }
        }
    }
    let mut after = None;
    loop {
        let page = connection
            .list_pools(ListPools { after, limit: 100 })
            .await?;
        for pool in page
            .pools
            .into_iter()
            .filter(|p| !p.retired && !p.configuration.paused)
        {
            for alias in &pool.configuration.aliases {
                let Some(alias_id) = &alias.id else { continue };
                let routes: Vec<_> = alias
                    .targets
                    .iter()
                    .filter(|t| {
                        t.enabled
                            && pool.configuration.members.iter().any(|m| {
                                m.enabled
                                    && m.provider_id == t.provider_id
                                    && m.account_id == t.account_id
                            })
                    })
                    .filter_map(|t| {
                        choices.iter().find(|c| {
                            c.selection
                                == ModelSelection::Direct {
                                    provider_id: t.provider_id.clone(),
                                    account_id: t.account_id.clone(),
                                    model_id: t.model_id.clone(),
                                    protocol: t.protocol,
                                }
                        })
                    })
                    .collect();
                if routes.is_empty() {
                    continue;
                }
                let efforts = routes[0]
                    .efforts
                    .iter()
                    .copied()
                    .filter(|v| routes.iter().all(|r| r.efforts.contains(v)))
                    .collect();
                choices.push(AgentModelChoice {
                    selection: ModelSelection::PoolAlias {
                        pool_id: pool.id.clone(),
                        alias_id: alias_id.clone(),
                        revision: pool.revision,
                    },
                    label: format!("{} · {}", pool.configuration.label, alias.label),
                    efforts,
                });
            }
        }
        after = page.next_after;
        if after.is_none() {
            break;
        }
    }
    Ok(choices)
}

fn pool_slug(name: &str) -> String {
    name.to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(80)
        .collect()
}

fn pool_saved_matches(request: &SavePool, saved: &PoolView) -> bool {
    let mut draft = request.draft.clone();
    if draft.aliases.len() != saved.configuration.aliases.len() {
        return false;
    }
    for (alias, actual) in draft.aliases.iter_mut().zip(&saved.configuration.aliases) {
        if alias.id.is_none() {
            alias.id = actual.id.clone();
        }
        if alias.targets.len() != actual.targets.len() {
            return false;
        }
        for (target, actual) in alias.targets.iter_mut().zip(&actual.targets) {
            if target.id.is_none() {
                target.id = actual.id.clone();
            }
        }
    }
    request.pool_id.as_ref().is_none_or(|id| id == &saved.id)
        && request.expected_revision.checked_add(1) == Some(saved.revision)
        && !saved.retired
        && draft == saved.configuration
}

/// Every provider that signs in, in inventory order, before any list is read.
fn inventory() -> Vec<AccountGroup> {
    all_providers()
        .into_iter()
        .map(|provider| AccountGroup {
            provider: provider.id.to_owned(),
            label: provider.label.to_owned(),
            sign_in: match provider.default_method().auth {
                AuthType::ApiKey { .. } => SignIn::Key,
                AuthType::OAuth { .. } => SignIn::OAuth,
                AuthType::AwsCredentials => SignIn::Other,
            },
            requires_credential: provider.requires_credential,
            accounts: Err(String::new()),
        })
        .collect()
}

pub(super) fn new_operation_id() -> String {
    operation_id(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos()),
    )
}

/// Applies one change to the snapshot the write will compare against.
pub(super) fn apply(
    config: &Configuration,
    change: &Change,
    catalog: Option<&[ModelChoice]>,
) -> Result<Configuration, String> {
    let mut next = config.clone();
    match change {
        Change::DisplayName(name) => next.preferences.display_name = name.clone(),
        Change::Codemode(mode) => next.preferences.codemode = *mode,
        Change::Effort(variant) => {
            let selection = next
                .default_runtime
                .as_mut()
                .ok_or_else(|| "Choose a default model first".to_owned())?;
            selection.thinking_variant = *variant;
        }
        Change::Model(index) => {
            let choice = catalog
                .and_then(|models| models.get(*index))
                .ok_or_else(String::new)?;
            next.default_runtime = Some(model_selection(config, choice));
        }
        Change::Editor(flag, on) => {
            let editor = &mut next.preferences.editor;
            match flag {
                EditorFlag::Vim => editor.vim_mode = *on,
                EditorFlag::CodeTools => editor.code_tools = *on,
                EditorFlag::FormatAfterEdits => editor.format_after_edits = *on,
            }
        }
        Change::Search(change) => {
            let saved = &mut next.preferences.search;
            match change {
                search::Change::Mode(mode) => saved.mode = *mode,
                search::Change::Providers(providers) => saved.providers = providers.clone(),
                search::Change::Combine(model) => saved.combine_model = model.clone(),
                search::Change::Overrides(overrides) => saved.model_overrides = overrides.clone(),
            }
            // The same bounds the backend checks, so a bad list never reaches a write.
            if !saved.valid() {
                return Err("These search settings are not valid".into());
            }
        }
    }
    Ok(next)
}

/// A new default keeps the agent and, when the model is unchanged, the effort.
fn model_selection(config: &Configuration, choice: &ModelChoice) -> DefaultRuntimeSelection {
    let current = config.default_runtime.as_ref();
    let same_model =
        current.is_some_and(|c| c.provider_id == choice.provider && c.model_id == choice.model);
    DefaultRuntimeSelection {
        model_selection: None,
        agent_id: current.map_or_else(
            || {
                kanto_contracts::configuration::default_main_agent_id(
                    config
                        .agents
                        .iter()
                        .map(|agent| (agent.id.as_str(), agent.is_main_agent)),
                )
                .unwrap_or_default()
                .to_owned()
            },
            |c| c.agent_id.clone(),
        ),
        provider_id: choice.provider.clone(),
        model_id: choice.model.clone(),
        thinking_variant: if same_model {
            current.map_or(ThinkingVariant::Default, |c| c.thinking_variant)
        } else {
            ThinkingVariant::Default
        },
    }
}

/// Terminal protocols do not expose an OS reduced-motion preference. System
/// therefore uses the conservative stationary presentation, without an OS query.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum MotionChoice {
    #[default]
    System,
    On,
    Off,
}
impl MotionChoice {
    fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::On => "On",
            Self::Off => "Off",
        }
    }
}
struct TerminalMotion {
    path: Option<std::path::PathBuf>,
    choice: MotionChoice,
}
impl Default for TerminalMotion {
    fn default() -> Self {
        let path = (!cfg!(test))
            .then(|| kanto_platform::paths::default_data_dir().ok())
            .flatten()
            .map(|dir| dir.join("terminal-preferences.json"));
        let mut motion = Self {
            path,
            choice: MotionChoice::System,
        };
        motion.reload();
        motion
    }
}
impl TerminalMotion {
    fn reload(&mut self) {
        self.choice = self
            .path
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|value| serde_json::from_value(value["chat"]["reduce_motion"].clone()).ok())
            .unwrap_or_default();
    }
    fn save(&mut self, choice: MotionChoice) -> anyhow::Result<()> {
        if let Some(path) = &self.path {
            std::fs::create_dir_all(
                path.parent()
                    .ok_or_else(|| anyhow::anyhow!("missing folder"))?,
            )?;
            let _lock = kanto_platform::private_file::lock_private(&path.with_extension("lock"))?;
            let mut saved: serde_json::Value = match std::fs::read(path) {
                Ok(bytes) => serde_json::from_slice(&bytes)?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    serde_json::json!({"chat": {}})
                }
                Err(error) => return Err(error.into()),
            };
            anyhow::ensure!(saved.is_object(), "expected preferences");
            if saved.get("chat").is_none() {
                saved["chat"] = serde_json::json!({});
            }
            anyhow::ensure!(saved["chat"].is_object(), "expected chat preferences");
            saved["chat"]["reduce_motion"] = serde_json::to_value(choice)?;
            kanto_platform::private_file::write_private(path, &serde_json::to_vec(&saved)?)?;
        } else {
            anyhow::ensure!(cfg!(test), "missing preferences folder");
        }
        self.choice = choice;
        Ok(())
    }
}
impl Owner {
    fn reduced_motion(&self) -> bool {
        self.motion.choice != MotionChoice::Off
    }
}
impl super::SettingsOwner {
    pub(in crate::tui) fn reduced_motion(&self) -> bool {
        self.hub.reduced_motion()
    }
}

/// The same device-local record the terminal reads when it creates a chat.
fn read_terminal_preferences(path: &std::path::Path) -> Result<DevicePreferences, ClientError> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| ClientError::InvalidResponse),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(DevicePreferences::default())
        }
        Err(_) => Err(ClientError::InvalidResponse),
    }
}

fn save_terminal_preferences(
    path: &std::path::Path,
    mut request: DevicePreferences,
) -> Result<DevicePreferences, ClientError> {
    let parent = path.parent().ok_or(ClientError::InvalidRequest)?;
    std::fs::create_dir_all(parent).map_err(|_| ClientError::InvalidRequest)?;
    let _lock = kanto_platform::private_file::lock_private(&path.with_extension("lock"))
        .map_err(|_| ClientError::InvalidRequest)?;
    let saved = read_terminal_preferences(path)?;
    if saved.revision != request.revision {
        return Err(ClientError::Conflict);
    }
    request
        .validate()
        .map_err(|_| ClientError::InvalidRequest)?;
    request.revision = request
        .revision
        .checked_add(1)
        .ok_or(ClientError::InvalidRequest)?;
    let mut value = serde_json::to_value(&request).map_err(|_| ClientError::InvalidRequest)?;
    // Chat display saves must retain the independent terminal-local motion choice.
    if let Ok(bytes) = std::fs::read(path) {
        let previous: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| ClientError::InvalidResponse)?;
        if let Some(motion) = previous["chat"].get("reduce_motion") {
            value["chat"]["reduce_motion"] = motion.clone();
        }
    }
    let bytes = serde_json::to_vec(&value).map_err(|_| ClientError::InvalidRequest)?;
    kanto_platform::private_file::write_private(path, &bytes)
        .map_err(|_| ClientError::InvalidRequest)?;
    Ok(request)
}

fn custom_name(name: &str) -> String {
    if name.trim().is_empty() {
        "Custom".into()
    } else {
        name.trim().into()
    }
}

fn custom_credential(address: &str, key: &str) -> String {
    let address = address.trim().trim_end_matches('/');
    let address = address
        .strip_suffix("/chat/completions")
        .unwrap_or(address)
        .trim_end_matches('/');
    serde_json::json!({
        "api_key": key,
        "models_url": format!("{address}/models"),
        "inference_url": format!("{address}/chat/completions"),
    })
    .to_string()
}

fn rename_request(
    view: &ProviderAccountView,
    label: &str,
) -> Result<UpdateProviderAccountRequest, String> {
    Ok(UpdateProviderAccountRequest {
        method: String::new(),
        region: String::new(),
        operation_id: new_operation_id(),
        expected_revision: view.revision.ok_or_else(|| "Claim account".to_owned())?,
        id: view.id.clone(),
        provider_id: view.provider_id.clone(),
        label: label.trim().to_owned(),
        enabled: view.enabled,
    })
}

async fn load_network_targets(
    connection: &NativeConnection,
) -> Result<Vec<NetworkTarget>, ClientError> {
    use kanto_contracts::mcp_settings::McpTransport;
    let mut targets = Vec::new();
    for provider in all_providers() {
        let accounts = connection
            .list_provider_accounts(provider.id.into())
            .await?;
        let supported: Vec<_> = accounts
            .into_iter()
            .filter(|account| !matches!(account.method.as_str(), "claude_code" | "agent_sdk"))
            .collect();
        if supported.is_empty() {
            continue;
        }
        targets.push(NetworkTarget {
            scope: NetworkScope::Provider(provider.id.into()),
            label: provider.label.into(),
        });
        for account in supported {
            targets.push(NetworkTarget {
                scope: NetworkScope::Account(account.id),
                label: format!("{} · {}", provider.label, account.label),
            });
        }
    }
    let mut after = None;
    loop {
        let page = connection.list_mcp_settings(after).await?;
        for server in page.items {
            if let McpTransport::StreamableHttp { endpoint, .. } = server.definition.transport {
                let protocol = if endpoint.starts_with("https://") {
                    "HTTPS"
                } else {
                    "HTTP"
                };
                targets.push(NetworkTarget {
                    scope: NetworkScope::Mcp(server.reference.id),
                    label: format!("MCP {} · {protocol}", server.definition.label),
                });
            }
        }
        after = page.next_after;
        if after.is_none() {
            break;
        }
    }
    Ok(targets)
}

impl Owner {
    pub(super) fn section(&self) -> Section {
        self.section
    }
    pub(super) fn in_rows(&self) -> bool {
        self.pane == Pane::Rows
    }
    pub(super) fn blockers(&self) -> ResourceBlockers {
        ResourceBlockers {
            dirty: self.machine_name_draft.is_some()
                || !self.hooks.source.is_empty()
                || self.extensions.preview.is_some()
                || !self.extensions.source.is_empty()
                || self
                    .people
                    .as_ref()
                    .is_some_and(|p| p.draft.is_some() || p.inspection.dirty())
                || self.agent_draft.is_some()
                || self.pool_editor.is_some()
                || self.proxy_draft.is_some()
                || self.language_draft.is_some()
                || self.program_draft.is_some()
                || self.rule_draft.is_some()
                || self.modal.as_ref().is_some_and(|modal| match modal {
                    Modal::Text { editor, .. } => !editor.is_empty(),
                    Modal::Custom { fields, .. } => fields.iter().any(|field| !field.is_empty()),
                    _ => false,
                }),
            live: false,
            pending_effect: self.browser.saving()
                || self.backup.blocks_close()
                || self.leader_pending
                || self.device_revoke.is_some()
                || self.hooks.write.is_some()
                || self.extensions.write.is_some()
                || self.connector_write.is_some()
                || self.people_write.is_some()
                || self.pool_save.is_some()
                || self.pool_retire.is_some()
                || self.network_writing
                || self.device_writing
                || self.config_request.is_some()
                || self.tools_request.is_some()
                || self.config_writing
                || self.tools_writing
                || self.accounts_writing
                || self.accounts_unknown.is_some(),
        }
    }
    /// Opens the window on a section. Each opening reads the saved settings again,
    /// so changes made elsewhere show up. The window cannot open during a write.
    pub(super) fn show(&mut self, section: Section) {
        self.pending_model = false;
        self.visible = true;
        self.section = section;
        self.pane = Pane::Sections;
        self.cursor = 0;
        self.filter = None;
        self.filtering = false;
        self.modal = None;
        self.needs_load = true;
        self.diagnostics = None;
        self.diagnostics_request = None;
        self.installation = None;
        self.update_check = None;
        self.update_request = None;
        self.network = None;
        self.network_targets = None;
        self.network_targets_read = None;
        self.network_choice = None;
        self.network_check = None;
        self.config = None;
        self.device = None;
        self.tools = None;
        self.groups = None;
        self.pools = None;
        self.connections = None;
        self.hooks.page = None;
        self.hooks.read = None;
        self.paired_devices = None;
        self.paired_read = None;
        self.confirmed_device = None;
        self.extensions.page = None;
        self.extensions.selected = None;
        self.extensions.versions = None;
        self.extensions.read = None;
        self.usage_target = None;
        self.usage_load = None;
        self.usage = None;
        self.errors.clear();
        self.status.clear();
    }
    pub(super) fn hide(&mut self) {
        self.pool_read = None;
        self.diagnostics_request = None;
        self.update_request = None;
        self.usage_target = None;
        self.usage_load = None;
        self.visible = false;
        self.modal = None;
        self.filter = None;
        self.filtering = false;
    }
    /// Moves to another section, keeping the row cursor only within one section.
    pub(super) fn select_section(&mut self, section: Section) {
        if section != self.section {
            self.pending_model = false;
            self.pool_read = None;
            self.diagnostics_request = None;
            self.update_request = None;
            self.usage_load = None;
            self.usage_target = None;
            self.section = section;
            self.status.clear();
            self.cursor = 0;
            self.filter = None;
            self.filtering = false;
            self.needs_load = true;
        }
    }
    /// Reads from an earlier selection never land. Clears their loading flags so
    /// the next visit reads again instead of waiting forever.
    pub(super) fn follow_selection(&mut self, selection: u64) {
        if self.loads_from.is_some_and(|from| from != selection) {
            self.connections_loading = false;
            self.connections = None;
            self.paired_read = None;
            self.paired_devices = None;
            self.confirmed_device = None;
            self.hooks.read = None;
            self.hooks.page = None;
            self.extensions.read = None;
            self.extensions.page = None;
            self.extensions.confirmed = None;
            if let Some(people) = &mut self.people {
                people.loading = false;
                people.inspection.reading = false;
            }
            self.diagnostics = None;
            self.diagnostics_request = None;
            self.update_request = None;
            self.installation = None;
            self.update_check = None;
            self.network_loading = false;
            self.network_targets_read = None;
            self.network_choice = None;
            self.network_checking = false;
            self.proxy_secrets_loading = false;
            self.config_loading = false;
            self.device_loading = false;
            self.tools_loading = false;
            self.accounts_loading = false;
            self.pools_loading = false;
            self.pool_read = None;
            self.pool_routes_loading = None;
            self.catalog_loading = false;
            self.agent_models_loading = None;
            self.usage_load = None;
            self.loads_from = None;
            self.needs_load = true;
        }
    }
    pub(super) fn take_needs_load(&mut self) -> bool {
        std::mem::take(&mut self.needs_load)
    }
    pub(super) fn needs_load(&self) -> bool {
        self.needs_load
    }
    pub(super) fn set_pending_model(&mut self) {
        self.pending_model = true;
    }
    pub(super) fn config(&self) -> Option<&Configuration> {
        self.config.as_ref()
    }
    pub(in crate::tui::settings) fn observe_config(&mut self, config: Configuration) {
        if self
            .config
            .as_ref()
            .is_none_or(|known| config.revision > known.revision)
        {
            self.config = Some(config);
            if self.status == crate::tui::settings::SETTINGS_CHANGED_ELSEWHERE {
                self.status.clear();
            }
        }
    }
    pub(super) fn set_error(&mut self, id: Id, message: String) {
        self.errors.retain(|(other, _)| other != &id);
        if !message.is_empty() {
            self.errors.push((id, message));
        }
    }
    pub(super) fn clear_error(&mut self, id: &Id) {
        self.errors.retain(|(other, _)| other != id);
    }
    fn error_for(&self, id: &Id) -> Option<String> {
        self.errors
            .iter()
            .find(|(other, _)| other == id)
            .map(|(_, message)| message.clone())
    }
    pub(super) fn set_status(&mut self, message: impl Into<String>) {
        self.status = message.into();
    }
    pub(super) fn status(&self) -> &str {
        &self.status
    }

    /// Records that a read or write has started and which row it belongs to.
    pub(super) fn begin(&mut self, operation: &Operation, row: Option<Id>, from: u64) {
        if matches!(operation, Operation::OAuthStatus(_)) {
            if row.is_some() {
                self.oauth_retries = 0;
            }
            return;
        }
        self.writing_provider = match operation {
            Operation::Connect(request) => Some(request.provider_id.clone()),
            Operation::Update(request) => Some(request.provider_id.clone()),
            Operation::Claim(provider, _) | Operation::Delete(provider, _) => {
                Some(provider.clone())
            }
            _ => None,
        };
        match operation {
            Operation::LoadPairedDevices(key) => {
                self.paired_read = Some(key.clone());
                self.loads_from = Some(from);
            }
            Operation::RevokeDevice(id) => {
                self.device_revoke = Some(id.clone());
                self.paired_read = None;
                self.clear_error(&Id::RevokeDevice(id.clone()));
            }
            Operation::Hooks(key, action) => match action {
                HooksOperation::List => {
                    self.hooks.read = Some(key.clone());
                    self.loads_from = Some(from);
                }
                HooksOperation::Import(source, _) => {
                    self.hooks.read = None;
                    self.hooks.write = Some((key.clone(), source.clone()));
                    self.clear_error(&Id::HooksCommit);
                }
            },
            Operation::Extension(key, action) => {
                if action.is_read() {
                    self.extensions.read = Some((key.clone(), action.clone()));
                    self.loads_from = Some(from);
                } else {
                    self.extensions.write = Some((key.clone(), action.clone()));
                    if let Some(id) = &row {
                        self.clear_error(id);
                    }
                    self.writing_row = row;
                }
            }
            Operation::LoadConnections => {
                self.connections_loading = true;
                self.loads_from = Some(from);
            }
            Operation::InspectConnector(..) => {
                if let Some(people) = &mut self.people {
                    people.inspection.reading = true;
                }
                self.loads_from = Some(from);
            }
            Operation::CheckConnector(key, ..) | Operation::TestConnector(key, ..) => {
                self.connector_write = Some(key.clone());
            }
            Operation::LoadPeople(..) => {
                if let Some(people) = &mut self.people {
                    people.loading = true;
                }
                self.loads_from = Some(from);
            }
            Operation::SavePerson(key, ..) | Operation::RevokePerson(key, ..) => {
                self.people_write = Some(key.clone());
            }
            Operation::LoadDiagnostics(key) => {
                self.diagnostics_request = Some(key.clone());
                self.loads_from = Some(from);
            }
            Operation::LoadInstallation(key) | Operation::CheckUpdate(_, key) => {
                self.update_request = Some(key.clone());
                self.update_check = None;
                self.loads_from = Some(from);
            }
            Operation::LoadNetworkTargets(key) => {
                self.network_targets_read = Some(key.clone());
                self.loads_from = Some(from);
            }
            Operation::LoadNetwork => {
                self.network_loading = true;
                self.loads_from = Some(from);
            }
            Operation::SaveNetwork(request) => {
                self.network_writing = true;
                self.network_request = Some(request.clone());
                self.network_check = None;
                self.writing_row = row;
            }
            Operation::CheckNetwork(_) => {
                self.network_checking = true;
                self.network_check = None;
                self.loads_from = Some(from);
            }
            Operation::LoadProxySecrets(_) => {
                self.proxy_secrets_loading = true;
                self.loads_from = Some(from);
            }
            Operation::LoadDevice(_) => {
                self.device_loading = true;
                self.loads_from = Some(from);
            }
            Operation::SaveDevice(_, request) => {
                self.device_writing = true;
                self.device_request = Some(request.clone());
                self.writing_row = row;
            }
            Operation::LoadAgentModels(key) => {
                self.agent_models_loading = Some(key.clone());
                self.loads_from = Some(from);
            }
            Operation::LoadConfig => {
                self.config_loading = true;
                self.loads_from = Some(from);
            }
            Operation::SaveConfig(request) => {
                self.config_writing = true;
                self.config_request = Some(request.clone());
                self.writing_row = row;
            }
            Operation::LoadTools => {
                self.tools_loading = true;
                self.loads_from = Some(from);
            }
            Operation::SaveTools(request) => {
                self.tools_request = Some(request.clone());
                self.tools_writing = true;
                self.writing_row = row;
            }
            Operation::LoadPools(_) => {
                self.pools_loading = true;
                self.loads_from = Some(from);
            }
            Operation::LoadPool(key, id) => {
                self.pool_read = Some((key.clone(), id.clone()));
                self.loads_from = Some(from);
            }
            Operation::LoadPoolRoutes(key) => {
                self.pool_routes_loading = Some(key.clone());
                self.loads_from = Some(from);
            }
            Operation::SavePool(_, request) => self.pool_save = Some(request.clone()),
            Operation::RetirePool(_, request) => self.pool_retire = Some(request.clone()),
            Operation::LoadAccounts(providers) => {
                self.accounts_read = providers.clone();
                self.accounts_loading = true;
                self.loads_from = Some(from);
            }
            Operation::LoadUsage(_, _, key) => {
                self.usage_load = Some(key.clone());
                self.loads_from = Some(from);
            }
            Operation::RefreshUsage(request) => {
                self.accounts_writing = true;
                self.refresh_request = Some(request.clone());
            }
            Operation::LoadCatalog => {
                self.catalog_loading = true;
                self.loads_from = Some(from);
            }
            Operation::Connect(_)
            | Operation::Update(_)
            | Operation::Claim(..)
            | Operation::Delete(..)
            | Operation::OAuthRedirect(..) => {
                self.accounts_writing = true;
                self.writing_row = row;
            }
            Operation::StartOAuth(..) => {
                self.accounts_writing = true;
                if let Some(row) = &row {
                    self.clear_error(row);
                }
                self.clear_error(&Id::Attempt(AttemptRow::Paste));
                self.attempt_row = row.clone();
                self.writing_row = row;
            }
            Operation::OAuthStatus(_) => {}
        }
    }

    /// Whether another write may start: nothing in flight and the snapshot is current.
    pub(super) fn can_write(&self) -> Result<(), String> {
        if (self.config_request.is_some() && !self.config_writing)
            || (self.tools_request.is_some() && !self.tools_writing)
        {
            return Err(String::new());
        }
        if self.device_revoke.is_some()
            || self.hooks.write.is_some()
            || self.extensions.write.is_some()
            || self.connector_write.is_some()
            || self.people_write.is_some()
            || self.pool_save.is_some()
            || self.pool_retire.is_some()
            || self.network_writing
            || self.device_writing
            || self.config_request.is_some()
            || self.tools_request.is_some()
            || self.config_writing
            || self.tools_writing
            || self.accounts_writing
        {
            Err("Still saving the last change".into())
        } else {
            Ok(())
        }
    }
    /// Account writes also wait until an unconfirmed one has been read again.
    pub(super) fn can_write_account(&self) -> Result<(), String> {
        self.can_write()?;
        if self.accounts_unknown.is_some() {
            return Err(String::new());
        }
        Ok(())
    }
    pub(super) fn config_writing(&self) -> bool {
        self.config_writing
    }
    pub(super) fn tools_writing(&self) -> bool {
        self.tools_writing
    }
    pub(super) fn accounts_writing(&self) -> bool {
        self.accounts_writing
    }
    pub(super) fn config_ready(&self) -> Result<&Configuration, String> {
        if self.config_loading {
            return Err(String::new());
        }
        self.config.as_ref().ok_or_else(String::new)
    }

    /// Builds the next configuration for a change, if the snapshot allows it now.
    pub(super) fn config_change(&self, change: &Change) -> Result<Configuration, String> {
        self.can_write()?;
        let config = self.config_ready()?;
        apply(config, change, self.catalog.as_deref())
    }

    pub(super) fn tools_ready(&self) -> Result<&ToolPolicyView, String> {
        if self.tools_loading {
            return Err(String::new());
        }
        self.tools.as_ref().ok_or_else(String::new)
    }

    fn accept_extension(&mut self, outcome: Outcome) -> Option<Operation> {
        let state = &mut self.extensions;
        let writing = state
            .write
            .as_ref()
            .is_some_and(|(key, _)| Some(key) == outcome.key.as_ref());
        let pending = if writing {
            &mut state.write
        } else {
            &mut state.read
        };
        if pending
            .as_ref()
            .is_none_or(|(key, _)| Some(key) != outcome.key.as_ref())
        {
            return None;
        }
        let (_, action) = pending.take()?;
        match (action, outcome.result) {
            (ExtensionAction::List(after), Ok(Data::Extension(ExtensionReply::Page(page)))) => {
                if after.is_none() {
                    state.page = Some(page);
                } else if let Some(known) = &mut state.page {
                    if known.next_after == after {
                        known.items.extend(page.items);
                        known.next_after = page.next_after;
                    }
                }
            }
            (
                ExtensionAction::Preview(source, replacing),
                Ok(Data::Extension(ExtensionReply::Preview(preview))),
            ) if state.source == source
                && state.selected.as_ref().map(|v| &v.reference) == replacing.as_ref() =>
            {
                state.preview = Some(preview);
                self.modal = None;
                self.cursor = 0;
            }
            (
                ExtensionAction::Versions(reference, before),
                Ok(Data::Extension(ExtensionReply::Versions(page))),
            ) if state
                .selected
                .as_ref()
                .is_some_and(|v| v.reference == reference)
                && page.reference == reference =>
            {
                if before.is_none() {
                    state.versions = Some(page);
                } else if let Some(known) = &mut state.versions {
                    if known.next_before == before {
                        known.revisions.extend(page.revisions);
                        known.next_before = page.next_before;
                    }
                }
            }
            (ExtensionAction::Install(_), Ok(Data::Extension(ExtensionReply::Saved(view))))
            | (ExtensionAction::Restore(_), Ok(Data::Extension(ExtensionReply::Saved(view)))) => {
                if let Some(page) = &mut state.page {
                    page.items.retain(|v| v.reference.id != view.reference.id);
                    page.items.push(view.clone());
                    page.items
                        .sort_by(|a, b| a.reference.id.cmp(&b.reference.id));
                }
                state.selected = Some(view);
                state.preview = None;
                state.source.clear();
                state.versions = None;
                self.cursor = 0;
                self.modal = None;
            }
            (
                ExtensionAction::Uninstall(reference),
                Ok(Data::Extension(ExtensionReply::Removed(removed))),
            ) if reference == removed => {
                if let Some(page) = &mut state.page {
                    page.items.retain(|v| v.reference.id != reference.id);
                }
                state.selected = None;
                state.versions = None;
                self.cursor = 0;
            }
            (ExtensionAction::Preview(..), Err(_)) => {
                self.text_error("Could not read the extension file.")
            }
            (_, Err(_)) if writing => {
                self.fail_write("Couldn't save. Check extensions and try again".into());
                return Some(Operation::Extension(
                    new_operation_id(),
                    ExtensionAction::List(None),
                ));
            }
            _ => {}
        }
        None
    }

    /// Applies a finished read or write to the window.
    ///
    /// Returns a read that must follow, such as re-reading a snapshot after a failed write.
    pub(super) fn accept(&mut self, outcome: Outcome) -> Option<Operation> {
        match outcome.kind {
            Kind::LoadPairedDevices => {
                if self.paired_read.is_some() && self.paired_read == outcome.key {
                    self.paired_read = None;
                    if let Ok(Data::PairedDevices(devices)) = outcome.result {
                        self.paired_devices = Some(devices);
                    }
                }
                None
            }
            Kind::RevokeDevice => {
                if self.device_revoke.is_none() || self.device_revoke != outcome.key {
                    return None;
                }
                let id = self.device_revoke.take().unwrap();
                if matches!(outcome.result, Ok(Data::DeviceRevoked(ref actual, true)) if actual == &id)
                {
                    if let Some(devices) = &mut self.paired_devices {
                        for device in devices.iter_mut().filter(|device| device.id == id) {
                            device.enabled = false;
                        }
                    }
                } else {
                    self.set_error(Id::RevokeDevice(id), "Couldn't revoke. Try again.".into());
                }
                Some(Operation::LoadPairedDevices(new_operation_id()))
            }
            Kind::Hooks => {
                if self
                    .hooks
                    .write
                    .as_ref()
                    .is_some_and(|(key, _)| Some(key) == outcome.key.as_ref())
                {
                    let (_, source) = self.hooks.write.take()?;
                    match outcome.result {
                        Ok(Data::Hooks(values)) => {
                            let page = self.hooks.page.get_or_insert_with(Vec::new);
                            for value in values {
                                page.retain(|known| known.id != value.id);
                                page.push(value);
                            }
                            if self.hooks.source == source {
                                self.hooks.source.clear();
                                self.hooks.preview = None;
                                self.hooks.importing = false;
                                self.cursor = 0;
                            }
                        }
                        _ => self.set_error(Id::HooksCommit, "Couldn't import. Try again".into()),
                    }
                } else if self.hooks.read.as_ref() == outcome.key.as_ref()
                    && self.hooks.read.is_some()
                {
                    self.hooks.read = None;
                    if let Ok(Data::Hooks(values)) = outcome.result {
                        self.hooks.page = Some(values);
                    }
                }
                None
            }
            Kind::Extension => self.accept_extension(outcome),
            Kind::LoadConnections => {
                self.connections_loading = false;
                if let Ok(Data::Connections(connections, bots)) = outcome.result {
                    self.connections = Some(connections);
                    self.bots = bots;
                }
                None
            }
            Kind::InspectConnector => {
                let people = self
                    .people
                    .as_mut()
                    .filter(|p| Some(&p.key) == outcome.key.as_ref())?;
                let inspection = &mut people.inspection;
                inspection.reading = false;
                if let Ok(Data::Inspection(after, page, delivery)) = outcome.result {
                    if after == 0 {
                        inspection.activity = Some(page);
                    } else if let Some(known) = &mut inspection.activity {
                        if known.next == after {
                            known.items.extend(page.items);
                            known.next = page.next;
                            known.has_more = page.has_more;
                        }
                    }
                    if let Some(delivery) = delivery {
                        if inspection
                            .delivery
                            .as_ref()
                            .is_none_or(|known| known.id == delivery.id)
                        {
                            inspection.delivery = Some(delivery);
                        }
                    }
                }
                None
            }
            Kind::CheckConnector | Kind::TestConnector => {
                if self.connector_write != outcome.key {
                    return None;
                }
                self.connector_write = None;
                let people = self
                    .people
                    .as_mut()
                    .filter(|p| Some(&p.key) == outcome.key.as_ref())?;
                let inspection = &mut people.inspection;
                match outcome.result {
                    Ok(Data::ConnectorChecked(check))
                        if check.connection_id == people.connection.definition.id
                            && check.revision == people.connection.definition.revision =>
                    {
                        inspection.check = Some(check);
                    }
                    Ok(Data::ConnectorTested(request, delivery))
                        if inspection.submitted.as_ref() == Some(&request) =>
                    {
                        inspection.delivery = Some(delivery);
                    }
                    _ if outcome.kind == Kind::CheckConnector => {
                        inspection.check_failed = true;
                        return None;
                    }
                    _ => return None,
                }
                Some(Operation::InspectConnector(
                    people.key.clone(),
                    people.connection.clone(),
                    0,
                    inspection
                        .submitted
                        .as_ref()
                        .map(|r| r.operation_id.clone()),
                ))
            }
            Kind::LoadPeople => {
                let people = self
                    .people
                    .as_mut()
                    .filter(|p| Some(&p.key) == outcome.key.as_ref())?;
                people.loading = false;
                if let Ok(Data::People(view, page, routes, projects, append)) = outcome.result {
                    if view.definition == people.connection.definition
                        && view.binding == people.connection.binding
                    {
                        if !append {
                            people.grants = None;
                        }
                        if let Some(known) = &mut people.grants {
                            known.items.extend(page.items);
                            known.next_after = page.next_after;
                            known.has_more = page.has_more;
                        } else {
                            people.grants = Some(page);
                        }
                        people.routes = routes;
                        people.projects = projects;
                    }
                }
                None
            }
            Kind::SavePerson | Kind::RevokePerson => {
                if self.people_write != outcome.key {
                    return None;
                }
                self.people_write = None;
                let people = self.people.as_mut()?;
                let draft = people
                    .draft
                    .as_ref()
                    .filter(|d| Some(&d.key) == outcome.key.as_ref())?;
                let matches = match outcome.result {
                    Ok(Data::PersonSaved(request, receipt)) => {
                        request == draft.request
                            && receipt.revision == request.expected_revision.unwrap_or(0) + 1
                            && draft.id.as_ref().is_none_or(|id| id == &receipt.id)
                    }
                    Ok(Data::PersonRevoked(request)) => {
                        draft.id.as_ref() == Some(&request.id)
                            && draft.request.expected_revision == Some(request.expected_revision)
                    }
                    _ => false,
                };
                if matches {
                    people.draft = None;
                    people.grants = None;
                    self.cursor = 0;
                    return Some(Operation::LoadPeople(
                        people.key.clone(),
                        connector_revision(&people.connection),
                        None,
                    ));
                }
                let key = draft.key.clone();
                self.set_error(
                    Id::PersonField(key, PersonField::Save),
                    "Couldn't save. Try again.".into(),
                );
                None
            }
            Kind::LoadAgentModels => {
                if self.agent_models_loading != outcome.key {
                    return None;
                }
                self.agent_models_loading = None;
                if self
                    .agent_draft
                    .as_ref()
                    .map_or("", |draft| draft.key.as_str())
                    == outcome.key.as_deref().unwrap_or_default()
                {
                    if let Ok(Data::AgentModels(models)) = outcome.result {
                        self.agent_models = models;
                        self.agent_models_ready = true;
                    }
                }
                None
            }
            Kind::LoadPools => {
                self.pools_loading = false;
                if let Ok(Data::Pools(page)) = outcome.result {
                    let pools = self.pools.get_or_insert_with(Vec::new);
                    if outcome.key.is_none() {
                        pools.clear();
                    }
                    pools.extend(page.pools.into_iter().filter(|p| !p.retired));
                    return page
                        .next_after
                        .map(|after| Operation::LoadPools(Some(after)));
                }
                None
            }
            Kind::LoadPool => {
                let Some((key, id)) = &self.pool_read else {
                    return None;
                };
                if outcome.key.as_ref() != Some(key) {
                    return None;
                }
                let (key, id) = (key.clone(), id.clone());
                self.pool_read = None;
                if self.pool_editor.is_none() && self.visible && self.section == Section::Pools {
                    if let Ok(Data::Pool(view)) = outcome.result {
                        if view.id == id && !view.retired {
                            self.pool_editor = Some(PoolEditor {
                                key: key.clone(),
                                default_provider: view.default_provider,
                                request: SavePool {
                                    pool_id: Some(view.id),
                                    expected_revision: view.revision,
                                    draft: view.configuration,
                                },
                            });
                            self.cursor = 0;
                            self.filter = None;
                            self.filtering = false;
                            return Some(Operation::LoadPoolRoutes(key));
                        }
                    }
                }
                None
            }
            Kind::LoadPoolRoutes => {
                if self.pool_routes_loading != outcome.key {
                    return None;
                }
                self.pool_routes_loading = None;
                if self.pool_editor.as_ref().map(|e| &e.key) == outcome.key.as_ref() {
                    if let Ok(Data::PoolRoutes(routes)) = outcome.result {
                        self.pool_routes = routes;
                    }
                }
                None
            }
            Kind::SavePool | Kind::RetirePool => {
                if self.pool_editor.as_ref().map(|e| &e.key) != outcome.key.as_ref() {
                    return None;
                }
                let matches = if outcome.kind == Kind::SavePool {
                    let request = self.pool_save.take();
                    match (&request, &outcome.result, &self.pool_editor) {
                        (Some(request), Ok(Data::Pool(saved)), Some(editor)) => {
                            pool_saved_matches(request, saved)
                                && editor.default_provider == saved.default_provider
                        }
                        _ => false,
                    }
                } else {
                    let request = self.pool_retire.take();
                    match (&request, &outcome.result) {
                        (Some(request), Ok(Data::Pool(saved))) => {
                            saved.id == request.pool_id
                                && saved.retired
                                && request.expected_revision.checked_add(1) == Some(saved.revision)
                        }
                        _ => false,
                    }
                };
                if matches {
                    self.pool_editor = None;
                    self.pool_routes.clear();
                    self.cursor = 0;
                    self.modal = None;
                    return Some(Operation::LoadPools(None));
                }
                // Conflicts and unconfirmed saves never replace the draft or its captured revision.
                None
            }
            Kind::LoadDiagnostics => {
                if self.diagnostics_request.is_none() || self.diagnostics_request != outcome.key {
                    return None;
                }
                self.diagnostics_request = None;
                if let Ok(Data::Diagnostics(view)) = outcome.result {
                    self.diagnostics = Some(view);
                }
                None
            }
            Kind::LoadInstallation | Kind::CheckUpdate => {
                if self.update_request.is_none() || self.update_request != outcome.key {
                    return None;
                }
                self.update_request = None;
                match outcome.result {
                    Ok(Data::Installation(metadata)) => self.installation = Some(metadata),
                    Ok(Data::UpdateChecked(check)) => self.update_check = Some(check),
                    _ => {}
                }
                None
            }
            Kind::LoadNetwork => {
                self.network_loading = false;
                if let Ok(Data::Network(saved)) = outcome.result {
                    if self
                        .network
                        .as_ref()
                        .is_none_or(|known| saved.revision >= known.revision)
                    {
                        self.network = Some(saved);
                        self.network_check = None;
                    }
                }
                None
            }
            Kind::LoadNetworkTargets => {
                if self.network_targets_read.is_some() && self.network_targets_read == outcome.key {
                    self.network_targets_read = None;
                    if let Ok(Data::NetworkTargets(targets)) = outcome.result {
                        self.network_targets = Some(targets);
                    }
                }
                None
            }
            Kind::LoadProxySecrets => {
                self.proxy_secrets_loading = false;
                if self.proxy_draft.as_ref().map(|draft| &draft.endpoint.id) == outcome.key.as_ref()
                {
                    if let Ok(Data::ProxySecrets(secrets)) = outcome.result {
                        self.proxy_secrets = secrets;
                    }
                }
                None
            }
            Kind::CheckNetwork => {
                self.network_checking = false;
                if let Ok(Data::NetworkChecked(check)) = outcome.result {
                    if self
                        .network
                        .as_ref()
                        .is_some_and(|saved| saved.revision == check.revision)
                        && outcome.key.as_deref() == Some(check.revision.to_string().as_str())
                    {
                        self.network_check = Some(check);
                    }
                }
                None
            }
            Kind::SaveNetwork => {
                self.network_writing = false;
                let expected = self.network_request.take();
                if let (Ok(Data::Network(saved)), Some(request)) = (outcome.result, expected) {
                    if request.expected_revision.checked_add(1) == Some(saved.revision)
                        && request.configuration == saved.configuration
                    {
                        self.network = Some(saved);
                        self.proxy_draft = None;
                        self.network_choice = None;
                        self.proxy_secrets.clear();
                        self.cursor = 0;
                        if let Some(row) = self.writing_row.take() {
                            self.clear_error(&row);
                        }
                        return None;
                    }
                }
                self.fail_write("Couldn't save".into());
                Some(Operation::LoadNetwork)
            }
            Kind::LoadUsage => {
                if self.usage_load.is_some() && self.usage_load == outcome.key {
                    self.usage_load = None;
                    if let Ok(Data::Usage(view)) = outcome.result {
                        if self.usage_target.as_ref()
                            == Some(&(view.provider_id.clone(), view.account_id.clone()))
                        {
                            self.usage = Some(view);
                        }
                    }
                }
                None
            }
            Kind::RefreshUsage => {
                let Some(request) = self.refresh_request.as_ref() else {
                    return None;
                };
                if outcome.key.as_deref() != Some(request.operation_id.as_str()) {
                    return None;
                }
                let request = self.refresh_request.take().unwrap();
                self.accounts_writing = false;
                match outcome.result {
                    Ok(Data::Refreshed(view))
                        if view.operation_id == request.operation_id
                            && view.revision > request.expected_revision
                            && view.usage.provider_id == request.provider_id
                            && view.usage.account_id == request.account_id =>
                    {
                        if let Some(account) = self
                            .groups
                            .as_mut()
                            .and_then(|groups| {
                                groups
                                    .iter_mut()
                                    .find(|group| group.provider == request.provider_id)
                            })
                            .and_then(|group| group.accounts.as_mut().ok())
                            .and_then(|list| {
                                list.iter_mut()
                                    .find(|account| account.id == request.account_id)
                            })
                        {
                            account.revision = Some(view.revision);
                        }
                        if self.usage_target.as_ref()
                            == Some(&(request.provider_id.clone(), request.account_id.clone()))
                        {
                            self.usage_load = None;
                            self.usage = Some(view.usage);
                        }
                    }
                    _ => {
                        self.accounts_unknown = Some(request.provider_id.clone());
                    }
                }
                Some(Operation::LoadAccounts(vec![request.provider_id]))
            }
            Kind::LoadDevice => {
                self.device_loading = false;
                if let Ok(Data::Device(saved)) = outcome.result {
                    if self
                        .device
                        .as_ref()
                        .is_none_or(|known| saved.revision >= known.revision)
                    {
                        self.device = Some(saved);
                    }
                }
                None
            }
            Kind::SaveDevice => {
                self.device_writing = false;
                let expected = self.device_request.take().and_then(|mut request| {
                    request.revision = request.revision.checked_add(1)?;
                    Some(request)
                });
                if let Ok(Data::Device(saved)) = outcome.result {
                    if expected.as_ref() == Some(&saved) {
                        self.device = Some(saved);
                        self.set_status("Saved");
                        if let Some(row) = self.writing_row.take() {
                            self.clear_error(&row);
                        }
                        return None;
                    }
                }
                // Keep the last saved choices until the next explicit read.
                self.writing_row = None;
                None
            }
            Kind::LoadConfig => {
                self.config_loading = false;
                match outcome.result {
                    Ok(Data::Config(config)) if config.revision >= 1 => {
                        if self
                            .config
                            .as_ref()
                            .is_none_or(|known| config.revision >= known.revision)
                        {
                            if self.machine_name_draft.is_some() {
                                self.machine_name_base = Some(config.clone());
                            }
                            self.config = Some(config);
                        }
                        self.config_retries = 0;
                        if !self.config_writing
                            && self.config_request.as_ref().is_none_or(|request| {
                                self.config
                                    .as_ref()
                                    .is_some_and(|saved| saved.revision > request.revision)
                            })
                        {
                            self.config_request = None;
                            if let Some(row) = self.config_unknown.take() {
                                self.clear_error(&row);
                                self.clear_save_notice();
                            }
                        }
                    }
                    _ => {
                        if self.config_retries < 2 {
                            self.config_retries += 1;
                            return Some(Operation::LoadConfig);
                        }
                    }
                }
                None
            }
            Kind::SaveConfig => {
                self.config_writing = false;
                let expected = self.config_request.clone();
                let result = match (outcome.result, expected) {
                    (Ok(Data::Config(saved)), Some(mut expected)) => {
                        match expected.revision.checked_add(1) {
                            Some(next) => {
                                expected.revision = next;
                                if saved == expected {
                                    Ok(saved)
                                } else {
                                    Err(ClientError::InvalidResponse)
                                }
                            }
                            None => Err(ClientError::InvalidRequest),
                        }
                    }
                    (Err(error), _) => Err(error),
                    _ => Err(ClientError::InvalidResponse),
                };
                match result {
                    Ok(saved) => {
                        self.config_request = None;
                        if self.writing_row == Some(Id::DisplayName) {
                            self.modal = None;
                        }
                        if self.writing_row == Some(Id::MachineName) {
                            self.modal = None;
                            self.machine_name_base = None;
                            self.machine_name_draft = None;
                        }
                        if matches!(&self.writing_row, Some(Id::AgentField(key, AgentField::Save | AgentField::Delete))
                            if self.agent_draft.as_ref().is_some_and(|draft| &draft.key == key))
                        {
                            self.agent_draft = None;
                            self.cursor = 0;
                        }
                        if matches!(self.writing_row, Some(Id::LanguageField(_))) {
                            self.language_draft = None;
                            self.cursor = 0;
                        }
                        if matches!(self.writing_row, Some(Id::ProgramField(ProgramField::Save))) {
                            self.program_draft = None;
                            self.cursor = 0;
                        }
                        self.config = Some(saved);
                        self.set_status("Saved");
                        if let Some(row) = self.writing_row.take() {
                            self.clear_error(&row);
                        }
                        None
                    }
                    Err(error) => {
                        if super::refused(&error) {
                            self.config_request = None;
                            self.config_unknown = None;
                            self.fail_write("Couldn't save. Try again.".into());
                        } else {
                            self.config_unknown = self.writing_row.clone();
                            self.fail_write("Not sure that saved. Reopen to check.".into());
                        }
                        // Re-read the saved settings before another change; the old value stays.
                        Some(Operation::LoadConfig)
                    }
                }
            }
            Kind::LoadTools => {
                self.tools_loading = false;
                match outcome.result {
                    Ok(Data::Tools(view)) => {
                        self.tools_retries = 0;
                        if !self.tools_writing
                            && self
                                .tools_request
                                .as_ref()
                                .is_none_or(|request| view.revision > request.expected_revision)
                        {
                            self.tools_request = None;
                            if let Some(row) = self.tools_unknown.take() {
                                self.clear_error(&row);
                                self.clear_save_notice();
                            }
                        }
                        if self
                            .tools
                            .as_ref()
                            .is_none_or(|known| view.revision >= known.revision)
                        {
                            self.tools = Some(view);
                        }
                    }
                    _ => {
                        if self.tools_retries < 2 {
                            self.tools_retries += 1;
                            return Some(Operation::LoadTools);
                        }
                    }
                }
                None
            }
            Kind::SaveTools => {
                self.tools_writing = false;
                let request = self.tools_request.clone();
                match outcome.result {
                    Ok(Data::Tools(view))
                        if request.as_ref().is_some_and(|sent| {
                            sent.expected_revision.checked_add(1) == Some(view.revision)
                                && sent.policy == view.policy
                        }) =>
                    {
                        self.tools_request = None;
                        self.tools = Some(view);
                        self.set_status("Saved");
                        if self.rule_draft.is_some() {
                            self.rule_draft = None;
                            self.cursor = 0;
                        }
                        if let Some(row) = self.writing_row.take() {
                            self.clear_error(&row);
                        }
                        None
                    }
                    result => {
                        if matches!(&result, Err(error) if super::refused(error)) {
                            self.tools_request = None;
                            self.tools_unknown = None;
                            self.fail_write("Couldn't save. Try again.".into());
                        } else {
                            self.tools_unknown = self.writing_row.clone();
                            self.fail_write("Not sure that saved. Reopen to check.".into());
                        }
                        Some(Operation::LoadTools)
                    }
                }
            }
            Kind::LoadAccounts => {
                self.accounts_loading = false;
                match outcome.result {
                    Ok(Data::Accounts(rows)) => {
                        // Only a read of the provider whose outcome is unknown settles it.
                        if let Some(unknown) = self.accounts_unknown.clone() {
                            if rows
                                .iter()
                                .any(|(provider, list)| provider == &unknown && list.is_ok())
                            {
                                self.accounts_unknown = None;
                                if matches!(&self.modal, Some(Modal::Custom { .. }))
                                    || matches!(&self.modal, Some(Modal::Text { id: Id::Credential { account, .. }, .. }) if account.is_empty())
                                {
                                    self.modal = None;
                                }
                                self.clear_save_notice();
                            }
                        }
                        let mut retry = Vec::new();
                        let groups = self.groups.get_or_insert_with(inventory);
                        for (provider, list) in rows {
                            if let Some(group) = groups.iter_mut().find(|g| g.provider == provider)
                            {
                                match list {
                                    Ok(accounts) => group.accounts = Ok(accounts),
                                    Err(_) => retry.push(provider),
                                }
                            }
                        }
                        if retry.is_empty() {
                            self.accounts_retries = 0;
                        } else if self.accounts_retries < 2 {
                            self.accounts_retries += 1;
                            return Some(Operation::LoadAccounts(retry));
                        }
                    }
                    _ => {
                        if self.accounts_retries < 2 && !self.accounts_read.is_empty() {
                            self.accounts_retries += 1;
                            return Some(Operation::LoadAccounts(self.accounts_read.clone()));
                        }
                    }
                }
                None
            }
            Kind::LoadCatalog => {
                self.catalog_loading = false;
                match outcome.result {
                    Ok(Data::Catalog(models)) => {
                        self.catalog_retries = 0;
                        self.catalog = Some(models);
                        if std::mem::take(&mut self.pending_model)
                            && self.visible
                            && self.section == Section::ModelDefaults
                            && self.modal.is_none()
                        {
                            self.open_model_choice();
                        }
                    }
                    _ => {
                        if self.catalog_retries < 2 {
                            self.catalog_retries += 1;
                            return Some(Operation::LoadCatalog);
                        }
                    }
                }
                None
            }
            Kind::AccountWrite => {
                self.accounts_writing = false;
                let provider = self.writing_provider.take();
                match outcome.result {
                    Ok(Data::Connected(view)) => {
                        let label = match self.modal.as_ref() {
                            Some(Modal::Custom { fields, .. }) => custom_name(fields[0].text()),
                            _ => view.label.clone(),
                        };
                        // The connection landed. Drop the key and retain only the name
                        // if the metadata write fails, so retry cannot add another account.
                        self.open_text(
                            Id::Rename {
                                provider: view.provider_id.clone(),
                                account: view.id.clone(),
                            },
                            "Rename",
                            &label,
                            false,
                        );
                        if let Some(group) = self
                            .groups
                            .get_or_insert_with(inventory)
                            .iter_mut()
                            .find(|group| group.provider == view.provider_id)
                        {
                            if let Ok(accounts) = &mut group.accounts {
                                accounts.retain(|account| account.id != view.id);
                                accounts.push(view.clone());
                            }
                        }
                        match rename_request(&view, &label) {
                            Ok(request) => Some(Operation::Update(request)),
                            Err(_) => {
                                self.fail_write("Couldn't save. Try again.".into());
                                None
                            }
                        }
                    }
                    Ok(Data::Done(done)) => {
                        self.pending_credential = None;
                        if matches!(self.modal, Some(Modal::Text { .. } | Modal::Custom { .. })) {
                            self.modal = None;
                        }
                        if let Some(row) = self.writing_row.take() {
                            self.clear_error(&row);
                        }
                        // The provider's list is the truth; the write only says it landed.
                        Some(Operation::LoadAccounts(vec![done]))
                    }
                    Ok(_) => {
                        self.accounts_unknown = provider;
                        self.fail_write("Not sure that saved. Reopen to check.".into());
                        None
                    }
                    Err(error) => {
                        if !super::refused(&error) {
                            self.accounts_unknown = provider;
                        }
                        self.fail_write(
                            if super::refused(&error) {
                                "Couldn't save. Try again."
                            } else {
                                "Not sure that saved. Reopen to check."
                            }
                            .into(),
                        );
                        None
                    }
                }
            }
            Kind::StartOAuth | Kind::OAuthRedirect | Kind::OAuthStatus => {
                let attempt = self.attempt.as_ref()?;
                if Some(&attempt.id) != outcome.key.as_ref() {
                    return None;
                }
                if outcome.kind != Kind::OAuthStatus {
                    self.accounts_writing = false;
                }
                match outcome.result {
                    Ok(Data::Attempt(view))
                        if view.id == attempt.id && view.provider_id == attempt.provider =>
                    {
                        self.oauth_retries = 0;
                        if outcome.kind == Kind::StartOAuth {
                            self.writing_row = None;
                        }
                        match view.status.as_str() {
                            "connected" => {
                                let provider = attempt.provider.clone();
                                self.attempt = None;
                                self.attempt_row = None;
                                self.clear_error(&Id::Attempt(AttemptRow::Paste));
                                Some(Operation::LoadAccounts(vec![provider]))
                            }
                            "failed" | "expired" => {
                                self.attempt = None;
                                self.clear_error(&Id::Attempt(AttemptRow::Paste));
                                if let Some(row) = self.attempt_row.take() {
                                    let message = if view.status == "expired"
                                        && matches!(row, Id::Account { .. })
                                    {
                                        "Sign in again."
                                    } else {
                                        "Couldn't sign in. Try again."
                                    };
                                    self.set_error(row, message.into());
                                }
                                None
                            }
                            _ => {
                                self.attempt.as_mut().unwrap().view = Some(view);
                                None
                            }
                        }
                    }
                    _ if outcome.kind == Kind::OAuthStatus => {
                        // Retry only the read, leaving the last link and code intact.
                        if self.oauth_retries < 2 {
                            self.oauth_retries += 1;
                            outcome.key.map(Operation::OAuthStatus)
                        } else {
                            None
                        }
                    }
                    Ok(Data::Redirected) if outcome.kind == Kind::OAuthRedirect => {
                        self.writing_row = None;
                        self.clear_error(&Id::Attempt(AttemptRow::Paste));
                        outcome.key.map(Operation::OAuthStatus)
                    }
                    Err(error)
                        if !super::refused(&error) && !matches!(error, ClientError::Offline) =>
                    {
                        // The write might have landed. Check the same attempt; never repeat it.
                        self.writing_row = None;
                        outcome.key.map(Operation::OAuthStatus)
                    }
                    _ => {
                        if outcome.kind == Kind::StartOAuth {
                            self.attempt = None;
                            self.attempt_row = None;
                        }
                        if let Some(row) = self.writing_row.take() {
                            self.set_error(row, "Couldn't sign in. Try again.".into());
                        }
                        None
                    }
                }
            }
        }
    }

    /// Attaches a failure to the row that started the write, if one is known.
    fn fail_write(&mut self, message: String) {
        if let Some(modal) = self.pending_credential.take() {
            self.modal = Some(modal);
        }
        if matches!(self.modal, Some(Modal::Text { .. } | Modal::Custom { .. })) {
            self.text_error(&message);
            self.writing_row = None;
            return;
        }
        if let Some(row) = self.writing_row.take() {
            self.set_error(row, message);
        }
    }

    fn clear_save_notice(&mut self) {
        self.errors
            .retain(|(_, message)| message != "Not sure that saved. Reopen to check.");
        match &mut self.modal {
            Some(Modal::Text { error, .. } | Modal::Custom { error, .. })
                if error.as_deref() == Some("Not sure that saved. Reopen to check.") =>
            {
                *error = None;
            }
            _ => {}
        }
    }

    fn open_model_choice(&mut self) {
        let options = self.model_options();
        if options.is_empty() {
            self.status = "No models are available. Sign in to a provider first".into();
            return;
        }
        self.modal = Some(Modal::Choice {
            id: Id::Model,
            title: "Default model".into(),
            options,
            cursor: 0,
        });
    }

    pub(super) fn model_options(&self) -> Vec<Opt> {
        self.catalog
            .iter()
            .flatten()
            .enumerate()
            .map(|(index, choice)| Opt {
                hint: None,
                value: index.to_string(),
                label: format!("{} · {}", choice.label, choice.provider_label),
            })
            .collect()
    }

    pub(super) fn modal(&self) -> Option<&Modal> {
        self.modal.as_ref()
    }
    pub(super) fn set_modal(&mut self, modal: Option<Modal>) {
        self.modal = modal;
    }
    pub(super) fn tools(&self) -> Option<&ToolPolicyView> {
        self.tools.as_ref()
    }
    pub(super) fn groups(&self) -> Option<&[AccountGroup]> {
        self.groups.as_deref()
    }
    pub(super) fn catalog(&self) -> Option<&[ModelChoice]> {
        self.catalog.as_deref()
    }
    pub(super) fn attempt(&self) -> Option<&Attempt> {
        self.attempt.as_ref()
    }
    /// The saved search settings; None until the configuration has loaded.
    pub(super) fn search(&self) -> Option<&SearchSettings> {
        self.config
            .as_ref()
            .map(|config| &config.preferences.search)
    }
    pub(super) fn config_loading(&self) -> bool {
        self.config_loading
    }
    pub(super) fn tools_loading(&self) -> bool {
        self.tools_loading
    }
    pub(super) fn accounts_loading(&self) -> bool {
        self.accounts_loading
    }
    pub(super) fn catalog_loading(&self) -> bool {
        self.catalog_loading
    }
    pub(super) fn start_attempt(&mut self, provider: String, id: String, flow: OAuthFlow) {
        self.oauth_retries = 0;
        self.attempt = Some(Attempt {
            provider,
            id,
            flow,
            view: None,
        });
    }
    pub(super) fn error_of(&self, id: &Id) -> Option<String> {
        self.error_for(id)
    }
    pub(super) fn accounts_for_provider(&self, provider: &str) -> Option<&AccountGroup> {
        self.groups
            .as_ref()
            .and_then(|groups| groups.iter().find(|group| group.provider == provider))
    }
}
