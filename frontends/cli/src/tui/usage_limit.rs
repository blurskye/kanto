//! The in-chat usage limit notice and its captured continuation actions.
use super::*;
use kanto_client::providers::ProviderAccountsConnection;
use kanto_contracts::{
    providers::{accounts::ProviderAccountView, inventory::find_provider},
    runs::{RunStop, UsageLimitResume},
};
use ratatui::text::Line;

const SAVE_FAILURE: &str = "Couldn't save. Try again.";
const RESUME_KEY: char = 's';
const ACCOUNT_KEY: char = 'u';
pub(super) const SHORTCUTS: [(&str, char); 2] = [
    ("Resume at reset", RESUME_KEY),
    ("Use another account", ACCOUNT_KEY),
];

fn hint((label, key): (&str, char)) -> String {
    format!("Alt+{} {label}", key.to_ascii_uppercase())
}

pub(super) struct Notice {
    run: String,
    state: UsageLimitResume,
    saving: bool,
    uncertain: bool,
    error: bool,
    action_version: u64,
    menu: Option<Menu>,
}

#[derive(Default)]
struct Menu {
    choices: Option<Vec<ProviderAccountView>>,
    selected: usize,
}

pub(super) enum Reply {
    Read(Option<u64>, Option<(String, UsageLimitResume, bool)>),
    Accounts(u64, Result<Vec<ProviderAccountView>, ClientError>),
    Saved(Result<(Option<UsageLimitResume>, bool), ClientError>),
}

impl Notice {
    pub fn new(run: String, stop: RunStop) -> Self {
        Self {
            run,
            state: UsageLimitResume {
                stop,
                resume_at_reset: false,
                resumed: None,
            },
            saving: false,
            uncertain: false,
            error: false,
            action_version: 0,
            menu: None,
        }
    }

    pub fn is_pending(&self) -> bool {
        self.saving || self.uncertain
    }

    #[cfg(test)]
    pub(in crate::tui) fn test_state(&self) -> (bool, bool, Option<usize>, bool) {
        (
            self.error,
            self.state.resume_at_reset,
            self.menu
                .as_ref()
                .and_then(|menu| menu.choices.as_ref().map(Vec::len)),
            self.state.resumed.is_some(),
        )
    }

    pub fn display(
        &self,
        anchor: SourceAnchor,
        no_color: bool,
        actionable: bool,
        now: i64,
    ) -> Vec<SourceLine> {
        let RunStop::UsageLimit {
            provider,
            resets_at,
            account_label,
            ..
        } = &self.state.stop;
        let provider = find_provider(provider).map_or(provider.as_str(), |entry| entry.label);
        let label = crate::render::display_text(provider);
        let mut rows = Vec::new();
        let mut push = |text: String, color| {
            let line = usize::MAX - 80 - rows.len();
            rows.push(SourceLine {
                anchor: SourceAnchor { line, ..anchor },
                line: Line::styled(text, theme::style(no_color, color, theme::BG)),
                layout: SourceLayout::Plain,
            });
        };
        let mut heading = format!("◷ Usage limit reached · {label}");
        if let Some(resumed) = &self.state.resumed {
            let state = if resumed.account_label == *account_label {
                "Resumed at reset".into()
            } else {
                format!(
                    "Resumed on {label} · {}",
                    crate::render::display_text(&resumed.account_label)
                )
            };
            heading.push_str(&format!(" · {state}"));
        } else if let Some(reset) = resets_at {
            heading.push_str(&format!(" · {}", reset_label(*reset, now)));
        }
        push(heading, theme::TEXT);
        if actionable && self.state.resumed.is_none() {
            let check = if self.state.resume_at_reset {
                "✓ "
            } else {
                ""
            };
            let hints = if resets_at.is_some() {
                format!("{check}{} · {}", hint(SHORTCUTS[0]), hint(SHORTCUTS[1]))
            } else {
                hint(SHORTCUTS[1])
            };
            push(hints, theme::MUTED);
            if let Some(menu) = &self.menu {
                if let Some(choices) = &menu.choices {
                    if choices.is_empty() {
                        push("No other account".into(), theme::MUTED);
                    } else {
                        let first = menu.selected.saturating_sub(4);
                        for (offset, choice) in choices.iter().skip(first).take(5).enumerate() {
                            let selected = offset + first == menu.selected;
                            let mark = if selected { "▌ " } else { "  " };
                            push(
                                format!("{mark}{}", crate::render::display_text(&choice.label)),
                                if selected {
                                    theme::ACCENT
                                } else {
                                    theme::SECONDARY
                                },
                            );
                        }
                        push("↑↓ move · Enter select · Esc back".into(), theme::MUTED);
                    }
                }
            }
            if self.error {
                push(SAVE_FAILURE.into(), theme::RED);
            }
        }
        rows
    }
}

fn reset_label(reset: i64, now: i64) -> String {
    let s = reset.saturating_sub(now).max(0);
    match s {
        0 => "Reset".into(),
        1..=59 => format!("Resets in {s}s"),
        60..=3599 => format!("Resets in {}m {}s", s / 60, s % 60),
        _ => format!("Resets in {}h {}m", s / 3600, s / 60 % 60),
    }
}

impl TuiApp {
    pub(super) fn read_usage_limit(&mut self, tab: TabId, follow: bool) -> anyhow::Result<()> {
        let Some(runtime) = self.state.runtime.clone() else {
            return Ok(());
        };
        let Some(chat) = self.sessions.get(tab).filter(|chat| !chat.is_closed()) else {
            return Ok(());
        };
        let transcript = &chat.transcript.transcript;
        let Some(block) = transcript.current_limit_block() else {
            return Ok(());
        };
        let notice = transcript.usage_limits.get(&block);
        if notice.is_some_and(|notice| notice.saving || (follow && notice.state.resumed.is_some()))
        {
            return Ok(());
        }
        let run = notice.map(|notice| notice.run.clone());
        let version = notice.map(|notice| notice.action_version);
        let owner = self.sessions.capture_request(tab, RequestKind::View)?;
        let sender = self.sender.clone();
        runtime.spawn(async move {
            let connection = owner.session.connection();
            let result = async {
                let run = match run {
                    Some(run) => run,
                    None => {
                        let root = connection
                            .workers(owner.source_chat)
                            .await
                            .ok()?
                            .root_run_id?;
                        let info = connection.inspect_run(&root).await.ok()??;
                        if info.chat_id != owner.source_chat {
                            return None;
                        }
                        info.latest_continuation_run_id.unwrap_or(root)
                    }
                };
                let snapshot = connection.inspect_run(&run).await.ok()??;
                (snapshot.chat_id == owner.source_chat && snapshot.run_id == run).then_some((
                    run,
                    snapshot.usage_limit?,
                    follow && snapshot.latest_continuation_run_id.is_some(),
                ))
            }
            .await;
            let _ = sender.send(Completion::UsageLimit(
                owner,
                block,
                Reply::Read(version, result),
            ));
        });
        Ok(())
    }

    pub(super) fn usage_limit_event(&mut self, event: &Event) -> anyhow::Result<bool> {
        let Event::Key(key) = event else {
            return Ok(false);
        };
        let Some(runtime) = self.state.runtime.clone() else {
            return Ok(false);
        };
        if key.kind != crossterm::event::KeyEventKind::Press {
            return Ok(false);
        }
        let tab = self.selected_id();
        let chat = self.selected_mut();
        let allowed = matches!(
            chat.transcript.focus,
            FocusTarget::Composer | FocusTarget::Transcript
        ) && chat.transcript.inspector.is_none()
            && chat.transcript.read_surface.is_none()
            && chat.transcript.history_visible
            && !chat.transcript.history_pending
            && !chat.transcript.running
            && chat.pending().is_none();
        let transcript = &mut chat.transcript.transcript;
        let Some(block) = transcript.current_limit_block().filter(|_| allowed) else {
            return Ok(false);
        };
        let Some(notice) = transcript
            .usage_limits
            .get_mut(&block)
            .filter(|notice| notice.state.resumed.is_none())
        else {
            return Ok(false);
        };
        let account = if let Some(menu) = &mut notice.menu {
            if key.modifiers.is_empty() {
                let length = menu.choices.as_ref().map_or(0, Vec::len);
                match key.code {
                    KeyCode::Esc => {
                        notice.menu = None;
                        return Ok(true);
                    }
                    KeyCode::Up => menu.selected = menu.selected.saturating_sub(1),
                    KeyCode::Down => {
                        menu.selected = (menu.selected + 1).min(length.saturating_sub(1))
                    }
                    KeyCode::Enter if length > 0 => {}
                    KeyCode::Enter => return Ok(true),
                    _ => {
                        notice.menu = None;
                        return Ok(false);
                    }
                }
                if key.code != KeyCode::Enter {
                    return Ok(true);
                }
                Some(menu.choices.as_ref().unwrap()[menu.selected].id.clone())
            } else {
                None
            }
        } else {
            None
        };
        let alt = key.modifiers == KeyModifiers::ALT;
        let RunStop::UsageLimit {
            provider,
            account_id,
            resets_at,
            ..
        } = &notice.state.stop;
        let choose = alt && key.code == KeyCode::Char(ACCOUNT_KEY);
        let toggle = alt && key.code == KeyCode::Char(RESUME_KEY) && resets_at.is_some();
        if !choose && !toggle && account.is_none() {
            return Ok(false);
        }
        if notice.uncertain {
            self.read_usage_limit(tab, true)?;
            return Ok(true);
        }
        if notice.saving {
            return Ok(true);
        }

        let run = notice.run.clone();
        let on = !notice.state.resume_at_reset;
        let provider = provider.clone();
        let account_id = account_id.clone();
        notice.error = false;
        if choose {
            if notice.menu.take().is_some() {
                return Ok(true);
            }
            notice.menu = Some(Menu::default());
        } else {
            notice.menu = None;
            notice.saving = true;
        }

        notice.action_version = notice.action_version.saturating_add(1);
        let version = notice.action_version;
        let kind = if choose {
            RequestKind::View
        } else {
            RequestKind::Mutation
        };
        if choose {
            chat.reading = ReadingPosition::FollowLatest;
            chat.transcript.scroll_rows = 0;
        }
        let owner = self.sessions.capture_request(tab, kind)?;
        let sender = self.sender.clone();
        runtime.spawn(async move {
            let connection = owner.session.connection();
            let reply = if choose {
                Reply::Accounts(
                    version,
                    connection
                        .list_provider_accounts(provider.clone())
                        .await
                        .map(|mut accounts| {
                            accounts.retain(|item| {
                                item.id != account_id && item.provider_id == provider
                        && kanto_frontend_shared::presentation::runtime_selection::is_ready(item)
                            });
                            accounts.sort_by(|left, right| left.label.cmp(&right.label));
                            accounts
                        }),
                )
            } else if let Some(account) = account {
                let started = connection.resume_run(&run, &account).await;
                Reply::Saved(match started {
                    Ok(started) if started.chat_id == owner.source_chat => {
                        let state = connection
                            .inspect_run(&run)
                            .await
                            .ok()
                            .flatten()
                            .filter(|info| info.run_id == run && info.chat_id == owner.source_chat)
                            .and_then(|info| info.usage_limit);
                        Ok((state, true))
                    }
                    Ok(_) => Err(ClientError::InvalidResponse),
                    Err(error) => Err(error),
                })
            } else {
                Reply::Saved(
                    connection
                        .set_resume_at_reset(&run, on)
                        .await
                        .map(|state| (Some(state), false)),
                )
            };
            let _ = sender.send(Completion::UsageLimit(owner, block, reply));
        });
        Ok(true)
    }

    pub(super) fn usage_limit_reply(
        &mut self,
        owner: RequestOwner,
        block: BlockId,
        reply: Reply,
    ) -> anyhow::Result<()> {
        let mut reread = false;
        let follow = self
            .sessions
            .with_request(&owner, |chat| {
                if chat.chat_id() != owner.source_chat {
                    return false;
                }
                let can_follow =
                    !chat.is_closed() && !chat.transcript.running && chat.pending().is_none();
                let transcript = &mut chat.transcript.transcript;
                if let Reply::Read(version, result) = reply {
                    let Some((run, state, follow)) = result else {
                        return false;
                    };
                    if transcript.current_limit_block() != Some(block)
                        || transcript
                            .usage_limits
                            .get(&block)
                            .map(|notice| notice.action_version)
                            != version
                    {
                        return false;
                    }
                    let notice = transcript
                        .usage_limits
                        .entry(block)
                        .or_insert_with(|| Notice::new(run.clone(), state.stop.clone()));
                    if notice.run != run || notice.saving || notice.state.stop != state.stop {
                        return false;
                    }
                    let follow =
                        follow && state.resumed.is_some() && notice.state.resumed.is_none();
                    notice.state = state;
                    notice.uncertain = false;
                    if follow || notice.state.resumed.is_some() {
                        notice.menu = None;
                    }
                    return follow && can_follow;
                }
                let Some(notice) = transcript.usage_limits.get_mut(&block) else {
                    return false;
                };
                match reply {
                    Reply::Accounts(version, result) if notice.action_version == version => {
                        if let Some(menu) = &mut notice.menu {
                            match result {
                                Ok(choices) => menu.choices = Some(choices),
                                Err(_) => {
                                    notice.menu = None;
                                    notice.error = true;
                                }
                            }
                        }
                        false
                    }
                    Reply::Saved(Ok((state, follow))) => {
                        let state = state.filter(|state| state.stop == notice.state.stop);
                        notice.saving = false;
                        notice.uncertain = state.is_none();
                        if let Some(state) = state {
                            notice.state = state;
                        }
                        reread = notice.uncertain && !follow;
                        follow && can_follow
                    }
                    Reply::Saved(Err(error)) => {
                        notice.saving = false;
                        notice.uncertain = !error.definitely_rejected();
                        notice.error = true;
                        reread = true;
                        false
                    }
                    Reply::Accounts(..) => false,
                    Reply::Read(..) => unreachable!(),
                }
            })
            .unwrap_or(false);
        let _ = self.sessions.finish_request(&owner);
        if reread {
            self.read_usage_limit(owner.tab, true)?;
        }
        if follow {
            self.load_initial_history(owner.tab)?;
        }
        Ok(())
    }
}
