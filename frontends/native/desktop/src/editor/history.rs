//! Read-only commit history for the Editor's side panel.
use super::{explorer::retry_read, status::project_scope, EditorTab};
use crate::{
    net,
    single_line::SingleLine,
    theme::{px, Theme},
};
use gpui::{div, prelude::*, AnyElement, ClickEvent, Context, IntoElement, ScrollHandle};
use kanto_client::projects::git::GitConnection;
use kanto_contracts::projects::git::{
    GitCommit, GitHistoryCursor, GitHistoryPage, GitQuery, GitQueryRequest, GitQueryResult,
};

#[derive(Default)]
pub(super) struct History {
    pub shown: bool,
    commits: Vec<GitCommit>,
    next: Option<GitHistoryCursor>,
    loading: bool,
    loaded: bool,
    scroll: ScrollHandle,
}

impl History {
    fn received(&mut self, more: bool, page: Option<GitHistoryPage>) {
        self.loading = false;
        if let Some(page) = page {
            if !more {
                self.commits.clear();
            }
            self.commits.extend(page.commits);
            self.next = page.next_cursor;
            self.loaded = true;
        }
    }
}

impl EditorTab {
    pub(super) fn show_history(&mut self, shown: bool, cx: &mut Context<Self>) {
        if shown && !self.history.shown {
            self.load_history(false, cx);
        }
        self.history.shown = shown;
        cx.notify();
    }
    fn load_history(&mut self, more: bool, cx: &mut Context<Self>) {
        if self.history.loading {
            return;
        }
        self.history.loading = true;
        let connection = self.session.connection.clone();
        let request = GitQueryRequest {
            scope: project_scope(&self.session, &self.project),
            query: GitQuery::Graph {
                cursor: if more {
                    self.history.next.clone()
                } else {
                    None
                },
                limit: 50,
            },
            expected_state: None,
        };
        net::run(
            cx,
            async move {
                let page = retry_read(|| async {
                    match connection.git_query(request.clone()).await {
                        Ok(GitQueryResult::Graph(page)) => Ok(page),
                        _ => Err(()),
                    }
                })
                .await
                .ok();
                Ok(page)
            },
            move |this, result, cx| {
                this.history.received(more, result.ok().flatten());
                cx.notify();
            },
        );
    }
    pub(super) fn history_view(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div()
            .id("editor-history")
            .track_scroll(&self.history.scroll)
            .size_full()
            .overflow_y_scroll()
            .pt(px(8.))
            .px(px(6.));
        for commit in &self.history.commits {
            list = list.child(
                div()
                    .py(px(6.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .hover(move |s| s.bg(theme.hover))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .text_size(px(12.))
                    .child(div().single_line().child(commit.subject.clone()))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted)
                            .child(commit.object_id.chars().take(7).collect::<String>()),
                    ),
            );
        }
        if self.history.next.is_some() {
            list = list.child(
                div()
                    .id("editor-history-more")
                    .p(px(8.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.hover))
                    .active(move |s| s.bg(theme.hover))
                    .child("Show more")
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.load_history(true, cx)),
                    ),
            );
        } else if self.history.loaded && self.history.commits.is_empty() {
            list = list.child(
                div()
                    .p(px(8.))
                    .text_color(theme.muted)
                    .child("No commits yet"),
            );
        }
        list.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_refresh_keeps_commits_and_cursor_until_a_new_page_arrives() {
        let page = |subject: &str| {
            serde_json::from_value::<GitHistoryPage>(serde_json::json!({
            "scope": {"runtime_id": "r", "project_directory_id": "p", "chat_id": null},
            "guard": {"state": "state"}, "head": null, "head_ref": null, "refs": [], "shallow": [],
            "commits": [{"object_id": "a", "parents": [], "tree": "b", "author": "A",
                "timestamp": 0, "subject": subject, "message": ""}],
            "next_cursor": {"guard": {"state": "state"}, "skip": 1}
        })).unwrap()
        };
        let mut history = History::default();
        history.received(false, Some(page("First")));
        history.received(false, None);
        assert_eq!(history.commits[0].subject, "First");
        assert_eq!(history.next.as_ref().unwrap().skip, 1);
        history.received(false, Some(page("Second")));
        assert_eq!(history.commits.len(), 1);
        assert_eq!(history.commits[0].subject, "Second");
    }
}
