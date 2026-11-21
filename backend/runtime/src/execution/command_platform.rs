//! Command lane selection shared by the tool gate and the engine.
use kanto_contracts::runs::access::AccessScope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Platform {
    Linux,
    MacOs,
    Windows,
    Other,
}

impl Platform {
    pub(crate) const CURRENT: Self = if cfg!(target_os = "linux") {
        Self::Linux
    } else if cfg!(target_os = "macos") {
        Self::MacOs
    } else if cfg!(windows) {
        Self::Windows
    } else {
        Self::Other
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommandLane {
    Host,
    Bubblewrap,
    Seatbelt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SandboxUnavailable;

impl std::fmt::Display for SandboxUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Commands need Auto-review or Full access on Windows for now.")
    }
}

impl std::error::Error for SandboxUnavailable {}

/// Choose the chat command lane, or refuse before a restricted Windows run
/// can reach any command engine. Explicit bot engines are still selected
/// separately where those engines are supported.
pub(crate) fn select(
    platform: Platform,
    access: Option<AccessScope>,
    bot: bool,
) -> Result<CommandLane, SandboxUnavailable> {
    if !matches!(
        access,
        Some(AccessScope::ReadOnly | AccessScope::WorkspaceWrite)
    ) {
        return Ok(CommandLane::Host);
    }
    match platform {
        Platform::Windows => Err(SandboxUnavailable),
        Platform::Linux if !bot => Ok(CommandLane::Bubblewrap),
        Platform::MacOs => Ok(CommandLane::Seatbelt),
        _ => Ok(CommandLane::Host),
    }
}
