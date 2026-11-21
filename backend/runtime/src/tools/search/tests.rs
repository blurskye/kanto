use super::*;
use serde_json::json;

#[test]
fn query_bound_and_whole_words() {
    assert_eq!(
        query(&json!({"query": "A".repeat(256)})).unwrap(),
        "a".repeat(256)
    );
    // The bound counts characters, like the schema's maxLength, before lowercasing.
    for accepted in ["雪".repeat(256), "İ".repeat(256)] {
        query(&json!({"query": accepted})).unwrap();
    }
    for oversized in ["a".repeat(257), "é".repeat(257)] {
        let args = json!({"query": oversized});
        assert_eq!(
            query(&args).unwrap_err().to_string(),
            "Tool-search query exceeds its bound."
        );
    }
    assert_eq!(
        words("Read_read FILE-file,雪2!"),
        ["read", "read", "file", "file", "雪2"]
    );
    let documents = vec![words("read file"), words("profile")];
    assert_eq!(
        bm25(&documents, "read file"),
        bm25(&documents, "Read read FILE file")
    );
}

fn request() -> crate::runs::context::AdmittedRunRequest {
    serde_json::from_value(json!({"chat_id":1,"prompt":"search","execution_principal":"owner"}))
        .unwrap()
}

fn tool(name: &str, description: &str) -> ToolDefinition {
    crate::tools::registry::tool(name, description, json!({"type":"object"}))
}

fn installed(
    name: &str,
    label: &str,
    description: Option<&str>,
    extension: bool,
) -> crate::tools::installed::BoundInstalledTool {
    let kind = if extension { "Extension" } else { "Mcp" };
    serde_json::from_value(json!({
        "definition": tool(name, "Tool"),
        "policy_key": name,
        "target": {kind: {"reference":{"id":label,"revision":1},"tool":"search"}},
        "source": format!("{label}: search"),
        "source_description": description,
    }))
    .unwrap()
}

#[test]
fn ranking_uses_whole_words_and_parameter_metadata() {
    let request = request();
    let mut parameter = tool("lookup", "Look up an entry");
    parameter.parameters = json!({"type":"object","properties":{
        "filename":{"type":"string","description":"Document location"},
        "options":{"type":"object","properties":{"recursive":{"type":"boolean"}}},
        "entries":{"type":"array","items":{"type":"object","properties":{"checksum":{"description":"Integrity digest"}}}},
        "choice":{"anyOf":[{"type":"object","properties":{"revision":{"description":"Version identifier"}}}]}
    }});
    let tools = vec![tool("profile", "User profiles"), parameter];
    assert!(ranked(&tools, &request, "file").is_empty());
    for query in [
        "filename",
        "location",
        "recursive",
        "checksum",
        "digest",
        "revision",
        "identifier",
    ] {
        assert_eq!(ranked(&tools, &request, query)[0].name, "lookup", "{query}");
    }
    assert!(ranked(&tools, &request, "missing").is_empty());
}

#[test]
fn exact_name_is_first_and_bm25_beats_name_order() {
    let request = request();
    let tools = vec![
        tool(
            "a_weak",
            "File plus unrelated words to dilute its relevance",
        ),
        tool("z_strong", "File file file file file"),
        tool(
            "file",
            "Exact identity with a long description about unrelated things",
        ),
    ];
    let names = ranked(&tools, &request, "file")
        .into_iter()
        .map(|tool| tool.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["file", "z_strong", "a_weak"]);
    assert_eq!(
        bm25(&[words("file file"), words("profile")], "file")[1],
        0.0
    );
    assert!(bm25(&[], "file").is_empty());
}

#[test]
fn captured_search_ranks_and_pages_without_returning_itself() {
    let request = request();
    let mut tools = vec![
        tool("a_weak", "File and many unrelated words"),
        tool("z_strong", "File file file"),
    ];
    tools.extend((0..8).map(|n| tool(&format!("other_{n}"), "File")));
    tools.push(tool("profile", "Profile"));
    tools.push(crate::tools::registry::tool_search_definition(""));
    let first: serde_json::Value =
        serde_json::from_str(&search_captured(&tools, &json!({}), &request, "file").unwrap())
            .unwrap();
    assert_eq!(first["total"], 10);
    assert_eq!(first["tools"].as_array().unwrap().len(), 8);
    assert_eq!(first["tools"][0]["name"], "z_strong");
    assert_eq!(first["next_offset"], 8);
    let second: serde_json::Value = serde_json::from_str(
        &search_captured(&tools, &json!({"offset":8}), &request, "file").unwrap(),
    )
    .unwrap();
    assert_eq!(second["tools"].as_array().unwrap().len(), 2);
    assert_eq!(second["next_offset"], serde_json::Value::Null);
    let all: serde_json::Value =
        serde_json::from_str(&search_captured(&tools, &json!({}), &request, "").unwrap()).unwrap();
    assert_eq!(all["total"], 11);
    let exact: serde_json::Value =
        serde_json::from_str(&search_captured(&tools, &json!({}), &request, "profile").unwrap())
            .unwrap();
    assert_eq!(exact["tools"][0]["name"], "profile");
}

#[test]
fn description_lists_only_deferred_sources_and_sdk_uses_the_same_list() {
    let mut request = request();
    request.installed_tools = vec![
        installed("mcp_one", "Project: server", None, false),
        installed("mcp_two", "Project: server", None, false),
        installed(
            "wasm_one",
            "Formatter",
            Some("Format code.\n Keep it readable."),
            true,
        ),
        installed("not_deferred", "Hidden", None, false),
    ];
    let mut deferred = request.installed_tools[..3]
        .iter()
        .map(|tool| tool.definition().clone())
        .collect::<Vec<_>>();
    deferred.extend([
        tool("glob", "Find files"),
        tool("grep", "Search files"),
        tool("list_workflows", "List workflows"),
    ]);
    let list = source_list(&request, &deferred);
    assert!(list.contains("MCP server: Project: server: 2 deferred tools"));
    assert!(list.contains("Extension: Formatter: Format code. Keep it readable."));
    assert!(list.contains("File search: 2 deferred tools"));
    assert!(list.contains("Workflows: 1 deferred tool"));
    assert!(!list.contains("Hidden"));
    assert!(!list.contains("Browser"));
    let definition = crate::tools::registry::tool_search_definition(&list);
    assert!(definition
        .description
        .starts_with("Find more tools. Only the common tools are loaded at first."));
    assert!(definition.description.ends_with(&list));
    assert!(source_list(&request, &[]).is_empty());
    assert_eq!(ranked(&deferred, &request, "formatter")[0].name, "wasm_one");
}

#[test]
fn source_list_is_bounded_in_count_and_line_length() {
    let mut request = request();
    for n in 0..MAX_SOURCES + 3 {
        request.installed_tools.push(installed(
            &format!("mcp_{n}"),
            &format!("{n:02} {}", "雪".repeat(300)),
            Some(&"Long description\n".repeat(100)),
            false,
        ));
    }
    let deferred = request
        .installed_tools
        .iter()
        .map(|tool| tool.definition().clone())
        .collect::<Vec<_>>();
    let list = source_list(&request, &deferred);
    assert_eq!(
        list.lines().filter(|line| line.starts_with("- ")).count(),
        MAX_SOURCES + 1
    );
    assert!(list.ends_with("- and 3 more"));
    assert!(list.lines().all(|line| line.chars().count() <= 246));
}

#[tokio::test]
async fn oversized_query_is_rejected_before_discovery_for_native_and_captured_search() {
    let root = std::env::temp_dir().join(format!(
        "kanto-search-bound-{:032x}",
        rand::random::<u128>()
    ));
    std::fs::create_dir(&root).unwrap();
    let store = crate::storage::installed::DurableStore::connect("sqlite::memory:")
        .await
        .unwrap();
    let resources = crate::resources::RuntimeResources::from_store(store.clone(), &root).unwrap();
    let request = serde_json::from_value(
        json!({"chat_id":1,"prompt":"search","execution_principal":"owner"}),
    )
    .unwrap();
    // Catalog discovery would need the database. A bound error must win over a
    // closed-pool error, and no chat tools can be loaded into this pool.
    store.database.sqlite_pool().unwrap().close().await;
    let arguments = json!({"query":"word ".repeat(52)});
    for captured in [false, true] {
        let search = run(
            &store.database,
            &resources.credentials,
            &resources.handles,
            &request,
            1,
            &arguments,
        );
        let result = if captured {
            scope_captured(std::sync::Arc::new(Vec::new()), search).await
        } else {
            search.await
        };
        assert_eq!(
            result.unwrap_err().to_string(),
            "Tool-search query exceeds its bound."
        );
    }
    drop(resources);
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
