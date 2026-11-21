use super::Directory;
use anyhow::{ensure, Context, Result};
use globset::{GlobBuilder, GlobMatcher};
use regex::RegexBuilder;
use rustix::fs::{self, FileType, Mode, OFlags};
use std::{
    ffi::{CString, OsStr},
    fs::File,
    io::Read,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

const MAX_WALK_FILES: usize = 20_000;
const SEARCH_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);
const MAX_SEARCH_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SEARCH_FILE_BYTES: u64 = 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_WALK_DEPTH: usize = 64;

impl Directory {
    pub fn find_files(
        &self,
        request: &kanto_contracts::tools::project::FindFiles,
    ) -> Result<String> {
        ensure!(
            !request.pattern.is_empty() && request.pattern.len() <= 1024,
            "pattern must be 1–1024 bytes."
        );
        ensure!(
            (1..=2000).contains(&request.max_results),
            "max_results must be 1–2000."
        );
        let matcher = glob(&request.pattern)?;
        let (root, base) = self.search_root(&request.path)?;
        let mut seen = 0;
        let deadline = std::time::Instant::now() + SEARCH_DEADLINE;
        let mut output_bytes = 0;
        let mut matches = Vec::new();
        let mut visit = |path: &Path, file: Option<&File>| {
            if let Some(file) = file {
                self.guard_file(file)?;
            }
            if glob_matches(&matcher, relative_to_base(path, &base)) {
                let mut path = path.to_string_lossy().into_owned();
                if file.is_none() {
                    path.push('/');
                }
                if output_bytes + path.len() + 1 > MAX_OUTPUT_BYTES {
                    return Ok(true);
                }
                output_bytes += path.len() + 1;
                matches.push(path);
            }
            Ok(matches.len() >= request.max_results as usize)
        };
        let depth = request.max_depth.map_or(MAX_WALK_DEPTH, |depth| {
            (depth as usize).clamp(1, MAX_WALK_DEPTH)
        });
        let stopped = match root {
            SearchRoot::Directory(dir) => walk_files(
                self, &dir, &base, 0, depth, true, &mut seen, deadline, &mut visit,
            )?,
            SearchRoot::File(file) => {
                seen = 1;
                visit(&base, Some(&file))?
            }
        };
        let mut output = if matches.is_empty() {
            format!(
                "No files matched {:?} under {}.",
                request.pattern, request.path
            )
        } else {
            matches.join("\n")
        };
        if stopped || seen >= MAX_WALK_FILES {
            output.push_str("\n[Search incomplete; unsafe/non-UTF-8 names, unreadable entries or scan limits may omit results. Narrow path or pattern.]");
        }
        Ok(output)
    }

    pub fn search_files(
        &self,
        request: &kanto_contracts::tools::project::SearchFiles,
    ) -> Result<String> {
        ensure!(
            !request.pattern.is_empty() && request.pattern.len() <= 1024,
            "pattern must be 1–1024 bytes."
        );
        ensure!(
            (1..=1000).contains(&request.max_results),
            "max_results must be 1–1000."
        );
        ensure!(
            request
                .include
                .as_ref()
                .is_none_or(|pattern| pattern.len() <= 1024),
            "include must not exceed 1024 bytes."
        );
        let expression = RegexBuilder::new(&request.pattern)
            .case_insensitive(request.case_insensitive)
            .size_limit(1024 * 1024)
            .build()
            .context("Invalid search regex")?;
        let include = request.include.as_deref().map(glob).transpose()?;
        let (root, base) = self.search_root(&request.path)?;
        let mut seen = 0;
        let deadline = std::time::Instant::now() + SEARCH_DEADLINE;
        let explicit_file = matches!(&root, SearchRoot::File(_));
        let mut skipped_large = false;
        let mut scanned = 0_u64;
        let mut output_bytes = 0;
        let mut matches = Vec::new();
        let mut visit = |path: &Path, file: Option<&File>| {
            let Some(file) = file else {
                return Ok(false);
            };
            self.guard_file(file)?;
            let relative = relative_to_base(path, &base);
            if include
                .as_ref()
                .is_some_and(|matcher| !glob_matches(matcher, relative))
            {
                return Ok(false);
            }
            let bytes = file.metadata()?.len();
            if bytes > MAX_SEARCH_FILE_BYTES {
                ensure!(!explicit_file, "File exceeds the 1 MiB search limit. Search a smaller file or use file_read pages.");
                skipped_large = true;
                return Ok(false);
            }
            if scanned.saturating_add(bytes) > MAX_SEARCH_BYTES {
                return Ok(true);
            }
            scanned += bytes;
            let mut content = Vec::with_capacity(bytes as usize);
            file.try_clone()?.take(bytes).read_to_end(&mut content)?;
            if content.contains(&0) {
                return Ok(false);
            }
            let Ok(content) = std::str::from_utf8(&content) else {
                return Ok(false);
            };
            for (index, line) in content.lines().enumerate() {
                if expression.is_match(line) {
                    let excerpt = line.chars().take(500).collect::<String>();
                    let matched = format!("{}:{}:{excerpt}", path.display(), index + 1);
                    if output_bytes + matched.len() + 1 > MAX_OUTPUT_BYTES {
                        return Ok(true);
                    }
                    output_bytes += matched.len() + 1;
                    matches.push(matched);
                    if matches.len() >= request.max_results as usize {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        };
        let stopped = match root {
            SearchRoot::Directory(dir) => walk_files(
                self,
                &dir,
                &base,
                0,
                MAX_WALK_DEPTH,
                false,
                &mut seen,
                deadline,
                &mut visit,
            )?,
            SearchRoot::File(file) => {
                seen = 1;
                visit(&base, Some(&file))?
            }
        };
        let mut output = if matches.is_empty() {
            format!(
                "No matches for {:?} under {}.",
                request.pattern, request.path
            )
        } else {
            matches.join("\n")
        };
        if skipped_large {
            output.push_str("\n[Search incomplete: files exceeding the 1 MiB search limit were skipped. Use file_read pages to inspect them.]");
        }
        if stopped || seen >= MAX_WALK_FILES || scanned >= MAX_SEARCH_BYTES {
            output.push_str(
                "\n[Search incomplete; unsafe/non-UTF-8 names, unreadable entries or scan limits may omit results. Narrow path, include, or pattern.]",
            );
        }
        Ok(output)
    }

    fn search_root(&self, path: &str) -> Result<(SearchRoot, PathBuf)> {
        let parts = Self::parts(path)?;
        let base = parts.iter().collect::<PathBuf>();
        match self.directory(&parts, false) {
            Ok(dir) => Ok((SearchRoot::Directory(dir), base)),
            Err(error)
                if error.downcast_ref::<rustix::io::Errno>()
                    == Some(&rustix::io::Errno::NOTDIR) =>
            {
                let (name, parents) = parts.split_last().context("Choose a file or directory.")?;
                let dir = self.directory(parents, false)?;
                Ok((SearchRoot::File(self.open_read_at(&dir, name)?), base))
            }
            Err(error) => Err(error),
        }
    }
}

enum SearchRoot {
    Directory(File),
    File(File),
}

fn relative_to_base<'a>(path: &'a Path, base: &Path) -> &'a Path {
    path.strip_prefix(base)
        .ok()
        .filter(|relative| !relative.as_os_str().is_empty())
        .unwrap_or(path)
}

fn glob_matches(matcher: &GlobMatcher, path: &Path) -> bool {
    matcher.is_match(path) || path.file_name().is_some_and(|name| matcher.is_match(name))
}

fn glob(pattern: &str) -> Result<GlobMatcher> {
    Ok(GlobBuilder::new(pattern)
        .literal_separator(true)
        .build()
        .context("Invalid glob pattern")?
        .compile_matcher())
}

fn entries(
    directory: &Directory,
    dir: &File,
    seen: &mut usize,
    deadline: std::time::Instant,
) -> Result<Vec<(CString, FileType)>> {
    directory.guard_directory(dir)?;
    let mut entries = Vec::new();
    for entry in fs::Dir::read_from(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if name.to_bytes() == b"." || name.to_bytes() == b".." {
            continue;
        }
        ensure!(
            std::time::Instant::now() < deadline,
            "Project search deadline exceeded; narrow the search path."
        );
        ensure!(
            *seen < MAX_WALK_FILES,
            "Project search entry limit reached; narrow the search path."
        );
        *seen += 1;
        directory.guard_entry(dir, OsStr::from_bytes(name.to_bytes()))?;
        let kind = if entry.file_type() == FileType::Unknown {
            FileType::from_raw_mode(fs::statat(dir, name, fs::AtFlags::SYMLINK_NOFOLLOW)?.st_mode)
        } else {
            entry.file_type()
        };
        entries.push((name.to_owned(), kind));
    }
    entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_searches_report_byte_cutoffs_and_explicit_oversize() {
        let root =
            std::env::temp_dir().join(format!("kanto-search-empty-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let directory = Directory::at(&root).unwrap();
        let request = kanto_contracts::tools::project::SearchFiles {
            path: ".".into(),
            pattern: "needle".into(),
            include: None,
            case_insensitive: false,
            max_results: 100,
        };
        for i in 0..33 {
            std::fs::write(
                root.join(format!("{i:02}.txt")),
                vec![b'x'; MAX_SEARCH_FILE_BYTES as usize],
            )
            .unwrap();
        }
        std::fs::write(root.join("99.txt"), b"needle").unwrap();
        let result = directory.search_files(&request).unwrap();
        assert!(
            result.contains("No matches") && result.contains("Search incomplete"),
            "{result}"
        );
        std::fs::write(
            root.join("big.txt"),
            vec![b'x'; MAX_SEARCH_FILE_BYTES as usize + 1],
        )
        .unwrap();
        let error = directory
            .search_files(&kanto_contracts::tools::project::SearchFiles {
                path: "big.txt".into(),
                ..request.clone()
            })
            .unwrap_err();
        assert!(error.to_string().contains("1 MiB search limit"));
        let result = directory
            .search_files(&kanto_contracts::tools::project::SearchFiles {
                include: Some("big.txt".into()),
                ..request
            })
            .unwrap();
        assert!(result.contains("Search incomplete"), "{result}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unrepresentable_names_never_alias_actionable_paths() {
        use std::os::unix::ffi::OsStringExt;
        let root =
            std::env::temp_dir().join(format!("kanto-search-names-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        if let Err(error) = std::fs::write(
            root.join(std::ffi::OsString::from_vec(b"bad\xff.rs".to_vec())),
            "invalid needle",
        ) {
            // Some mounted builder filesystems reject raw byte names outright.
            assert_eq!(error.raw_os_error(), Some(84), "{error}");
            std::fs::remove_dir_all(root).unwrap();
            eprintln!("Filesystem rejects non-UTF-8 names; collision scenario unavailable.");
            return;
        }
        std::fs::write(root.join("bad�.rs"), "valid haystack").unwrap();
        let directory = Directory::at(&root).unwrap();
        let request = kanto_contracts::tools::project::SearchFiles {
            path: ".".into(),
            pattern: "needle".into(),
            include: None,
            max_results: 10,
            case_insensitive: false,
        };
        let output = directory.search_files(&request).unwrap();
        assert!(
            output.contains("Search incomplete") && output.contains("non-UTF-8"),
            "{output}"
        );
        assert!(!output.contains("bad�.rs:"), "{output}");
        let output = directory
            .search_files(&kanto_contracts::tools::project::SearchFiles {
                pattern: "haystack".into(),
                ..request
            })
            .unwrap();
        assert!(output.contains("bad�.rs:1:valid haystack"), "{output}");
        let output = directory
            .find_files(&kanto_contracts::tools::project::FindFiles {
                path: ".".into(),
                pattern: "*".into(),
                max_results: 10,
                max_depth: None,
            })
            .unwrap();
        assert_eq!(output.matches("bad�.rs").count(), 1, "{output}");
        assert!(output.contains("Search incomplete"));
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        let output = directory
            .find_files(&kanto_contracts::tools::project::FindFiles {
                path: ".".into(),
                pattern: "missing".into(),
                max_results: 1,
                max_depth: Some(1),
            })
            .unwrap();
        assert!(output.contains("Search incomplete"), "{output}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn enumeration_bounds_wide_directories_and_directory_only_trees() {
        let root =
            std::env::temp_dir().join(format!("kanto-search-budget-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("a/b/c")).unwrap();
        std::fs::create_dir(root.join("d")).unwrap();
        std::fs::create_dir(root.join("e")).unwrap();
        let directory = Directory::at(&root).unwrap();
        let deadline = std::time::Instant::now() + SEARCH_DEADLINE;
        let mut seen = MAX_WALK_FILES - 2;
        assert!(entries(&directory, &directory.0, &mut seen, deadline)
            .unwrap_err()
            .to_string()
            .contains("entry limit"));
        assert_eq!(seen, MAX_WALK_FILES);
        let mut seen = MAX_WALK_FILES - 4;
        assert!(walk_files(
            &directory,
            &directory.0,
            Path::new(""),
            0,
            MAX_WALK_DEPTH,
            false,
            &mut seen,
            deadline,
            &mut |_, _| Ok(false)
        )
        .unwrap_err()
        .to_string()
        .contains("entry limit"));
        assert_eq!(seen, MAX_WALK_FILES);
        let mut seen = 0;
        assert!(entries(
            &directory,
            &directory.0,
            &mut seen,
            std::time::Instant::now()
        )
        .unwrap_err()
        .to_string()
        .contains("deadline"));
        assert_eq!(seen, 0);
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// Visits files, and directories too (with no file handle) when `dirs` is set.
/// `limit` is how many directory levels may be entered: 1 lists only the
/// entries directly under `dir`.
#[allow(clippy::too_many_arguments)]
fn walk_files(
    directory: &Directory,
    dir: &File,
    base: &Path,
    depth: usize,
    limit: usize,
    dirs: bool,
    seen: &mut usize,
    deadline: std::time::Instant,
    visit: &mut impl FnMut(&Path, Option<&File>) -> Result<bool>,
) -> Result<bool> {
    if depth >= MAX_WALK_DEPTH {
        return Ok(true);
    }
    let mut incomplete = false;
    for (name, kind) in entries(directory, dir, seen, deadline)? {
        ensure!(
            std::time::Instant::now() < deadline,
            "Project search deadline exceeded; narrow the search path."
        );
        let Ok(display) = name.to_str() else {
            incomplete = true;
            continue;
        };
        let path = base.join(display);
        if !kanto_contracts::projects::file_tree::valid_name(display)
            || Directory::parts(path.to_str().unwrap()).is_err()
        {
            incomplete = true;
            continue;
        }
        if kind == FileType::Directory {
            if matches!(
                display,
                ".git" | ".venv" | "node_modules" | "target" | "__pycache__" | ".cache" | ".next"
            ) {
                continue;
            }
            if dirs && visit(&path, None)? {
                return Ok(true);
            }
            if depth + 1 >= limit {
                incomplete = true;
                continue;
            }
            let Ok(child) = fs::openat(
                dir,
                name.as_c_str(),
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            ) else {
                incomplete = true;
                continue;
            };
            if walk_files(
                directory,
                &File::from(child),
                &path,
                depth + 1,
                limit,
                dirs,
                seen,
                deadline,
                visit,
            )? {
                return Ok(true);
            }
        } else if kind == FileType::RegularFile {
            let file = match directory.open_read_at(dir, OsStr::from_bytes(name.as_bytes())) {
                Ok(file) => file,
                Err(error) if directory.1.is_none() => {
                    let _ = error;
                    incomplete = true;
                    continue;
                }
                Err(error) => return Err(error),
            };
            if visit(&path, Some(&file))? {
                return Ok(true);
            }
        }
    }
    Ok(incomplete)
}
