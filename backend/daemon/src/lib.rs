//! Daemon composition root: installed lifecycle, canonical resources and
//! optional server presentation.
//!
//! API owns authenticated routes and request-scoped resources; this owner
//! creates the executor, canonical store and background dispatcher exactly once
//! and supplies them to ingress. No frontend or API module opens storage.

/// Canonical store, dispatcher and Iroh/ticket startup. Linux managed hosting
/// today; broader platforms keep the portable [`lifecycle`] path.
#[cfg(target_os = "linux")]
pub mod installation;
pub mod lifecycle;
pub mod presentation;

pub use lifecycle::{launch, launch_ssr, run};
