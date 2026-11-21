//! The human-question tool. A worker is never offered it; native and external-engine
//! root runs are, while a person can answer.
use kanto_contracts::providers::wire::ToolDefinition;
use serde_json::json;

pub(crate) fn definition() -> ToolDefinition {
    super::registry::tool("ask_user",
        "Ask the user only when blocked on a decision that is theirs to make. Offer two to four clear options per question. The user may always type their own answer. This tool waits for their reply; do not ask for decisions you can reasonably make yourself.",
        json!({"type":"object","additionalProperties":false,"required":["questions"],"properties":{
            "questions":{"type":"array","minItems":1,"maxItems":4,"items":{
                "type":"object","additionalProperties":false,"required":["question","options"],"properties":{
                    "question":{"type":"string","minLength":1},"header":{"type":"string","maxLength":12},
                    "multi_select":{"type":"boolean","default":false},
                    "options":{"type":"array","minItems":2,"maxItems":4,"items":{
                        "type":"object","additionalProperties":false,"required":["label"],"properties":{
                            "label":{"type":"string","minLength":1},"description":{"type":"string"}
                        }
                    }}
                }
            }}
        }}))
}
