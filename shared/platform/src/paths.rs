//! Installation-directory resolution, shared by the daemon and every native client.
//! `scripts/install-user-daemon.py` uses the same rule for its data root.
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

/// The one Kanto data root: `$KANTO_DATA_DIR` when set, otherwise `kanto` under
/// the XDG data home.
pub fn default_data_dir() -> anyhow::Result<PathBuf> {
    if let Some(path) = std::env::var_os("KANTO_DATA_DIR") {
        return Ok(path.into());
    }
    xdg_data_dir(std::env::var_os("XDG_DATA_HOME"), dirs::home_dir)
}

/// `XDG_DATA_HOME/kanto` when `XDG_DATA_HOME` is an absolute path, otherwise
/// `~/.local/share/kanto`. An empty or relative value is ignored, as the XDG
/// base directory specification requires.
fn xdg_data_dir(
    xdg_data_home: Option<OsString>,
    home: impl FnOnce() -> Option<PathBuf>,
) -> anyhow::Result<PathBuf> {
    if let Some(value) = xdg_data_home.filter(|value| Path::new(value).is_absolute()) {
        return Ok(PathBuf::from(value).join("kanto"));
    }
    let home = home().ok_or_else(|| anyhow::anyhow!("Home directory is not available."))?;
    Ok(home.join(".local/share").join("kanto"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_xdg_root_does_not_require_a_home_directory() {
        assert_eq!(
            xdg_data_dir(Some("/srv/share".into()), || panic!(
                "home must not be resolved"
            ))
            .unwrap(),
            PathBuf::from("/srv/share/kanto")
        );
        assert!(xdg_data_dir(None, || None).is_err());
        assert!(xdg_data_dir(Some("relative".into()), || None).is_err());
    }

    #[test]
    fn default_data_dir_matches_the_installer_rule() {
        // scripts/install-user-daemon.py: XDG_DATA_HOME when absolute, else
        // ~/.local/share, then /kanto.
        let home = || Some(PathBuf::from("/home/user"));
        let installer = PathBuf::from("/home/user/.local/share/kanto");
        assert_eq!(xdg_data_dir(None, home).unwrap(), installer);
        assert_eq!(
            xdg_data_dir(Some(OsString::new()), home).unwrap(),
            installer
        );
        assert_eq!(xdg_data_dir(Some("share".into()), home).unwrap(), installer);
        assert_eq!(
            xdg_data_dir(Some("/srv/share".into()), home).unwrap(),
            PathBuf::from("/srv/share/kanto")
        );
    }
}
