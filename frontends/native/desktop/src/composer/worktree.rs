//! The strip's branch chip: the branch the chat works on, and "· own worktree" when the chat
//! has a linked worktree that keeps its edits on their own branch. It shows nothing until the
//! branch is known. Its menu picks the main checkout or a worktree; typing a name that no
//! worktree has offers a new worktree on that branch.
use super::{project::strip_trigger, Composer, ComposerEvent, Menu};
use crate::{
    dropdown::{self, Placement},
    icons,
    single_line::SingleLine,
    theme::{px, Theme},
};
use gpui::{
    div, prelude::*, AnyElement, App, ClickEvent, Context, Focusable, MouseDownEvent, SharedString,
    Window,
};

/// The row that works in the project folder itself.
const MAIN_CHECKOUT: &str = "Main checkout";

/// One row of the worktree list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum WorktreeRow {
    Pick(Option<String>),
    New(String),
}

/// The name shown for a worktree path: its last folder.
fn worktree_label(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

impl Composer {
    pub fn choose_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.worktree_ready {
            return;
        }
        self.menu = Some(Menu::Worktree);
        self.highlighted = 0;
        self.search.update(cx, |search, cx| {
            search.set_text("", cx);
            search.set_placeholder("Search branches and worktrees", cx);
        });
        window.focus(&self.search.read(cx).focus_handle(cx));
        cx.emit(ComposerEvent::WorktreesOpened);
        cx.notify();
    }

    /// The branch chip, or nothing before the branch is known (or without a project).
    pub(super) fn worktree_control(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let branch = self.state.branch.clone()?;
        let open = self.menu == Some(Menu::Worktree);
        let ready = self.state.worktree_ready;
        let own = self.state.worktree.is_some();
        let trigger = strip_trigger("composer-worktree", open, theme)
            .when(ready, |trigger| trigger.cursor_pointer())
            .child(icons::icon(
                if own { icons::FORK } else { icons::BRANCH },
                px(13.),
                theme.muted,
            ))
            .child(div().min_w(px(0.)).single_line().child(branch))
            .when(own, |trigger| {
                trigger.child(
                    div()
                        .flex_none()
                        .text_color(theme.muted)
                        .child("· own worktree"),
                )
            })
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                if this.menu == Some(Menu::Worktree) {
                    this.close_menu(window, cx);
                } else {
                    this.choose_worktree(window, cx);
                }
            }));
        let menu = open.then(|| {
            let mut panel = dropdown::surface(theme)
                .w(px(360.))
                .max_h(px(480.))
                .child(dropdown::search(self.search.clone(), theme))
                .child(dropdown::section("Worktrees", theme));
            for (index, row) in self.worktree_rows(cx).into_iter().enumerate() {
                let (glyph, label, hint): (&str, String, Option<SharedString>) = match &row {
                    WorktreeRow::Pick(None) => (
                        icons::FOLDER,
                        MAIN_CHECKOUT.to_owned(),
                        Some("Project folder".into()),
                    ),
                    WorktreeRow::Pick(Some(path)) => (
                        icons::FORK,
                        worktree_label(path).to_owned(),
                        self.worktree_branch(path).map(Into::into),
                    ),
                    WorktreeRow::New(branch) => {
                        (icons::PLUS, format!("New worktree “{branch}”"), None)
                    }
                };
                let selected =
                    matches!(&row, WorktreeRow::Pick(path) if *path == self.state.worktree);
                panel = panel.child(
                    dropdown::row(
                        SharedString::from(format!("worktree-choice-{index}")),
                        theme,
                    )
                    .when(index == self.highlighted, |line| line.bg(theme.hover))
                    .child(dropdown::row_icon(glyph, theme))
                    .child(dropdown::label(label, hint, theme))
                    .when(selected, |line| line.child(dropdown::row_check(theme)))
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.close_menu(window, cx);
                            this.emit_worktree(row.clone(), cx);
                        },
                    )),
                );
            }
            panel.into_any_element()
        });
        Some(dropdown::floating(
            trigger,
            menu,
            Placement::Above { end: true },
            px(5.),
            cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_menu(window, cx)),
        ))
    }

    fn worktree_branch(&self, path: &str) -> Option<String> {
        self.state
            .worktrees
            .iter()
            .flatten()
            .find(|tree| tree.id == path)
            .map(|tree| tree.label.clone())
    }

    /// The main checkout, the worktrees that match the search, and a new worktree named by it.
    pub(super) fn worktree_rows(&self, cx: &App) -> Vec<WorktreeRow> {
        let typed = self.search.read(cx).text().trim().to_owned();
        let query = typed.to_lowercase();
        let mut rows = Vec::new();
        if MAIN_CHECKOUT.to_lowercase().contains(&query) || "project folder".contains(&query) {
            rows.push(WorktreeRow::Pick(None));
        }
        let mut paths: Vec<String> = self
            .state
            .worktrees
            .iter()
            .flatten()
            .map(|tree| tree.id.clone())
            .collect();
        // A saved worktree that isn't listed yet still shows.
        if let Some(saved) = &self.state.worktree {
            if !paths.contains(saved) {
                paths.push(saved.clone());
            }
        }
        rows.extend(
            paths
                .into_iter()
                .filter(|path| {
                    let branch = self.worktree_branch(path).unwrap_or_default();
                    path.to_lowercase().contains(&query) || branch.to_lowercase().contains(&query)
                })
                .map(|path| WorktreeRow::Pick(Some(path))),
        );
        let taken = self
            .state
            .worktrees
            .iter()
            .flatten()
            .any(|tree| tree.label == typed);
        if !typed.is_empty() && !typed.contains(char::is_whitespace) && !taken {
            rows.push(WorktreeRow::New(typed));
        }
        rows
    }

    fn emit_worktree(&mut self, row: WorktreeRow, cx: &mut Context<Self>) {
        match row {
            WorktreeRow::Pick(path) => {
                self.state.worktree = path.clone();
                cx.emit(ComposerEvent::Worktree(path));
            }
            WorktreeRow::New(branch) => cx.emit(ComposerEvent::NewWorktree(branch)),
        }
    }

    pub(super) fn submit_worktree(&mut self, cx: &mut Context<Self>) {
        if let Some(row) = self.worktree_rows(cx).into_iter().nth(self.highlighted) {
            self.menu = None;
            self.focus_input = true;
            self.emit_worktree(row, cx);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use gpui::{AppContext, TestAppContext};

    #[gpui::test]
    fn the_branch_chip_waits_for_the_branch_and_never_says_auto(cx: &mut TestAppContext) {
        let composer = cx.new(Composer::new);
        composer.update(cx, |composer, cx| {
            composer.state.worktree_ready = true;
            assert!(composer.worktree_control(Theme::dark(), cx).is_none());
            composer.state.branch = Some("main".into());
            assert!(composer.worktree_control(Theme::dark(), cx).is_some());
            // The project folder is the main checkout; "auto" finds nothing.
            assert_eq!(composer.worktree_rows(cx), vec![WorktreeRow::Pick(None)]);
            composer
                .search
                .update(cx, |search, cx| search.set_text("auto", cx));
            assert_eq!(
                composer.worktree_rows(cx),
                vec![WorktreeRow::New("auto".into())]
            );
            composer
                .search
                .update(cx, |search, cx| search.set_text("main", cx));
            assert_eq!(composer.worktree_rows(cx)[0], WorktreeRow::Pick(None));
        });
    }
}
