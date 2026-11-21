//! `tool_search`: lists the tools a chat has not loaded yet and loads the matches.
#[cfg(test)]
mod tests;
use crate::{credentials::CredentialCustody, resources::RuntimeHandles, storage::db::Database};
use kanto_contracts::providers::wire::ToolDefinition;

const MAX_MATCHES: usize = 25;
tokio::task_local! {
    static CAPTURED: std::sync::Arc<Vec<ToolDefinition>>;
}
/// The exact immutable catalog retained by an MCP run, never a fresh grant or
/// provider history. Native tool_search keeps its existing deferred behavior.
pub(crate) fn scope_captured<T>(
    catalog: std::sync::Arc<Vec<ToolDefinition>>,
    future: impl std::future::Future<Output = T>,
) -> impl std::future::Future<Output = T> {
    CAPTURED.scope(catalog, future)
}
fn query(arguments: &serde_json::Value) -> anyhow::Result<String> {
    let query = arguments["query"].as_str().unwrap_or("");
    anyhow::ensure!(
        query.chars().count() <= 256,
        "Tool-search query exceeds its bound."
    );
    Ok(query.to_lowercase())
}
fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

fn schema_search_text(schema: &serde_json::Value, text: &mut String) {
    if let Some(description) = schema["description"].as_str() {
        text.push(' ');
        text.push_str(description);
    }
    if let Some(properties) = schema["properties"].as_object() {
        for (name, property) in properties {
            text.push(' ');
            text.push_str(name);
            schema_search_text(property, text);
        }
    }
    if let Some(items) = schema.get("items") {
        schema_search_text(items, text);
    }
    if let Some(variants) = schema["anyOf"].as_array() {
        for variant in variants {
            schema_search_text(variant, text);
        }
    }
}

/// Standard BM25, with document frequency measured over the searchable catalog.
fn bm25(documents: &[Vec<String>], query: &str) -> Vec<f64> {
    let mut terms = words(query);
    terms.sort_unstable();
    terms.dedup();
    let count = documents.len() as f64;
    let average = documents.iter().map(Vec::len).sum::<usize>() as f64 / count.max(1.0);
    let mut scores = vec![0.0; documents.len()];
    for term in terms {
        let frequencies = documents
            .iter()
            .map(|document| document.iter().filter(|word| **word == term).count() as f64)
            .collect::<Vec<_>>();
        let frequency = frequencies.iter().filter(|&&n| n > 0.0).count() as f64;
        let idf = (1.0 + (count - frequency + 0.5) / (frequency + 0.5)).ln();
        for ((score, document), frequency) in scores.iter_mut().zip(documents).zip(frequencies) {
            if frequency > 0.0 {
                *score += idf * frequency * 2.2
                    / (frequency + 1.2 * (0.25 + 0.75 * document.len() as f64 / average));
            }
        }
    }
    scores
}

fn ranked<'a>(
    tools: &'a [ToolDefinition],
    request: &crate::runs::context::AdmittedRunRequest,
    query: &str,
) -> Vec<&'a ToolDefinition> {
    let tools = tools
        .iter()
        .filter(|tool| tool.name != "tool_search")
        .collect::<Vec<_>>();
    let documents = tools
        .iter()
        .map(|tool| {
            let mut text = format!(
                "{} {} {} {}",
                tool.name,
                tool.name.replace('_', " "),
                source(request, tool),
                tool.description
            );
            if let Some(method) = super::namespaces::METHODS
                .iter()
                .find(|m| m.tool == tool.name)
            {
                text.push_str(&format!(" {} {}", method.namespace, method.method));
            }
            schema_search_text(&tool.parameters, &mut text);
            words(&text)
        })
        .collect::<Vec<_>>();
    let mut matches = tools
        .into_iter()
        .zip(bm25(&documents, query))
        .filter(|(tool, score)| {
            query.trim().is_empty() || *score > 0.0 || tool.name.to_lowercase() == query
        })
        .collect::<Vec<_>>();
    matches.sort_by(|(a, a_score), (b, b_score)| {
        (a.name.to_lowercase() != query)
            .cmp(&(b.name.to_lowercase() != query))
            .then_with(|| b_score.total_cmp(a_score))
            .then_with(|| a.name.cmp(&b.name))
    });
    matches.into_iter().map(|(tool, _)| tool).collect()
}
fn search_captured(
    tools: &[ToolDefinition],
    args: &serde_json::Value,
    request: &crate::runs::context::AdmittedRunRequest,
    query: &str,
) -> anyhow::Result<String> {
    use serde_json::json;
    let offset = usize::try_from(args["offset"].as_u64().unwrap_or(0))?;
    let matching = ranked(tools, request, query);
    if super::codemode::scripting(request) == kanto_contracts::configuration::Codemode::Only {
        return Ok(matching
            .into_iter()
            .skip(offset)
            .take(MAX_MATCHES)
            .map(super::namespaces::call_line)
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let total = matching.len();
    let page: Vec<_> = matching.into_iter().skip(offset).take(8).collect();
    Ok(serde_json::to_string(
        &json!({"tools":page,"total":total,"next_offset":(offset.saturating_add(8)<total).then_some(offset.saturating_add(8))}),
    )?)
}

pub(crate) async fn run(
    database: &Database,
    credentials: &CredentialCustody,
    handles: &RuntimeHandles,
    request: &crate::runs::context::AdmittedRunRequest,
    chat_id: i64,
    arguments: &serde_json::Value,
) -> anyhow::Result<String> {
    let query = query(arguments)?;
    if let Ok(catalog) = CAPTURED.try_with(std::sync::Arc::clone) {
        return search_captured(&catalog, arguments, request, &query);
    }
    let catalog = crate::tools::registry::declared_tools(
        database,
        credentials,
        &handles.provider_operations,
        request,
    )
    .await?;
    if super::codemode::scripting(request) == kanto_contracts::configuration::Codemode::Only {
        let tools = catalog.all();
        let lines = ranked(&tools, request, &query)
            .into_iter()
            .take(MAX_MATCHES)
            .map(super::namespaces::call_line)
            .collect::<Vec<_>>();
        return Ok(if lines.is_empty() {
            format!("No tool matches \"{query}\".")
        } else {
            lines.join("\n")
        });
    }
    let deferred = catalog.deferred;
    // Tools this chat already has are not listed again, so repeating a broad
    // query moves on to the remaining matches.
    let deferred = if chat_id > 0 {
        let loaded =
            crate::storage::db::queries::conversations::chat_tools::loaded_tools(database, chat_id)
                .await?;
        deferred
            .into_iter()
            .filter(|tool| !loaded.contains(&tool.name))
            .collect()
    } else {
        deferred
    };
    let mut matches = ranked(&deferred, request, &query);
    matches.truncate(MAX_MATCHES);
    if matches.is_empty() {
        return Ok(format!(
            "No tool matches \"{query}\". {} tools are not loaded yet; try other words, or an empty query to list them.",
            deferred.len()
        ));
    }
    if chat_id > 0 {
        let names = matches
            .iter()
            .map(|tool| tool.name.clone())
            .collect::<Vec<_>>();
        crate::storage::db::queries::conversations::chat_tools::load_tools(
            database, chat_id, &names,
        )
        .await?;
    }
    let lines = matches
        .iter()
        .map(|tool| {
            let source = source(request, tool);
            let summary = tool
                .description
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(160)
                .collect::<String>();
            if source.is_empty() {
                format!("- {}: {summary}", tool.name)
            } else {
                format!("- {} ({source}): {summary}", tool.name)
            }
        })
        .collect::<Vec<_>>();
    Ok(format!("{}\nThese tools are now loaded.", lines.join("\n")))
}

/// A model that calls a deferred tool by name, without searching first, gets
/// the call; the tool is then loaded for the rest of the chat. The call still
/// passes the same checks as any other.
pub(crate) async fn load_on_call(
    database: &Database,
    credentials: &CredentialCustody,
    handles: &RuntimeHandles,
    request: &crate::runs::context::AdmittedRunRequest,
    chat_id: i64,
    name: &str,
) -> anyhow::Result<bool> {
    let deferred = crate::tools::registry::declared_tools(
        database,
        credentials,
        &handles.provider_operations,
        request,
    )
    .await?
    .deferred;
    if !deferred.iter().any(|tool| tool.name == name) {
        return Ok(false);
    }
    if chat_id > 0 {
        crate::storage::db::queries::conversations::chat_tools::load_tools(
            database,
            chat_id,
            &[name.to_owned()],
        )
        .await?;
    }
    Ok(true)
}

const MAX_SOURCES: usize = 12;

fn short_line(text: &str, limit: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = line.chars();
    let mut result: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

/// Describe only sources with tools deferred in this run, after policy filtering.
pub(crate) fn source_list(
    request: &crate::runs::context::AdmittedRunRequest,
    deferred: &[ToolDefinition],
) -> String {
    let mut sources = std::collections::BTreeMap::<_, (String, Option<&str>, usize)>::new();
    for tool in deferred {
        let (key, name, description) = if let Some(installed) = request
            .installed_tools
            .iter()
            .find(|installed| installed.definition().name == tool.name)
        {
            let ((kind, id), name, description) = installed.discovery_source();
            (
                (kind.to_owned(), id.to_owned()),
                format!("{kind}: {name}"),
                description,
            )
        } else {
            let group = match tool.name.as_str() {
                "glob" | "grep" => "File search",
                "web_fetch" => "Web fetch",
                "browser" => "Browser",
                "generate_media" => "Media",
                "subagent_list" | "subagent_stop" | "subagent_message" => "Workers",
                "list_workflows" | "load_workflow" | "save_workflow" | "start_workflow" => {
                    "Workflows"
                }
                "list_projects" | "create_project" | "project_list" | "project_open"
                | "project_diff" => "Projects",
                "create_task" => "Tasks",
                _ => tool
                    .name
                    .split_once("__")
                    .map_or("Built-in tools", |(provider, _)| provider),
            };
            (
                ("Tools".to_owned(), group.to_owned()),
                group.to_owned(),
                None,
            )
        };
        let entry = sources.entry(key).or_insert((name, description, 0));
        entry.2 += 1;
    }
    if sources.is_empty() {
        return String::new();
    }
    let mut lines = vec!["\n\nYou have access to tools from the following sources:".to_owned()];
    for (name, description, count) in sources.values().take(MAX_SOURCES) {
        let summary = description
            .map(|text| short_line(text, 160))
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "{count} deferred tool{}",
                    if *count == 1 { "" } else { "s" }
                )
            });
        lines.push(format!("- {}: {summary}", short_line(name, 80)));
    }
    if sources.len() > MAX_SOURCES {
        lines.push(format!("- and {} more", sources.len() - MAX_SOURCES));
    }
    lines.join("\n")
}

/// The MCP server or extension an installed tool comes from.
fn source<'a>(
    request: &'a crate::runs::context::AdmittedRunRequest,
    tool: &ToolDefinition,
) -> &'a str {
    request
        .installed_tools
        .iter()
        .find(|installed| installed.definition().name == tool.name)
        .map_or("", |installed| installed.source())
}
