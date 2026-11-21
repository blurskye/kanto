//! Shared OS leaf facilities used by more than one binary without backend policy.
//!
//! Explicit frontend-selected file custody lives here because native clients,
//! ingress uploads and the CLI all need the same descriptor-safe reader. The
//! module stays Unix-only until a real non-Unix descriptor implementation exists.

#[cfg(feature = "saved-avatar")]
pub mod avatar;
pub mod clock;
#[cfg(any(target_os = "linux", target_os = "android"))]
pub mod device_records;
pub mod private_file;
pub mod request_identity;

#[cfg(all(unix, feature = "installation"))]
pub mod installation;
#[cfg(unix)]
pub mod native_files;
#[cfg(feature = "installation")]
pub mod paths;
