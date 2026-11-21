//! What needs the owner: the machine's list of waiting questions, failed runs, broken
//! connectors, schedules and upkeep, and the seen mark that clears one on every device.
//! The runtime computes the rows; this maps them to the values the app shows, with the
//! connector's service and the account's provider and label named for the row.

use crate::api::{AttentionAccount, AttentionFeed, AttentionKind, AttentionRow, SecretCondition};
use crate::machines::{self, describe};
use crate::transcript::prompts;
use futures_util::future::join_all;
use kanto_client::{
    attention::AttentionConnection, connectors::ConnectorConnection,
    providers::ProviderAccountsConnection,
};
use kanto_contracts::{
    attention as wire,
    providers::inventory::{all_providers, find_provider},
    secrets::SecretState,
};
use kanto_frontend_shared::presentation::connectors::status_label;
use std::collections::BTreeMap;

pub(crate) mod reset;

pub(crate) async fn list(machine_id: String) -> Result<AttentionFeed, String> {
    let connection = machines::connection(&machine_id)?;
    let feed = connection.attention().await.map_err(describe)?;
    let names = Names::read(&connection, &feed.rows).await;
    Ok(AttentionFeed {
        count: feed.count,
        rows: feed
            .rows
            .into_iter()
            .map(|value| row(value, &names))
            .collect(),
    })
}

pub(crate) async fn dismiss(machine_id: String, event_id: String) -> Result<(), String> {
    machines::connection(&machine_id)?
        .dismiss_attention(event_id)
        .await
        .map_err(describe)
}

/// What the rows refer to by id. Read only for the rows that need it; a name that
/// cannot be read falls back to the id, as the web's rows do.
#[derive(Default)]
struct Names {
    /// A connection's service ("Telegram"), by connection id.
    services: BTreeMap<String, String>,
    /// Provider id and account label, by account id.
    accounts: BTreeMap<String, (String, String)>,
}

impl Names {
    async fn read(
        connection: &kanto_client::iroh::IrohConnection,
        rows: &[wire::AttentionRow],
    ) -> Self {
        use wire::AttentionKind as Wire;
        let mut names = Self::default();
        if rows
            .iter()
            .any(|row| matches!(row.kind, Wire::ConnectorDown { .. }))
        {
            if let Ok(views) = connection.connectors().await {
                names.services = views
                    .into_iter()
                    .map(|view| {
                        (
                            view.definition.id,
                            view.definition.draft.service.label().to_owned(),
                        )
                    })
                    .collect();
            }
        }
        if rows.iter().any(|row| {
            matches!(
                row.kind,
                Wire::AccountSignIn { .. } | Wire::QuotaLow { .. } | Wire::ResetExpiring { .. }
            )
        }) {
            let providers = all_providers();
            let lists = join_all(
                providers
                    .iter()
                    .map(|provider| connection.list_provider_accounts(provider.id.to_owned())),
            )
            .await;
            names.accounts = lists
                .into_iter()
                .flatten()
                .flatten()
                .map(|account| (account.id, (account.provider_id, account.label)))
                .collect();
        }
        names
    }

    /// The provider's name, the account's label and the provider's mark. An unknown
    /// account shows its id and no label.
    fn account(&self, id: &str) -> AttentionAccount {
        match self.accounts.get(id) {
            Some((provider, label)) => {
                let found = find_provider(provider);
                AttentionAccount {
                    account_id: id.to_owned(),
                    provider: found.map_or_else(|| provider.clone(), |p| p.label.to_owned()),
                    label: label.clone(),
                    logo_svg: found.map(|p| p.logo_svg.to_owned()),
                }
            }
            None => AttentionAccount {
                account_id: id.to_owned(),
                provider: id.to_owned(),
                label: String::new(),
                logo_svg: None,
            },
        }
    }
}

fn row(row: wire::AttentionRow, names: &Names) -> AttentionRow {
    AttentionRow {
        event_id: row.event_id,
        kind: kind(row.kind, names),
        bot_id: row.bot_id,
        project_id: row.project_id,
        chat_id: row.chat_id,
        since: row.since,
        seen: row.seen,
    }
}

fn kind(kind: wire::AttentionKind, names: &Names) -> AttentionKind {
    use wire::AttentionKind as Wire;
    match kind {
        Wire::BotAsk {
            ask_id,
            run_id,
            bot_name,
            action,
            command,
            scope,
        } => AttentionKind::BotAsk {
            ask_id,
            run_id,
            bot_name,
            action,
            command,
            scope: scope.key(),
        },
        Wire::Question { question } => AttentionKind::Question {
            question_id: question.id.clone(),
            prompts: prompts(&question),
        },
        Wire::FailedRun {
            run_id,
            title,
            message,
            settled_at,
        } => AttentionKind::FailedRun {
            run_id,
            title,
            message,
            settled_at,
        },
        Wire::Changes {
            target,
            revision,
            files,
            added,
            removed,
        } => AttentionKind::Changes {
            bot_id: target.bot_id,
            project_id: target.project_id,
            revision,
            files,
            added,
            removed,
        },
        Wire::ConnectorDown {
            connection_id,
            status,
            explanation,
        } => AttentionKind::ConnectorDown {
            service: names
                .services
                .get(&connection_id)
                .cloned()
                .unwrap_or_default(),
            connection_id,
            status: status_label(status).to_owned(),
            explanation,
        },
        Wire::ScheduleBlocked {
            schedule_id,
            title,
            reason,
        } => AttentionKind::ScheduleBlocked {
            schedule_id,
            title,
            reason,
        },
        Wire::ScheduleResult {
            occurrence_id,
            title,
            message_id,
        } => AttentionKind::ScheduleResult {
            occurrence_id,
            title,
            message_id,
        },
        Wire::SecretExpiring {
            name,
            expires_at,
            state,
        } => AttentionKind::SecretExpiring {
            name,
            expires_at,
            state: match state {
                SecretState::Configured => SecretCondition::Configured,
                SecretState::Expired => SecretCondition::Expired,
                SecretState::Revoked => SecretCondition::Revoked,
                SecretState::Unavailable => SecretCondition::Unavailable,
            },
        },
        Wire::AccountSignIn { account_id, label } => {
            let mut account = names.account(&account_id);
            if account.label.is_empty() {
                account.label = label;
            }
            AttentionKind::AccountSignIn { account }
        }
        Wire::QuotaLow {
            account_id,
            window,
            used_percent,
            resets_at,
        } => AttentionKind::QuotaLow {
            account: names.account(&account_id),
            window,
            used_percent,
            resets_at,
        },
        Wire::ResetExpiring {
            account_id,
            benefit_id,
            expires_at,
        } => AttentionKind::ResetExpiring {
            account: names.account(&account_id),
            benefit_id,
            expires_at,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_bot_ask_keeps_its_id_and_command() {
        let kind = kind(
            wire::AttentionKind::BotAsk {
                ask_id: "ask".into(),
                run_id: "run".into(),
                bot_name: "Bot".into(),
                action: "run a command".into(),
                command: Some("git status".into()),
                scope: kanto_contracts::bots::BotScope::Commands,
            },
            &Names::default(),
        );
        assert!(
            matches!(kind, AttentionKind::BotAsk { ask_id, command: Some(command), .. }
            if ask_id == "ask" && command == "git status")
        );
    }

    #[test]
    fn a_secret_row_carries_the_name_and_state_only() {
        let AttentionKind::SecretExpiring { name, state, .. } = kind(
            wire::AttentionKind::SecretExpiring {
                name: "GITHUB_TOKEN".into(),
                expires_at: Some(5),
                state: SecretState::Expired,
            },
            &Names::default(),
        ) else {
            panic!("a secret stays a secret");
        };
        assert_eq!(name, "GITHUB_TOKEN");
        assert_eq!(state, SecretCondition::Expired);
    }

    #[test]
    fn changes_keep_the_revision_identity_and_counts() {
        let mapped = row(
            wire::AttentionRow {
                event_id: "changes:rev".into(),
                kind: wire::AttentionKind::Changes {
                    target: kanto_contracts::bots::BotChangeTarget {
                        bot_id: "bot".into(),
                        project_id: "project".into(),
                    },
                    revision: "rev".into(),
                    files: 2,
                    added: 4,
                    removed: 1,
                },
                bot_id: Some("bot".into()),
                project_id: Some("project".into()),
                chat_id: Some(9),
                since: 30,
                seen: false,
            },
            &Names::default(),
        );
        assert_eq!(mapped.event_id, "changes:rev");
        assert_eq!(mapped.chat_id, Some(9));
        assert_eq!(
            mapped.kind,
            AttentionKind::Changes {
                bot_id: "bot".into(),
                project_id: "project".into(),
                revision: "rev".into(),
                files: 2,
                added: 4,
                removed: 1,
            }
        );
    }

    #[test]
    fn rows_name_the_connector_service_and_the_account() {
        let names = Names {
            services: [("c1".to_owned(), "Telegram".to_owned())].into(),
            accounts: [("acc".to_owned(), ("openai".to_owned(), "Work".to_owned()))].into(),
        };
        let AttentionKind::ConnectorDown { service, .. } = kind(
            wire::AttentionKind::ConnectorDown {
                connection_id: "c1".into(),
                status: kanto_contracts::connectors::ConnectorStatus::Disconnected,
                explanation: "Token revoked".into(),
            },
            &names,
        ) else {
            panic!("a connector stays a connector");
        };
        assert_eq!(service, "Telegram");
        let AttentionKind::QuotaLow { account, .. } = kind(
            wire::AttentionKind::QuotaLow {
                account_id: "acc".into(),
                window: "Weekly".into(),
                used_percent: 91.0,
                resets_at: None,
            },
            &names,
        ) else {
            panic!("a quota row stays a quota row");
        };
        assert_eq!(account.label, "Work");
        assert_eq!(account.provider, "OpenAI");
        assert!(account.logo_svg.is_some());
        // An unknown account shows its id; a sign-in row falls back to its own label.
        let AttentionKind::AccountSignIn { account } = kind(
            wire::AttentionKind::AccountSignIn {
                account_id: "gone".into(),
                label: "Personal".into(),
            },
            &names,
        ) else {
            panic!("a sign-in row stays a sign-in row");
        };
        assert_eq!(
            (account.provider.as_str(), account.label.as_str()),
            ("gone", "Personal")
        );
        assert_eq!(account.logo_svg, None);
    }
}
