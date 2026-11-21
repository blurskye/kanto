//! Owned disposable installation directories for API tests.
use std::path::{Path, PathBuf};

pub(crate) struct TestDirectory(PathBuf);
impl TestDirectory {
    pub(crate) fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!("{prefix}-{:032x}", rand::random::<u128>()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl std::ops::Deref for TestDirectory {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}
impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn removes_unique_directories_on_drop_and_unwind() {
    let first = TestDirectory::new("kanto-api-cleanup");
    let second = TestDirectory::new("kanto-api-cleanup");
    assert_ne!(first.0, second.0);
    let path = first.0.clone();
    drop(first);
    assert!(!path.exists());
    let path = second.0.clone();
    let _ = std::panic::catch_unwind(move || {
        let _directory = second;
        panic!("fixture assertion");
    });
    assert!(!path.exists());
}
