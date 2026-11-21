//! `kanto resets`: banked quota resets per account, through the same calls Settings > Quota &
//! usage makes.

use crate::connection::Session;
use kanto_client::providers::usage_reporting::UsageReportingConnection;
use kanto_contracts::providers::usage::reporting::{
    AccountUsage, RedeemReset, RefreshResetQuota, ResetOperation, ResetState, ResetSupport,
};
use kanto_frontend_shared::presentation::resets::label;
use std::io::Write;

pub(super) async fn run(
    session: &Session,
    redeem: Option<String>,
    check: Option<String>,
    output: &mut impl Write,
) -> anyhow::Result<()> {
    if let Some(operation_id) = check {
        let operation = session.connection().check_reset(operation_id).await?;
        writeln!(
            output,
            "{} · {}",
            operation.operation_id,
            label(operation.state)
        )?;
        return Ok(());
    }
    let accounts = session.connection().usage_accounts().await?;
    if let Some(account_id) = redeem {
        let account = accounts
            .iter()
            .find(|a| a.account_id == account_id)
            .ok_or_else(|| {
                anyhow::anyhow!("No account {account_id}. Run `kanto resets` to list accounts.")
            })?;
        return use_reset(session, account, output).await;
    }
    if accounts.is_empty() {
        writeln!(output, "No provider accounts yet.")?;
    }
    for account in &accounts {
        writeln!(output, "{}", summary(account))?;
    }
    Ok(())
}

/// Checks the allowance (read-only) so the reset uses current numbers, then uses one reset. The
/// operation ID is printed first: if the reply is lost, `--check` finds the outcome instead of
/// spending another reset.
async fn use_reset(
    session: &Session,
    account: &AccountUsage,
    output: &mut impl Write,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        matches!(account.reset_support, ResetSupport::Supported { .. }),
        "{} doesn't support banked resets.",
        account.label
    );
    let quota = session
        .connection()
        .refresh_reset_quota(RefreshResetQuota {
            provider_id: account.provider_id.clone(),
            account_id: account.account_id.clone(),
        })
        .await?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let request = RedeemReset {
        provider_id: account.provider_id.clone(),
        account_id: account.account_id.clone(),
        operation_id: format!("cli_{}_{stamp}", std::process::id()),
        expected_quota_revision: quota.revision,
    };
    writeln!(output, "Using a reset ({})", request.operation_id)?;
    output.flush()?;
    let operation = session
        .connection()
        .redeem_reset(request.clone())
        .await
        .map_err(|error| {
            anyhow::anyhow!(
                "{error} Run `kanto resets --check {}` to see the outcome.",
                request.operation_id
            )
        })?;
    writeln!(output, "{}", label(operation.state))?;
    redemption_result(&operation)
}

fn redemption_result(operation: &ResetOperation) -> anyhow::Result<()> {
    anyhow::ensure!(
        matches!(operation.state, ResetState::Confirmed | ResetState::RecoveryVerified),
        "Reset {}: {} Run `kanto resets --check {}` to see the outcome. Do not redeem again automatically.",
        operation.operation_id, label(operation.state), operation.operation_id
    );
    Ok(())
}

fn summary(account: &AccountUsage) -> String {
    let resets = match &account.reset_support {
        ResetSupport::Unavailable { .. } => "banked resets not supported".to_owned(),
        ResetSupport::Supported { .. } => {
            match account.quota.as_ref().and_then(|q| q.available_reset_count) {
                Some(count) => format!("{count} banked resets"),
                None => "banked resets unknown".to_owned(),
            }
        }
    };
    let mut line = format!(
        "{} · {} · {} · {resets}",
        account.account_id, account.label, account.provider_id
    );
    if let Some(latest) = &account.latest_reset {
        line.push_str(&format!(
            " · last reset {}: {}",
            latest.operation_id,
            label(latest.state)
        ));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::providers::usage::reporting::{ResetOperation, ResetState};

    fn account(support: ResetSupport) -> AccountUsage {
        AccountUsage {
            account_id: "acct".into(),
            provider_id: "openai".into(),
            label: "Work".into(),
            enabled: true,
            plan: None,
            quota: None,
            cached_usage: None,
            unpriced_credit_quantity: None,
            reset_support: support,
            latest_reset: None,
        }
    }

    #[test]
    fn redemption_requires_confirmed_consumption() {
        for state in [
            ResetState::Claimed,
            ResetState::Dispatching,
            ResetState::CheckingOutcome,
            ResetState::NotConsumed,
            ResetState::Confirmed,
            ResetState::RecoveryVerified,
        ] {
            let operation = ResetOperation {
                operation_id: "saved-operation".into(),
                provider_id: "openai".into(),
                account_id: "acct".into(),
                quota_revision: 1,
                state,
                revision: 1,
                updated_at: 0,
            };
            let result = redemption_result(&operation);
            assert_eq!(
                result.is_ok(),
                matches!(state, ResetState::Confirmed | ResetState::RecoveryVerified)
            );
            if let Err(error) = result {
                assert!(error.to_string().contains("--check saved-operation"));
            }
        }
    }

    #[test]
    fn summary_shows_support_count_and_the_last_reset() {
        let unsupported = account(ResetSupport::Unavailable {
            reason: "no".into(),
            evidence: None,
        });
        assert_eq!(
            summary(&unsupported),
            "acct · Work · openai · banked resets not supported"
        );
        let mut supported = account(ResetSupport::Supported {
            protocol: "Codex reset credits".into(),
        });
        assert_eq!(
            summary(&supported),
            "acct · Work · openai · banked resets unknown"
        );
        supported.latest_reset = Some(ResetOperation {
            operation_id: "op".into(),
            provider_id: "openai".into(),
            account_id: "acct".into(),
            quota_revision: 1,
            state: ResetState::CheckingOutcome,
            revision: 1,
            updated_at: 0,
        });
        assert!(summary(&supported).ends_with(
            "last reset op: Couldn't confirm the result. The account stays locked until checked."
        ));
    }
}
