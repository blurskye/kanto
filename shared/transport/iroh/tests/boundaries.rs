//! Leaf-graph guard: the shared Iroh transport carries framing and identity
//! mechanics for both host and remote graphs. It must not pull backend ingress,
//! runtime, daemon or SQL implementations into browser/native/Android builds.

#[test]
fn manifest_has_no_backend_implementation_dependencies() {
    let manifest = include_str!("../Cargo.toml");
    for forbidden in [
        "kanto-api",
        "kanto-runtime",
        "kanto-daemon",
        "kanto-client",
        "kanto-frontend-shared",
        "dioxus",
        "sqlx",
        "rusqlite",
    ] {
        assert!(
            !manifest.lines().any(|line| {
                let line = line.trim();
                !line.starts_with('#') && line.starts_with(forbidden)
            }),
            "kanto-iroh-transport must not depend on {forbidden}"
        );
    }
}

#[test]
fn leaf_sources_do_not_import_backend_owners() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("transport source directory") {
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
    assert!(!files.is_empty(), "transport sources must exist");
    for file in files {
        let source = std::fs::read_to_string(&file).expect("transport source");
        for forbidden in [
            "kanto_api",
            "kanto_runtime",
            "kanto_daemon",
            "kanto_client",
            "sqlx::",
            "rusqlite::",
        ] {
            assert!(
                !source.contains(forbidden),
                "{} must not reference backend implementation ({forbidden})",
                file.display()
            );
        }
    }
}
