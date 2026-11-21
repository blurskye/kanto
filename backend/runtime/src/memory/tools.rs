//! Tool definitions owned by durable memory.
use crate::tools::registry::tool;
use kanto_contracts::{memory::MemoryMode, providers::wire::ToolDefinition};
use serde_json::json;

/// The memory tools for a captured mode. File mode edits the user's memory file,
/// Direct mode gets the record tool, and Agent mode asks and tells the memory agent
/// instead. Off has none.
pub fn memory_tools(mode: MemoryMode) -> Vec<ToolDefinition> {
    match mode {
        MemoryMode::Off => Vec::new(),
        MemoryMode::File => vec![memory_file_tool()],
        MemoryMode::Direct => vec![memory_record_tool()],
        MemoryMode::Agent => vec![
            tool(
                "ask_memory",
                "Ask the memory agent what is saved about the user, and wait for its short answer, which cites memory IDs. Ask before a personal recommendation, and before anything that depends on the user's preferences, history, people or plans that is not already in the profile.",
                json!({"type":"object","properties":{"question":{"type":"string","minLength":1,"maxLength":2000}},"required":["question"]}),
            ),
            tool(
                "tell_memory",
                "Tell the memory agent a lasting fact or preference the user stated, or a correction to something saved. It records the note in the background and replies Noted; you do not get its result, so do not wait for it.",
                json!({"type":"object","properties":{"note":{"type":"string","minLength":1,"maxLength":4000}},"required":["note"]}),
            ),
        ],
    }
}

/// The `memory` tool in File mode: exact-match edits of the user's memory file,
/// which every chat already has in its prompt.
pub fn memory_file_tool() -> ToolDefinition {
    tool(
        "memory",
        "Edit your memory file: short facts, preferences, lessons and decisions about the user that stay true across chats. The whole file is already in your context, so there is no search or view. save appends one line. update replaces one exact piece of text that appears once in the file. forget removes the one line that contains exact text. Use this when the user states a lasting fact or preference, or corrects one; update an existing line instead of adding a copy. Never save credentials, tool output or unverified guesses.",
        json!({
            "type": "object",
            "properties": {
                "operation": {"type":"string","enum":["save","update","forget"]},
                "text": {"type":"string","description":"save: the line to add, as one short sentence. forget: exact text from the line to remove."},
                "old_text": {"type":"string","description":"update: exact text to replace. It must appear exactly once in the file."},
                "new_text": {"type":"string","description":"update: the replacement text."}
            },
            "required": ["operation"]
        }),
    )
}

/// The `memory` tool with search, view and the record operations. The main agent
/// gets it in Direct mode; the memory agent has it in every mode it runs in.
pub fn memory_record_tool() -> ToolDefinition {
    tool(
        "memory",
        "Search, view, save, update or forget durable memory: facts, preferences, lessons and decisions kept across chats. Use it when the user states a lasting fact or preference, corrects one, or asks what you know. Search first and update an existing memory instead of saving a copy. File each memory in a folder from the profile when one fits. Never save credentials, tool output or unverified guesses.",
        json!({
            "type": "object",
            "properties": {
                "operation": {"type":"string","enum":["search","view","save","update","forget"]},
                "id": {"type":"string","description":"view, update and forget: the memory ID, as shown in the profile or returned by search."},
                "query": {"type":"string","description":"search: words to match in title, folder, when or content."},
                "folder": {"type":"string","description":"search: only this folder and below. view: the folder to list (empty is the top level). save and update: lowercase path such as personal/health or prefs/coding/rust; empty is the top level."},
                "limit": {"type":"integer","minimum":1,"maximum":25,"description":"search: most results, default 10."},
                "expected_version": {"type":"integer","minimum":1,"description":"update: the version you read. A different current version is refused."},
                "title": {"type":"string"},
                "content": {"type":"string"},
                "kind": {"type":"string","enum":["fact","preference","lesson","decision"]},
                "when": {"type":"string","description":"save and update: one plain sentence saying when a preference or lesson applies. Empty clears it on update."},
                "pinned": {"type":"boolean","description":"Pinned memories are in every run's profile. Pin only identity, health and safety, and standing preferences that shape most replies."},
                "scope": {"type":"string","enum":["user","workspace","session"],"description":"save: user (every chat of this user, the default), workspace (the current project) or session (this chat only)."}
            },
            "required": ["operation"]
        }),
    )
}

/// The `memory` tool for a read-only run or memory worker. It has search and view
/// only; save, update and forget need write access and are not declared.
pub fn memory_read_tool() -> ToolDefinition {
    let mut definition = memory_record_tool();
    definition.description = "Search or view durable memory: facts, preferences, lessons and decisions kept across chats. Use it when the user asks what you know. Search first, then view a memory by its ID.".into();
    let properties = definition.parameters["properties"].as_object_mut().unwrap();
    properties.retain(|key, _| {
        matches!(
            key.as_str(),
            "operation" | "id" | "query" | "folder" | "limit"
        )
    });
    properties.insert(
        "operation".into(),
        json!({"type":"string","enum":["search","view"]}),
    );
    properties["id"]["description"] =
        json!("view: the memory ID, as shown in the profile or returned by search.");
    properties["folder"]["description"] = json!(
        "search: only this folder and below. view: the folder to list (empty is the top level)."
    );
    definition
}
