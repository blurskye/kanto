//! R4 boundary guard: the frontend client owns outgoing connections. It must
//! not depend on backend ingress, runtime or database implementations.

#[test]
fn manifest_has_no_backend_dependencies() {
    let manifest = include_str!("../Cargo.toml");
    for forbidden in ["kanto-api", "kanto-runtime", "sqlx", "rusqlite"] {
        assert!(
            !manifest.lines().any(|line| {
                let line = line.trim();
                !line.starts_with('#') && line.starts_with(forbidden)
            }),
            "kanto-client manifest must not depend on {forbidden}"
        );
    }
}

#[test]
fn production_sources_do_not_import_backend_owners() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("client source directory") {
            let path = entry.expect("source entry").path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                out.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    assert!(!files.is_empty(), "client sources must exist");
    for file in files {
        let source = std::fs::read_to_string(&file).expect("client source");
        for forbidden in ["kanto_api", "kanto_runtime", "sqlx::", "rusqlite::"] {
            assert!(
                !source.contains(forbidden),
                "{} must not reference backend implementation ({forbidden})",
                file.display()
            );
        }
    }
}

#[test]
fn endpoint_identity_custody_stays_in_the_shared_leaf_owners() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/machines_client.rs"),
    )
    .expect("machines client source");
    for duplicated in [
        "fn load_or_create_secret",
        "fn write_private",
        "fn random_id",
        "fn unix_timestamp",
    ] {
        assert!(
            !source.contains(duplicated),
            "endpoint custody must use the shared owners, not a client-local {duplicated}"
        );
    }
}
