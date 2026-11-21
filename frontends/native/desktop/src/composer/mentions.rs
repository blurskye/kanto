use super::Composer;
use crate::{
    icons, motion, net,
    single_line::SingleLine,
    theme::{px, Theme, ROW, TEXT_BASE, TEXT_CAPTION, TEXT_SMALL},
};
use gpui::{
    div, prelude::*, AnyElement, ClickEvent, Context, Focusable, KeyDownEvent, MouseButton, Task,
    Window,
};
use kanto_client::{native::NativeConnection, project_files::ProjectFilesConnection};
use kanto_contracts::projects::file_tree::{
    DirectoryListing, DirectoryTarget, EntryKind, ListDirectory, MAX_PAGE_ENTRIES, MAX_SCAN_ENTRIES,
};
use kanto_frontend_shared::conversations::chips::{ChipKind, LineRange};
use std::{collections::BTreeSet, ops::Range};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Mention {
    pub range: Range<usize>,
    query: String,
    lines: Option<LineRange>,
}

pub(super) fn at(text: &str, caret: usize) -> Option<Mention> {
    let before = text.get(..caret)?;
    let start = before.rfind(char::is_whitespace).map_or(0, |offset| {
        offset + before[offset..].chars().next().map_or(0, char::len_utf8)
    });
    let word = before[start..].strip_prefix('@')?;
    if word.contains('@') {
        return None;
    }
    let (query, lines) = word.split_once('#').unwrap_or((word, ""));
    let number = |n: &str| n.strip_prefix(['L', 'l']).unwrap_or(n).parse::<u32>().ok();
    let lines = (|| {
        let (first, last) = lines.split_once('-').unwrap_or((lines, lines));
        let first = number(first)?;
        let last = number(last)?;
        (first > 0 && last >= first).then_some((first, last))
    })();
    Some(Mention {
        range: start..caret,
        query: query.to_lowercase(),
        lines,
    })
}

fn ranked_files<'a>(files: &'a [String], query: &str) -> Vec<&'a str> {
    if query.is_empty() {
        return files.iter().take(8).map(String::as_str).collect();
    }
    let mut matches: Vec<_> = files
        .iter()
        .filter_map(|path| {
            let full = path.to_lowercase();
            let name = full.rsplit('/').next().unwrap_or(&full);
            let rank = if name.starts_with(query) {
                0
            } else if name.contains(query) {
                1
            } else if full.contains(query) {
                2
            } else {
                let mut letters = full.chars();
                for letter in query.chars() {
                    if !letters.any(|candidate| candidate == letter) {
                        return None;
                    }
                }
                3
            };
            Some((rank, path.as_str()))
        })
        .collect();
    matches.sort_by_key(|(rank, path)| (*rank, path.len()));
    matches.into_iter().take(8).map(|(_, path)| path).collect()
}

#[derive(Default)]
pub(super) struct Mentions {
    pub connection: Option<NativeConnection>,
    active: Option<Mention>,
    project: Option<String>,
    files: Vec<String>,
    selected: usize,
    load: Option<Task<()>>,
}

async fn project_files(connection: NativeConnection, project: String) -> Vec<String> {
    let mut directories = vec![String::new()];
    let mut files = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut scanned = 0;
    while let Some(path) = directories.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        let target = DirectoryTarget {
            project_directory_id: project.clone(),
            path,
        };
        let mut cursor = None;
        let mut restarted = false;
        loop {
            let request = ListDirectory {
                target: target.clone(),
                cursor,
                limit: MAX_PAGE_ENTRIES,
            };
            let page = match connection.list_directory(request.clone()).await {
                Ok(DirectoryListing::Page(page)) => page,
                // A transient read or stale cursor gets one quiet retry.
                Ok(DirectoryListing::StaleCursor) if !restarted && request.cursor.is_some() => {
                    cursor = None;
                    restarted = true;
                    continue;
                }
                Err(_) => match connection.list_directory(request).await {
                    Ok(DirectoryListing::Page(page)) => page,
                    _ => break,
                },
                _ => break,
            };
            for entry in page.entries.into_iter().take(MAX_SCAN_ENTRIES - scanned) {
                scanned += 1;
                if entry.name == ".git" {
                    continue;
                }
                let name = if target.path.is_empty() {
                    entry.name
                } else {
                    format!("{}/{}", target.path, entry.name)
                };
                match entry.kind {
                    EntryKind::Directory => directories.push(name),
                    EntryKind::File => {
                        files.insert(name);
                    }
                    _ => {}
                }
            }
            cursor = page.next_cursor;
            if scanned == MAX_SCAN_ENTRIES {
                return files.into_iter().collect();
            }
            if cursor.is_none() {
                break;
            }
        }
    }
    files.into_iter().collect()
}

impl Composer {
    pub(super) fn update_mentions(&mut self, cx: &mut Context<Self>) {
        let mention = self.input.read(cx).mention();
        let project_changed = self.mentions.project != self.state.mention_project;
        if project_changed {
            self.mentions.files.clear();
            self.mentions
                .project
                .clone_from(&self.state.mention_project);
            self.mentions.load = None;
        }
        let new_trigger = mention
            .as_ref()
            .zip(self.mentions.active.as_ref())
            .is_none_or(|(next, old)| next.range.start != old.range.start);
        if mention != self.mentions.active {
            self.mentions.selected = 0;
        }
        self.mentions.active = mention;
        if self.mentions.active.is_some() && (new_trigger || project_changed) {
            if let Some((connection, project)) = self
                .mentions
                .connection
                .clone()
                .zip(self.mentions.project.clone())
            {
                let request = net::spawn(cx, project_files(connection, project.clone()));
                self.mentions.load = Some(cx.spawn(async move |this, cx| {
                    let files = request.await;
                    this.update(cx, |this, cx| {
                        if this.mentions.project.as_ref() == Some(&project) && !files.is_empty() {
                            this.mentions.files = files;
                            this.update_mention_keys(cx);
                            cx.notify();
                        }
                    })
                    .ok();
                }));
            }
        }
        self.update_mention_keys(cx);
        cx.notify();
    }

    fn mention_choices(&self) -> Vec<ChipKind> {
        let Some(active) = &self.mentions.active else {
            return Vec::new();
        };
        let agents = self
            .state
            .mention_agents
            .iter()
            .filter(|name| active.lines.is_none() && name.to_lowercase().contains(&active.query))
            .take(4)
            .map(|name| ChipKind::Agent { name: name.clone() })
            .collect::<Vec<_>>();
        let files = ranked_files(&self.mentions.files, &active.query)
            .into_iter()
            .map(|path| ChipKind::File {
                path: path.into(),
                lines: active.lines,
            });
        let agents_first = !active.query.is_empty() && agents.iter().any(|chip| {
            matches!(chip, ChipKind::Agent { name } if name.to_lowercase().starts_with(&active.query))
        });
        if agents_first {
            agents.into_iter().chain(files).collect()
        } else {
            files.chain(agents).collect()
        }
    }

    fn pick_mention(&mut self, kind: ChipKind, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.pick_mention(kind, cx));
    }

    pub(super) fn mentions_visible(&self, cx: &gpui::App) -> bool {
        self.input.read(cx).mention().is_some() && !self.mention_choices().is_empty()
    }

    fn update_mention_keys(&self, cx: &mut Context<Self>) {
        let ready = self.mentions_visible(cx);
        self.input
            .update(cx, |input, _| input.mention_choices_ready = ready);
    }

    pub(super) fn apply_mention_key(
        &mut self,
        older: Option<bool>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.input.read(cx).mention().is_none() {
            return false;
        }
        let mut rows = self.mention_choices();
        if rows.is_empty() {
            return false;
        }
        let len = rows.len();
        let at = self.mentions.selected.min(len - 1);
        match older {
            Some(true) => self.mentions.selected = (at + len - 1) % len,
            Some(false) => self.mentions.selected = (at + 1) % len,
            None => self.pick_mention(rows.swap_remove(at), cx),
        }
        cx.notify();
        true
    }

    pub(super) fn mention_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key != "tab"
            || self.menu.is_some()
            || self.question_focus.is_some()
            || !self.input.read(cx).focus_handle(cx).is_focused(window)
        {
            return;
        }
        let mods = event.keystroke.modifiers;
        if !(mods.shift || mods.control || mods.alt || mods.platform)
            && self.apply_mention_key(None, cx)
        {
            cx.stop_propagation();
        }
    }

    pub(super) fn mention_menu(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.menu.is_some()
            || self.question_focus.is_some()
            || !self.input.read(cx).focus_handle(cx).is_focused(window)
        {
            return None;
        }
        let rows = self.mention_choices();
        if rows.is_empty() {
            return None;
        }
        let highlighted = self.mentions.selected.min(rows.len() - 1);
        let mut menu = crate::dropdown::surface(theme)
            .id("Mention a file or agent")
            .absolute()
            .left_0()
            .right_0()
            .bottom(gpui::relative(1.))
            .mb(px(super::POPUP_GAP))
            .max_h(self.popup_space())
            .overflow_y_scroll();
        let mut previous = None;
        for (index, chip) in rows.into_iter().enumerate() {
            let (agent, face, name, detail, range) = match &chip {
                ChipKind::File { path, lines } => {
                    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
                    let range = lines.map(|(a, b)| {
                        if a == b {
                            format!("L{a}")
                        } else {
                            format!("L{a}–{b}")
                        }
                    });
                    (
                        false,
                        icons::icon(icons::LU_FILE_CODE, px(13.), theme.muted).into_any_element(),
                        name.to_owned(),
                        dir.to_owned(),
                        range,
                    )
                }
                ChipKind::Agent { name } => {
                    let (hue, initial) = agent_face(name);
                    (
                        true,
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(14.))
                            .rounded(px(4.2))
                            .border_1()
                            .border_color(hue.opacity(0.24))
                            .bg(motion::mix(theme.bg, hue, 0.17))
                            .text_size(px(7.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(motion::mix(theme.text, hue, 0.7))
                            .child(initial)
                            .into_any_element(),
                        name.clone(),
                        "Subagent".to_owned(),
                        None,
                    )
                }
                _ => unreachable!(),
            };
            if previous != Some(agent) && (previous.is_some() || agent) {
                menu = menu.child(
                    div()
                        .flex_none()
                        .px(px(8.))
                        .pt(px(6.))
                        .pb(px(2.))
                        .text_size(px(TEXT_CAPTION))
                        .line_height(px(14.))
                        .text_color(theme.muted)
                        .child(if agent { "Agents" } else { "Files" }),
                );
            }
            previous = Some(agent);
            menu = menu.child(
                div()
                    .id(("mention", index))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(ROW))
                    .flex_none()
                    .px(px(8.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(index == highlighted, |row| row.bg(theme.hover))
                    .hover(|row| row.bg(theme.hover))
                    .active(|row| row.bg(theme.hover))
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered && this.mentions.selected != index {
                            this.mentions.selected = index;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.pick_mention(chip.clone(), cx)
                    }))
                    .child(face)
                    .child(
                        div()
                            .min_w_0()
                            .single_line()
                            .text_size(px(TEXT_BASE))
                            .text_color(theme.text)
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .single_line()
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.muted)
                            .child(detail),
                    )
                    .children(range.map(|range| {
                        div()
                            .flex_none()
                            .font_family(theme.mono)
                            .text_size(px(TEXT_CAPTION))
                            .text_color(theme.secondary)
                            .child(range)
                    })),
            );
        }
        Some(gpui::deferred(menu).priority(2).into_any_element())
    }
}

pub(super) fn agent_face(name: &str) -> (gpui::Hsla, String) {
    const HUES: [u32; 7] = [
        0x6aa5ff, 0x5fd0a4, 0xe0a458, 0xb994f7, 0xd98ad6, 0x58c4dc, 0xc7c76a,
    ];
    let hash = name.chars().fold(7usize, |hash, letter| {
        (hash * 31 + letter as usize) % HUES.len()
    });
    let initial = name
        .trim()
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase()
        .to_string();
    (gpui::rgb(HUES[hash]).into(), initial)
}
