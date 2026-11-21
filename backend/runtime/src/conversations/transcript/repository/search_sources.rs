//! Read-only source recovery for the search output actually stored by these tools.
//! Never fetch current pages, inspect native history, or infer links from prose.
use crate::storage::db::Database;
use kanto_contracts::tools::{ToolPresentation, ToolPresentationKind};
use serde_json::{json, Value};

pub async fn restore(
    db: &Database,
    chat: i64,
    message: i64,
    raw: String,
) -> anyhow::Result<String> {
    let Ok(mut presentation) = serde_json::from_str::<ToolPresentation>(&raw) else {
        return Ok(raw);
    };
    if presentation.kind != ToolPresentationKind::Search || presentation.sources.is_some() {
        return Ok(raw);
    }
    let row =
        crate::storage::db::queries::conversations::transcript::search_source(db, chat, message)
            .await?;
    let Some((name, content, total)) = row else {
        return Ok(raw);
    };
    let truncated = total > content.chars().count() as i64;
    let complete_lines = if truncated {
        content.rsplit_once('\n').map_or("", |(lines, _)| lines)
    } else {
        &content
    };
    let Some((records, incomplete)) = records(&name, complete_lines) else {
        return Ok(raw);
    };
    let mut sources = crate::providers::tool_sources::from_results(&records);
    sources.more |= truncated || incomplete;
    presentation.sources = Some(sources);
    Ok(serde_json::to_string(&presentation)?)
}

fn records(name: &str, content: &str) -> Option<(Vec<Value>, bool)> {
    let (header, body) = content.split_once("\n\n")?;
    if !match name {
        "openai__web_search" => header.starts_with("Search results for: "),
        "kimi__web_search" => header == "Kimi web search results:",
        _ => false,
    } {
        return None;
    }
    let mut records = Vec::new();
    for block in body.split("\n\n").filter(|block| !block.trim().is_empty()) {
        if records.len() == 32 {
            return Some((records, true));
        }
        let mut lines = block.lines();
        let Some(title) = lines
            .next()
            .and_then(|line| line.strip_prefix(&format!("{}. ", records.len() + 1)))
        else {
            return Some((records, true));
        };
        let mut next = lines.next().unwrap_or_default();
        if name == "kimi__web_search" && next.starts_with("   Site: ") {
            next = lines.next().unwrap_or_default();
        }
        let Some(url) = next.strip_prefix("   URL: ") else {
            return Some((records, true));
        };
        records.push(json!({"title":title, "url":url, "snippet":lines.collect::<Vec<_>>().join("\n").trim()}));
    }
    Some((records, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_complete_numbered_result_records_are_recovered() {
        let body = "Search results for: rust\n\n1. Real title\n   URL: https://example.com/one\n   See https://not-a-result.example\n\n2. Second\n   URL: https://example.com/two\n   More";
        let (values, incomplete) = records("openai__web_search", body).unwrap();
        assert!(!incomplete);
        assert_eq!(values.len(), 2);
        assert_eq!(values[1]["url"], "https://example.com/two");
        assert!(records("unknown", body).is_none());
        assert!(records("openai__web_search", "random prose https://example.com").is_none());
    }
}
