//! Phone tools use the same authorized project, editor, terminal and worker calls as the web.
use crate::{
    api::*,
    machines::{self, describe},
};
use kanto_client::{
    connection::RuntimeConnection, project_editor::EditorConnection,
    project_files::ProjectFilesConnection, projects::ProjectConnection,
    terminal::TerminalConnection,
};
use kanto_contracts::projects::{editor::*, file_tree::*, terminal::*};
use kanto_contracts::runs::workers::{Worker, WorkerTree};
use kanto_frontend_shared::presentation::subagent_bar::{bar_agents, bar_label, BarAgent};

pub(crate) async fn directory(machine_id: String, chat_id: i64) -> Result<String, String> {
    let connection = machines::connection(&machine_id)?;
    connection
        .chat_workspace(chat_id)
        .await
        .map_err(describe)?
        .map(|workspace| workspace.directory_id)
        .ok_or_else(|| "Open a project to use the terminal and editor.".to_owned())
}

async fn git_scope(
    machine_id: &str,
    chat_id: i64,
) -> Result<kanto_contracts::projects::git::GitScope, String> {
    let terminal = scope(machine_id, chat_id).await?;
    Ok(kanto_contracts::projects::git::GitScope {
        runtime_id: terminal.runtime_id,
        project_directory_id: terminal.project_directory_id,
        chat_id: Some(chat_id),
    })
}

pub(crate) async fn checkout(machine_id: String, chat_id: i64) -> Result<PhoneCheckout, String> {
    use kanto_client::projects::git::GitConnection;
    use kanto_contracts::projects::git::*;
    let connection = machines::connection(&machine_id)?;
    let scope = git_scope(&machine_id, chat_id).await?;
    let query = |query| GitQueryRequest {
        scope: scope.clone(),
        query,
        expected_state: None,
    };
    let GitQueryResult::Snapshot(snapshot) = connection
        .git_query(query(GitQuery::Snapshot))
        .await
        .map_err(describe)?
    else {
        return Err("Branch details are unavailable.".into());
    };
    let GitQueryResult::Worktrees(trees) = connection
        .git_query(query(GitQuery::Worktrees))
        .await
        .map_err(describe)?
    else {
        return Err("Worktrees are unavailable.".into());
    };
    let workspace = connection
        .chat_workspace(chat_id)
        .await
        .map_err(describe)?
        .ok_or("Open a project first.")?;
    Ok(PhoneCheckout {
        branch: snapshot
            .head_ref
            .unwrap_or_else(|| "Detached HEAD".into())
            .trim_start_matches("refs/heads/")
            .into(),
        path: workspace.path,
        branches: snapshot
            .refs
            .into_iter()
            .filter_map(|r| {
                r.name.strip_prefix("refs/heads/").map(|name| PhoneBranch {
                    name: name.into(),
                    object_id: r.object_id,
                })
            })
            .collect(),
        worktrees: trees.into_iter().map(|tree| tree.path).collect(),
    })
}

pub(crate) async fn select_checkout(
    machine_id: String,
    chat_id: i64,
    branch: Option<PhoneBranch>,
    worktree: Option<String>,
) -> Result<(), String> {
    use kanto_client::projects::git::GitConnection;
    use kanto_contracts::projects::git::*;
    let connection = machines::connection(&machine_id)?;
    match (branch, worktree) {
        (None, Some(path)) => {
            let choices = checkout(machine_id.clone(), chat_id).await?;
            if !choices.worktrees.contains(&path) {
                return Err("The worktree changed. Open the picker again.".into());
            }
            connection
                .open_project(
                    kanto_contracts::projects::ProjectTarget::Directory(path),
                    Some(chat_id),
                )
                .await
                .map_err(describe)?;
        }
        (Some(branch), None) => {
            let scope = git_scope(&machine_id, chat_id).await?;
            let preview = connection
                .git_preview(GitPreviewRequest {
                    scope: scope.clone(),
                    operation: GitOperation::SwitchBranch {
                        branch: branch.name.clone(),
                        object_id: branch.object_id,
                    },
                })
                .await
                .map_err(describe)?;
            let result = connection
                .git_apply(GitApplyRequest {
                    request_id: preview.request_id,
                    scope: scope.clone(),
                    operation: preview.operation,
                    expected_state: preview.expected_state,
                    confirmation: Some(preview.confirmation),
                })
                .await
                .map_err(describe)?;
            if let GitApplyResult::Uncertain { message } = result {
                return Err(message);
            }
            let current = checkout(machine_id.clone(), chat_id).await?;
            if current.branch != branch.name {
                return Err("The branch did not switch. Refresh before trying again.".into());
            }
        }
        _ => return Err("Choose one branch or worktree.".into()),
    }
    Ok(())
}

pub(crate) async fn files(
    machine_id: String,
    chat_id: i64,
    path: String,
) -> Result<PhoneDirectory, String> {
    let id = directory(machine_id.clone(), chat_id).await?;
    let connection = machines::connection(&machine_id)?;
    let target = DirectoryTarget {
        project_directory_id: id,
        path,
    };
    let mut cursor = None;
    let mut entries = Vec::new();
    let mut truncated = false;
    loop {
        let listing = connection
            .list_directory(ListDirectory {
                target: target.clone(),
                cursor,
                limit: MAX_PAGE_ENTRIES,
            })
            .await
            .map_err(describe)?;
        let DirectoryListing::Page(page) = listing else {
            return Err("The folder changed. Open it again.".into());
        };
        truncated |=
            page.scan_truncated || page.skipped_non_utf8 > 0 || page.skipped_unsafe_names > 0;
        entries.extend(
            page.entries
                .into_iter()
                .filter_map(|entry| match entry.kind {
                    EntryKind::Directory | EntryKind::File => Some(PhoneFileEntry {
                        name: entry.name,
                        directory: entry.kind == EntryKind::Directory,
                    }),
                    _ => None,
                }),
        );
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    Ok(PhoneDirectory { entries, truncated })
}

pub(crate) async fn open_file(
    machine_id: String,
    chat_id: i64,
    path: String,
) -> Result<PhoneFile, String> {
    let id = directory(machine_id.clone(), chat_id).await?;
    let connection = machines::connection(&machine_id)?;
    let file = connection
        .open_file(FileTarget {
            project_directory_id: id,
            path,
        })
        .await
        .map_err(describe)?;
    Ok(PhoneFile {
        directory_id: file.target.project_directory_id,
        path: file.target.path,
        revision: file.revision.0,
        content: file.content,
    })
}

pub(crate) async fn save_file(
    machine_id: String,
    chat_id: i64,
    file: PhoneFile,
) -> Result<PhoneFile, String> {
    let id = directory(machine_id.clone(), chat_id).await?;
    if id != file.directory_id {
        return Err("The chat's project changed. Your unsaved text is still in the editor.".into());
    }
    let connection = machines::connection(&machine_id)?;
    match connection
        .save_file(SaveFile {
            target: FileTarget {
                project_directory_id: id,
                path: file.path,
            },
            expected_revision: FileRevision(file.revision),
            content: file.content,
        })
        .await
        .map_err(describe)?
    {
        SaveOutcome::Saved { file } => Ok(PhoneFile {
            directory_id: file.target.project_directory_id,
            path: file.target.path,
            revision: file.revision.0,
            content: file.content,
        }),
        SaveOutcome::Conflict { .. } => {
            Err("The file changed on the machine. Your unsaved text has not been replaced.".into())
        }
    }
}

async fn scope(machine_id: &str, chat_id: i64) -> Result<TerminalScope, String> {
    let connection = machines::connection(machine_id)?;
    Ok(TerminalScope {
        runtime_id: machines::runtime_id(machine_id, &connection).await?,
        project_directory_id: directory(machine_id.into(), chat_id).await?,
        chat_id,
    })
}

pub(crate) async fn start_terminal(
    machine_id: String,
    chat_id: i64,
    operation_id: String,
    cols: u16,
    rows: u16,
) -> Result<PhoneTerminalView, String> {
    let scope = scope(&machine_id, chat_id).await?;
    let connection = machines::connection(&machine_id)?;
    let snapshot = connection
        .start_terminal(StartTerminal {
            scope,
            operation_id,
            acknowledgement: Some(HostAccessAcknowledgement::FullHostAccess),
            size: TerminalSize { rows, cols },
        })
        .await
        .map_err(|error| error.to_string())?;
    Ok(terminal_view(snapshot))
}

pub(crate) async fn read_terminal(
    machine_id: String,
    chat_id: i64,
    session_id: String,
) -> Result<PhoneTerminalView, String> {
    let scope = scope(&machine_id, chat_id).await?;
    let connection = machines::connection(&machine_id)?;
    let snapshot = connection
        .read_terminal(ReadTerminal {
            scope,
            session_id,
            after_revision: None,
            scrollback: 0,
        })
        .await
        .map_err(|error| error.to_string())?;
    Ok(terminal_view(snapshot))
}

pub(crate) async fn terminal_input(
    machine_id: String,
    chat_id: i64,
    session_id: String,
    sequence: u64,
    text: String,
    close: bool,
) -> Result<PhoneTerminalView, String> {
    let scope = scope(&machine_id, chat_id).await?;
    let connection = machines::connection(&machine_id)?;
    let action = if close {
        TerminalAction::Close
    } else {
        TerminalAction::Input { text, paste: false }
    };
    let snapshot = connection
        .command_terminal(TerminalCommand {
            scope,
            session_id,
            sequence,
            action,
        })
        .await
        .map_err(|error| error.to_string())?;
    Ok(terminal_view(snapshot))
}

pub(crate) async fn resize_terminal(
    machine_id: String,
    chat_id: i64,
    session_id: String,
    sequence: u64,
    cols: u16,
    rows: u16,
) -> Result<PhoneTerminalView, String> {
    let scope = scope(&machine_id, chat_id).await?;
    let connection = machines::connection(&machine_id)?;
    let snapshot = connection
        .command_terminal(TerminalCommand {
            scope,
            session_id,
            sequence,
            action: TerminalAction::Resize {
                size: TerminalSize { rows, cols },
            },
        })
        .await
        .map_err(|error| error.to_string())?;
    Ok(terminal_view(snapshot))
}

fn terminal_color(color: TerminalColor) -> Option<u32> {
    match color {
        TerminalColor::Default => None,
        TerminalColor::Rgb { r, g, b } => {
            Some(0xff000000 | (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b))
        }
        TerminalColor::Indexed { index } => {
            const ANSI: [u32; 16] = [
                0x181818, 0xcd3131, 0x6a9955, 0xdcdcaa, 0x569cd6, 0xc586c0, 0x4ec9b0, 0xe5e5e5,
                0x666666, 0xf14c4c, 0x73c991, 0xf5d08b, 0x6cb6ff, 0xd7a0dd, 0x9cdcfe, 0xffffff,
            ];
            let rgb = match index {
                0..=15 => ANSI[index as usize],
                16..=231 => {
                    let n = u32::from(index - 16);
                    let component = |v| if v == 0 { 0 } else { 55 + 40 * v };
                    (component(n / 36) << 16) | (component(n / 6 % 6) << 8) | component(n % 6)
                }
                _ => {
                    let v = 8 + 10 * u32::from(index - 232);
                    (v << 16) | (v << 8) | v
                }
            };
            Some(0xff000000 | rgb)
        }
    }
}

fn terminal_view(snapshot: TerminalSnapshot) -> PhoneTerminalView {
    let running = matches!(
        snapshot.status.phase,
        TerminalPhase::Starting | TerminalPhase::Running
    );
    let detail = match snapshot.status.phase {
        TerminalPhase::Exited => Some(match snapshot.status.exit_code {
            Some(code) => format!("Exited · exit {code}"),
            None => "Exited".into(),
        }),
        TerminalPhase::Closed => Some("Stopped".into()),
        TerminalPhase::Failed => Some("Failed".into()),
        TerminalPhase::OutputLimit => Some("Output limit reached".into()),
        TerminalPhase::TimedOut => Some("Session deadline reached".into()),
        TerminalPhase::Revoked => Some("Authority revoked".into()),
        TerminalPhase::Starting
        | TerminalPhase::Running
        | TerminalPhase::Closing
        | TerminalPhase::Eof => None,
    };
    let (rows, cursor_row, cursor_col, cursor_visible) = snapshot
        .screen
        .map(|screen| {
            (
                screen
                    .rows
                    .into_iter()
                    .map(|row| {
                        row.cells
                            .into_iter()
                            .map(|cell| PhoneTerminalCell {
                                text: cell.text,
                                wide: cell.wide,
                                continuation: cell.continuation,
                                foreground: terminal_color(cell.foreground),
                                background: terminal_color(cell.background),
                                bold: cell.bold,
                                dim: cell.dim,
                                italic: cell.italic,
                                underline: cell.underline,
                                inverse: cell.inverse,
                            })
                            .collect()
                    })
                    .collect(),
                screen.cursor_row,
                screen.cursor_col,
                screen.cursor_visible,
            )
        })
        .unwrap_or_default();
    PhoneTerminalView {
        session_id: snapshot.session_id,
        next_sequence: snapshot.next_sequence,
        running,
        detail,
        rows,
        cursor_visible,
        cursor_row,
        cursor_col,
    }
}

pub(crate) async fn subagent_bar(
    machine_id: String,
    chat_id: i64,
    viewing_worker_chat: Option<i64>,
) -> Result<PhoneSubagentBar, String> {
    let connection = machines::connection(&machine_id)?;
    let tree = connection.workers(chat_id).await.map_err(describe)?;
    Ok(phone_bar(&tree, viewing_worker_chat))
}

fn phone_bar(tree: &WorkerTree, viewing_worker_chat: Option<i64>) -> PhoneSubagentBar {
    let agents = bar_agents(tree);
    let viewing = viewing_worker_chat.and_then(|chat_id| {
        tree.workers
            .iter()
            .find(|worker| worker.chat_id == chat_id && worker.parent_run_id.is_some())
            .map(|worker| BarAgent {
                chat_id,
                run_id: worker.run_id.clone(),
                name: worker.name.clone(),
                task: String::new(),
                live: worker.status.is_active(),
            })
    });
    PhoneSubagentBar {
        label: bar_label(&agents, viewing.as_ref()),
        agents: agents
            .into_iter()
            .map(|agent| PhoneBarAgent {
                chat_id: agent.chat_id,
                name: agent.name,
                task: agent.task,
                live: agent.live,
            })
            .collect(),
    }
}

pub(crate) async fn subagents(
    machine_id: String,
    chat_id: i64,
) -> Result<Vec<PhoneWorker>, String> {
    let connection = machines::connection(&machine_id)?;
    let tree = connection.workers(chat_id).await.map_err(describe)?;
    if tree.more {
        return Err(
            "There are more than 256 runs. Open the conversation to inspect this run.".into(),
        );
    }
    Ok(tree
        .workers
        .into_iter()
        .filter(|worker| worker.parent_run_id.is_some())
        .map(phone_worker)
        .collect())
}

fn phone_worker(worker: Worker) -> PhoneWorker {
    PhoneWorker {
        run_id: worker.run_id,
        chat_id: worker.chat_id,
        name: worker.name,
        assignment: worker.assignment,
        model: worker.model_id,
        status: status(worker.status).into(),
        active: worker.status.is_active(),
        error: worker.error,
        created_at: worker.created_at,
        started_at: worker.started_at,
        ended_at: worker.ended_at,
    }
}

fn status(status: kanto_contracts::runs::RunLifecycleState) -> &'static str {
    use kanto_contracts::runs::RunLifecycleState::*;
    match status {
        Queued => "Queued",
        Running => "Working",
        Cancelling => "Stopping",
        Completed => "Done",
        Failed => "Failed",
        Cancelled => "Stopped",
        Interrupted => "Interrupted",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_timing_preserves_recorded_seconds_and_unknowns() {
        use kanto_contracts::runs::{RunLifecycleState::*, RunPhase};
        for (status, phase, created, started, ended) in [
            (
                Running,
                RunPhase::Tool,
                Some(1_700_000_000),
                Some(1_700_000_002),
                None,
            ),
            (
                Completed,
                RunPhase::Terminal,
                Some(946_684_800),
                Some(946_684_802),
                Some(946_684_807),
            ),
            (Queued, RunPhase::Queued, None, None, None),
        ] {
            let worker = phone_worker(Worker {
                run_id: "worker".into(),
                root_run_id: "root".into(),
                chat_id: 2,
                parent_run_id: Some("root".into()),
                depth: 1,
                agent_id: None,
                name: String::new(),
                bot_id: None,
                provider_id: None,
                model_id: None,
                status,
                phase,
                created_at: created,
                started_at: started,
                ended_at: ended,
                assignment: String::new(),
                assignment_truncated: false,
                error: None,
            });
            assert_eq!(
                (worker.created_at, worker.started_at, worker.ended_at),
                (created, started, ended)
            );
        }
    }

    #[test]
    fn bar_names_the_worker_even_after_it_finishes() {
        use kanto_contracts::runs::{RunLifecycleState::*, RunPhase};
        let mut tree = WorkerTree {
            workers: vec![Worker {
                run_id: "child".into(),
                root_run_id: "root".into(),
                chat_id: 2,
                parent_run_id: Some("root".into()),
                depth: 1,
                agent_id: None,
                name: "Sisyphus".into(),
                bot_id: None,
                provider_id: None,
                model_id: None,
                status: Running,
                phase: RunPhase::Tool,
                created_at: None,
                started_at: None,
                ended_at: None,
                assignment: "Compare the source evidence".into(),
                assignment_truncated: false,
                error: None,
            }],
            ..WorkerTree::default()
        };
        assert_eq!(
            phone_bar(&tree, None).label,
            "Sisyphus · Compare the source evidence"
        );
        tree.workers[0].status = Completed;
        assert!(phone_bar(&tree, None).agents.is_empty());
        assert_eq!(phone_bar(&tree, Some(2)).label, "Talking to Sisyphus");
    }

    fn snapshot(phase: TerminalPhase, exit_code: Option<u32>) -> TerminalSnapshot {
        TerminalSnapshot {
            scope: TerminalScope {
                runtime_id: "machine".into(),
                project_directory_id: "project".into(),
                chat_id: 1,
            },
            session_id: "terminal".into(),
            revision: 1,
            next_sequence: 1,
            screen: None,
            status: TerminalStatus {
                phase,
                exit_code,
                signal: Some("SIGTERM".into()),
                cleanup_confirmed: true,
                output_bytes: 0,
                detail: Some("PTY EOF observed; shell exit is not yet known.".into()),
            },
        }
    }

    #[test]
    fn terminal_active_and_unknown_exit_phases_show_nothing() {
        for phase in [
            TerminalPhase::Starting,
            TerminalPhase::Running,
            TerminalPhase::Closing,
            TerminalPhase::Eof,
        ] {
            assert_eq!(terminal_view(snapshot(phase, None)).detail, None);
        }
    }

    #[test]
    fn terminal_exited_shows_the_known_exit_code() {
        assert_eq!(
            terminal_view(snapshot(TerminalPhase::Exited, Some(2)))
                .detail
                .as_deref(),
            Some("Exited · exit 2")
        );
    }

    #[test]
    fn terminal_ended_phases_show_labels_not_backend_details() {
        for (phase, label) in [
            (TerminalPhase::Exited, "Exited"),
            (TerminalPhase::Closed, "Stopped"),
            (TerminalPhase::Failed, "Failed"),
            (TerminalPhase::OutputLimit, "Output limit reached"),
            (TerminalPhase::TimedOut, "Session deadline reached"),
            (TerminalPhase::Revoked, "Authority revoked"),
        ] {
            assert_eq!(
                terminal_view(snapshot(phase, None)).detail.as_deref(),
                Some(label)
            );
        }
    }
}
