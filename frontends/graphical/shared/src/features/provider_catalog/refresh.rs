//! Picker refresh owns original metadata intent before ONE dispatch. Reopening
//! or receiving a push event only reads; account presence is no ACK.
use super::StillOpen;
use crate::features::{connections::Operation, session::OwnerIdentity};
use kanto_contracts::providers::{accounts::*, catalog::AccountCatalog};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
struct Original {
    identity: Option<OwnerIdentity>,
    provider: String,
    account: String,
    receipt_id: String,
}
#[derive(Default)]
pub(super) struct Retained {
    originals: Vec<Original>,
}

pub(super) async fn refresh(
    operation: Operation,
    retained: Rc<RefCell<Retained>>,
    identity: Option<OwnerIdentity>,
    provider: String,
    account: String,
    observe: bool,
    current: StillOpen,
) -> Option<AccountCatalog> {
    let known = retained
        .borrow()
        .originals
        .iter()
        .find(|o| o.identity == identity && o.provider == provider && o.account == account)
        .cloned();
    if let Some(original) = known {
        return inspect(operation, retained, original, current).await;
    }
    if !observe {
        return operation.catalog(provider, account).await.ok();
    }
    // A remounted picker discovers unresolved originals from the authenticated
    // journal. A bounded gap cannot establish that another effect is safe.
    let page = operation.pending_account_operations().await.ok()?;
    if page.has_more || !current() {
        return None;
    }
    if let Some(row) = page.operations.iter().find(|r| {
        r.provider_id == provider
            && r.account_id.as_deref() == Some(account.as_str())
            && r.kind == AccountOperationKind::ObservationRefresh
    }) {
        let original = Original {
            identity,
            provider,
            account,
            receipt_id: row.id.clone(),
        };
        retained.borrow_mut().originals.push(original.clone());
        return inspect(operation, retained, original, current).await;
    }
    if page.operations.iter().any(|r| {
        r.provider_id == provider
            && (r.account_id.is_none() || r.account_id.as_deref() == Some(account.as_str()))
            && r.status != "connected"
    }) {
        return None;
    }
    // Read the REAL current account revision without publishing a list or
    // invalidating our captured source. No revision is inferred/defaulted.
    let view = operation
        .account_revision(provider.clone(), account.clone())
        .await
        .ok()?;
    let revision = view.revision.filter(|r| *r >= 0)?;
    if view.claim_required || !view.enabled || !view.credential_present || !current() {
        return None;
    }
    let operation_id = new_id();
    let original = Original {
        identity,
        provider: provider.clone(),
        account: account.clone(),
        receipt_id: format!("observation-refresh:{operation_id}"),
    };
    retained.borrow_mut().originals.push(original.clone());
    let request = RefreshProviderAccountRequest {
        provider_id: provider.clone(),
        account_id: account.clone(),
        operation_id: operation_id.clone(),
        expected_revision: revision,
    };
    match operation.observe_account(request).await {
        Ok(ack)
            if ack.operation_id == operation_id
                && ack.revision > revision
                && ack.usage.provider_id == provider
                && ack.usage.account_id == account =>
        {
            retire(&retained, &original);
            if current() {
                operation.catalog(provider, account).await.ok()
            } else {
                None
            }
        }
        Err(error)
            if error.definitely_rejected()
                || matches!(error, kanto_client::connection::ClientError::Conflict) =>
        {
            retire(&retained, &original);
            None
        }
        _ => None,
    }
}
async fn inspect(
    operation: Operation,
    retained: Rc<RefCell<Retained>>,
    original: Original,
    current: StillOpen,
) -> Option<AccountCatalog> {
    let receipt = operation
        .account_operation(original.receipt_id.clone())
        .await
        .ok()?;
    if receipt.id != original.receipt_id
        || receipt.provider_id != original.provider
        || receipt.account_id.as_deref() != Some(original.account.as_str())
        || receipt.kind != AccountOperationKind::ObservationRefresh
        || !matches!(receipt.status.as_str(), "connected" | "failed")
    {
        return None;
    }
    retire(&retained, &original);
    if receipt.status == "failed" || !current() {
        return None;
    }
    operation
        .catalog(original.provider, original.account)
        .await
        .ok()
}
fn retire(retained: &Rc<RefCell<Retained>>, original: &Original) {
    retained.borrow_mut().originals.retain(|o| {
        !(o.identity == original.identity
            && o.provider == original.provider
            && o.account == original.account
            && o.receipt_id == original.receipt_id)
    });
}
fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    format!(
        "picker_{}_{}",
        crate::platform::clock::now_nanos(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    )
}
