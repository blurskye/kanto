//! Skills: the skills the agent can use. Each is a folder, either global or in the project. The page
//! turns skills on and off, updates them from their source, copies a skill between the two places,
//! removes a copy, and installs new skills from a git URL or a folder after a preview. Project actions
//! use the project chosen above the list. The calls and the labels are the ones the web uses.

use super::layout::{
    card, empty, input_box, labelled, note, on_off, outline_button, run, section, segment,
};
use crate::composer::input::TextInput;
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, ClickEvent, Context, Div, Entity, Render, Window};
use kanto_client::connection::ClientError;
use kanto_client::projects::ProjectConnection;
use kanto_client::skills::SkillsConnection;
use kanto_contracts::projects::ProjectDirectory;
use kanto_contracts::skills::{
    InstallSkill, SetSkillEnabled, SkillCopy, SkillListingScope, SkillPreview, SkillScope,
    SkillSource, SkillTarget, SkillView, TransferSkill,
};
use kanto_frontend_shared::presentation::skills::skill_scope_label;
use std::future::Future;

/// How much of a skill's instructions the preview shows.
const PREVIEW_CHARS: usize = 240;

/// The skills settings page.
pub struct SkillsPage {
    session: Session,
    /// The projects the project actions can use.
    projects: Vec<ProjectDirectory>,
    /// The project the list and the project actions use.
    chosen: usize,
    skills: Vec<SkillView>,
    source: Entity<TextInput>,
    /// The source the open preview came from.
    preview_source: String,
    previews: Vec<SkillPreview>,
    /// A removal waits for a second click on the same copy.
    confirming: Option<(String, SkillScope)>,
    loaded: bool,
    failed: bool,
    message: Option<String>,
}

impl SkillsPage {
    /// Reads the page's daemon data again. The settings window calls this each time the page opens.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
    }

    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let source = cx.new(|cx| {
            TextInput::new(
                cx,
                "https://github.com/owner/skills.git or /path/to/folder",
                false,
                false,
            )
        });
        Self {
            session,
            projects: Vec::new(),
            chosen: 0,
            skills: Vec::new(),
            source,
            preview_source: String::new(),
            previews: Vec::new(),
            confirming: None,
            loaded: false,
            failed: false,
            message: None,
        }
    }

    /// The chosen project's ID, when the account has a project.
    fn project_id(&self) -> Option<String> {
        self.projects
            .get(self.chosen)
            .map(|project| project.id.clone())
    }

    /// The project a request names for a scope. Personal requests name none; a project request names
    /// the chosen project, and is unavailable when there is none.
    fn project_for(&self, scope: SkillScope) -> Option<Option<String>> {
        match scope {
            SkillScope::Personal => Some(None),
            SkillScope::Project => self.project_id().map(Some),
        }
    }

    /// Reads the projects, then the skills of the chosen one.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let chosen = self.chosen;
        run(
            cx,
            async move {
                let projects = connection
                    .projects()
                    .await
                    .map_err(|error| error.to_string())?;
                let chosen = chosen.min(projects.len().saturating_sub(1));
                let scope = projects
                    .get(chosen)
                    .map_or(SkillListingScope::Personal, |project| {
                        SkillListingScope::Project(project.id.clone())
                    });
                let skills = connection
                    .list_skills(scope.first_page())
                    .await
                    .map_err(|error| error.to_string())?
                    .into_skill_views();
                Ok::<(Vec<ProjectDirectory>, usize, Vec<SkillView>), String>((
                    projects, chosen, skills,
                ))
            },
            |page, result, cx| {
                match result {
                    Ok((projects, chosen, skills)) => {
                        page.projects = projects;
                        page.chosen = chosen;
                        page.skills = skills;
                        page.loaded = true;
                        page.failed = false;
                    }
                    Err(_) => page.failed = true,
                }
                cx.notify();
            },
        );
    }

    fn choose_project(&mut self, index: usize, cx: &mut Context<Self>) {
        if index != self.chosen {
            self.chosen = index;
            self.confirming = None;
            self.reload(cx);
        }
    }

    /// Runs one change, then reloads the list. A failure keeps the list and says what failed.
    fn perform<F>(&mut self, cx: &mut Context<Self>, action: &'static str, work: F)
    where
        F: Future<Output = Result<(), ClientError>> + Send + 'static,
    {
        self.message = None;
        self.confirming = None;
        run(
            cx,
            async move { work.await.map_err(|error| error.to_string()) },
            move |page, result, cx| {
                match result {
                    Ok(()) => page.reload(cx),
                    Err(error) => page.message = Some(format!("Couldn't {action}: {error}")),
                }
                cx.notify();
            },
        );
    }

    fn no_project(&mut self, cx: &mut Context<Self>) {
        self.message = Some("Choose a project first.".to_owned());
        cx.notify();
    }

    fn set_enabled(&mut self, name: String, enabled: bool, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        self.perform(cx, "change the skill", async move {
            connection
                .set_skill_enabled(SetSkillEnabled { name, enabled })
                .await
        });
    }

    fn update_copy(&mut self, name: String, scope: SkillScope, cx: &mut Context<Self>) {
        let Some(project_directory_id) = self.project_for(scope) else {
            return self.no_project(cx);
        };
        let connection = self.session.connection.clone();
        self.perform(cx, "update the skill", async move {
            connection
                .update_skill(SkillTarget {
                    name,
                    scope,
                    project_directory_id,
                })
                .await
        });
    }

    /// The first click asks for confirmation; the second removes the copy.
    fn remove_copy(&mut self, name: String, scope: SkillScope, cx: &mut Context<Self>) {
        let key = (name.clone(), scope);
        if self.confirming.as_ref() != Some(&key) {
            self.confirming = Some(key);
            cx.notify();
            return;
        }
        let Some(project_directory_id) = self.project_for(scope) else {
            return self.no_project(cx);
        };
        let connection = self.session.connection.clone();
        self.perform(cx, "remove the skill", async move {
            connection
                .remove_skill(SkillTarget {
                    name,
                    scope,
                    project_directory_id,
                })
                .await
        });
    }

    /// Copies a skill from one place to the other, keeping the original.
    fn copy_to(&mut self, name: String, from: SkillScope, to: SkillScope, cx: &mut Context<Self>) {
        self.transfer(name, from, to, false, cx);
    }

    fn transfer(
        &mut self,
        name: String,
        from: SkillScope,
        to: SkillScope,
        remove_original: bool,
        cx: &mut Context<Self>,
    ) {
        let project_directory_id = if from == SkillScope::Project || to == SkillScope::Project {
            match self.project_id() {
                Some(id) => Some(id),
                None => return self.no_project(cx),
            }
        } else {
            None
        };
        let connection = self.session.connection.clone();
        self.perform(cx, "copy the skill", async move {
            connection
                .transfer_skill(TransferSkill {
                    name,
                    from,
                    to,
                    project_directory_id,
                    remove_original,
                })
                .await
        });
    }

    /// Reads what a git URL or folder holds, before anything is installed.
    fn preview(&mut self, cx: &mut Context<Self>) {
        let source = self.source.read(cx).text().trim().to_owned();
        if source.is_empty() {
            self.message = Some("Enter a git URL or a folder on this computer.".to_owned());
            cx.notify();
            return;
        }
        let connection = self.session.connection.clone();
        self.message = None;
        let request = SkillSource {
            source: source.clone(),
        };
        run(
            cx,
            async move {
                connection
                    .preview_skills(request)
                    .await
                    .map_err(|error| error.to_string())
            },
            move |page, result, cx| {
                match result {
                    Ok(previews) if previews.is_empty() => {
                        page.previews.clear();
                        page.message = Some("No skills were found there.".to_owned());
                    }
                    Ok(previews) => {
                        page.previews = previews;
                        page.preview_source = source;
                    }
                    Err(error) => {
                        page.previews.clear();
                        page.message = Some(format!("Couldn't preview the source: {error}"));
                    }
                }
                cx.notify();
            },
        );
    }

    /// Installs one previewed skill into a place.
    fn install(&mut self, index: usize, scope: SkillScope, cx: &mut Context<Self>) {
        let Some(preview) = self.previews.get(index).cloned() else {
            return;
        };
        let Some(project_directory_id) = self.project_for(scope) else {
            return self.no_project(cx);
        };
        let source = self.preview_source.clone();
        self.previews.clear();
        self.preview_source.clear();
        let connection = self.session.connection.clone();
        self.perform(cx, "install the skill", async move {
            connection
                .install_skill(InstallSkill {
                    source,
                    name: preview.name,
                    scope,
                    project_directory_id,
                })
                .await
        });
    }
}

impl Render for SkillsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let page = div().flex().flex_col();
        if self.failed {
            let retry = cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx));
            return page
                .child(note("Couldn't load the skills.", theme))
                .child(outline_button("skills-retry", "Try again", theme).on_click(retry));
        }
        if !self.loaded {
            return page.child(note("Loading…", theme));
        }
        let mut page = page.child(note("A skill is a folder of instructions for one kind of job. Skills in .claude/skills and .agents/skills work in Claude Code and other tools too.", theme).mb(px(16.)));
        if !self.projects.is_empty() {
            page = page.child(self.project_section(cx, theme));
        } else {
            page = page.child(note("No project is open, so only your own skills are shown. Open a project to see and install its skills.", theme));
        }
        if let Some(message) = &self.message {
            page = page.child(note(message.clone(), theme));
        }
        page.child(self.installed_section(cx, theme))
            .child(self.install_section(cx, theme))
    }
}

impl SkillsPage {
    fn project_section(&self, cx: &mut Context<Self>, theme: Theme) -> impl IntoElement {
        let mut choices = div().flex().flex_row().gap(px(6.));
        for (index, project) in self.projects.iter().enumerate() {
            let choose =
                cx.listener(move |this, _: &ClickEvent, _, cx| this.choose_project(index, cx));
            choices = choices.child(
                segment(
                    ("skills-project", index),
                    &project.label,
                    index == self.chosen,
                    theme,
                )
                .on_click(choose),
            );
        }
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(note("Project:", theme))
            .child(choices)
    }

    fn installed_section(&self, cx: &mut Context<Self>, theme: Theme) -> impl IntoElement {
        let mut list = div().flex().flex_col();
        if self.skills.is_empty() {
            list = list.child(card(theme).child(empty("No skills are installed yet.", theme)));
        }
        for (index, skill) in self.skills.iter().enumerate() {
            list = list.child(self.skill_row(index, skill, cx, theme));
        }
        section("Installed", list)
    }

    fn skill_row(
        &self,
        index: usize,
        skill: &SkillView,
        cx: &mut Context<Self>,
        theme: Theme,
    ) -> Div {
        let name = skill.name.clone();
        let on = {
            let name = name.clone();
            cx.listener(move |this, _: &ClickEvent, _, cx| this.set_enabled(name.clone(), true, cx))
        };
        let off = {
            let name = name.clone();
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_enabled(name.clone(), false, cx)
            })
        };
        let mut copies = div().flex().flex_col().gap(px(8.));
        for copy in &skill.copies {
            copies = copies.child(self.copy_row(index, &name, copy, cx, theme));
        }
        // A copy can be made in the place the skill is missing from.
        if let Some(from) = skill.copies.first().map(|copy| copy.scope) {
            for to in [SkillScope::Personal, SkillScope::Project] {
                let present = skill.copies.iter().any(|copy| copy.scope == to);
                if present || (to == SkillScope::Project && self.projects.is_empty()) {
                    continue;
                }
                let label: &'static str = match to {
                    SkillScope::Personal => "Copy to Global",
                    SkillScope::Project => "Copy to this project",
                };
                let copy_name = name.clone();
                let copy = cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.copy_to(copy_name.clone(), from, to, cx)
                });
                let move_name = name.clone();
                copies = copies.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            outline_button(
                                ("skill-copy", index * 2 + scope_index(to)),
                                label,
                                theme,
                            )
                            .on_click(copy),
                        )
                        .child(
                            outline_button(
                                ("skill-move", index * 2 + scope_index(to)),
                                &label.replace("Copy", "Move"),
                                theme,
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.transfer(move_name.clone(), from, to, true, cx)
                                },
                            )),
                        ),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .py(px(12.))
            .border_b_1()
            .border_color(theme.line)
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(theme.text)
                    .child(skill.name.clone()),
            )
            .child(note(skill.description.clone(), theme))
            .child(labelled(
                "Enabled",
                on_off(("skill-enabled", index), skill.enabled, theme, on, off),
                theme,
            ))
            .child(copies)
    }

    /// One place the skill lives: its label and folder, then its actions.
    fn copy_row(
        &self,
        index: usize,
        name: &str,
        copy: &SkillCopy,
        cx: &mut Context<Self>,
        theme: Theme,
    ) -> Div {
        let scope = copy.scope;
        let id = index * 2 + scope_index(scope);
        let confirming = self.confirming.as_ref() == Some(&(name.to_owned(), scope));
        let mut actions = div().flex().flex_row().gap(px(6.));
        if copy.updatable {
            let name = name.to_owned();
            let update = cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.update_copy(name.clone(), scope, cx)
            });
            actions = actions
                .child(outline_button(("skill-update", id), "Update", theme).on_click(update));
        }
        let name = name.to_owned();
        let remove = cx
            .listener(move |this, _: &ClickEvent, _, cx| this.remove_copy(name.clone(), scope, cx));
        let remove_label = if confirming {
            "Confirm remove"
        } else {
            "Remove"
        };
        actions = actions
            .child(outline_button(("skill-remove", id), remove_label, theme).on_click(remove));
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(theme.secondary)
                            .child(skill_scope_label(scope)),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.muted)
                            .child(copy.path.clone()),
                    ),
            )
            .child(actions)
    }

    fn install_section(&self, cx: &mut Context<Self>, theme: Theme) -> impl IntoElement {
        let preview = cx.listener(|this, _: &ClickEvent, _, cx| this.preview(cx));
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(card(theme).child(empty(
                "Paste a git URL or the full path of a folder on this machine, then preview what it contains. Browsing skills.sh is not available here yet.",
                theme,
            )))
            .child(
                div().flex().items_center().gap(px(8.))
                    .child(div().flex_1().min_w_0().child(input_box(self.source.clone(), theme)))
                    .child(outline_button("skills-preview", "Preview", theme).on_click(preview)),
            );
        for (index, skill) in self.previews.iter().enumerate() {
            body = body.child(self.preview_card(index, skill, cx, theme));
        }
        section("Install a skill", body)
    }

    /// What a previewed skill contains, with the choices to install it.
    fn preview_card(
        &self,
        index: usize,
        skill: &SkillPreview,
        cx: &mut Context<Self>,
        theme: Theme,
    ) -> Div {
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .py(px(10.))
            .border_b_1()
            .border_color(theme.line)
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(theme.text)
                    .child(skill.name.clone()),
            )
            .child(note(skill.description.clone(), theme))
            .child(note(file_count(skill.files.len()), theme));
        if skill.has_scripts {
            card = card.child(note("This skill includes scripts.", theme));
        }
        card = card.child(note(preview_excerpt(&skill.instructions), theme));
        let personal = cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.install(index, SkillScope::Personal, cx)
        });
        card = card.child(
            outline_button(("skill-install-personal", index), "Install globally", theme)
                .on_click(personal),
        );
        if !self.projects.is_empty() {
            let project = cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.install(index, SkillScope::Project, cx)
            });
            card = card.child(
                outline_button(
                    ("skill-install-project", index),
                    "Install for this project",
                    theme,
                )
                .on_click(project),
            );
        }
        card
    }
}

/// How many files a preview holds, in words.
fn file_count(count: usize) -> String {
    if count == 1 {
        "1 file".to_owned()
    } else {
        format!("{count} files")
    }
}

fn scope_index(scope: SkillScope) -> usize {
    match scope {
        SkillScope::Personal => 0,
        SkillScope::Project => 1,
    }
}

/// The start of a skill's instructions, cut to a short length.
fn preview_excerpt(instructions: &str) -> String {
    let mut text: String = instructions.chars().take(PREVIEW_CHARS).collect();
    if instructions.chars().count() > PREVIEW_CHARS {
        text.push('…');
    }
    text
}
