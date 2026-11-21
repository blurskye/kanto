//! Bounded display records supplied by the tool adapter, not inferred by the UI.
use kanto_contracts::tools::{ToolSource, ToolSources};
use serde_json::Value;

pub fn from_results(results: &[Value]) -> ToolSources {
    let mut sources = ToolSources::default();
    for result in results {
        let Some(url) = result.get("url").and_then(Value::as_str) else {
            continue;
        };
        if url.len() > 2048 || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
            continue;
        }
        let Ok(parsed) = url::Url::parse(url) else {
            continue;
        };
        if !matches!(parsed.scheme(), "http" | "https")
            || parsed.host_str().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            continue;
        }
        if sources.links.len() == 32 {
            sources.more = true;
            break;
        }
        sources.links.push(ToolSource {
            title: excerpt(
                result.get("title").and_then(Value::as_str).unwrap_or(url),
                256,
            ),
            url: url.to_owned(),
            excerpt: result
                .get("snippet")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|s| excerpt(s, 320)),
        });
        // Keep search metadata within the inline transcript budget, independently
        // of arbitrarily large raw output. Omitted records remain in raw output.
        if serde_json::to_vec(&sources).map_or(true, |json| json.len() > 10 * 1024) {
            sources.links.pop();
            sources.more = true;
            break;
        }
    }
    sources
}

fn excerpt(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let mut preview: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        preview.push('…');
    }
    preview
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn sources_are_returned_records_not_urls_embedded_in_prose() {
        let sources = from_results(&[
            json!({"title":"<actual title>","url":"https://example.com/real","snippet":"See https://not-a-result.example"}),
            json!({"url":"javascript:alert(1)"}),
            json!({"url":"https://user:secret@example.com"}),
            json!({"snippet":"https://not-a-result.example"}),
        ]);
        assert_eq!(sources.links.len(), 1);
        assert_eq!(sources.links[0].url, "https://example.com/real");
        assert_eq!(sources.links[0].title, "<actual title>");
        assert!(!sources.more);
    }
    #[test]
    fn large_results_have_an_explicit_bounded_preview() {
        let results = (0..100).map(|n| json!({"title":"字".repeat(400),"url":format!("https://example.com/{n}"),"snippet":"文".repeat(1000)})).collect::<Vec<_>>();
        let sources = from_results(&results);
        assert!(sources.more);
        assert!(!sources.links.is_empty());
        assert!(serde_json::to_vec(&sources).unwrap().len() <= 10 * 1024);
        assert!(sources.links[0].excerpt.as_ref().unwrap().ends_with('…'));
    }
}
