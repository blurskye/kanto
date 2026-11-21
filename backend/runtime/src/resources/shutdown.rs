//! Stops and joins owned work and reports the cleanup that was actually observed.

use super::*;

impl ShutdownReport {
    /// A clean shutdown stopped admitting work, joined every owned task and
    /// never had to abort a supervising execution, a provider stream or an
    /// effect with unconfirmed cleanup. A provider stream that had to be aborted
    /// is not clean: the attempt capture owns received evidence, the physical
    /// run-owner clone and returned credential-rotation custody inside that
    /// task, so forcing it drops uncommitted work instead of confirming it.
    /// Cooperative provider completion still counts as clean. A poisoned lock
    /// is never clean.
    pub fn clean(&self) -> bool {
        self.admission_quiesced
            && self.executions_aborted == 0
            && self.provider_tasks_aborted == 0
            && self.effects_aborted == 0
            && self.unjoined == 0
            && !self.forced_stop
            && !self.lock_poisoned
    }
}

#[derive(Default)]
struct AbortCounts {
    total: usize,
    executions: usize,
    providers: usize,
    effects: usize,
    interrupted_runs: Vec<String>,
}

impl RuntimeLifecycle {
    /// Bounded owned shutdown: close admission, let execution/effect/provider
    /// tasks stop cooperatively within `grace`, then deliver abort to whatever
    /// remains and wait a further fixed bound for that abort to be observed.
    /// Registrations are removed only after the owned future or blocking
    /// closure drops, so `unjoined` always names cleanup that was not confirmed,
    /// never a claimed join.
    pub async fn shutdown(&self, grace: Duration) -> ShutdownReport {
        const ABORT_JOIN_BOUND: Duration = Duration::from_secs(2);
        // The accounting boundary is the first stop, not this call: a caller
        // (such as the daemon) may close the gate before invoking shutdown.
        // Closing the gate first freezes the registry: after this returns no
        // new task can register, so the abort pass below sees every task this
        // runtime owns.
        let first_shutdown = !self.shutdown_reported.swap(true, Ordering::SeqCst);
        self.request_stop();
        let cooperatively_completed_before = if first_shutdown {
            let baseline = self.stop_completed_baseline.load(Ordering::SeqCst);
            if baseline == usize::MAX {
                // A gate that was already closed before this runtime tracked a
                // baseline still starts accounting now rather than counting
                // pre-stop completions.
                self.lock_registry().cooperatively_completed
            } else {
                baseline
            }
        } else {
            self.completed_reported.load(Ordering::SeqCst)
        };
        let deadline = tokio::time::Instant::now() + grace;
        let admission_quiesced = self.wait_admission_drained(deadline).await;
        self.wait_tasks_empty(deadline).await;

        let aborted = self.abort_registered();
        let mut report = ShutdownReport {
            admission_quiesced,
            forced_stop: aborted.total > 0,
            executions_aborted: aborted.executions,
            provider_tasks_aborted: aborted.providers,
            effects_aborted: aborted.effects,
            interrupted_runs: aborted.interrupted_runs,
            ..ShutdownReport::default()
        };
        // Wait for the abort to be observed. Entries that remain past this
        // bound are explicit unjoined cleanup, never a claimed join.
        let abort_deadline = tokio::time::Instant::now() + ABORT_JOIN_BOUND;
        self.wait_tasks_empty(abort_deadline).await;

        report.unjoined = self.outstanding();
        let total_completed = self.lock_registry().cooperatively_completed;
        report.completed = total_completed.saturating_sub(cooperatively_completed_before);
        // Remember what this report already accounted so a repeated shutdown
        // reports only completions observed after this close, never a duplicate.
        self.completed_reported
            .store(total_completed, Ordering::SeqCst);
        // Final gate state: an accepted operation that released its slot while
        // the tasks above were being aborted is reported quiesced, and a leaked
        // slot is reported open instead of trusted from the cooperative pass.
        report.admission_quiesced = self.lock_admission().admitted == 0;
        report.lock_poisoned = self.poisoned.load(Ordering::SeqCst);
        report
    }

    async fn wait_admission_drained(&self, deadline: tokio::time::Instant) -> bool {
        loop {
            if self.lock_admission().admitted == 0 {
                return true;
            }
            tokio::select! {
                _ = self.admission_idle.notified() => {}
                _ = tokio::time::sleep_until(deadline) => return self.lock_admission().admitted == 0,
            }
        }
    }

    async fn wait_tasks_empty(&self, deadline: tokio::time::Instant) -> bool {
        loop {
            if self.outstanding() == 0 {
                return true;
            }
            tokio::select! {
                _ = self.tasks_idle.notified() => {}
                _ = tokio::time::sleep_until(deadline) => return self.outstanding() == 0,
            }
        }
    }

    /// Deliver abort to every still-registered task exactly once. Entries stay
    /// registered until the task future is dropped, so an aborted task that has
    /// not observed cancellation keeps its registration and is later reported
    /// as unjoined instead of vanishing from the registry.
    fn abort_registered(&self) -> AbortCounts {
        let mut counts = AbortCounts::default();
        let mut registry = self.lock_registry();
        for task in registry.tasks.values_mut() {
            if task.aborted {
                continue;
            }
            task.aborted = true;
            counts.total += 1;
            match task.work {
                OwnedWork::Execution => counts.executions += 1,
                OwnedWork::ProviderStream | OwnedWork::RealtimeSession => counts.providers += 1,
                OwnedWork::Effect => counts.effects += 1,
            }
            if task.work == OwnedWork::Execution {
                if let Some(run_id) = task.run_id.as_ref() {
                    counts.interrupted_runs.push(run_id.clone());
                }
            }
            task.abort.abort();
        }
        counts
    }
}

impl RuntimeResources {
    /// Bounded owned shutdown for this runtime instance. Daemon composition
    /// calls this before releasing the installation lock.
    pub async fn shutdown_owned_work(&self, grace: Duration) -> ShutdownReport {
        self.handles.lifecycle.request_stop();
        let deadline = tokio::time::Instant::now() + grace;
        let mcp_stopped = tokio::time::timeout_at(deadline, self.handles.mcp_stdio.shutdown())
            .await
            .is_ok();
        let mut report = self
            .handles
            .lifecycle
            .shutdown(deadline.saturating_duration_since(tokio::time::Instant::now()))
            .await;
        if !mcp_stopped {
            report.unjoined += 1;
        }
        report
    }
}
