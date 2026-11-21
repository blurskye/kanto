//! Go to file searches the runtime's file listings, never the frontend filesystem.
use super::explorer::retry_read;
use crate::{
    composer::input::{InputEvent, TextInput},
    icons, net,
    session::Session,
    single_line::SingleLine,
    theme::{px, Theme},
};
use gpui::{
    div, prelude::*, ClickEvent, Context, Entity, EventEmitter, Focusable, IntoElement,
    KeyDownEvent, Render, Task, Window,
};
use kanto_client::project_files::ProjectFilesConnection;
use kanto_contracts::projects::file_tree::{
    DirectoryListing, DirectoryTarget, EntryKind, ListDirectory, MAX_PAGE_ENTRIES, MAX_SCAN_ENTRIES,
};

use std::collections::BTreeSet;

pub enum QuickFileEvent {
    Open(String),
    Close,
}
pub struct QuickFile {
    input: Entity<TextInput>,
    results: FileResults,
    complete: bool,
    focus: bool,
    _scan: Task<()>,
}
impl EventEmitter<QuickFileEvent> for QuickFile {}
impl QuickFile {
    pub fn new(session: Session, project: String, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(cx, "Go to file…", false, false));
        cx.subscribe(&input, |this: &mut Self, _, event, cx| match event {
            InputEvent::Changed => {
                this.results.cursor = 0;
                cx.notify();
            }
            InputEvent::Submit => this.pick(cx),
            _ => {}
        })
        .detach();
        let (sender, mut pages) = tokio::sync::mpsc::channel(1);
        let scan = net::spawn(cx, async move {
            let mut directories = vec![String::new()];
            let mut seen = BTreeSet::new();
            let mut scanned = 0;
            let mut complete = true;
            while let Some(dir) = directories.pop() {
                if !seen.insert(dir.clone()) {
                    continue;
                }
                let target = DirectoryTarget {
                    project_directory_id: project.clone(),
                    path: dir.clone(),
                };
                let mut cursor = None;
                let mut restarted = false;
                loop {
                    let request = ListDirectory {
                        target: target.clone(),
                        cursor,
                        limit: MAX_PAGE_ENTRIES,
                    };
                    let page =
                        match retry_read(|| session.connection.list_directory(request.clone()))
                            .await
                        {
                            Ok(DirectoryListing::Page(page)) => page,
                            Ok(DirectoryListing::StaleCursor)
                                if request.cursor.is_some() && !restarted =>
                            {
                                complete = false;
                                restarted = true;
                                cursor = None;
                                continue;
                            }
                            _ => {
                                complete = false;
                                break;
                            }
                        };
                    complete &= !page.scan_truncated;
                    let mut files = Vec::new();
                    for entry in page.entries.into_iter().take(MAX_SCAN_ENTRIES - scanned) {
                        scanned += 1;
                        if entry.name == ".git" {
                            continue;
                        }
                        let path = if dir.is_empty() {
                            entry.name
                        } else {
                            format!("{dir}/{}", entry.name)
                        };
                        match entry.kind {
                            EntryKind::Directory => directories.push(path),
                            EntryKind::File => files.push(path),
                            _ => {}
                        }
                    }
                    if !files.is_empty() && sender.send(files).await.is_err() {
                        return false;
                    }
                    if scanned == MAX_SCAN_ENTRIES {
                        return false;
                    }
                    cursor = page.next_cursor;
                    if cursor.is_none() {
                        break;
                    }
                }
            }
            complete
        });
        let scan = cx.spawn(async move |this, cx| {
            while let Some(files) = pages.recv().await {
                if this
                    .update(cx, |this, cx| {
                        this.results.add(files, this.input.read(cx).text());
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let complete = scan.await;
            this.update(cx, |this, cx| {
                this.complete = complete;
                cx.notify();
            })
            .ok();
        });
        Self {
            input,
            results: FileResults::default(),
            complete: false,
            focus: true,
            _scan: scan,
        }
    }
    fn matches(&self, cx: &Context<Self>) -> Vec<&String> {
        self.results.matches(self.input.read(cx).text())
    }
    fn pick(&self, cx: &mut Context<Self>) {
        if let Some(path) = self.matches(cx).get(self.results.cursor) {
            cx.emit(QuickFileEvent::Open((*path).clone()));
        }
    }
}
#[derive(Default)]
struct FileResults {
    paths: BTreeSet<String>,
    cursor: usize,
}

impl FileResults {
    fn add(&mut self, paths: Vec<String>, query: &str) {
        let selected = self.matches(query).get(self.cursor).map(|p| (*p).clone());
        self.paths.extend(paths);
        let matches = self.matches(query);
        self.cursor = selected
            .and_then(|selected| matches.iter().position(|path| **path == selected))
            .unwrap_or_else(|| self.cursor.min(matches.len().saturating_sub(1)));
    }

    fn matches(&self, query: &str) -> Vec<&String> {
        let query = query.trim().to_lowercase();
        self.paths
            .iter()
            .filter(|path| path.to_lowercase().contains(&query))
            .take(80)
            .collect()
    }
}
impl Render for QuickFile {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if self.focus {
            self.focus = false;
            window.focus(&self.input.focus_handle(cx));
        }
        let mut list = div()
            .id("quick-file-results")
            .max_h(px(320.))
            .overflow_y_scroll()
            .py(px(4.));
        for (index, path) in self.matches(cx).into_iter().enumerate() {
            let path = path.clone();
            list = list.child(
                div()
                    .id(("quick-file", index))
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .when(self.results.cursor == index, |s| s.bg(theme.selected))
                    .hover(move |s| s.bg(theme.hover))
                    .child(icons::icon(icons::FILE, px(14.), theme.secondary))
                    .child(div().min_w_0().single_line().child(path.clone()))
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(QuickFileEvent::Open(path.clone()))
                    })),
            );
        }
        if self.complete && self.matches(cx).is_empty() {
            list = list.child(
                div()
                    .p(px(12.))
                    .text_color(theme.muted)
                    .child("No matching files."),
            );
        }
        div()
            .id("quick-file")
            .w_full()
            .flex()
            .flex_col()
            .rounded(px(10.))
            .border_1()
            .border_color(theme.line)
            .bg(theme.raised)
            .overflow_hidden()
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => cx.emit(QuickFileEvent::Close),
                    "up" => this.results.cursor = this.results.cursor.saturating_sub(1),
                    "down" => {
                        this.results.cursor =
                            (this.results.cursor + 1).min(this.matches(cx).len().saturating_sub(1))
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .h(px(38.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.line)
                    .child(self.input.clone()),
            )
            .child(list)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_matches_the_path_case_insensitively() {
        let results = FileResults {
            paths: ["README.md", "src/main.rs", "tests/main.rs"]
                .map(String::from)
                .into(),
            ..Default::default()
        };
        assert_eq!(results.matches(" SRC/MAIN "), ["src/main.rs"]);
        assert_eq!(results.matches("main"), ["src/main.rs", "tests/main.rs"]);
        assert!(results.matches("missing").is_empty());
    }

    #[test]
    fn later_file_results_preserve_the_selected_path() {
        let mut results = FileResults::default();
        results.add(vec!["src/old.rs".into()], "src");
        results.add(Vec::new(), "src");
        assert_eq!(results.matches("src")[results.cursor], "src/old.rs");
        results.add(vec!["src/new.rs".into()], "src");
        assert_eq!(results.matches("src"), ["src/new.rs", "src/old.rs"]);
        assert_eq!(results.matches("src")[results.cursor], "src/old.rs");
    }
}
