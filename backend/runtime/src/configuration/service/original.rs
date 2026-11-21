//! ORIGINAL intent reconciliation in the authoritative configuration writer.
//! The installed ingress supplies its verified runtime ID, never a wire grant.
use super::{stage_verified, Failure};
use crate::{
    identity::caller::AuthenticatedCaller, resources::RuntimeResources,
    storage::db::queries::configuration::original_operations as journal,
};
use kanto_contracts::configuration::operations::*;
use sha2::{Digest, Sha256};

#[derive(Debug)]
pub struct ReferenceConflict;
impl std::fmt::Display for ReferenceConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "Original configuration identity belongs to a different intent; no replay was sent.",
        )
    }
}
impl std::error::Error for ReferenceConflict {}

fn require(
    resources: &RuntimeResources,
    caller: &AuthenticatedCaller,
    verified_runtime: &str,
    reference: &ConfigurationOperationReference,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        caller.runtime_matches(resources),
        "Original configuration caller belongs to another runtime/custody."
    );
    anyhow::ensure!(
        reference.valid() && reference.runtime_id == verified_runtime,
        "Original configuration reference does not match the verified installed runtime."
    );
    Ok(())
}
fn intent(submitted: &SubmitConfigurationOperation) -> anyhow::Result<String> {
    let bytes = serde_json::to_vec(&submitted.configuration)?;
    anyhow::ensure!(
        bytes.len() <= 1024 * 1024,
        "Original configuration intent exceeds bounds."
    );
    let digest = Sha256::digest(&bytes);
    let fingerprint: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    anyhow::ensure!(
        fingerprint == submitted.reference.fingerprint,
        ReferenceConflict
    );
    Ok(String::from_utf8(bytes)?)
}

pub async fn submit(
    resources: &RuntimeResources,
    caller: &AuthenticatedCaller,
    verified_runtime: &str,
    submitted: SubmitConfigurationOperation,
) -> anyhow::Result<ConfigurationOperationStatus> {
    require(resources, caller, verified_runtime, &submitted.reference)?;
    // Verify before ANY waits; this is the same original lifecycle Admission.
    let _admission = caller
        .admit_for(
            &resources.store.database,
            caller.principal().user_id(),
            &resources.credentials,
        )
        .await?;
    let original_intent = intent(&submitted)?;
    let mut tx = resources.store.database.write_transaction().await?;
    caller.verify_in_transaction(&mut tx).await?;
    if let Some(original) =
        journal::find(&mut tx, caller.principal().user_id(), &submitted.reference).await?
    {
        if original.fingerprint != submitted.reference.fingerprint
            || original.intent != original_intent
        {
            return Err(ReferenceConflict.into());
        }
        caller.verify_in_transaction(&mut tx).await?;
        tx.rollback().await?;
        return Ok(original.status); // BEFORE compatibility merge/preparation/CAS.
    }
    let mut value = submitted.configuration.clone();
    // Reuse save_verified's ONE original-authority compatibility/validation/CAS
    // path; only the journal participates additionally in this SAME writer.
    let status = match stage_verified(&mut tx, caller, &mut value).await {
        Ok(()) => ConfigurationOperationStatus::Accepted(ConfigurationOperationReceipt {
            reference: submitted.reference.clone(),
            expected_revision: submitted.configuration.revision,
            configuration: value,
        }),
        Err(error) => {
            let reason = match error.downcast_ref::<Failure>() {
                Some(Failure::Invalid) => ConfigurationOperationRejection::Invalid,
                Some(Failure::Conflict) => ConfigurationOperationRejection::Conflict,
                None => return Err(error), // Missing proof/driver outcome is NOT a recorded refusal.
            };
            ConfigurationOperationStatus::Rejected {
                reference: submitted.reference.clone(),
                expected_revision: submitted.configuration.revision,
                reason,
            }
        }
    };
    caller.verify_in_transaction(&mut tx).await?;
    journal::record(
        &mut tx,
        caller.principal().user_id(),
        &submitted,
        &original_intent,
        &status,
    )
    .await?;
    caller.verify_in_transaction(&mut tx).await?;
    // Ambiguous commit is NOT reported as rollback/refusal. Status reads the
    // original identity; the client never issues submit again after ACK loss.
    tx.commit().await?;
    Ok(status)
}

/// Read with genuinely current caller on this runtime/principal. No lifecycle
/// admission, CAS/default/preparation or saved grant/session resurrection.
pub async fn status(
    resources: &RuntimeResources,
    caller: &AuthenticatedCaller,
    verified_runtime: &str,
    reference: ConfigurationOperationReference,
) -> anyhow::Result<ConfigurationOperationStatus> {
    require(resources, caller, verified_runtime, &reference)?;
    caller.verify().await?;
    let mut tx = resources.store.database.transaction().await?;
    caller.verify_in_transaction(&mut tx).await?;
    let status = match journal::find(&mut tx, caller.principal().user_id(), &reference).await? {
        Some(original) => {
            if original.fingerprint != reference.fingerprint {
                return Err(ReferenceConflict.into());
            }
            original.status
        }
        None => ConfigurationOperationStatus::NotObserved { reference },
    };
    caller.verify_in_transaction(&mut tx).await?;
    tx.rollback().await?;
    Ok(status)
}

#[cfg(test)]
mod tests;
