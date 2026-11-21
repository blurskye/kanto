//! Validates Git paths, object IDs, branch references and safe repository configuration.

use super::*;

pub(super) fn valid_path(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty() && path.len() <= 4096 && !path.contains('\0'),
        "Invalid Git file path."
    );
    let parts = Directory::parts(path)?;
    ensure!(
        !parts.is_empty() && parts.iter().all(|p| *p != std::ffi::OsStr::new(".git")),
        "Git metadata paths cannot be file targets."
    );
    ensure!(
        path.split('/')
            .all(|p| !p.is_empty() && p != "." && p != ".."),
        "Git path must be canonical and relative."
    );
    Ok(())
}
pub(super) fn valid_oid(id: &str) -> Result<()> {
    ensure!(
        (id.len() == 40 || id.len() == 64)
            && id
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "Use a full lowercase Git object ID, not a revision expression."
    );
    Ok(())
}
pub(super) fn valid_ref(name: &str) -> Result<()> {
    ensure!(
        name.starts_with("refs/")
            && name.len() <= 240
            && !name.contains("..")
            && !name.contains("@{")
            && !name.ends_with('.'),
        "Invalid Git reference."
    );
    ensure!(
        name.split('/')
            .all(|p| !p.is_empty() && !p.starts_with('.') && !p.ends_with(".lock")),
        "Invalid Git reference component."
    );
    ensure!(
        name.bytes()
            .all(|c| c > 32 && c != 127 && !b"~^:?*[\\".contains(&c)),
        "Invalid Git reference characters."
    );
    Ok(())
}
/// The full local branch reference that a switch or a new worktree names.
pub(super) fn branch_ref(name: &str) -> Result<String> {
    ensure!(
        !name.starts_with('-') && name != "@",
        "Invalid or reserved reference name."
    );
    let reference = format!("refs/heads/{name}");
    valid_ref(&reference)?;
    Ok(reference)
}
/// Where a new chat worktree goes; one folder per branch.
pub(super) fn worktree_path(branch: &str) -> String {
    format!(".kanto/worktrees/{}", branch.replace('/', "-"))
}
/// Plumbing does not need arbitrary repository configuration. Unknown executable /
/// include / alternate / promisor / worktree settings fail closed, not merely UI warnings.
pub(super) fn validate_config(config: &str) -> Result<()> {
    context::validate_standalone_config(config)
}
