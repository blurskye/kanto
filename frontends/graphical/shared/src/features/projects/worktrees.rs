//! The composer's branch chip: the main checkout works in the project folder;
//! a linked worktree inside the project keeps the chat's edits on their own
//! branch. The chip names the real branch either way.
use crate::features::conversations::composer::{RuntimePicker, RuntimePickerOption};
use crate::features::provider_catalog::state::RuntimePickerView;
use crate::models::AppState;
use crate::primitives::controls::{Button, Div, Input};
use dioxus::prelude::*;
use kanto_client::projects::git::GitConnection;
use kanto_contracts::conversations::sessions::ChatRuntimeSelection;
use kanto_contracts::projects::git::{
    context::GitHeadState, GitApplyRequest, GitApplyResult, GitOperation, GitOperationState,
    GitPreviewRequest, GitQuery, GitQueryRequest, GitQueryResult, GitScope,
};

/// A worktree the chat can work in, as a path inside the project.
#[derive(Clone, PartialEq)]
struct Worktree {
    path: String,
    branch: Option<String>,
}

/// Starts a different chat or project on Auto. Returns whether it did, so the
/// chat's saved choice replaces Auto once it loads.
pub(crate) fn follow_chat(mut app: Signal<AppState>, chat: usize, project: Option<String>) -> bool {
    let key = (chat, project);
    if app.peek().chat.worktree_for.as_ref() == Some(&key) {
        return false;
    }
    app.with_mut(|state| {
        state.chat.worktree = None;
        state.chat.worktree_for = Some(key);
    });
    true
}

/// Shows the worktree the chat last sent with.
pub(crate) fn restore(
    mut app: Signal<AppState>,
    chat: usize,
    saved: Option<&ChatRuntimeSelection>,
) {
    if app.peek().chat.worktree_for.as_ref().map(|key| key.0) != Some(chat) {
        return;
    }
    let worktree = saved.and_then(|saved| saved.worktree.clone());
    if app.peek().chat.worktree != worktree {
        app.write().chat.worktree = worktree;
    }
}

fn scope(state: &AppState) -> Option<GitScope> {
    Some(GitScope {
        runtime_id: state.auth.owner_identity()?.runtime_id,
        project_directory_id: state.projects.selected_id.clone()?,
        chat_id: None,
    })
}

fn project_root(state: &AppState) -> Option<String> {
    let id = state.projects.selected_id.as_ref()?;
    let directory = state.projects.registered.iter().find(|d| &d.id == id)?;
    Some(directory.path.trim_end_matches('/').to_owned())
}

/// Linked worktrees that live inside the project folder. Others are outside
/// what the chat may touch, so they are not offered.
async fn load(app: Signal<AppState>) -> Result<Vec<Worktree>, String> {
    let (scope, root) = {
        let state = app.peek();
        (scope(&state), project_root(&state))
    };
    let (Some(scope), Some(root)) = (scope, root) else {
        return Ok(Vec::new());
    };
    let source = crate::features::run_view::capture(app);
    source
        .revalidate()
        .await
        .map_err(|error| error.to_string())?;
    let result = source
        .endpoint()
        .map_err(|error| error.to_string())?
        .git_query(GitQueryRequest {
            scope,
            query: GitQuery::Worktrees,
            expected_state: None,
        })
        .await
        .map_err(|error| error.to_string())?;
    let GitQueryResult::Worktrees(trees) = result else {
        return Err("Couldn't list worktrees.".into());
    };
    let prefix = format!("{root}/");
    Ok(trees
        .into_iter()
        .filter(|tree| !tree.main)
        .filter_map(|tree| {
            Some(Worktree {
                path: tree.path.strip_prefix(&prefix)?.to_owned(),
                branch: tree.branch.map(|branch| {
                    branch
                        .strip_prefix("refs/heads/")
                        .unwrap_or(&branch)
                        .to_owned()
                }),
            })
        })
        .collect())
}

/// The project's HEAD.
async fn head(app: Signal<AppState>, scope: GitScope) -> Result<GitHeadState, String> {
    let source = crate::features::run_view::capture(app);
    source
        .revalidate()
        .await
        .map_err(|error| error.to_string())?;
    let context = source
        .endpoint()
        .map_err(|error| error.to_string())?
        .git_query(GitQueryRequest {
            scope,
            query: GitQuery::Context,
            expected_state: None,
        })
        .await
        .map_err(|error| error.to_string())?;
    match context {
        GitQueryResult::Context(context) => Ok(context.head),
        GitQueryResult::NoRepository { .. } => Ok(GitHeadState::Unavailable),
        _ => Err("Couldn't read the project's Git state. Try again.".into()),
    }
}

/// The branch the chat works on: the chosen worktree's, or the project's.
async fn branch(
    app: Signal<AppState>,
    scope: GitScope,
    worktree: Option<String>,
) -> Option<String> {
    match worktree {
        Some(path) => {
            load(app)
                .await
                .ok()?
                .into_iter()
                .find(|tree| tree.path == path)?
                .branch
        }
        None => super::editor::branch_of(&head(app, scope).await.ok()?),
    }
}

/// Adds `.kanto/worktrees/<branch>` on a new branch from the project's HEAD.
async fn create(app: Signal<AppState>, branch: String) -> Result<String, String> {
    let scope = scope(&app.peek()).ok_or("Pick a project first.")?;
    let commit = match head(app, scope.clone()).await? {
        GitHeadState::Attached { object_id, .. } | GitHeadState::Detached { object_id } => {
            object_id
        }
        _ => return Err("The project has no commit to start a worktree from.".into()),
    };
    let source = crate::features::run_view::capture(app);
    source
        .revalidate()
        .await
        .map_err(|error| error.to_string())?;
    let endpoint = source.endpoint().map_err(|error| error.to_string())?;
    let preview = endpoint
        .git_preview(GitPreviewRequest {
            scope,
            operation: GitOperation::AddWorktree {
                branch: branch.clone(),
                commit,
            },
        })
        .await
        .map_err(|error| error.to_string())?;
    let result = endpoint
        .git_apply(GitApplyRequest {
            request_id: preview.request_id,
            scope: preview.scope,
            operation: preview.operation,
            expected_state: preview.expected_state,
            confirmation: None,
        })
        .await
        .map_err(|error| error.to_string())?;
    match result {
        GitApplyResult::Applied { .. } => {}
        GitApplyResult::Recorded { operation }
            if operation.state == GitOperationState::Succeeded => {}
        GitApplyResult::Recorded { operation } => return Err(operation.message),
        GitApplyResult::Uncertain { message } => return Err(message),
    }
    Ok(format!(".kanto/worktrees/{}", branch.replace('/', "-")))
}

fn label(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

#[component]
pub(crate) fn WorktreePicker(mut app: Signal<AppState>) -> Element {
    let mut open = use_signal(|| false);
    let mut trees = use_signal(Vec::<Worktree>::new);
    let mut error = use_signal(|| None::<String>);
    let mut name = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let state = app.read();
    let git = scope(&state);
    let selected = state.chat.worktree.clone();
    let running = state.chat.pending_run_chat_id.is_some() || state.chat.loading_chat;
    drop(state);
    // Reload after each run too: the agent may have switched branches. While a
    // run goes the last answer stays.
    let head_branch = use_resource(use_reactive!(|git, selected, running| async move {
        let git = git.filter(|_| !running)?;
        let found = branch(app, git.clone(), selected.clone()).await;
        Some((git, selected, found))
    }));
    let mut shown = use_signal(|| None::<(GitScope, Option<String>, Option<String>)>);
    use_effect(move || {
        if let Some(Some(next)) = head_branch() {
            if shown.peek().as_ref() != Some(&next) {
                shown.set(Some(next));
            }
        }
    });
    let mut options = vec![RuntimePickerOption {
        value: String::new(),
        label: "Main checkout".into(),
        detail: "Project folder".into(),
        notice: None,
    }];
    options.extend(trees().into_iter().map(|tree| RuntimePickerOption {
        label: label(&tree.path),
        detail: tree.branch.unwrap_or_else(|| "Detached".into()),
        value: tree.path,
        notice: None,
    }));
    // A saved worktree that isn't listed yet still shows its name.
    if let Some(path) = selected
        .as_ref()
        .filter(|path| !options.iter().any(|o| &o.value == *path))
    {
        options.push(RuntimePickerOption {
            value: path.clone(),
            label: label(path),
            detail: String::new(),
            notice: None,
        });
    }
    // With no project, or before the branch is known, there is nothing to name.
    let Some(current) = shown()
        .filter(|(scope, worktree, _)| git.as_ref() == Some(scope) && *worktree == selected)
        .and_then(|(_, _, branch)| branch)
    else {
        return rsx! {};
    };
    let note = selected.is_some().then(|| "· own worktree".to_owned());
    let mut submit = move || {
        let branch = name.peek().trim().to_owned();
        if branch.is_empty() || *busy.peek() {
            return;
        }
        busy.set(true);
        error.set(None);
        spawn(async move {
            match create(app, branch).await {
                Ok(path) => {
                    name.set(String::new());
                    app.write().chat.worktree = Some(path);
                    open.set(false);
                    if let Ok(list) = load(app).await {
                        trees.set(list);
                    }
                }
                Err(message) => error.set(Some(message)),
            }
            busy.set(false);
        });
    };
    rsx! {
        RuntimePicker {
            kind: RuntimePickerView::Worktree, label: current, aria_label: "Choose branch and worktree",
            trigger_note: note,
            open: open(), disabled: running,
            options, selected_value: selected.clone().unwrap_or_default(),
            on_toggle: move |_| {
                error.set(None);
                open.toggle();
                if open() {
                    spawn(async move {
                        match load(app).await {
                            Ok(list) => trees.set(list),
                            Err(message) => error.set(Some(message)),
                        }
                    });
                }
            },
            on_close: move |_| open.set(false),
            on_select: move |path: String| {
                app.write().chat.worktree = (!path.is_empty()).then_some(path);
                open.set(false);
            },
            reports: error().into_iter().collect::<Vec<_>>(),
            footer: rsx! {
                Div { class: "composer-worktree-new border-t border-kanto-border px-1 pt-1.5",
                    form {
                        class: "flex items-center gap-2",
                        onsubmit: move |event: FormEvent| { event.prevent_default(); submit(); },
                        Input {
                            class: "kanto-field min-w-0 flex-1",
                            aria_label: "New worktree branch", placeholder: "New branch name",
                            value: "{name}", disabled: busy(),
                            oninput: move |event: FormEvent| name.set(event.value()),
                        }
                        Button { r#type: "submit", class: "kanto-button", disabled: busy() || name().trim().is_empty(), "New worktree" }
                    }
                }
            },
        }
    }
}
