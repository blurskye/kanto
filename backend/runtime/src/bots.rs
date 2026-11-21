//! Owns each user's saved bots and the binding between a bot and its chats.
//! `create`, `update`, `list` and `delete` manage bots, while `set_chat_bot` and
//! `resolve_for_run` keep a chat tied to its original bot.
//! It does not execute the bot's agent; `runs` handles execution and
//! `storage::db::queries::bots` handles database queries.
use crate::{
    identity::Principal,
    projects::Projects,
    storage::db::{migrations, queries::bots as bot_queries, Database},
};
use anyhow::{ensure, Result};
use kanto_contracts::bots::{
    kept_asks, Bot, BotProjects, EngineConfig, NewBot, UpdateBot, VmImage,
};

pub mod changes;

pub mod chat_bots;
pub(crate) mod copies;
pub mod grants;
pub mod project_tools;
mod routing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateError {
    Conflict,
    NotFound,
    InvalidRevision,
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Conflict => "This bot changed since you opened it. Your edits are kept; reload the saved bot before editing again.",
            Self::NotFound => "That bot no longer exists.",
            Self::InvalidRevision => "A bot update needs a valid saved revision.",
        })
    }
}
impl std::error::Error for UpdateError {}

/// Versioned bot schema and chat binding. Repeated startup preserves real records.
pub async fn migrate_bots(database: &Database) -> Result<()> {
    migrations::bots::migrate(database).await
}

fn normalize(new: &NewBot) -> Result<NewBot> {
    let name = new.name.trim().chars().take(64).collect::<String>();
    ensure!(!name.is_empty(), "A bot needs a name.");
    let icon = new.icon.trim();
    let icon = if icon.starts_with("data:") {
        crate::avatars::validate(icon)?;
        icon.to_owned()
    } else if icon.is_empty() || icon == "agent" {
        "agent".to_owned()
    } else {
        icon.chars().take(4).collect::<String>()
    };
    ensure!(
        new.instructions.len() <= 16 * 1024,
        "Bot instructions exceed 16 KiB."
    );
    ensure!(
        !new.agent_id.trim().is_empty(),
        "Choose the agent that powers this bot."
    );
    let secrets = crate::credentials::named::normalize_secret_names(&new.secrets)?;
    Ok(NewBot {
        name,
        icon,
        avatar_seed: new.avatar_seed.trim().chars().take(32).collect(),
        instructions: new.instructions.clone(),
        agent_id: new.agent_id.trim().to_owned(),
        model_selection: new.model_selection.clone(),
        provider: new.provider.trim().to_owned(),
        model: new.model.trim().to_owned(),
        thinking_variant: new.thinking_variant.trim().to_owned(),
        engine: normalize_engine(&new.engine)?,
        ask_first: kept_asks(&new.ask_first, &new.projects, &secrets),
        secrets,
        projects: new.projects.clone(),
    })
}

/// Trimmed and bounded engine settings. Engines that have not landed yet still
/// save, so their settings are checked here and refused when a run starts.
fn normalize_engine(engine: &EngineConfig) -> Result<EngineConfig> {
    Ok(match engine {
        EngineConfig::Host | EngineConfig::Sandbox { .. } => engine.clone(),
        EngineConfig::Container { image, network } => {
            let image = image.trim().to_owned();
            ensure!(
                !image.is_empty() && image.len() <= 256,
                "A container needs an image name."
            );
            EngineConfig::Container {
                image,
                network: *network,
            }
        }
        EngineConfig::VirtualMachine {
            image,
            cpus,
            memory_mb,
        } => {
            ensure!(
                (1..=16).contains(cpus),
                "A virtual machine needs 1 to 16 CPUs."
            );
            ensure!(
                (512..=65_536).contains(memory_mb),
                "A virtual machine needs 512 MB to 64 GB of memory."
            );
            let image = match image {
                VmImage::Path(path) => {
                    let path = path.trim().to_owned();
                    ensure!(
                        !path.is_empty() && path.len() <= 4096,
                        "Choose the virtual machine's disk image file."
                    );
                    VmImage::Path(path)
                }
                other => other.clone(),
            };
            EngineConfig::VirtualMachine {
                image,
                cpus: *cpus,
                memory_mb: *memory_mb,
            }
        }
        EngineConfig::Remote {
            host,
            port,
            user,
            key_secret,
        } => {
            let host = host.trim().to_owned();
            let user = user.trim().to_owned();
            let key_secret = key_secret.trim().to_owned();
            ensure!(
                !host.is_empty() && host.len() <= 255,
                "A remote computer needs a host name."
            );
            ensure!(*port > 0, "A remote computer needs a port.");
            ensure!(
                !user.is_empty() && user.len() <= 64,
                "A remote computer needs a user name."
            );
            ensure!(
                !key_secret.is_empty() && key_secret.len() <= 128,
                "Choose the saved key for the remote computer."
            );
            EngineConfig::Remote {
                host,
                port: *port,
                user,
                key_secret,
            }
        }
    })
}

/// Grants may name only projects this principal can use now, each at most once.
async fn checked_projects(
    database: &Database,
    principal: &Principal,
    projects: &BotProjects,
) -> Result<()> {
    let BotProjects::Some(grants) = projects else {
        return Ok(());
    };
    if grants.is_empty() {
        return Ok(());
    }
    let mut seen = std::collections::BTreeSet::new();
    ensure!(
        grants
            .iter()
            .all(|grant| seen.insert(grant.project_id.as_str())),
        "A project can be granted to a bot only once."
    );
    let available = Projects::new(database.clone()).list(principal).await?;
    ensure!(
        grants.iter().all(|grant| available
            .iter()
            .any(|project| project.id == grant.project_id)),
        "Choose a project that still exists."
    );
    Ok(())
}

/// The durable bots this principal owns, newest first.
pub async fn list(database: &Database, principal: &Principal) -> Result<Vec<Bot>> {
    bot_queries::list(database, principal.user_id()).await
}

pub async fn by_id(database: &Database, principal: &Principal, id: &str) -> Result<Option<Bot>> {
    bot_queries::by_id(database, principal.user_id(), id).await
}

/// Eight random base36 characters, the seed a new bot's face is drawn from.
fn new_avatar_seed() -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut value = rand::random::<u64>();
    (0..8)
        .map(|_| {
            let digit = DIGITS[(value % 36) as usize] as char;
            value /= 36;
            digit
        })
        .collect()
}

pub async fn create(database: &Database, principal: &Principal, new: &NewBot) -> Result<Bot> {
    let new = normalize(new)?;
    checked_projects(database, principal, &new.projects).await?;
    let now = crate::storage::unix_timestamp()? as i64;
    // Random rather than derived from owner, name and time: two same-named bots
    // created in one second must not collide on the durable primary key.
    let id = format!("bot_{}", uuid::Uuid::new_v4().simple());
    let bot = Bot {
        id,
        name: new.name,
        icon: new.icon,
        avatar_seed: if new.avatar_seed.is_empty() {
            new_avatar_seed()
        } else {
            new.avatar_seed
        },
        instructions: new.instructions,
        agent_id: new.agent_id,
        model_selection: new.model_selection,
        provider: new.provider,
        model: new.model,
        thinking_variant: new.thinking_variant,
        engine: new.engine,
        ask_first: new.ask_first,
        secrets: new.secrets,
        projects: new.projects,
        revision: 1,
        created_at: now,
    };
    bot_queries::insert(database, principal.user_id(), &bot).await?;
    Ok(bot)
}

/// Save against the editor's original revision. The identity and its threads stay.
pub async fn update(
    database: &Database,
    principal: &Principal,
    request: &UpdateBot,
) -> Result<Bot> {
    ensure!(
        request.expected_revision > 0 && request.expected_revision < i64::MAX,
        UpdateError::InvalidRevision
    );
    let request = UpdateBot {
        draft: normalize(&request.draft)?,
        ..request.clone()
    };
    checked_projects(database, principal, &request.draft.projects).await?;
    if let Some(bot) = bot_queries::update(database, principal.user_id(), &request).await? {
        return Ok(bot);
    }
    // A foreign bot and a missing bot are indistinguishable to this principal.
    if by_id(database, principal, &request.id).await?.is_none() {
        return Err(UpdateError::NotFound.into());
    }
    Err(UpdateError::Conflict.into())
}

/// Delete a bot. Its threads survive as ordinary chats.
pub async fn delete(database: &Database, principal: &Principal, id: &str) -> Result<()> {
    ensure!(
        bot_queries::delete(database, principal.user_id(), id).await?,
        "That bot no longer exists."
    );
    Ok(())
}

/// Bind a newly admitted thread, or reaffirm its existing identity. A run may
/// never replace that identity, including during competing admissions.
pub async fn set_chat_bot(
    database: &Database,
    principal: &Principal,
    chat_id: i64,
    bot_id: &str,
) -> Result<()> {
    ensure!(
        bot_queries::set_chat_bot(database, principal.user_id(), chat_id, bot_id).await?,
        "This chat's bot isn't available."
    );
    Ok(())
}

/// Every bot in the chat, lead first, after checking each is this principal's.
pub(crate) async fn authorized_members(
    database: &Database,
    principal: &Principal,
    chat_id: i64,
) -> Result<Vec<Bot>> {
    let members = bot_queries::chat_bots(database, chat_id).await?;
    for bot in &members {
        ensure!(
            by_id(database, principal, &bot.id).await?.is_some(),
            "This bot thread is not available to this principal."
        );
    }
    Ok(members)
}

/// Resolve the bot that answers a run when no one is @mentioned: the requested member,
/// else the chat's lead. A run may not bring in a bot the chat does not hold.
pub async fn resolve_for_run(
    database: &Database,
    principal: &Principal,
    chat_id: i64,
    requested: Option<&str>,
) -> Result<Option<Bot>> {
    ensure!(
        !requested.is_some_and(|id| id.trim().is_empty()),
        "Selected bot is unavailable; choose a bot explicitly."
    );
    if chat_id > 0 {
        let mut members = authorized_members(database, principal, chat_id).await?;
        let Some(requested) = requested else {
            return Ok((!members.is_empty()).then(|| members.remove(0)));
        };
        let position = members.iter().position(|bot| bot.id == requested);
        ensure!(position.is_some(),
            "Starting a run cannot change a thread's bot identity; open the intended bot's own thread.");
        return Ok(position.map(|position| members.swap_remove(position)));
    }
    match requested {
        Some(id) => Ok(Some(by_id(database, principal, id).await?.ok_or_else(
            || anyhow::anyhow!("Selected bot is unavailable; choose a bot explicitly."),
        )?)),
        None => Ok(None),
    }
}

/// The outcome of routing one message.
pub struct Routed {
    /// The bot that answers now; None in a chat with no bots.
    pub bot: Option<Bot>,
    /// Bots the message also @mentioned, to answer after `bot`, in order.
    pub later: Vec<String>,
    /// Whether the chat holds several bots. Each then answers with its own agent and
    /// model, never the composer's pick for another.
    pub group: bool,
}

/// Who answers a message and who follows. A group chat sends the message to every
/// member it @mentions, in order; with no mention the requested member or the lead
/// answers alone.
pub async fn route_turn(
    database: &Database,
    principal: &Principal,
    chat_id: i64,
    requested: Option<&str>,
    prompt: &str,
) -> Result<Routed> {
    let mut group = false;
    if chat_id > 0 {
        let members = authorized_members(database, principal, chat_id).await?;
        group = members.len() > 1;
        if group {
            let mut named = routing::mentioned(prompt, &members);
            if !named.is_empty() {
                let first = named.remove(0);
                let bot = members.into_iter().find(|bot| bot.id == first);
                return Ok(Routed {
                    bot,
                    later: named,
                    group,
                });
            }
        }
    }
    Ok(Routed {
        bot: resolve_for_run(database, principal, chat_id, requested).await?,
        later: Vec::new(),
        group,
    })
}

/// Reopen conversational history, not an independently executing task.
pub async fn newest_chat(
    database: &Database,
    principal: &Principal,
    bot_id: &str,
) -> Result<Option<i64>> {
    bot_queries::newest_chat(database, principal.user_id(), bot_id).await
}

#[cfg(test)]
mod changes_tests;
#[cfg(test)]
mod projects_tests;
#[cfg(test)]
mod tests;
