//! Shared wire-protocol lowering and streaming parsers.
//!
//! Provider modules select a protocol; this module owns no provider identity.

mod extract;
mod replay;
mod request;
mod stream;
mod usage;

pub use extract::{extract_text, extract_tool_calls, normalize_response};
pub use replay::same_responses_item;
pub use request::{
    body_for_model, is_window, reasoning_effort, validate, validate_tool_name, IncompatibleWindow,
};
pub use stream::{ProtocolStreamParser, ProviderStreamParser};
pub use usage::{cache_read_tokens, cache_write_tokens};

pub(crate) use stream::{ensure_line_bound, MAX_STREAM_LINE_BYTES};

#[cfg(test)]
mod tests;
