//! Provider-neutral pay-as-you-go accounting contract.
//!
//! PAYG data is monetary account state, not a subscription allowance. Provider
//! adapters normalize balances and observed spend here so the API and UI never
//! present currency as a resettable quota window.

pub use kanto_contracts::providers::payg::*;
