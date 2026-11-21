//! Tail injection lives in `kanto_runtime::runs::tail`; the API keeps the
//! integration tests that exercise it through the store.
#[cfg(feature = "server")]
pub(crate) use kanto_runtime::runs::tail::{decode, Tail};

#[cfg(test)]
mod integration_tests;
