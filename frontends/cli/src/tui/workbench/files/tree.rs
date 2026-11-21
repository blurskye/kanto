//! Retained, bounded projection of authorized direct-child listings. Paths are
//! opaque project-relative identities; this owner never consults the local FS.
use super::*;
use std::{cell::Cell, collections::BTreeMap};

const MAX_DIRECTORIES: usize = 256;
const MAX_DEPTH: usize = 32;
const MAX_CACHED_ENTRIES: usize = MAX_SCAN_ENTRIES;

#[derive(Default)]
struct Directory {
    entries: Vec<DirectoryEntry>,
    revision: Option<DirectoryRevision>,
    next_cursor: Option<DirectoryCursor>,
    complete: bool,
    pending: Option<(u64, ListDirectory)>,
    expanded: bool,
    retry: Option<(ListDirectory, std::time::Instant)>,
    retried: bool,
}
#[derive(Clone)]
pub(super) struct Row {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub kind: Option<EntryKind>,
    pub guides: String,
}
pub(super) struct Browser {
    pub target: Option<DirectoryTarget>,
    directories: BTreeMap<String, Directory>,
    pub selected: String,
    pub focused: bool,
    pub error: Option<String>,
    pub width: u16,
    scroll: Cell<usize>,
    height: Cell<usize>,
}
impl Default for Browser {
    fn default() -> Self {
        Self {
            target: None,
            directories: BTreeMap::new(),
            selected: String::new(),
            focused: true,
            error: None,
            width: 28,
            scroll: Cell::new(0),
            height: Cell::new(1),
        }
    }
}
impl Browser {
    pub fn bind(&mut self, project: &str) {
        if self
            .target
            .as_ref()
            .is_some_and(|t| t.project_directory_id == project)
        {
            return;
        }
        self.directories.clear();
        self.directories.insert(
            String::new(),
            Directory {
                expanded: true,
                ..Default::default()
            },
        );
        self.target = Some(DirectoryTarget {
            project_directory_id: project.into(),
            path: String::new(),
        });
        self.selected.clear();
        self.error = None;
        self.scroll.set(0);
    }
    /// Revoke presentation only; unsaved buffers and unknown-save custody remain
    /// with Files and the parent workbench's original session owner.
    pub fn revoke(&mut self) {
        self.directories.clear();
        self.directories.insert(String::new(), Directory::default());
        self.selected.clear();
        self.scroll.set(0);
    }
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = vec![Row {
            path: String::new(),
            name: "/".into(),
            depth: 0,
            kind: Some(EntryKind::Directory),
            guides: String::new(),
        }];
        self.children("", 1, "", &mut rows);
        rows
    }
    fn children(&self, path: &str, depth: usize, guides: &str, rows: &mut Vec<Row>) {
        let Some(node) = self.directories.get(path).filter(|n| n.expanded) else {
            return;
        };
        // Wire order stays untouched for cursor validation. Presentation puts
        // directories first, then exact UTF-8 names, without changing identity.
        let mut entries: Vec<_> = node.entries.iter().collect();
        entries.sort_by(|a, b| {
            (a.kind != EntryKind::Directory, &a.name)
                .cmp(&(b.kind != EntryKind::Directory, &b.name))
        });
        for (index, entry) in entries.iter().enumerate() {
            let child = child_path(path, &entry.name);
            let last = index + 1 == entries.len() && node.next_cursor.is_none();
            rows.push(Row {
                path: child.clone(),
                name: entry.name.clone(),
                depth,
                kind: Some(entry.kind),
                guides: format!("{guides}{}", if last { "└─" } else { "├─" }),
            });
            if entry.kind == EntryKind::Directory {
                let guides = format!("{guides}{}", if last { "  " } else { "│ " });
                self.children(&child, depth + 1, &guides, rows);
            }
        }
        let notice = if node.next_cursor.is_some() {
            Some("m next page")
        } else if node.complete && node.entries.is_empty() {
            Some("Empty directory")
        } else {
            None
        };
        if let Some(name) = notice {
            rows.push(Row {
                path: path.into(),
                name: name.into(),
                depth,
                kind: None,
                guides: format!("{guides}└─"),
            });
        }
    }
    pub fn selected_row(&self) -> Option<Row> {
        self.rows()
            .into_iter()
            .find(|r| r.kind.is_some() && r.path == self.selected)
    }
    pub fn selected_directory(&self) -> String {
        match self.selected_row() {
            Some(row) if row.kind == Some(EntryKind::Directory) => row.path,
            _ => parent_path(&self.selected).into(),
        }
    }
    pub fn has_next_page(&self) -> bool {
        self.directories
            .get(&self.selected_directory())
            .is_some_and(|node| node.next_cursor.is_some())
    }
    pub fn expanded(&self, path: &str) -> bool {
        self.directories.get(path).is_some_and(|node| node.expanded)
    }
    pub fn navigate(&mut self, delta: isize) {
        let rows: Vec<_> = self
            .rows()
            .into_iter()
            .filter(|r| r.kind.is_some())
            .collect();
        let index = rows
            .iter()
            .position(|r| r.path == self.selected)
            .unwrap_or(0);
        let index = index
            .saturating_add_signed(delta)
            .min(rows.len().saturating_sub(1));
        if let Some(row) = rows.get(index) {
            self.selected = row.path.clone();
        }
        self.error = None;
    }
    pub fn page(&mut self, forward: bool) {
        let delta = self.height.get().max(1) as isize;
        self.navigate(if forward { delta } else { -delta });
    }
    pub fn top(&mut self) {
        self.selected.clear();
        self.scroll.set(0);
    }
    pub fn end(&mut self) {
        if let Some(row) = self.rows().into_iter().rev().find(|r| r.kind.is_some()) {
            self.selected = row.path;
        }
    }
    pub fn parent(&mut self) {
        let path = self.selected.clone();
        if self.expanded(&path) {
            self.collapse(&path);
        } else {
            self.selected = parent_path(&path).into();
        }
    }
    pub fn collapse(&mut self, path: &str) {
        for (key, node) in &mut self.directories {
            if key == path || descendant(key, path) {
                node.pending = None;
                node.retry = None;
            }
        }
        if let Some(node) = self.directories.get_mut(path) {
            node.expanded = false;
        }
        if descendant(&self.selected, path) {
            self.selected = path.into();
        }
    }
    /// Expanding a loaded node is entirely local. Only the explicitly opened
    /// directory may issue a request; descendants never recursively preload.
    pub fn expand(&mut self, path: &str) -> bool {
        if self.ancestor_refreshing(path) {
            return false;
        }
        if !self.directories.contains_key(path) {
            if self.directories.len() >= MAX_DIRECTORIES || path.split('/').count() > MAX_DEPTH {
                return false;
            }
            self.directories.insert(path.into(), Directory::default());
        }
        let node = self.directories.get_mut(path).expect("directory inserted");
        node.expanded = true;
        node.revision.is_none() && node.pending.is_none()
    }
    pub fn first_child(&mut self, path: &str) {
        if let Some(row) = self
            .rows()
            .into_iter()
            .find(|r| r.kind.is_some() && r.path != path && parent_path(&r.path) == path)
        {
            self.selected = row.path;
        }
    }
    fn ancestor_refreshing(&self, path: &str) -> bool {
        self.directories.iter().any(|(parent, node)| {
            descendant(path, parent)
                && node
                    .pending
                    .as_ref()
                    .is_some_and(|(_, request)| request.cursor.is_none())
        })
    }
    pub fn begin(
        &mut self,
        id: u64,
        project: String,
        path: String,
        more: bool,
    ) -> Option<FileRequest> {
        let target = DirectoryTarget {
            project_directory_id: project,
            path: path.clone(),
        };
        if !target.valid() {
            return None;
        }
        self.bind(&target.project_directory_id);
        if self.ancestor_refreshing(&path) {
            return None;
        }
        // Requests must originate from a current directory row, not arbitrary
        // string concatenation or a stale selected name.
        if !self
            .rows()
            .iter()
            .any(|r| r.path == path && r.kind == Some(EntryKind::Directory))
        {
            return None;
        }
        if !self.directories.contains_key(&path) && !self.expand(&path) {
            return None;
        }
        let node = self.directories.get(&path)?;
        let cursor = if more {
            if node.pending.is_some() {
                return None;
            }
            Some(node.next_cursor.clone()?)
        } else {
            None
        };
        let request = ListDirectory {
            target,
            cursor,
            limit: MAX_PAGE_ENTRIES,
        };
        if !request.valid() {
            return None;
        }
        if !more {
            // Cancel descendant requests, not the authorized rows they already published.
            for (child, node) in &mut self.directories {
                if descendant(child, &path) {
                    node.pending = None;
                    node.retry = None;
                }
            }
        }
        let node = self.directories.get_mut(&path)?;
        node.expanded = true;
        node.pending = Some((id, request.clone()));
        node.retry = None;
        node.retried = false;
        self.error = None;
        Some(FileRequest::List { id, request })
    }
    pub fn retry(&mut self, id: u64) -> Option<FileRequest> {
        let now = std::time::Instant::now();
        let node = self.directories.values_mut().find(|node| {
            node.expanded
                && node.pending.is_none()
                && node.retry.as_ref().is_some_and(|(_, time)| now >= *time)
        })?;
        let (request, _) = node.retry.take()?;
        node.retried = true;
        node.pending = Some((id, request.clone()));
        Some(FileRequest::List { id, request })
    }
    pub fn apply(
        &mut self,
        id: u64,
        request: ListDirectory,
        result: Result<DirectoryListing, ClientError>,
    ) -> Result<(), ClientError> {
        let path = &request.target.path;
        if self
            .target
            .as_ref()
            .is_none_or(|t| t.project_directory_id != request.target.project_directory_id)
            || self
                .directories
                .get(path)
                .is_none_or(|n| n.pending.as_ref() != Some(&(id, request.clone())))
        {
            return Err(ClientError::StaleContext);
        }
        self.directories
            .get_mut(path)
            .expect("matched node")
            .pending = None;
        self.error = None;
        if matches!(
            &result,
            Err(ClientError::Unauthorized | ClientError::Forbidden)
        ) {
            self.revoke();
            return Ok(());
        }
        match result {
            Ok(DirectoryListing::StaleCursor) => {
                if request.cursor.is_some() {
                    let node = self.directories.get_mut(path).expect("matched node");
                    node.next_cursor = None;
                    node.retry = Some((
                        ListDirectory {
                            cursor: None,
                            ..request.clone()
                        },
                        std::time::Instant::now(),
                    ));
                }
            }
            Ok(DirectoryListing::Page(page)) => {
                let node = self.directories.get(path).expect("matched node");
                let invalid = validate_listing(&DirectoryListing::Page(page.clone()), &request)
                    .is_err()
                    || request.cursor.is_some()
                        && (node.revision.as_ref() != Some(&page.revision)
                            || node.entries.last().is_some_and(|e| {
                                page.entries.first().is_some_and(|n| n.name <= e.name)
                            }));
                if invalid {
                    return Err(ClientError::InvalidResponse);
                }
                let count: usize = self.directories.values().map(|n| n.entries.len()).sum();
                let replaced = if request.cursor.is_none() {
                    node.entries.len()
                } else {
                    0
                };
                if count - replaced + page.entries.len() > MAX_CACHED_ENTRIES {
                    return Ok(());
                }
                if request.cursor.is_none() {
                    self.directories.retain(|key, _| {
                        !descendant(key, path)
                            || page.entries.iter().any(|entry| {
                                let child = child_path(path, &entry.name);
                                entry.kind == EntryKind::Directory
                                    && (key == &child || descendant(key, &child))
                            })
                    });
                }
                let node = self.directories.get_mut(path).expect("matched node");
                if request.cursor.is_none() {
                    node.entries = page.entries;
                } else {
                    node.entries.extend(page.entries);
                }
                node.revision = Some(page.revision);
                node.complete = page.next_cursor.is_none()
                    && !page.scan_truncated
                    && page.skipped_non_utf8 == 0
                    && page.skipped_unsafe_names == 0;
                node.next_cursor = page.next_cursor;
            }
            Err(_) => {
                let node = self.directories.get_mut(path).expect("matched node");
                if !node.retried {
                    node.retry = Some((
                        request,
                        std::time::Instant::now() + std::time::Duration::from_millis(200),
                    ));
                }
            }
        }
        self.repair_selection();
        Ok(())
    }
    fn repair_selection(&mut self) {
        let rows = self.rows();
        while !rows
            .iter()
            .any(|r| r.kind.is_some() && r.path == self.selected)
        {
            if self.selected.is_empty() {
                break;
            }
            self.selected = parent_path(&self.selected).into();
        }
    }
    pub fn viewport_top(&self, rows: &[Row], height: usize) -> usize {
        self.height.set(height.max(1));
        let selected = rows
            .iter()
            .position(|r| r.kind.is_some() && r.path == self.selected)
            .unwrap_or(0);
        let mut top = self.scroll.get().min(rows.len().saturating_sub(height));
        if selected < top {
            top = selected;
        } else if selected >= top.saturating_add(height) {
            top = selected.saturating_sub(height.saturating_sub(1));
        }
        self.scroll.set(top);
        top
    }
}
fn descendant(path: &str, parent: &str) -> bool {
    path != parent
        && (parent.is_empty()
            || path
                .strip_prefix(parent)
                .is_some_and(|suffix| suffix.starts_with('/')))
}
fn parent_path(path: &str) -> &str {
    path.rsplit_once('/')
        .map(|(parent, _)| parent)
        .unwrap_or("")
}
fn child_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.into()
    } else {
        format!("{parent}/{name}")
    }
}
