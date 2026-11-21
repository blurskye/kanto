//! Browser domain: one managed browser per owner and profile, used by that owner's
//! people and agents. `sessions` owns the running browsers, `service` applies grants and
//! input ownership for each caller, and `tools` exposes the agent's `browser` tool.
//! Physical effects stay in `execution::browser`.
#[cfg(target_os = "linux")]
pub mod downloads;
#[cfg(target_os = "linux")]
pub(crate) mod live;
pub mod navigation;
#[cfg(target_os = "linux")]
pub mod profiles;
#[cfg(target_os = "linux")]
pub mod service;
#[cfg(target_os = "linux")]
pub mod sessions;
pub mod tools;
#[cfg(target_os = "linux")]
mod webrtc;
