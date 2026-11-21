//! Protocol lowering lives in `kanto_runtime::providers::protocols`; the API
//! re-exports it for the adapter implementations, which are server-only.

#[cfg(feature = "server")]
pub use kanto_runtime::providers::protocols::*;
