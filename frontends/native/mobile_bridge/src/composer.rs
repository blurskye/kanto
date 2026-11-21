//! The choices a chat's composer offers: agent, model, effort, access and project.
//! Each call uses the client function the web composer uses and applies the
//! same rules, so the lists and what gets saved match the web.

use crate::api::{
    AccessChoice, AccountChoice, AgentChoice, ChatRuntime, ContextUsage, EffortOption, ModelChoice,
    PhoneModelProtocol, PhoneModelSelection, ProjectChoice, ProviderModels, SpeedChoice,
};
use crate::machines::{self, describe};
use kanto_client::{
    configuration::ConfigurationConnection,
    conversations::ConversationConnection,
    iroh::IrohConnection,
    projects::ProjectConnection,
    providers::{ProviderAccountsConnection, ProviderCatalogConnection},
};
use kanto_contracts::{
    conversations::{
        sessions::{ChatRuntimeSelection, StoredProject},
        transcript::TranscriptRequest,
    },
    projects::{ProjectDirectory, ProjectSelection, ProjectTarget},
    providers::{
        accounts::ProviderAccountView,
        catalog::{CatalogModelView, ModelProtocol},
        inventory::all_providers,
        pools::ModelSelection,
        SpeedVariant, ThinkingVariant,
    },
    runs::access::AccessScope,
};
use std::collections::BTreeSet;

const EFFORTS: [ThinkingVariant; 8] = [
    ThinkingVariant::Default,
    ThinkingVariant::None,
    ThinkingVariant::Minimal,
    ThinkingVariant::Low,
    ThinkingVariant::Medium,
    ThinkingVariant::High,
    ThinkingVariant::XHigh,
    ThinkingVariant::Max,
];

/// The agents the runtime has configured, main and sub agents alike.
pub(crate) async fn agents(machine_id: String) -> Result<Vec<AgentChoice>, String> {
    let connection = machines::connection(&machine_id)?;
    let configuration = connection.load_configuration().await.map_err(describe)?;
    Ok(configuration
        .agents
        .into_iter()
        .map(|agent| AgentChoice {
            id: agent.id,
            name: agent.name,
            is_main_agent: agent.is_main_agent,
            is_subagent: agent.is_subagent,
            default_effort_label: effort_label(&agent.default_thinking_variant),
            default_effort: agent.default_thinking_variant,
        })
        .collect())
}

/// The accounts of one provider, with the web's Ready status.
pub(crate) async fn provider_accounts(
    machine_id: String,
    provider_id: String,
) -> Result<Vec<AccountChoice>, String> {
    let connection = machines::connection(&machine_id)?;
    let accounts = connection
        .list_provider_accounts(provider_id)
        .await
        .map_err(describe)?;
    Ok(accounts.iter().map(account_choice).collect())
}

/// The conversation models the web's model menu lists, provider by provider.
pub(crate) async fn model_menu(machine_id: String) -> Result<Vec<ProviderModels>, String> {
    let connection = machines::connection(&machine_id)?;
    Ok(load_menu(&connection).await?.0)
}

/// The agent, model, effort and access a chat runs with, or None before it has any.
pub(crate) async fn chat_runtime(
    machine_id: String,
    chat_id: i64,
) -> Result<Option<ChatRuntime>, String> {
    let connection = machines::connection(&machine_id)?;
    let runtime = connection
        .load_chat_runtime(chat_id)
        .await
        .map_err(describe)?;
    let Some(runtime) = runtime else {
        return Ok(None);
    };
    let page = connection
        .transcript_page(TranscriptRequest {
            chat_id,
            before: None,
            through: 0,
            limit: 1,
        })
        .await
        .map_err(describe)?;
    let project = page
        .project
        .ok_or_else(|| describe(kanto_client::connection::ClientError::InvalidResponse))?;
    Ok(Some(ChatRuntime {
        agent_id: runtime.agent_id,
        provider_id: runtime.provider_id,
        model_id: runtime.model_id,
        model_selection: runtime.model_selection.map(Into::into),
        effort: effort_key(runtime.thinking_variant).to_owned(),
        access: access_choice(runtime.access_scope.unwrap_or_default()),
        project: selected_project(project),
    }))
}

/// Saves agent, model and effort. Only an explicit model pick replaces the saved route.
pub(crate) async fn save_chat_runtime(
    machine_id: String,
    chat_id: i64,
    agent_id: String,
    provider_id: String,
    model_id: String,
    effort: String,
    model_selection: Option<PhoneModelSelection>,
) -> Result<(), String> {
    let thinking_variant = parse_effort(&effort)?;
    let connection = machines::connection(&machine_id)?;
    let current = connection
        .load_chat_runtime(chat_id)
        .await
        .map_err(describe)?;
    let model_selection = model_selection.map(Into::into).or_else(|| {
        current
            .as_ref()
            .and_then(|runtime| runtime.model_selection.clone())
    });
    connection
        .save_chat_runtime(ChatRuntimeSelection {
            access_scope: None,
            model_selection,
            chat_id,
            agent_id,
            provider_id,
            model_id,
            thinking_variant,
            worktree: current.and_then(|runtime| runtime.worktree),
        })
        .await
        .map_err(describe)
}

/// Sets the access of a chat for its next send.
pub(crate) async fn save_chat_access(
    machine_id: String,
    chat_id: i64,
    access: AccessChoice,
) -> Result<(), String> {
    let connection = machines::connection(&machine_id)?;
    connection
        .save_chat_access(chat_id, access_scope(access))
        .await
        .map_err(describe)
}

/// The projects a chat can open in: saved projects as "p:<id>" and registered
/// directories as "d:<id>". The default entry is the UI's, with the value "".
pub(crate) async fn projects(machine_id: String) -> Result<Vec<ProjectChoice>, String> {
    let connection = machines::connection(&machine_id)?;
    let saved = connection.list_projects().await.map_err(describe)?;
    let registered = connection.projects().await.map_err(describe)?;
    Ok(saved
        .into_iter()
        .map(|project| {
            let directory = registered
                .iter()
                .find(|directory| directory.record_id == Some(project.id));
            saved_choice(project, directory)
        })
        .chain(registered.iter().map(|directory| ProjectChoice {
            value: format!("d:{}", directory.id),
            label: directory.label.clone(),
            project_id: directory.record_id,
            directory_id: Some(directory.id.clone()),
            path: Some(directory.path.clone()),
        }))
        .collect())
}

fn saved_choice(record: StoredProject, directory: Option<&ProjectDirectory>) -> ProjectChoice {
    ProjectChoice {
        value: format!("p:{}", record.id),
        label: record.title,
        project_id: Some(record.id),
        directory_id: directory.map(|directory| directory.id.clone()),
        path: directory
            .map(|directory| directory.path.clone())
            .or(record.location),
    }
}

fn selected_project(selection: ProjectSelection) -> Option<ProjectChoice> {
    selection
        .record
        .map(|record| saved_choice(record, selection.directory.as_ref()))
}

/// Opens a project for a chat. The value is one the projects call returned, or "".
pub(crate) async fn open_project(
    machine_id: String,
    chat_id: i64,
    value: String,
) -> Result<(), String> {
    let target = project_target(&value)?;
    let connection = machines::connection(&machine_id)?;
    connection
        .open_project(target, Some(chat_id))
        .await
        .map_err(describe)?;
    Ok(())
}

pub(crate) async fn open_project_directory(
    machine_id: String,
    chat_id: Option<i64>,
    path: String,
) -> Result<ProjectChoice, String> {
    let connection = machines::connection(&machine_id)?;
    let selection = connection
        .open_project(ProjectTarget::Directory(path), chat_id)
        .await
        .map_err(describe)?;
    selected_project(selection)
        .ok_or_else(|| describe(kanto_client::connection::ClientError::InvalidResponse))
}

/// The line under the greeting, or None when the chat can send.
pub(crate) async fn greeting_hint(
    machine_id: String,
    chat_id: i64,
) -> Result<Option<String>, String> {
    let connection = machines::connection(&machine_id)?;
    let (menu, connected) = load_menu(&connection).await?;
    let runtime = match chat_id {
        0 => None,
        _ => connection
            .load_chat_runtime(chat_id)
            .await
            .map_err(describe)?
            .map(|runtime| (runtime.provider_id, runtime.model_id)),
    };
    let (provider, model) = match runtime {
        Some(runtime) => runtime,
        None => connection
            .load_default_runtime()
            .await
            .map_err(describe)?
            .map(|runtime| (runtime.provider_id, runtime.model_id))
            .unwrap_or_default(),
    };
    Ok(greeting_line(&menu, &connected, &provider, &model).map(str::to_owned))
}

/// Reads the catalog of each ready account without combining accounts.
async fn load_menu(
    connection: &IrohConnection,
) -> Result<(Vec<ProviderModels>, BTreeSet<String>), String> {
    let mut menu = Vec::new();
    let mut connected = BTreeSet::new();
    for provider in all_providers() {
        let provider_id = provider.id.to_owned();
        let accounts = connection
            .list_provider_accounts(provider_id.clone())
            .await
            .map_err(describe)?;
        if accounts
            .iter()
            .any(|account| is_ready(account) && account.credential_present)
        {
            connected.insert(provider_id.clone());
        }
        for account in accounts {
            let ready = is_ready(&account) && account.credential_present;
            let (catalog_revision, models) = if ready {
                let catalog = connection
                    .list_provider_models(provider_id.clone(), account.id.clone())
                    .await
                    .map_err(describe)?;
                (
                    Some(catalog.revision),
                    catalog
                        .models
                        .iter()
                        .filter(|model| model.is_conversation())
                        .map(model_choice)
                        .collect(),
                )
            } else {
                (None, Vec::new())
            };
            menu.push(ProviderModels {
                provider_id: provider_id.clone(),
                logo_svg: Some(provider.logo_svg.to_owned()),
                account_id: account.id,
                account_label: account.label,
                ready,
                catalog_revision,
                models,
            });
        }
    }
    Ok((menu, connected))
}

/// The web's Ready status: enabled, and not waiting for a claim.
pub(crate) fn is_ready(account: &ProviderAccountView) -> bool {
    account.enabled && !account.claim_required
}

macro_rules! model_selection_conversion {
    ($from:ident, $to:ident, $protocol_from:ident, $protocol_to:ident) => {
        impl From<$protocol_from> for $protocol_to {
            fn from(value: $protocol_from) -> Self {
                match value {
                    $protocol_from::OpenAiCompatible => Self::OpenAiCompatible,
                    $protocol_from::OpenAiResponses => Self::OpenAiResponses,
                    $protocol_from::AnthropicMessages => Self::AnthropicMessages,
                    $protocol_from::AlibabaChatCompletions => Self::AlibabaChatCompletions,
                    $protocol_from::RadiusMessages => Self::RadiusMessages,
                    $protocol_from::ClaudeAgentSdk => Self::ClaudeAgentSdk,
                }
            }
        }
        impl From<$from> for $to {
            fn from(value: $from) -> Self {
                match value {
                    $from::Direct {
                        provider_id,
                        account_id,
                        model_id,
                        protocol,
                    } => Self::Direct {
                        provider_id,
                        account_id,
                        model_id,
                        protocol: protocol.into(),
                    },
                    $from::PoolAlias {
                        pool_id,
                        alias_id,
                        revision,
                    } => Self::PoolAlias {
                        pool_id,
                        alias_id,
                        revision,
                    },
                }
            }
        }
    };
}

model_selection_conversion!(
    ModelSelection,
    PhoneModelSelection,
    ModelProtocol,
    PhoneModelProtocol
);
model_selection_conversion!(
    PhoneModelSelection,
    ModelSelection,
    PhoneModelProtocol,
    ModelProtocol
);

fn account_choice(account: &ProviderAccountView) -> AccountChoice {
    AccountChoice {
        id: account.id.clone(),
        provider_id: account.provider_id.clone(),
        label: account.label.clone(),
        ready: is_ready(account),
        credential_present: account.credential_present,
    }
}

fn model_choice(model: &CatalogModelView) -> ModelChoice {
    ModelChoice {
        id: model.id.clone(),
        label: model.label.clone(),
        protocol: model.protocol.into(),
        input_modalities: model.capabilities.input_modalities.value().cloned(),
        output_modalities: model.capabilities.output_modalities.value().cloned(),
        context_window: model.capabilities.context_window.value().copied(),
        max_input_tokens: model.capabilities.max_input_tokens.value().copied(),
        max_output_tokens: model.capabilities.max_output_tokens.value().copied(),
        supports_forced_tool_choice: model.supports_forced_tool_choice,
        efforts: efforts_for(model),
        notice: model.selection_notice.clone(),
        speed_variants: speed_choices(model),
    }
}

/// The words for an effort key, as the web's effort list shows them.
fn effort_label(key: &str) -> String {
    parse_effort(key).map_or_else(|_| key.to_owned(), |variant| variant.label().to_owned())
}

/// The effort choices for a model: Default, then the model's reasoning variants.
/// Only models that support reasoning with a wire format offer any.
fn efforts_for(model: &CatalogModelView) -> Vec<EffortOption> {
    let Some(reasoning) = model
        .capabilities
        .reasoning
        .value()
        .filter(|reasoning| reasoning.supported && reasoning.wire_format.value().is_some())
    else {
        return Vec::new();
    };
    std::iter::once(ThinkingVariant::Default)
        .chain(reasoning.variants.iter().copied())
        .map(|variant| EffortOption {
            key: effort_key(variant).to_owned(),
            label: variant.label().to_owned(),
        })
        .collect()
}

/// The speed choices a model accepts, keyed the way the phone's Speed menu sends them.
fn speed_choices(model: &CatalogModelView) -> Vec<SpeedChoice> {
    model
        .speed_variants
        .iter()
        .map(|variant| SpeedChoice {
            key: speed_key(*variant).to_owned(),
            label: variant.label().to_owned(),
        })
        .collect()
}

/// The key a speed variant travels under on the phone.
fn speed_key(variant: SpeedVariant) -> &'static str {
    match variant {
        SpeedVariant::Default => "default",
        SpeedVariant::Normal => "normal",
        SpeedVariant::Fast => "fast",
    }
}

/// The speed a key names. An unknown key means the model default.
pub(crate) fn parse_speed(key: &str) -> SpeedVariant {
    match key {
        "normal" => SpeedVariant::Normal,
        "fast" => SpeedVariant::Fast,
        _ => SpeedVariant::Default,
    }
}

/// The greeting's line, as the web's mobile greeting picks it.
fn greeting_line(
    menu: &[ProviderModels],
    connected: &BTreeSet<String>,
    provider: &str,
    model: &str,
) -> Option<&'static str> {
    let has_models = |entry: &ProviderModels| !entry.models.is_empty();
    let any_catalog = menu
        .iter()
        .any(|entry| connected.contains(&entry.provider_id) && has_models(entry));
    let available = connected.contains(provider)
        && menu.iter().any(|entry| {
            entry.provider_id == provider && entry.models.iter().any(|m| m.id == model)
        });
    if !any_catalog {
        Some("Connect a model provider in Settings to start chatting.")
    } else if !available {
        Some("The selected model is unavailable. Choose another model above.")
    } else {
        None
    }
}

/// The chat's context window and what its turns have cost, for the sheet's footer.
pub(crate) async fn context_usage(
    machine_id: String,
    chat_id: i64,
) -> Result<Option<ContextUsage>, String> {
    let connection = machines::connection(&machine_id)?;
    let usage = connection
        .load_chat_context_usage(chat_id)
        .await
        .map_err(describe)?;
    Ok(usage.map(|usage| ContextUsage {
        used_tokens: usage.input_tokens,
        context_window: usage.context_window,
        cost: sum_costs(&[
            usage.input_cost,
            usage.output_cost,
            usage.cache_read_cost,
            usage.cache_write_cost,
        ]),
    }))
}

/// The sum of the priced parts, or None when no part is priced.
fn sum_costs(parts: &[Option<f64>]) -> Option<f64> {
    let priced: Vec<f64> = parts.iter().flatten().copied().collect();
    (!priced.is_empty()).then(|| priced.iter().sum())
}

/// Whether the chat has a project workspace, which the terminal and editor need.
pub(crate) async fn workspace_ready(machine_id: String, chat_id: i64) -> Result<bool, String> {
    let connection = machines::connection(&machine_id)?;
    let workspace = connection.chat_workspace(chat_id).await.map_err(describe)?;
    Ok(workspace.is_some())
}

/// The key the Dart side and the saved runtime share for an effort.
fn effort_key(variant: ThinkingVariant) -> &'static str {
    match variant {
        ThinkingVariant::Default => "default",
        ThinkingVariant::None => "none",
        ThinkingVariant::Minimal => "minimal",
        ThinkingVariant::Low => "low",
        ThinkingVariant::Medium => "medium",
        ThinkingVariant::High => "high",
        ThinkingVariant::XHigh => "x_high",
        ThinkingVariant::Max => "max",
    }
}

pub(crate) fn parse_effort(key: &str) -> Result<ThinkingVariant, String> {
    EFFORTS
        .into_iter()
        .find(|variant| effort_key(*variant) == key)
        .ok_or_else(|| format!("unknown effort {key}"))
}

pub(crate) fn access_choice(scope: AccessScope) -> AccessChoice {
    match scope {
        AccessScope::ReadOnly => AccessChoice::ReadOnly,
        AccessScope::WorkspaceWrite => AccessChoice::WorkspaceWrite,
        AccessScope::AutoReview => AccessChoice::AutoReview,
        AccessScope::FullAccess => AccessChoice::FullAccess,
    }
}

fn access_scope(choice: AccessChoice) -> AccessScope {
    match choice {
        AccessChoice::ReadOnly => AccessScope::ReadOnly,
        AccessChoice::WorkspaceWrite => AccessScope::WorkspaceWrite,
        AccessChoice::AutoReview => AccessScope::AutoReview,
        AccessChoice::FullAccess => AccessScope::FullAccess,
    }
}

/// The web's project menu values: "" is the default, "p:<id>" a saved project,
/// "d:<id>" a registered directory.
fn project_target(value: &str) -> Result<ProjectTarget, String> {
    if value.is_empty() {
        return Ok(ProjectTarget::Default);
    }
    if let Some(id) = value.strip_prefix("p:") {
        let id = id
            .parse::<i64>()
            .map_err(|_| format!("bad project {value}"))?;
        return Ok(ProjectTarget::Saved(id));
    }
    if let Some(id) = value.strip_prefix("d:") {
        return Ok(ProjectTarget::Registered(id.to_owned()));
    }
    Err(format!("bad project {value}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(id: &str) -> ModelChoice {
        ModelChoice {
            id: id.to_owned(),
            label: id.to_owned(),
            protocol: PhoneModelProtocol::OpenAiCompatible,
            input_modalities: None,
            output_modalities: None,
            context_window: None,
            max_input_tokens: None,
            max_output_tokens: None,
            supports_forced_tool_choice: false,
            efforts: Vec::new(),
            notice: None,
            speed_variants: Vec::new(),
        }
    }

    fn entry(provider: &str, models: &[&str]) -> ProviderModels {
        ProviderModels {
            provider_id: provider.to_owned(),
            logo_svg: None,
            account_id: "account".to_owned(),
            account_label: "Account".to_owned(),
            ready: true,
            catalog_revision: Some(1),
            models: models.iter().map(|id| choice(id)).collect(),
        }
    }

    #[test]
    fn every_effort_key_parses_back_to_its_variant() {
        for variant in EFFORTS {
            assert_eq!(parse_effort(effort_key(variant)), Ok(variant));
        }
        assert!(parse_effort("turbo").is_err());
    }

    #[test]
    fn the_greeting_asks_for_a_provider_until_one_has_models() {
        let connected = BTreeSet::new();
        assert_eq!(
            greeting_line(&[], &connected, "", ""),
            Some("Connect a model provider in Settings to start chatting.")
        );
        let connected = BTreeSet::from(["openai".to_owned()]);
        let menu = [entry("openai", &["gpt"])];
        assert_eq!(greeting_line(&menu, &connected, "openai", "gpt"), None);
        assert_eq!(
            greeting_line(&menu, &connected, "openai", "other"),
            Some("The selected model is unavailable. Choose another model above.")
        );
    }

    #[test]
    fn equal_project_labels_keep_distinct_selections_and_paths() {
        for (id, directory, path) in [(7, "a", "/first/work"), (8, "b", "/second/work")] {
            let choice = selected_project(ProjectSelection {
                record: Some(StoredProject {
                    id,
                    title: "Work".into(),
                    location: None,
                }),
                directory: Some(ProjectDirectory {
                    id: directory.into(),
                    label: "Work".into(),
                    path: path.into(),
                    record_id: Some(id),
                }),
            })
            .unwrap();
            assert_eq!(
                (
                    choice.value,
                    choice.project_id,
                    choice.directory_id.as_deref(),
                    choice.path.as_deref()
                ),
                (format!("p:{id}"), Some(id), Some(directory), Some(path))
            );
        }
    }

    #[test]
    fn project_values_map_to_the_targets_the_web_opens() {
        assert_eq!(project_target(""), Ok(ProjectTarget::Default));
        assert_eq!(project_target("p:7"), Ok(ProjectTarget::Saved(7)));
        assert_eq!(
            project_target("d:/home/me/work"),
            Ok(ProjectTarget::Registered("/home/me/work".to_owned()))
        );
        assert!(project_target("x:1").is_err());
    }
}
