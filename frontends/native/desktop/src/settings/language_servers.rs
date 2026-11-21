//! The language servers the settings page can set up. The daemon lists the servers it knows and where
//! each one is installed on its own machine, so this page never looks at its own search path. The
//! daemon runs a server only after an administrator has registered it, so the user confirms each
//! registration here.

use kanto_contracts::lsp::{KnownLspServer, LspServerConfig};
use kanto_contracts::projects::language::TrustedServerView;
use std::collections::BTreeMap;

/// Where a server ID stands on the daemon's machine and with the daemon.
#[derive(Debug, PartialEq, Eq)]
pub enum ServerState {
    /// The daemon can run it.
    Registered { command: String },
    /// It is installed where the daemon runs, but no one has registered it yet.
    Installed { server: KnownLspServer },
    /// A known server that is not installed where the daemon runs.
    Missing { command: String },
    /// Neither registered nor known to the daemon, so it cannot be set up from this page.
    Unknown,
}

/// The state of `id`, given the registered servers and the servers the daemon knows.
pub fn server_state(
    id: &str,
    registered: &[TrustedServerView],
    known: &[KnownLspServer],
) -> ServerState {
    if let Some(view) = registered.iter().find(|view| view.id == id) {
        return ServerState::Registered {
            command: view.command.clone(),
        };
    }
    match known.iter().find(|server| server.id == id) {
        Some(server) if server.path.is_some() => ServerState::Installed {
            server: server.clone(),
        },
        Some(server) => ServerState::Missing {
            command: server.command.clone(),
        },
        None => ServerState::Unknown,
    }
}

/// The registration for an installed server, at the path where the daemon found it. None when the
/// server is not installed there.
pub fn registration(server: &KnownLspServer) -> Option<LspServerConfig> {
    let path = server.path.clone()?;
    Some(LspServerConfig {
        id: server.id.clone(),
        language_id: server.language_id.clone(),
        command: path,
        args: server.args.clone(),
        env: BTreeMap::new(),
        file_extensions: server.file_extensions.clone(),
        working_dir: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(id: &str, command: &str) -> TrustedServerView {
        TrustedServerView {
            id: id.to_owned(),
            language_id: "rust".to_owned(),
            command: command.to_owned(),
            file_extensions: Vec::new(),
            configured_arguments: false,
            configured_environment: false,
            configured_working_directory: false,
        }
    }

    fn known(id: &str, path: Option<&str>) -> KnownLspServer {
        KnownLspServer {
            id: id.to_owned(),
            language_id: "rust".to_owned(),
            command: id.to_owned(),
            args: vec!["--stdio".to_owned()],
            file_extensions: vec!["rs".to_owned()],
            path: path.map(str::to_owned),
        }
    }

    #[test]
    fn a_registered_server_is_ready_whatever_the_daemon_finds() {
        let state = server_state(
            "rust-analyzer",
            &[view("rust-analyzer", "/opt/ra")],
            &[known("rust-analyzer", None)],
        );
        assert_eq!(
            state,
            ServerState::Registered {
                command: "/opt/ra".into()
            }
        );
    }

    #[test]
    fn a_known_server_installed_on_the_daemon_is_offered_at_its_path() {
        let server = known("rust-analyzer", Some("/usr/bin/rust-analyzer"));
        assert_eq!(
            server_state("rust-analyzer", &[], std::slice::from_ref(&server)),
            ServerState::Installed { server }
        );
    }

    #[test]
    fn a_known_server_not_installed_on_the_daemon_is_missing() {
        assert_eq!(
            server_state("rust-analyzer", &[], &[known("rust-analyzer", None)]),
            ServerState::Missing {
                command: "rust-analyzer".into()
            }
        );
    }

    #[test]
    fn a_server_the_daemon_does_not_know_is_unknown() {
        assert_eq!(
            server_state(
                "my-server",
                &[],
                &[known("rust-analyzer", Some("/usr/bin/ra"))]
            ),
            ServerState::Unknown
        );
    }

    #[test]
    fn registration_runs_the_daemons_path_with_the_known_arguments() {
        let config = registration(&known("rust-analyzer", Some("/usr/bin/rust-analyzer"))).unwrap();
        assert_eq!(config.id, "rust-analyzer");
        assert_eq!(config.command, "/usr/bin/rust-analyzer");
        assert_eq!(config.args, vec!["--stdio".to_owned()]);
        assert_eq!(config.file_extensions, vec!["rs".to_owned()]);
        assert!(registration(&known("rust-analyzer", None)).is_none());
    }
}
