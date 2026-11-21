//! Seatbelt profiles for restricted chat commands.
use super::Place;
use anyhow::{ensure, Context, Result};
use std::{
    ffi::OsString,
    fmt::Write as _,
    path::{Path, PathBuf},
};

const EXEC: &str = "/usr/bin/sandbox-exec";
const BROWSERS: [&str; 5] = [
    "Library/Application Support/Google/Chrome",
    "Library/Application Support/Chromium",
    "Library/Application Support/BraveSoftware",
    "Library/Application Support/Firefox",
    "Library/Safari",
];

fn browser_profiles(home: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    BROWSERS.iter().map(|relative| home.join(relative))
}

fn subpath_rule(profile: &mut String, operations: &str, path: &Path) -> Result<()> {
    let literal = path
        .to_str()
        .context("Use folders with valid text names.")?;
    ensure!(
        path.is_absolute() && !literal.chars().any(char::is_control),
        "Choose a different folder to run commands."
    );
    let literal = literal.replace('\\', "\\\\").replace('"', "\\\"");
    writeln!(profile, "({operations} (subpath \"{literal}\"))").unwrap();
    Ok(())
}

fn argv(
    place: &Place,
    command: &str,
    data: &Path,
    home: &Path,
    temp: &Path,
    browsers: impl Iterator<Item = PathBuf>,
    writable: bool,
    internet: bool,
) -> Result<Vec<OsString>> {
    ensure!(
        place
            .granted_roots
            .iter()
            .any(|root| root.is_absolute() && place.cwd.starts_with(root)),
        "Choose a project folder to run commands."
    );
    let mut profile = String::from(
        "(version 1)\n(deny default)\n(allow process-exec process-fork sysctl-read)\n(allow file-read* (subpath \"/\"))\n",
    );
    if writable {
        for root in &place.granted_roots {
            subpath_rule(&mut profile, "allow file-write*", root)?;
        }
    }
    subpath_rule(&mut profile, "allow file-write*", temp)?;
    subpath_rule(&mut profile, "deny file-read* file-write*", data)?;
    for path in browsers {
        subpath_rule(&mut profile, "deny file-read* file-write*", &path)?;
    }
    for relative in [".ssh", ".gnupg"] {
        subpath_rule(&mut profile, "deny file-write*", &home.join(relative))?;
    }
    for root in &place.granted_roots {
        for relative in [".git/config", ".git/hooks"] {
            subpath_rule(&mut profile, "deny file-write*", &root.join(relative))?;
        }
    }
    if internet {
        profile.push_str("(allow network*)\n");
    }
    // TMPDIR is a positional argument, not interpolated into the shell text.
    Ok(vec![
        EXEC.into(),
        "-p".into(),
        profile.into(),
        "/bin/sh".into(),
        "-c".into(),
        format!("export TMPDIR=\"$1\"; shift\n{command}").into(),
        "/bin/sh".into(),
        temp.as_os_str().to_owned(),
    ])
}

#[cfg(target_os = "macos")]
pub(super) struct Seatbelt {
    pub(super) data_dir: PathBuf,
    pub(super) writable: bool,
    pub(super) network: bool,
    pub(super) temp: std::sync::OnceLock<Option<tempfile::TempDir>>,
}

#[cfg(target_os = "macos")]
impl super::Engine for Seatbelt {
    fn describe(&self) -> super::Description {
        super::describe_config(&kanto_contracts::bots::EngineConfig::Sandbox {
            network: self.network,
        })
    }

    fn health(&self) -> Result<()> {
        ensure!(
            Path::new(EXEC).is_file(),
            "Commands need Auto-review or Full access on this Mac."
        );
        Ok(())
    }

    fn shell_argv(&self, place: &Place, command: &str) -> Result<Vec<OsString>> {
        self.health()?;
        let home = dirs::home_dir()
            .context("Set your home folder before running commands.")?
            .canonicalize()
            .context("Check that your home folder is available.")?;
        let data = self
            .data_dir
            .canonicalize()
            .context("Check that Kanto's data folder is available.")?;
        let temp = self
            .temp
            .get_or_init(|| tempfile::Builder::new().prefix("kanto-").tempdir().ok())
            .as_ref()
            .context("Check that your temporary folder is available.")?
            .path()
            .canonicalize()
            .context("Check that your temporary folder is available.")?;
        let mut browsers = Vec::new();
        for profile in browser_profiles(&home) {
            match profile.canonicalize() {
                Ok(target) if target != profile => browsers.push(target),
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error).context("Check that your browser folders can be protected.")
                }
            }
            browsers.push(profile);
        }
        argv(
            place,
            command,
            &data,
            &home,
            &temp,
            browsers.into_iter(),
            self.writable,
            self.network,
        )
    }

    fn file_root(&self) -> Result<super::FileRoot> {
        Ok(super::FileRoot::Local)
    }

    fn unsandboxed_helpers_allowed(&self) -> bool {
        false
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn seatbelt_confines_writes_and_keeps_private_paths_and_network_closed() {
        let root = Path::new("/project/with\"quote");
        let place = Place {
            granted_roots: vec![root.into()],
            cwd: root.into(),
        };
        let home = Path::new("/Users/person");
        let build = |writable, internet| {
            argv(
                &place,
                "echo hi",
                Path::new("/data"),
                home,
                Path::new("/temp"),
                browser_profiles(home),
                writable,
                internet,
            )
            .unwrap()
        };
        let read = build(false, false);
        let write = build(true, true);
        assert_eq!(write[0], "/usr/bin/sandbox-exec");
        assert_eq!(write[1], "-p");
        assert_eq!(write[3], "/bin/sh");
        assert_eq!(write[7], "/temp");
        let read = read[2].to_str().unwrap();
        let write = write[2].to_str().unwrap();
        for profile in [read, write] {
            assert!(profile.contains("(deny default)"));
            assert!(profile.contains("(allow file-read* (subpath \"/\"))"));
            assert!(profile.contains("(deny file-read* file-write* (subpath \"/data\"))"));
            assert!(profile.contains("(allow file-write* (subpath \"/temp\"))"));
            for path in browser_profiles(home) {
                assert!(profile.contains(&format!(
                    "(deny file-read* file-write* (subpath \"{}\"))",
                    path.display()
                )));
            }
            for key in [".ssh", ".gnupg"] {
                assert!(profile.contains(&format!(
                    "(deny file-write* (subpath \"/Users/person/{key}\"))"
                )));
            }
        }
        let project_write = "(allow file-write* (subpath \"/project/with\\\"quote\"))";
        assert!(!read.contains(project_write));
        assert!(write.contains(project_write));
        assert!(!read.contains("network*"));
        assert!(write.contains("(allow network*)"));
    }
}
