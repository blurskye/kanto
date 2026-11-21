//! Re-exports the extension data types defined in `kanto_contracts::extensions`.
//! `ExtensionManifest` and `ExtensionPermissions` describe installed extensions
//! and the permissions they request.
//! It does not discover or execute extensions; `kanto_runtime::extensions` owns
//! those behaviors and `extension_settings` exposes settings requests.

pub use kanto_contracts::extensions::*;
