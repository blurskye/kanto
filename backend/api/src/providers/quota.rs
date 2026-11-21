//! Provider-neutral quota contract.
//!
//! Provider adapters own wire-format parsing and produce this normalized shape.
//! A successful arbitrary JSON response is not quota data until an adapter has
//! validated and translated it.

pub use kanto_contracts::providers::quota::*;
