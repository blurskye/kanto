//! Append disabled portable profiles without changing existing configuration values.
use super::validate;
use crate::storage::db::{queries::configuration, Transaction};
use crate::storage::maintenance::Failure;
use kanto_contracts::{
    configuration::{Configuration, StoredAgent},
    data_maintenance::PortableAgent,
};

pub(crate) async fn collisions(
    tx: &mut Transaction<'_>,
    agents: &[PortableAgent],
) -> anyhow::Result<(i64, Vec<String>)> {
    let config = configuration::load_configuration_in(tx).await?;
    let mut collisions: Vec<String> = agents
        .iter()
        .filter(|a| config.agents.iter().any(|existing| existing.id == a.id))
        .map(|a| format!("Agent ID already exists: {}", a.id))
        .collect();
    if config.agents.len() + agents.len() > 128 {
        collisions.push("The combined agent list exceeds 128 profiles.".into());
    }
    Ok((config.revision, collisions))
}

/// The maintenance owner authorizes the import in this same writer.
pub(crate) async fn append_disabled(
    tx: &mut Transaction<'_>,
    expected: i64,
    agents: &[PortableAgent],
) -> anyhow::Result<Vec<String>> {
    let (revision, payload) = configuration::load_in(tx).await?;
    anyhow::ensure!(
        revision == expected && revision < i64::MAX,
        Failure::Conflict
    );
    let (_, conflicts) = collisions(tx, agents).await?;
    anyhow::ensure!(conflicts.is_empty(), Failure::Conflict);
    let additions: Vec<StoredAgent> = agents
        .iter()
        .map(|a| StoredAgent {
            tools: None,
            id: a.id.clone(),
            name: a.name.clone(),
            description: a.description.clone(),
            prompt: a.instructions.clone(),
            provider: a.provider.clone(),
            model: a.model.clone(),
            default_thinking_variant: a.thinking_variant.clone(),
            icon: "agent".into(),
            is_main_agent: false,
            is_subagent: false,
            tail: None,
            model_selection: None,
        })
        .collect();
    let next = append_values(&payload, &additions, revision + 1)?;
    anyhow::ensure!(
        configuration::save_in(tx, revision + 1, &next, expected).await? == 1,
        Failure::Conflict
    );
    Ok(agents.iter().map(|a| a.id.clone()).collect())
}

fn append_values(
    payload: &str,
    additions: &[StoredAgent],
    revision: i64,
) -> anyhow::Result<String> {
    let mut value: serde_json::Value = serde_json::from_str(payload)?;
    value
        .get_mut("agents")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or(Failure::Invalid)?
        .extend(
            additions
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<Vec<_>, _>>()?,
        );
    value["revision"] = revision.into();
    let config: Configuration = serde_json::from_value(value.clone())?;
    validate(&config)?;
    let next = serde_json::to_string(&value)?;
    anyhow::ensure!(next.len() <= 1024 * 1024, Failure::Bounds);
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn append_preserves_unknown_fields_and_exact_text_values() {
        let mut config = serde_json::to_value(Configuration::default()).unwrap();
        config["revision"] = 1.into();
        config["unknown"] = serde_json::json!({"agents":[1], "text":" ] \" 日本語\r\n"});
        let before = config.clone();
        let agent = StoredAgent {
            tools: None,
            id: "new".into(),
            name: "New".into(),
            description: "".into(),
            prompt: "\r\n👩🏽‍💻\n".into(),
            provider: "exact".into(),
            model: "pin".into(),
            default_thinking_variant: "future".into(),
            icon: "agent".into(),
            is_main_agent: false,
            is_subagent: false,
            tail: None,
            model_selection: None,
        };
        let next = append_values(
            &serde_json::to_string_pretty(&config).unwrap(),
            &[agent.clone()],
            2,
        )
        .unwrap();
        let after: serde_json::Value = serde_json::from_str(&next).unwrap();
        for (key, value) in before.as_object().unwrap() {
            if key != "agents" && key != "revision" {
                assert_eq!(&after[key], value);
            }
        }
        assert_eq!(
            after["agents"].as_array().unwrap().last().unwrap(),
            &serde_json::to_value(agent).unwrap()
        );
    }
}
