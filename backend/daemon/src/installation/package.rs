//! Validate a built bundle before it is advertised as a managed web/API runtime.
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Component, Path},
};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    api_version: u32,
    server_sha256: String,
    files: BTreeMap<String, String>,
    #[serde(default)]
    claude_sdk_helper: BTreeMap<String, String>,
    #[serde(default)]
    browser_toolchain_sha256: Option<String>,
    // Accepted and ignored so bundles written with the former metadata still start.
    #[serde(default, rename = "installed")]
    _installed: Option<serde::de::IgnoredAny>,
    #[serde(default, rename = "licences_sha256")]
    _licences_sha256: Option<serde::de::IgnoredAny>,
}
pub(super) fn digest(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    ensure!(
        file.metadata()?.len() <= 512 * 1024 * 1024,
        "Bundle file exceeds 512 MiB: {}",
        path.display()
    );
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(data_encoding::HEXLOWER.encode(&hash.finalize()))
}
pub(super) fn verify(package: &Path, executable: &Path) -> Result<()> {
    let mut bytes = Vec::new();
    std::fs::File::open(package.join("bundle.json"))
        .context("Daemon bundle.json is missing or unreadable; install a complete package.")?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 1024 * 1024,
        "Bundle manifest exceeds its bound."
    );
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    ensure!(
        manifest.api_version == kanto_contracts::daemon::API_VERSION,
        "Bundle API version mismatch."
    );
    ensure!(
        digest(executable)? == manifest.server_sha256,
        "Daemon executable does not match its bundle."
    );
    ensure!(
        !manifest.files.is_empty() && manifest.files.len() <= 4096,
        "Invalid bundle file inventory."
    );
    ensure!(
        manifest.files.contains_key("index.html")
            && manifest.files.keys().any(|p| p.ends_with(".js"))
            && manifest.files.keys().any(|p| p.ends_with(".wasm"))
            && manifest.files.keys().any(|p| p.ends_with(".css")),
        "Bundle lacks required HTML/JS/Wasm/CSS assets."
    );
    let sdk_names = [
        "bridge.py",
        "install.py",
        "requirements.txt",
        "requirements.lock",
        "README.md",
    ];
    let browser = package.join("browser");
    if let Some(expected) = &manifest.browser_toolchain_sha256 {
        let descriptor = browser.join("toolchain.json");
        ensure!(
            !std::fs::symlink_metadata(&browser)?
                .file_type()
                .is_symlink()
                && !std::fs::symlink_metadata(&descriptor)?
                    .file_type()
                    .is_symlink()
                && descriptor.is_file()
                && digest(&descriptor)? == *expected,
            "Browser toolchain descriptor is missing or mismatched."
        );
    } else {
        ensure!(
            !browser.exists(),
            "Browser toolchain has no declared checksum."
        );
    }
    if !manifest.claude_sdk_helper.is_empty() {
        ensure!(
            manifest.claude_sdk_helper.len() == sdk_names.len(),
            "SDK helper inventory is incomplete."
        );
        for name in sdk_names {
            let relative = format!("providers/claude_agent_sdk/{name}");
            let expected = manifest
                .claude_sdk_helper
                .get(&relative)
                .context("SDK helper manifest entry is missing.")?;
            let mut target = package.to_path_buf();
            for component in Path::new(&relative).components() {
                target.push(component.as_os_str());
                ensure!(
                    !std::fs::symlink_metadata(&target)?.file_type().is_symlink(),
                    "SDK helper package must not contain symlinks."
                );
            }
            ensure!(
                target.is_file() && digest(&target)? == *expected,
                "SDK helper is missing or mismatched: {name}"
            );
        }
    } else {
        ensure!(
            !package.join("providers/claude_agent_sdk").exists(),
            "SDK helper package has no declared checksums."
        );
    }
    let mut total = 0_u64;
    for (name, expected) in &manifest.files {
        let path = Path::new(name);
        ensure!(
            !path.is_absolute() && path.components().all(|c| matches!(c, Component::Normal(_))),
            "Invalid bundle asset path."
        );
        let mut target = package.join("public");
        ensure!(
            !std::fs::symlink_metadata(&target)?.file_type().is_symlink(),
            "Public asset directory must not be a symlink."
        );
        for component in path.components() {
            target.push(component.as_os_str());
            ensure!(
                !std::fs::symlink_metadata(&target)
                    .with_context(|| format!(
                        "Bundle asset missing or unreadable: {}",
                        target.display()
                    ))?
                    .file_type()
                    .is_symlink(),
                "Bundle assets must not be symlinks."
            );
        }
        total = total.saturating_add(target.metadata()?.len());
        ensure!(total <= 1024 * 1024 * 1024, "Bundle assets exceed 1 GiB.");
        ensure!(
            target.is_file() && digest(&target)? == *expected,
            "Bundle asset missing or mismatched: {name}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bundle_requires_matching_executable_and_complete_unlinked_assets() {
        let root =
            std::env::temp_dir().join(format!("kanto-bundle-test-{:032x}", rand::random::<u128>()));
        std::fs::create_dir_all(root.join("public")).unwrap();
        let executable = root.join("kanto-daemon");
        std::fs::write(&executable, b"fixture executable").unwrap();
        let mut files = BTreeMap::new();
        for name in ["index.html", "app.js", "app.wasm", "app.css"] {
            let path = root.join("public").join(name);
            std::fs::write(&path, name).unwrap();
            files.insert(name.to_owned(), digest(&path).unwrap());
        }
        let manifest = serde_json::json!({"api_version":kanto_contracts::daemon::API_VERSION,"server_sha256":digest(&executable).unwrap(),"files":files});
        let save = |value: &serde_json::Value| {
            std::fs::write(root.join("bundle.json"), serde_json::to_vec(value).unwrap()).unwrap()
        };
        save(&manifest);
        verify(&root, &executable).unwrap();
        let mut former = manifest.clone();
        former["installed"] = serde_json::json!({"at": 1});
        former["licences_sha256"] = "former".into();
        save(&former);
        verify(&root, &executable).unwrap();
        save(&manifest);
        std::fs::write(&executable, b"wrong executable").unwrap();
        assert!(verify(&root, &executable).is_err());
        std::fs::write(&executable, b"fixture executable").unwrap();
        std::fs::remove_file(root.join("public/app.wasm")).unwrap();
        assert!(verify(&root, &executable).is_err());
        std::fs::write(root.join("public/app.wasm"), b"app.wasm").unwrap();
        std::fs::write(root.join("public/app.css"), b"wrong CSS").unwrap();
        assert!(verify(&root, &executable).is_err());
        std::fs::remove_file(root.join("public/app.css")).unwrap();
        std::os::unix::fs::symlink(&executable, root.join("public/app.css")).unwrap();
        assert!(verify(&root, &executable).is_err());
        std::fs::remove_file(root.join("public/app.css")).unwrap();
        std::fs::write(root.join("public/app.css"), b"app.css").unwrap();
        for missing in ["index.html", "app.js", "app.css", "app.wasm"] {
            let mut incomplete = manifest.clone();
            incomplete["files"].as_object_mut().unwrap().remove(missing);
            save(&incomplete);
            assert!(verify(&root, &executable).is_err());
        }
        let mut traversal = manifest.clone();
        traversal["files"]["../outside"] = "invalid".into();
        save(&traversal);
        assert!(verify(&root, &executable).is_err());
        for version in [0, 1, kanto_contracts::daemon::API_VERSION + 1] {
            let mut incompatible = manifest.clone();
            incompatible["api_version"] = version.into();
            save(&incompatible);
            assert!(
                verify(&root, &executable).is_err(),
                "bundle version {version} must not attach"
            );
        }
        save(&manifest);
        verify(&root, &executable).unwrap();
        std::fs::create_dir(root.join("browser")).unwrap();
        let descriptor = root.join("browser/toolchain.json");
        std::fs::write(&descriptor, b"{\"version\":1}").unwrap();
        assert!(
            verify(&root, &executable).is_err(),
            "Undeclared browser toolchain must be refused"
        );
        let mut with_browser = manifest.clone();
        with_browser["browser_toolchain_sha256"] = digest(&descriptor).unwrap().into();
        save(&with_browser);
        verify(&root, &executable).unwrap();
        std::fs::write(&descriptor, b"changed toolchain").unwrap();
        assert!(verify(&root, &executable).is_err());
        std::fs::remove_dir_all(root.join("browser")).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
