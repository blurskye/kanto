//! Daemon-owned spawn/stop/join, one listener per committed binding, bounded
//! reconnect and cursor recovery. This is NOT a work dispatcher or agent loop.
use super::*;
use crate::resources::OwnedWork;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{collections::BTreeMap, time::Duration};
use tokio::sync::watch;
struct OwnerLease(Arc<AtomicBool>);
impl Drop for OwnerLease {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[must_use = "Daemon must retain and stop/join the connector owner"]
pub struct ConnectorOwner {
    stop: watch::Sender<bool>,
    stopping: Arc<AtomicBool>,
    join: Option<tokio::task::JoinHandle<anyhow::Result<()>>>,
}
impl ConnectorOwner {
    pub async fn shutdown(mut self) -> anyhow::Result<()> {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = self.stop.send(true);
        if let Some(join) = self.join.take() {
            join.await
                .map_err(|_| anyhow::anyhow!("Connector owner task failed during shutdown."))??;
        }
        Ok(())
    }
}
impl Drop for ConnectorOwner {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = self.stop.send(true);
    }
}
struct Session {
    revision: i64,
    binding: i64,
    stop: watch::Sender<bool>,
    join: tokio::task::JoinHandle<()>,
}
/// Call once from daemon lifecycle after migrations/recovery, not from an API
/// request or Settings mount. Installed runtime's existing lease remains owner.
pub async fn spawn(runtime: ConnectorRuntime) -> anyhow::Result<ConnectorOwner> {
    anyhow::ensure!(
        runtime
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok(),
        "Connector owner is already running on this runtime."
    );
    let lease = OwnerLease(runtime.running.clone());
    anyhow::ensure!(
        !runtime.lifecycle.is_stopping(),
        "Runtime is stopping; connector owner was not started."
    );
    runtime.owner_stopping.store(false, Ordering::SeqCst);
    db::recover(&runtime.database).await?;
    let (stop, receiver) = watch::channel(false);
    let stopping = runtime.owner_stopping.clone();
    let lifecycle = runtime.lifecycle.clone();
    let join = lifecycle
        .spawn(OwnedWork::Effect, None, run(runtime, receiver, lease))
        .ok_or_else(|| anyhow::anyhow!("Runtime stopped before connector owner registration."))?;
    Ok(ConnectorOwner {
        stop,
        stopping,
        join: Some(join),
    })
}
async fn stop_session(mut session: Session) {
    let _ = session.stop.send(true);
    if tokio::time::timeout(Duration::from_secs(10), &mut session.join)
        .await
        .is_err()
    {
        // Listener tasks only own sockets/polling. Work admission/delivery is a
        // separate durable claim and is never erased by stopping a transport.
        session.join.abort();
        let _ = session.join.await;
    }
}
async fn run(
    runtime: ConnectorRuntime,
    mut stop: watch::Receiver<bool>,
    _lease: OwnerLease,
) -> anyhow::Result<()> {
    let mut sessions: BTreeMap<String, Session> = BTreeMap::new();
    let mut effects: Option<tokio::task::JoinHandle<anyhow::Result<String>>> = None;
    let mut deliveries: Option<tokio::task::JoinHandle<anyhow::Result<()>>> = None;
    let mut recovery_after = String::new();
    let result = async {
        loop {
            if *stop.borrow() || runtime.lifecycle.is_stopping() { break; }
            let records = db::active(&runtime.database).await?;
            let mut desired = BTreeMap::new();
            for record in records {
                let mut tx = runtime.database.transaction().await?;
                let binding = db::binding(&mut tx, &record.principal_id, &record.definition.draft.bot_id).await?;
                tx.commit().await?;
                if binding.connection_id.as_deref() == Some(&record.definition.id) { desired.insert(record.definition.id.clone(), (record, binding.revision)); }
            }
            let obsolete: Vec<_> = sessions.iter().filter(|(id, session)| desired.get(*id).is_none_or(|(record, binding)| record.definition.revision != session.revision || *binding != session.binding))
                .map(|(id, _)| id.clone()).collect();
            // Join old physical transports BEFORE starting replacements. SQL
            // uniqueness/CAS is the durable authority even if shutdown delays.
            for id in obsolete { if let Some(session) = sessions.remove(&id) { stop_session(session).await; } }
            for (id, (record, binding)) in desired {
                if sessions.contains_key(&id) { continue; }
                let (sender, receiver) = watch::channel(false);
                let revision = record.definition.revision; let owner = runtime.clone();
                let Some(join) = runtime.lifecycle.spawn(OwnedWork::Effect,None,async move { reconnect(owner, record, binding, receiver).await; }) else { break; };
                sessions.insert(id, Session { revision, binding, stop: sender, join });
            }
            // Delivery I/O has its own single task: slow platforms must not hold
            // inbound admission or accepted-work recovery behind network waits.
            if deliveries.as_ref().is_some_and(|handle| handle.is_finished()) {
                deliveries.take().expect("finished delivery handle").await??;
            }
            if deliveries.is_none() {
                let owner = runtime.clone();
                deliveries = runtime.lifecycle.spawn(OwnedWork::Effect, None, async move {
                    owner.deliver_pending().await
                });
            }
            // One bounded admission/recovery task, independent of delivery I/O.
            if effects.as_ref().is_some_and(|handle|handle.is_finished()) {
                let joined=effects.take().expect("finished effects handle").await;
                if let Ok(Ok(next)) = joined {
                    recovery_after = next;
                } else {
                    for record in db::active(&runtime.database).await? {
                        let mut tx=runtime.database.transaction().await?;
                        let binding=db::binding(&mut tx,&record.principal_id,&record.definition.draft.bot_id).await?; tx.commit().await?;
                        db::listener_status(&runtime.database,&record.definition.id,record.definition.revision,binding.revision,ConnectorStatus::ReconnectRequired,
                            "Communication effect owner failed; claimed effects require reconciliation, not replay. Daemon lifecycle must recover this owner.").await?;
                    }
                    anyhow::bail!("Communication effect owner failed; claimed effects were retained for reconciliation.");
                }
            }
            if effects.is_none() {
                let owner = runtime.clone();
                let after = recovery_after.clone();
                effects=runtime.lifecycle.spawn(OwnedWork::Effect,None,async move {
                    let next = owner.recover_accepted_work(&after).await?;
                    owner.admit_pending().await?;
                    owner.enqueue_completed_replies().await?;
                    Ok(next)
                });
            }
            tokio::select! { biased;
                _ = stop.changed() => break,
                _ = runtime.lifecycle.wait_for_stop() => break,
                _ = runtime.wake.notified() => {},
                _ = tokio::time::sleep(Duration::from_millis(500)) => {},
            }
        }
        Ok(())
    }.await;
    runtime.owner_stopping.store(true, Ordering::SeqCst);
    let mut status_failed = false;
    for (id, session) in sessions {
        let revision = session.revision;
        let binding = session.binding;
        stop_session(session).await;
        if result.is_ok() && db::listener_status(&runtime.database,&id,revision,binding,ConnectorStatus::Disconnected,
            "Daemon transport owner stopped. Exclusive saved intent is retained for restart; accepted Kanto work was not cancelled.").await.is_err() { status_failed=true; }
    }
    // On shutdown join accepted bounded effects; no new row can dispatch. An
    // aborted send/admission retains its claim for reconciliation on restart.
    let mut effect_cleanup_unconfirmed = false;
    if let Some(mut effects) = effects {
        match tokio::time::timeout(Duration::from_secs(30), &mut effects).await {
            Ok(Ok(Ok(_))) => {}
            Ok(_) => effect_cleanup_unconfirmed = true,
            Err(_) => {
                effects.abort();
                let _ = effects.await;
                effect_cleanup_unconfirmed = true;
            }
        }
    }
    if let Some(mut deliveries) = deliveries {
        match tokio::time::timeout(Duration::from_secs(30), &mut deliveries).await {
            Ok(Ok(Ok(()))) => {}
            Ok(_) => effect_cleanup_unconfirmed = true,
            Err(_) => {
                deliveries.abort();
                let _ = deliveries.await;
                effect_cleanup_unconfirmed = true;
            }
        }
    }
    if result.is_ok() && effect_cleanup_unconfirmed {
        return Err(anyhow::anyhow!("Connector owner joined after an interrupted/failed effect. Accepted admission/send claims remain uncertain and require reconciliation; shutdown did not prove their outcome."));
    }
    if result.is_ok() && status_failed {
        return Err(anyhow::anyhow!(
            "Connector transports stopped, but status publication was not confirmed."
        ));
    }
    result
}
async fn reconnect(
    runtime: ConnectorRuntime,
    mut record: db::ConnectionRecord,
    binding: i64,
    mut stop: watch::Receiver<bool>,
) {
    // ONE capture survives every reconnect. Saved policy edits never turn a
    // required proxy into an ambient/direct socket during this owned session.
    let captured = async {
        let guard = super::network::CurrentConnector::capture(
            &runtime,
            &record,
            Some(binding),
            Some(stop.clone()),
            None,
        )
        .await?;
        runtime
            .http
            .capture(&record.principal_id, &record.definition.id, guard)
            .await
    }
    .await;
    let http = match captured {
        Ok(http) => http,
        Err(_) => {
            let _ = db::listener_status(
                &runtime.database,
                &record.definition.id,
                record.definition.revision,
                binding,
                ConnectorStatus::ReconnectRequired,
                "Captured connector transport/authority is unavailable; no listener started.",
            )
            .await;
            return;
        }
    };
    let mut failures = 0u32;
    loop {
        if *stop.borrow() {
            return;
        }
        let started = tokio::time::Instant::now();
        let listener_stop = stop.clone();
        let result = tokio::select! { biased;
            _ = stop.changed() => return,
            result = adapters::listen(&runtime, &http, &record, binding, listener_stop) => result,
        };
        if result.is_ok() {
            return;
        }
        if started.elapsed() > Duration::from_secs(60) {
            failures = 0;
        }
        failures += 1;
        let reason = if failures >= 8 {
            "Connection unavailable after bounded reconnect attempts. Check credentials/platform grants and explicitly Reconnect; no work was cancelled."
        } else {
            "Connection interrupted; bounded reconnect uses the committed cursor. No ambiguous outbound send is replayed."
        };
        let _ = db::listener_status(
            &runtime.database,
            &record.definition.id,
            record.definition.revision,
            binding,
            ConnectorStatus::ReconnectRequired,
            reason,
        )
        .await;
        if failures >= 8 {
            return;
        }
        let delay = Duration::from_secs((1u64 << (failures - 1)).min(60));
        tokio::select! { biased; _ = stop.changed() => return, _ = tokio::time::sleep(delay) => {} }
        let refreshed = async {
            let mut tx = runtime.database.transaction().await?;
            let record = db::capture_current(
                &mut tx,
                &record.principal_id,
                &record.definition.id,
                record.definition.revision,
                binding,
            )
            .await?;
            tx.commit().await?;
            Ok::<_, anyhow::Error>(record)
        }
        .await;
        match refreshed {
            Ok(latest) => record = latest,
            Err(_) => return,
        }
    }
}
