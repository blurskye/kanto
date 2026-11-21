//! Agent profiles and their exact saved model routes.

use crate::api::{AgentEditor, AgentModelReadiness, AgentRow, AgentTailFile};
use crate::machines::{self, describe};
use kanto_client::{
    configuration::ConfigurationConnection, connection::ClientError,
    providers::pools::PoolsConnection,
};
use kanto_contracts::{
    configuration::{StoredAgent, TailFile},
    providers::{
        inventory::find_provider,
        pools::{CapabilityRequirements, ModelSelection, PreflightPool},
    },
};

pub(crate) async fn editor(machine_id: String, id: String) -> Result<AgentEditor, String> {
    let connection = machines::connection(&machine_id)?;
    editor_for(&connection, id).await
}

async fn editor_for(
    connection: &(impl ConfigurationConnection + PoolsConnection),
    id: String,
) -> Result<AgentEditor, String> {
    let configuration = connection.load_configuration().await.map_err(describe)?;
    let agent = configuration.agents.iter().find(|agent| agent.id == id);
    if !id.is_empty() && agent.is_none() {
        return Err("This agent no longer exists.".into());
    }
    let model_readiness = match agent {
        Some(agent) => model_status(connection, agent).await?.0,
        None => AgentModelReadiness::NotSelected,
    };
    Ok(AgentEditor {
        revision: configuration.revision,
        id,
        name: agent.map_or_else(String::new, |a| a.name.clone()),
        main: agent.is_some_and(|a| a.is_main_agent),
        subagent: agent.is_none_or(|a| a.is_subagent),
        description: agent.map_or_else(String::new, |a| a.description.clone()),
        provider: agent.map_or_else(String::new, |a| a.provider.clone()),
        model: agent.map_or_else(String::new, |a| a.model.clone()),
        thinking: agent.map_or_else(String::new, |a| a.default_thinking_variant.clone()),
        instructions: agent.map_or_else(String::new, |a| a.prompt.clone()),
        icon: agent.map_or_else(|| "agent".into(), |a| a.icon.clone()),
        tools: agent.and_then(|a| a.tools.clone()),
        model_selection: agent
            .and_then(|a| a.model_selection.clone())
            .map(Into::into),
        model_readiness,
        tail: agent.and_then(|a| tail_view(a.tail.as_ref())),
    })
}

fn tail_view(tail: Option<&TailFile>) -> Option<AgentTailFile> {
    tail.map(|tail| AgentTailFile {
        path: tail.path.clone(),
        every_turns: tail.every_turns,
    })
}

pub(crate) async fn save(
    machine_id: String,
    request: AgentEditor,
    delete: bool,
) -> Result<(), String> {
    let connection = machines::connection(&machine_id)?;
    save_for(&connection, request, delete).await
}

async fn save_for(
    connection: &impl ConfigurationConnection,
    request: AgentEditor,
    delete: bool,
) -> Result<(), String> {
    let mut configuration = connection.load_configuration().await.map_err(describe)?;
    if configuration.revision != request.revision {
        return Err("These settings changed. Reopen the agent to review the saved version.".into());
    }
    if delete {
        if request.id.is_empty() || !configuration.agents.iter().any(|a| a.id == request.id) {
            return Err("This agent no longer exists.".into());
        }
        configuration.agents.retain(|a| a.id != request.id);
    } else {
        if request.name.trim().is_empty() {
            return Err("Enter a name.".into());
        }
        let agent = if request.id.is_empty() {
            let id = (1..)
                .map(|index| format!("agent-{index}"))
                .find(|id| configuration.agents.iter().all(|agent| &agent.id != id))
                .unwrap();
            configuration.agents.push(StoredAgent {
                id,
                name: String::new(),
                is_main_agent: false,
                is_subagent: true,
                description: String::new(),
                icon: "agent".into(),
                provider: String::new(),
                model: String::new(),
                default_thinking_variant: String::new(),
                prompt: String::new(),
                tools: None,
                tail: None,
                model_selection: None,
            });
            configuration.agents.last_mut().unwrap()
        } else {
            configuration
                .agents
                .iter_mut()
                .find(|a| a.id == request.id)
                .ok_or("This agent no longer exists.")?
        };
        agent.name = request.name;
        agent.is_main_agent = request.main;
        agent.is_subagent = request.subagent;
        agent.description = request.description;
        agent.model_selection = request.model_selection.map(Into::into);
        (agent.provider, agent.model) = match &agent.model_selection {
            Some(ModelSelection::Direct {
                provider_id,
                model_id,
                ..
            }) => (provider_id.clone(), model_id.clone()),
            _ => (request.provider, request.model),
        };
        agent.default_thinking_variant = request.thinking;
        agent.prompt = request.instructions;
        agent.icon = request.icon;
        agent.tools = request.tools;
        agent.tail = request.tail.map(|tail| TailFile {
            path: tail.path,
            every_turns: tail.every_turns,
        });
        if agent.tail.as_ref().is_some_and(|tail| !tail.valid()) {
            return Err(describe(ClientError::InvalidRequest));
        }
    }
    let expected = configuration.agents.clone();
    let saved = connection
        .save_configuration(configuration)
        .await
        .map_err(describe)?;
    if saved.agents != expected {
        return Err(describe(ClientError::InvalidResponse));
    }
    Ok(())
}

pub(crate) async fn duplicate(machine_id: String, id: String, revision: i64) -> Result<(), String> {
    let connection = machines::connection(&machine_id)?;
    let mut configuration = connection.load_configuration().await.map_err(describe)?;
    if configuration.revision != revision {
        return Err("These settings changed. Reopen the agent to review the saved version.".into());
    }
    let mut agent = configuration
        .agents
        .iter()
        .find(|a| a.id == id)
        .cloned()
        .ok_or("This agent no longer exists.")?;
    agent.id = (1..)
        .map(|index| format!("agent-{index}"))
        .find(|id| configuration.agents.iter().all(|a| &a.id != id))
        .unwrap();
    agent.name = format!("{} copy", agent.name);
    configuration.agents.push(agent);
    connection
        .save_configuration(configuration)
        .await
        .map_err(describe)?;
    Ok(())
}

/// The agent profiles, including profiles whose roles are both off.
pub(crate) async fn list(machine_id: String) -> Result<Vec<AgentRow>, String> {
    let connection = machines::connection(&machine_id)?;
    let configuration = connection.load_configuration().await.map_err(describe)?;
    let mut rows = Vec::with_capacity(configuration.agents.len());
    for agent in configuration.agents {
        let (model_readiness, model_line) = model_status(&connection, &agent).await?;
        rows.push(AgentRow {
            id: agent.id,
            name: agent.name,
            icon: agent.icon,
            role: match (agent.is_main_agent, agent.is_subagent) {
                (true, true) => "Chats · Subagent",
                (true, false) => "Chats",
                (false, true) => "Subagent",
                (false, false) => "Not in use",
            }
            .to_owned(),
            description: agent.description,
            model_line,
            model_readiness,
            model_selection: agent.model_selection.map(Into::into),
            tail: tail_view(agent.tail.as_ref()),
            tools: agent.tools,
        });
    }
    Ok(rows)
}

async fn model_status(
    connection: &impl PoolsConnection,
    agent: &StoredAgent,
) -> Result<(AgentModelReadiness, String), String> {
    use AgentModelReadiness::{NotReady, NotSelected, Ready};
    let direct_label = |provider: &str, model: &str| {
        let provider = find_provider(provider).map_or(provider, |entry| entry.label);
        format!("{provider} · {model}")
    };
    let Some(selection) = &agent.model_selection else {
        return Ok(if agent.provider.is_empty() && agent.model.is_empty() {
            (NotSelected, String::new())
        } else {
            (NotReady, direct_label(&agent.provider, &agent.model))
        });
    };
    let (label, reset_policy) = match selection {
        ModelSelection::Direct {
            provider_id,
            model_id,
            ..
        } => (
            direct_label(provider_id, model_id),
            kanto_contracts::providers::usage::reporting::ResetPolicy::ManualOnly,
        ),
        ModelSelection::PoolAlias {
            pool_id,
            alias_id,
            revision,
        } => {
            let pool = match connection.load_pool(pool_id.clone()).await {
                Ok(pool) => pool,
                Err(ClientError::Forbidden | ClientError::Refused { status: 403, .. }) => {
                    return Ok((NotReady, alias_id.clone()))
                }
                Err(error) => return Err(describe(error)),
            };
            let Some(alias) = pool
                .configuration
                .aliases
                .iter()
                .find(|a| a.id.as_ref() == Some(alias_id))
            else {
                return Ok((NotReady, pool.configuration.label));
            };
            let label = format!("{} · {}", pool.configuration.label, alias.label);
            if pool.retired || pool.configuration.paused || pool.revision != *revision {
                return Ok((NotReady, label));
            }
            (label, pool.configuration.reset_policy)
        }
    };
    let requirements = CapabilityRequirements {
        tools: agent.tools.as_ref().is_none_or(|tools| !tools.is_empty()),
        reasoning: crate::composer::parse_effort(&agent.default_thinking_variant)
            .ok()
            .filter(|variant| *variant != kanto_contracts::providers::ThinkingVariant::Default),
        ..Default::default()
    };
    let readiness = match connection
        .preflight_pool(PreflightPool {
            selection: selection.clone(),
            requirements,
        })
        .await
    {
        Ok(preflight)
            if preflight
                .routes
                .iter()
                .any(|route| route.admission_eligible(reset_policy)) =>
        {
            Ready
        }
        Ok(_) | Err(ClientError::Conflict | ClientError::Refused { status: 409, .. }) => NotReady,
        Err(error) => return Err(describe(error)),
    };
    Ok((readiness, label))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{PhoneModelProtocol, PhoneModelSelection};
    use kanto_client::in_process::{InProcessBody, InProcessConnection};
    use kanto_contracts::configuration::Configuration;

    #[tokio::test]
    async fn exact_route_tools_and_tail_survive_revisioned_agent_saves() {
        let stored = std::sync::Mutex::new(Configuration {
            revision: 1,
            machine_name: None,
            preferences: Default::default(),
            agents: vec![],
            default_runtime: None,
        });
        let connection = InProcessConnection::from_dispatch(move |path, body, _| {
            let reply = {
                let mut stored = stored.lock().unwrap();
                match path {
                    "/api/app/configuration/load" => serde_json::to_value(&*stored).unwrap(),
                    "/api/app/configuration/save" => {
                        let mut next: Configuration =
                            serde_json::from_value(body["configuration"].clone()).unwrap();
                        assert_eq!(next.revision, stored.revision);
                        next.revision += 1;
                        *stored = next;
                        serde_json::to_value(&*stored).unwrap()
                    }
                    "/api/provider/pools/load" => serde_json::json!({
                        "id": "pool", "revision": 4, "retired": false,
                        "configuration": kanto_contracts::providers::pools::PoolDraft {
                            paused: true,
                            aliases: vec![kanto_contracts::providers::pools::AliasDraft {
                                id: Some("alias".into()), slug: "alias".into(), label: "Review".into(),
                                declared_identity: "same".into(), requirements: Default::default(),
                                targets: vec![],
                            }],
                            ..Default::default()
                        }
                    }),
                    "/api/provider/pools/preflight" => serde_json::json!({
                        "selection": body["request"]["selection"], "routes": [],
                        "capabilities": kanto_contracts::providers::catalog::ModelCapabilities::default(),
                        "quota_support": "",
                    }),
                    _ => panic!("unexpected request {path}"),
                }
            };
            let bytes = serde_json::to_vec(&reply).unwrap();
            Box::pin(async move { Ok(InProcessBody::from_bytes(bytes)) })
        });
        let mut edit = editor_for(&connection, String::new()).await.unwrap();
        assert_eq!(edit.model_readiness, AgentModelReadiness::NotSelected);
        edit.name = "Review".into();
        edit.subagent = false;
        edit.tail = Some(AgentTailFile {
            path: "notes/tail.md".into(),
            every_turns: 3,
        });
        let tail = edit.tail.clone();
        for (selection, tools) in [
            (
                PhoneModelSelection::PoolAlias {
                    pool_id: "pool".into(),
                    alias_id: "alias".into(),
                    revision: 4,
                },
                None,
            ),
            (
                PhoneModelSelection::Direct {
                    provider_id: "openai".into(),
                    account_id: "chosen".into(),
                    model_id: "same".into(),
                    protocol: PhoneModelProtocol::OpenAiResponses,
                },
                Some(vec![]),
            ),
        ] {
            edit.model_selection = Some(selection.clone());
            edit.tools = tools.clone();
            let revision = edit.revision;
            save_for(&connection, edit, false).await.unwrap();
            edit = editor_for(&connection, "agent-1".into()).await.unwrap();
            assert_eq!(edit.revision, revision + 1);
            assert_eq!(edit.model_selection, Some(selection));
            assert_eq!(edit.model_readiness, AgentModelReadiness::NotReady);
            assert_eq!(edit.tools, tools);
            assert_eq!(edit.tail, tail);
            assert!(!edit.main && !edit.subagent);
        }
    }
}
