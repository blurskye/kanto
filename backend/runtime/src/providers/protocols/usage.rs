//! Cache token usage extraction across provider wire formats.

use serde_json::Value;

pub fn cache_read_tokens(usage: &Value) -> Option<u64> {
    [
        "/prompt_tokens_details/cached_tokens",
        "/input_tokens_details/cached_tokens",
        "/cache_read_input_tokens",
        "/cached_tokens",
    ]
    .into_iter()
    .find_map(|path| usage.pointer(path).and_then(Value::as_u64))
}

pub fn cache_write_tokens(usage: &Value) -> Option<u64> {
    [
        "/input_tokens_details/cache_write_tokens",
        "/cache_creation_input_tokens",
        "/cache_write_input_tokens",
        "/cache_write_tokens",
    ]
    .into_iter()
    .find_map(|path| usage.pointer(path).and_then(Value::as_u64))
}
