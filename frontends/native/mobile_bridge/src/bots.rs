//! Bot roster and saved identity, through the same client calls as the web.
use crate::{
    api::{
        BotChangeInfo, BotEngine, BotEngineText, BotGrant, BotInfo, BotPoolChoice, BotProjects,
        BotScopeRow, BotVmImage, LatestWords, ProjectChoice,
    },
    machines::{self, describe},
};
use futures_util::{stream, StreamExt};
use kanto_client::{
    bots::BotConnection, conversations::ConversationConnection, iroh::IrohConnection,
    projects::ProjectConnection, providers::pools::PoolsConnection,
};
use kanto_contracts::bots::{
    self as contract, Bot, BotChange, BotChangeTarget, BotScope, CopyMethod, EngineConfig,
    GrantMode, NewBot, ProjectGrant, UpdateBot, VmImage,
};
use kanto_contracts::conversations::transcript::{TranscriptEntry, TranscriptRequest, PAGE_SIZE};

use kanto_contracts::providers::pools::{ListPools, ModelSelection};

pub(crate) async fn pool_choices(machine_id: String) -> Result<Vec<BotPoolChoice>, String> {
    let connection = machines::connection(&machine_id)?;
    let mut choices = Vec::new();
    let mut after = None;
    loop {
        let page = connection
            .list_pools(ListPools { after, limit: 100 })
            .await
            .map_err(describe)?;
        for pool in page.pools {
            for alias in pool.configuration.aliases {
                let Some(alias_id) = alias.id else { continue };
                choices.push(BotPoolChoice {
                    selection: ModelSelection::PoolAlias {
                        pool_id: pool.id.clone(),
                        alias_id,
                        revision: pool.revision,
                    }
                    .into(),
                    label: format!("{} · {}", pool.configuration.label, alias.label),
                    available: !pool.retired
                        && !pool.configuration.paused
                        && alias.targets.iter().any(|target| target.enabled),
                });
            }
        }
        after = page.next_after;
        if after.is_none() {
            return Ok(choices);
        }
    }
}

fn info(bot: Bot) -> BotInfo {
    BotInfo {
        id: bot.id,
        name: bot.name,
        icon: bot.icon,
        avatar_seed: bot.avatar_seed,
        instructions: bot.instructions,
        agent_id: bot.agent_id,
        model_selection: bot.model_selection.map(Into::into),
        provider: bot.provider,
        model: bot.model,
        effort: bot.thinking_variant,
        engine: engine_info(bot.engine),
        ask_first: bot.ask_first.iter().map(BotScope::key).collect(),
        secrets: bot.secrets,
        projects: match bot.projects {
            contract::BotProjects::Some(grants) => BotProjects::Chosen {
                grants: grants
                    .into_iter()
                    .map(|grant| BotGrant {
                        project_id: grant.project_id,
                        live: grant.mode == GrantMode::Live,
                    })
                    .collect(),
            },
            contract::BotProjects::All { copy } => BotProjects::All { copy },
        },
        revision: bot.revision,
    }
}

fn engine_info(engine: EngineConfig) -> BotEngine {
    match engine {
        EngineConfig::Host => BotEngine::Host,
        EngineConfig::Sandbox { network } => BotEngine::Sandbox { network },
        EngineConfig::Container { image, network } => BotEngine::Container { image, network },
        EngineConfig::VirtualMachine {
            image,
            cpus,
            memory_mb,
        } => BotEngine::VirtualMachine {
            image: match image {
                VmImage::Debian => BotVmImage::Debian,
                VmImage::Arch => BotVmImage::Arch,
                VmImage::Path(path) => BotVmImage::File { path },
            },
            cpus,
            memory_mb,
        },
        EngineConfig::Remote {
            host,
            port,
            user,
            key_secret,
        } => BotEngine::Remote {
            host,
            port,
            user,
            key_secret,
        },
    }
}

fn engine_config(engine: BotEngine) -> EngineConfig {
    match engine {
        BotEngine::Host => EngineConfig::Host,
        BotEngine::Sandbox { network } => EngineConfig::Sandbox { network },
        BotEngine::Container { image, network } => EngineConfig::Container {
            image: image.trim().to_owned(),
            network,
        },
        BotEngine::VirtualMachine {
            image,
            cpus,
            memory_mb,
        } => EngineConfig::VirtualMachine {
            image: match image {
                BotVmImage::Debian => VmImage::Debian,
                BotVmImage::Arch => VmImage::Arch,
                BotVmImage::File { path } => VmImage::Path(path.trim().to_owned()),
            },
            cpus,
            memory_mb,
        },
        BotEngine::Remote {
            host,
            port,
            user,
            key_secret,
        } => EngineConfig::Remote {
            host: host.trim().to_owned(),
            port,
            user: user.trim().to_owned(),
            key_secret,
        },
    }
}

/// What stops an engine from being saved, in the web editor's words.
fn engine_problem(engine: &EngineConfig) -> Option<&'static str> {
    match engine {
        EngineConfig::Container { image, .. } if image.trim().is_empty() => {
            Some("Choose a container image.")
        }
        EngineConfig::VirtualMachine {
            image,
            cpus,
            memory_mb,
        } => {
            if matches!(image, VmImage::Path(path) if path.trim().is_empty()) {
                Some("Choose a disk image.")
            } else if !(1..=64).contains(cpus) {
                Some("Use 1 to 64 CPUs.")
            } else if *memory_mb < 512 {
                Some("Give it at least 512 MB of memory.")
            } else {
                None
            }
        }
        EngineConfig::Remote {
            host,
            port,
            user,
            key_secret,
        } => {
            if host.trim().is_empty() || user.trim().is_empty() {
                Some("Add the host and user.")
            } else if *port == 0 {
                Some("Use a port from 1 to 65535.")
            } else if key_secret.is_empty() {
                Some("Choose the ssh key secret.")
            } else {
                None
            }
        }
        _ => None,
    }
}

pub(crate) fn engine_text(engine: BotEngine) -> BotEngineText {
    let engine = engine_config(engine);
    BotEngineText {
        label: engine.label().to_owned(),
        prompt_line: engine.prompt_line().unwrap_or_default().to_owned(),
        problem: engine_problem(&engine).map(str::to_owned),
    }
}

/// Registered project directories, the ids bot grants name.
pub(crate) async fn project_choices(machine_id: String) -> Result<Vec<ProjectChoice>, String> {
    let connection = machines::connection(&machine_id)?;
    Ok(connection
        .projects()
        .await
        .map_err(describe)?
        .into_iter()
        .map(|directory| ProjectChoice {
            value: directory.id.clone(),
            label: directory.label,
            project_id: directory.record_id,
            directory_id: Some(directory.id),
            path: Some(directory.path),
        })
        .collect())
}

pub(crate) fn scope_rows(
    projects: BotProjects,
    secrets: &[String],
    directories: &[ProjectChoice],
) -> Vec<BotScopeRow> {
    kanto_frontend_shared::presentation::bots::scope_rows(&projects.into(), secrets, |id| {
        directories
            .iter()
            .find(|directory| directory.value == id)
            .map_or_else(|| "Project".to_owned(), |directory| directory.label.clone())
    })
    .into_iter()
    .map(|row| BotScopeRow {
        key: row.scope.key(),
        title: row.title,
        meta: row.meta.to_owned(),
    })
    .collect()
}

impl From<BotProjects> for contract::BotProjects {
    fn from(projects: BotProjects) -> Self {
        match projects {
            BotProjects::Chosen { grants } => Self::Some(
                grants
                    .into_iter()
                    .map(|grant| ProjectGrant {
                        project_id: grant.project_id,
                        mode: if grant.live {
                            GrantMode::Live
                        } else {
                            GrantMode::Copy
                        },
                    })
                    .collect(),
            ),
            BotProjects::All { copy } => Self::All { copy },
        }
    }
}

pub(crate) async fn list(machine_id: String) -> Result<Vec<BotInfo>, String> {
    let connection = machines::connection(&machine_id)?;
    Ok(connection
        .bots()
        .await
        .map_err(describe)?
        .into_iter()
        .map(info)
        .collect())
}

fn draft(bot: BotInfo) -> Result<NewBot, String> {
    let engine = engine_config(bot.engine);
    if let Some(problem) = engine_problem(&engine) {
        return Err(problem.to_owned());
    }
    Ok(NewBot {
        name: bot.name,
        icon: bot.icon,
        avatar_seed: bot.avatar_seed,
        instructions: bot.instructions,
        agent_id: bot.agent_id,
        model_selection: bot.model_selection.map(Into::into),
        provider: bot.provider,
        model: bot.model,
        thinking_variant: bot.effort,
        engine,
        secrets: bot.secrets,
        ask_first: bot
            .ask_first
            .iter()
            .map(|key| {
                BotScope::from_key(key)
                    .ok_or_else(|| "Couldn't save the bot. Try again.".to_owned())
            })
            .collect::<Result<_, _>>()?,
        projects: bot.projects.into(),
    })
}

pub(crate) async fn save(machine_id: String, bot: BotInfo) -> Result<BotInfo, String> {
    let connection = machines::connection(&machine_id)?;
    let (id, revision) = (bot.id.clone(), bot.revision);
    let draft = draft(bot)?;
    let saved = if id.is_empty() {
        connection.create_bot(draft).await
    } else {
        connection
            .update_bot(UpdateBot {
                id,
                expected_revision: revision,
                draft,
            })
            .await
    }
    .map_err(describe)?;
    Ok(info(saved))
}
pub(crate) async fn delete(machine_id: String, id: String) -> Result<(), String> {
    machines::connection(&machine_id)?
        .delete_bot(id)
        .await
        .map_err(describe)
}
pub(crate) async fn thread(machine_id: String, id: String) -> Result<i64, String> {
    let connection = machines::connection(&machine_id)?;
    if let Some(chat) = connection.bot_thread(id).await.map_err(describe)? {
        return Ok(chat);
    }
    connection
        .create_chat("New chat".into())
        .await
        .map_err(describe)
}

/// Transcript pages read at once while gathering bot rows.
const LATEST_CONCURRENCY: usize = 6;

pub(crate) async fn latest(machine_id: String) -> Result<Vec<LatestWords>, String> {
    let connection = machines::connection(&machine_id)?;
    let bots = connection.bots().await.map_err(describe)?;
    // Collected before any other await, so the future holds no borrowed iterator.
    let groups: Vec<(Option<String>, i64)> = connection
        .all_chats()
        .await
        .map_err(describe)?
        .into_iter()
        .filter(|chat| chat.bot_ids.len() > 1)
        .map(|chat| (None, chat.id))
        .collect();
    let connection = &connection;
    let owned: Vec<(Option<String>, i64)> = stream::iter(bots)
        .map(|bot| async move {
            let chat_id = connection.bot_thread(bot.id.clone()).await.ok().flatten()?;
            Some((Some(bot.id), chat_id))
        })
        .buffered(LATEST_CONCURRENCY)
        .filter_map(|row| async move { row })
        .collect()
        .await;
    Ok(stream::iter(owned.into_iter().chain(groups))
        .map(|(bot_id, chat_id)| async move {
            LatestWords {
                chat_id,
                bot_id,
                preview: words(connection, chat_id).await,
            }
        })
        .buffered(LATEST_CONCURRENCY)
        .collect()
        .await)
}

/// The last thing said in a chat; empty when it cannot be read.
async fn words(connection: &IrohConnection, chat_id: i64) -> String {
    connection
        .transcript_page(TranscriptRequest {
            chat_id,
            before: None,
            through: i64::MAX,
            limit: PAGE_SIZE,
        })
        .await
        .map(|page| last_words(&page.entries))
        .unwrap_or_default()
}

/// One line of plain text: markdown marks dropped, whitespace collapsed.
fn one_line(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '#' | '*' | '_' | '`' | '>' | '[' | ']'))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The newest message you or a bot wrote, ignoring tools, thinking and errors.
fn last_words(entries: &[TranscriptEntry]) -> String {
    entries
        .iter()
        .rev()
        .map(|entry| &entry.message)
        .filter(|message| matches!(message.role.as_str(), "user" | "assistant"))
        .map(|message| one_line(&message.content))
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

fn change_info(change: BotChange) -> BotChangeInfo {
    BotChangeInfo {
        bot_id: change.bot_id,
        project_id: change.project_id,
        path: change.path,
        worktree: change.method == CopyMethod::Worktree,
        branch: change.branch,
        files: change.files,
        added: change.added,
        removed: change.removed,
        paths: change.paths,
        chat_id: change.chat_id,
        updated_at: change.updated_at,
    }
}
pub(crate) async fn changes(machine_id: String) -> Result<Vec<BotChangeInfo>, String> {
    Ok(machines::connection(&machine_id)?
        .bot_changes()
        .await
        .map_err(describe)?
        .into_iter()
        .map(change_info)
        .collect())
}
pub(crate) async fn discard_changes(
    machine_id: String,
    bot_id: String,
    project_id: String,
) -> Result<(), String> {
    machines::connection(&machine_id)?
        .discard_bot_changes(BotChangeTarget { bot_id, project_id })
        .await
        .map_err(describe)
}
pub(crate) async fn merge_changes(
    machine_id: String,
    bot_id: String,
    project_id: String,
) -> Result<String, String> {
    machines::connection(&machine_id)?
        .merge_bot_changes(BotChangeTarget { bot_id, project_id })
        .await
        .map_err(describe)
}

pub(crate) async fn add_to_chat(
    machine_id: String,
    chat_id: i64,
    bot_id: String,
) -> Result<Vec<String>, String> {
    machines::connection(&machine_id)?
        .add_chat_bot(chat_id, bot_id)
        .await
        .map_err(describe)
}
pub(crate) async fn remove_from_chat(
    machine_id: String,
    chat_id: i64,
    bot_id: String,
) -> Result<Vec<String>, String> {
    machines::connection(&machine_id)?
        .remove_chat_bot(chat_id, bot_id)
        .await
        .map_err(describe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::conversations::sessions::StoredMessage;

    fn bot(engine: BotEngine, projects: BotProjects) -> BotInfo {
        BotInfo {
            id: String::new(),
            name: "Researcher".into(),
            icon: String::new(),
            avatar_seed: "abc12345".into(),
            instructions: String::new(),
            agent_id: "build".into(),
            model_selection: None,
            provider: String::new(),
            model: String::new(),
            effort: String::new(),
            engine,
            ask_first: vec!["commands".into(), "secret:deploy-key".into()],
            secrets: vec!["deploy-key".into()],
            projects,
            revision: 0,
        }
    }

    #[test]
    fn scope_rows_follow_project_grants_and_secrets() {
        let directories = [ProjectChoice {
            value: "lab".into(),
            label: "Research lab".into(),
            project_id: None,
            directory_id: Some("lab".into()),
            path: None,
        }];
        let chosen = BotProjects::Chosen {
            grants: vec![BotGrant {
                project_id: "lab".into(),
                live: true,
            }],
        };
        let rows = scope_rows(chosen, &["GITHUB_TOKEN".into()], &directories);
        assert_eq!(
            rows.iter()
                .map(|row| (row.key.as_str(), row.title.as_str()))
                .collect::<Vec<_>>(),
            [
                ("project:lab", "Research lab"),
                ("commands", "Run commands"),
                ("secret:GITHUB_TOKEN", "GITHUB_TOKEN"),
                ("messages", "Post on its own"),
            ],
        );
        let all = scope_rows(BotProjects::All { copy: false }, &[], &directories);
        assert_eq!(
            all.iter().map(|row| row.key.as_str()).collect::<Vec<_>>(),
            ["project:*", "commands", "messages"],
        );
    }

    #[test]
    fn a_bot_draft_distinguishes_an_exact_pool_from_agent_inheritance() {
        let selected = ModelSelection::PoolAlias {
            pool_id: "pool".into(),
            alias_id: "alias".into(),
            revision: 4,
        };
        for selection in [Some(selected), None] {
            let mut view = bot(BotEngine::Host, BotProjects::All { copy: true });
            view.model_selection = selection.clone().map(Into::into);
            let saved = draft(view).unwrap();
            assert_eq!(saved.model_selection, selection);
            assert!(saved.provider.is_empty() && saved.model.is_empty());
        }
    }

    #[test]
    fn a_saved_draft_keeps_the_engine_grants_secrets_and_asks() {
        let draft = draft(bot(
            BotEngine::Remote {
                host: " build.example.com ".into(),
                port: 22,
                user: "kanto".into(),
                key_secret: "deploy-key".into(),
            },
            BotProjects::Chosen {
                grants: vec![BotGrant {
                    project_id: "d1".into(),
                    live: true,
                }],
            },
        ))
        .unwrap();
        assert_eq!(
            draft.ask_first,
            [BotScope::Commands, BotScope::Secret("deploy-key".into())]
        );
        assert_eq!(
            draft.engine,
            EngineConfig::Remote {
                host: "build.example.com".into(),
                port: 22,
                user: "kanto".into(),
                key_secret: "deploy-key".into(),
            }
        );
        assert_eq!(
            draft.projects,
            contract::BotProjects::Some(vec![ProjectGrant {
                project_id: "d1".into(),
                mode: GrantMode::Live,
            }])
        );
        assert_eq!(draft.secrets, ["deploy-key"]);
    }

    #[test]
    fn an_unreadable_ask_first_scope_refuses_the_bot_save() {
        let mut input = bot(BotEngine::Host, BotProjects::All { copy: true });
        input.ask_first.push("unrecognized".into());
        assert_eq!(
            draft(input).unwrap_err(),
            "Couldn't save the bot. Try again."
        );
    }

    #[test]
    fn an_unfinished_engine_is_refused_in_plain_words() {
        let vm = |path: &str, cpus, memory_mb| BotEngine::VirtualMachine {
            image: BotVmImage::File { path: path.into() },
            cpus,
            memory_mb,
        };
        for (engine, problem) in [
            (vm(" ", 2, 4096), "Choose a disk image."),
            (vm("~/vms/dev.qcow2", 0, 4096), "Use 1 to 64 CPUs."),
            (
                vm("~/vms/dev.qcow2", 2, 256),
                "Give it at least 512 MB of memory.",
            ),
        ] {
            assert_eq!(
                engine_text(engine.clone()).problem.as_deref(),
                Some(problem)
            );
            assert_eq!(
                draft(bot(engine, BotProjects::All { copy: true })).unwrap_err(),
                problem
            );
        }
        let host = engine_text(BotEngine::Host);
        assert_eq!(host.label, "This computer");
        assert!(host.problem.is_none());
    }

    fn entry(role: &str, content: &str) -> TranscriptEntry {
        TranscriptEntry {
            message: StoredMessage {
                steered: false,
                bot_id: None,
                attachments: Vec::new(),
                id: 1,
                chat_id: 1,
                role: role.to_owned(),
                content: content.to_owned(),
                tool_name: None,
                tool_title: None,
                tool_target: None,
                tool_success: None,
                tool_presentation_json: None,
                provider_payload_json: None,
            },
            content_chars: content.chars().count() as u64,
            tool_call_id: None,
            presentation_deferred: false,
            usage_limit: None,
            failed_run: None,
        }
    }

    #[test]
    fn a_bot_row_shows_the_last_thing_said_on_one_line() {
        let entries = [
            entry("user", "Check the **tests**"),
            entry(
                "assistant",
                "## Done\n\nThree checks   now run `before` anything.",
            ),
            entry("tool", "ls -la"),
            entry("assistant", "  "),
        ];
        assert_eq!(
            last_words(&entries),
            "Done Three checks now run before anything."
        );
        assert_eq!(last_words(&entries[2..]), "");
    }
}
