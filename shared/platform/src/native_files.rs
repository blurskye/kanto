//! Explicit frontend-selected file custody. No daemon path or project authority.
use kanto_contracts::attachments::ATTACHMENT_CHUNK_BYTES;
use std::{fs::File, path::Path};
pub struct SelectedFile {
    file: File,
    pub name: String,
    pub size: u64,
    modified: std::time::SystemTime,
}
impl SelectedFile {
    pub fn capture(path: &Path) -> anyhow::Result<Self> {
        #[cfg(unix)]
        let file = File::from(rustix::fs::open(
            path,
            rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )?);
        #[cfg(not(unix))]
        let file = File::open(path)?;
        let meta = file.metadata()?;
        anyhow::ensure!(meta.is_file(), "Select a regular file.");
        Ok(Self {
            file,
            size: meta.len(),
            modified: meta.modified()?,
            name: path
                .file_name()
                .ok_or_else(|| anyhow::anyhow!("Select a file."))?
                .to_string_lossy()
                .into_owned(),
        })
    }
    /// Independent descriptor custody for a local thumbnail decoder. Upload
    /// reads are positional and never share its mutable stream position.
    pub fn duplicate(&self) -> anyhow::Result<File> {
        Ok(self.file.try_clone()?)
    }
    pub fn read_chunk(&self, offset: u64) -> anyhow::Result<Vec<u8>> {
        use std::os::unix::fs::FileExt;
        anyhow::ensure!(offset <= self.size, "Selected file changed.");
        self.check_unchanged()?;
        let mut bytes = vec![0; (self.size - offset).min(ATTACHMENT_CHUNK_BYTES as u64) as usize];
        self.file.read_exact_at(&mut bytes, offset)?;
        self.check_unchanged()?;
        Ok(bytes)
    }
    fn check_unchanged(&self) -> anyhow::Result<()> {
        let metadata = self.file.metadata()?;
        anyhow::ensure!(
            metadata.len() == self.size && metadata.modified()? == self.modified,
            "Selected file changed. Select it again before uploading."
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    #[test]
    fn equal_length_edits_are_rejected_between_chunks_and_at_completion() {
        let path = std::env::temp_dir().join(format!("kanto-selected-edit-{}", std::process::id()));
        std::fs::write(&path, vec![b'a'; ATTACHMENT_CHUNK_BYTES * 2]).unwrap();
        let selected = SelectedFile::capture(&path).unwrap();
        assert_eq!(
            selected.read_chunk(0).unwrap(),
            vec![b'a'; ATTACHMENT_CHUNK_BYTES]
        );
        let mut writer = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        writer
            .write_all(&vec![b'b'; ATTACHMENT_CHUNK_BYTES * 2])
            .unwrap();
        writer
            .set_modified(selected.modified + std::time::Duration::from_secs(1))
            .unwrap();
        assert!(selected.read_chunk(ATTACHMENT_CHUNK_BYTES as u64).is_err());
        assert!(selected.read_chunk(selected.size).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn selected_descriptor_streams_large_files_without_reopening_paths() {
        let root = std::env::temp_dir().join(format!(
            "kanto-selected-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("large.bin");
        let block = (0..ATTACHMENT_CHUNK_BYTES)
            .map(|i| (i % 251) as u8)
            .collect::<Vec<_>>();
        let mut output = File::create(&path).unwrap();
        for _ in 0..128 {
            output.write_all(&block).unwrap();
        }
        output.write_all(b"trailer").unwrap();
        drop(output);
        let selected = SelectedFile::capture(&path).unwrap();
        assert!(selected.size > 25 * 1024 * 1024);
        let mut preview = selected.duplicate().unwrap();
        let mut header = [0u8; 4];
        preview.read_exact(&mut header).unwrap();
        assert_eq!(header, block[..4]);
        let original = root.join("original.bin");
        std::fs::rename(&path, &original).unwrap();
        let outside = root.join("other.bin");
        std::fs::write(&outside, b"not selected").unwrap();
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        for part in 0..128 {
            assert_eq!(
                selected
                    .read_chunk((part * ATTACHMENT_CHUNK_BYTES) as u64)
                    .unwrap(),
                block
            );
        }
        assert_eq!(
            selected
                .read_chunk((128 * ATTACHMENT_CHUNK_BYTES) as u64)
                .unwrap(),
            b"trailer"
        );
        assert!(selected.read_chunk(selected.size).unwrap().is_empty());
        assert!(selected.read_chunk(selected.size + 1).is_err());
        let empty = root.join("empty.txt");
        std::fs::write(&empty, []).unwrap();
        let captured = SelectedFile::capture(&empty).unwrap();
        assert!(captured.read_chunk(0).unwrap().is_empty());
        std::fs::write(&empty, b"grew").unwrap();
        assert!(captured.read_chunk(0).is_err());
        drop((captured, selected, preview));
        std::fs::remove_dir_all(root).unwrap();
    }
}
