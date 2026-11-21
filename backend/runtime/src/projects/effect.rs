//! Bounded project mutations: cancelable waiting, then physically owned settlement.
//! Authority is captured before queueing and rechecked after capacity AND the
//! directory lease. The retained descriptor is never resolved from cwd/selection.
use super::Directory;
use crate::resources::RuntimeLifecycle;
use anyhow::{ensure, Result};
use std::{future::Future, pin::Pin, sync::Arc, time::Duration};

pub type AuthorityFuture = Pin<Box<dyn Future<Output = Result<()>> + Send>>;
pub type LiveAuthority = Arc<dyn Fn() -> AuthorityFuture + Send + Sync>;
const RECHECK: Duration = Duration::from_millis(25);

/// No async wrapper owns the physical registration: it belongs to the blocking
/// closure. Losing this caller cancels only waiting-to-begin. Once admitted,
/// cancellation/stop cannot abandon an already started bounded publication.
pub(crate) async fn mutate<T: Send + 'static>(
    lifecycle: Arc<RuntimeLifecycle>,
    run_id: Option<String>,
    directory: Arc<Directory>,
    authority: LiveAuthority,
    operation: impl FnOnce(&Directory) -> Result<T> + Send + 'static,
) -> Result<T> {
    check(&lifecycle, &authority).await?;
    let capacity = lifecycle.file_capacity();
    let permit = match capacity.clone().try_acquire_owned() {
        Ok(permit) => permit,
        Err(tokio::sync::TryAcquireError::Closed) => {
            anyhow::bail!("File effect capacity is closed.")
        }
        Err(tokio::sync::TryAcquireError::NoPermits) => {
            #[cfg(any(test, feature = "test-support"))]
            checkpoint(&lifecycle, Stage::CapacityWait).await;
            let acquire = capacity.acquire_owned();
            tokio::pin!(acquire);
            loop {
                tokio::select! {
                    biased;
                    _ = lifecycle.wait_for_stop() => anyhow::bail!("Runtime stopped; no file mutation began."),
                    permit = &mut acquire => break permit?,
                    _ = tokio::time::sleep(RECHECK) => check(&lifecycle, &authority).await?,
                }
            }
        }
    };
    check(&lifecycle, &authority).await?;
    let executor = tokio::runtime::Handle::current();
    // Dropping the async waiter closes this channel. A queued/running blocking
    // closure observes closure while waiting, but ignores it AFTER begin.
    let (caller, mut abandoned) = tokio::sync::oneshot::channel::<()>();
    let physical_lifecycle = Arc::clone(&lifecycle);
    let job = lifecycle.spawn_blocking_effect(run_id, move || {
        let _capacity = permit;
        let lease = executor.block_on(async {
            loop {
                check_waiting(&physical_lifecycle, &authority, &mut abandoned).await?;
                match directory.mutation_lease() {
                    Ok(lease) => break Ok::<_, anyhow::Error>(lease),
                    Err(error) if busy(&error) => {
                        #[cfg(any(test, feature = "test-support"))]
                        checkpoint(&physical_lifecycle, Stage::LeaseWait).await;
                        tokio::select! {
                            biased;
                            _ = &mut abandoned => anyhow::bail!("File mutation caller left before begin."),
                            _ = physical_lifecycle.wait_for_stop() => anyhow::bail!("Runtime stopped; no file mutation began."),
                            _ = tokio::time::sleep(RECHECK) => {}
                        }
                    }
                    Err(error) => return Err(error),
                }
            }
        })?;
        let _lease = lease;
        // The lease has no publication side effects. Revocation during lock
        // contention must deny here, even when an earlier check was successful.
        let _begun = executor.block_on(async {
            loop {
                check_waiting(&physical_lifecycle, &authority, &mut abandoned).await?;
                ensure!(matches!(abandoned.try_recv(), Err(tokio::sync::oneshot::error::TryRecvError::Empty)),
                    "File mutation caller left before begin.");
                // Physical-start linearization on the mutating thread, under
                // the same gate as request_stop. Nonblocking acquisition means
                // gate contention cannot leave authority from before a wait.
                if let Some(begun) = physical_lifecycle.try_begin_file_effect()? {
                    break Ok::<_, anyhow::Error>(begun);
                }
                tokio::select! {
                    biased;
                    _ = &mut abandoned => anyhow::bail!("File mutation caller left before begin."),
                    _ = physical_lifecycle.wait_for_stop() => anyhow::bail!("Runtime stopped; no file mutation began."),
                    _ = tokio::time::sleep(RECHECK) => {}
                }
            }
        })?;
        // Keep captured runtime/caller/run-owner custody through the whole IO,
        // even though no further live checks interrupt this begun mutation.
        let _authority = authority;
        // No pool, capacity, lock or async waits follow begin in production.
        #[cfg(any(test, feature = "test-support"))]
        executor.block_on(checkpoint(&physical_lifecycle, Stage::Begun));
        operation(&directory)
    }).ok_or_else(|| anyhow::anyhow!("Runtime stopped; no file mutation was dispatched."))?;
    let result = job.await?;
    drop(caller);
    result
}

async fn check(lifecycle: &RuntimeLifecycle, authority: &LiveAuthority) -> Result<()> {
    ensure!(
        !lifecycle.is_stopping(),
        "Runtime stopped; no file mutation began."
    );
    tokio::select! {
        biased;
        _ = lifecycle.wait_for_stop() => anyhow::bail!("Runtime stopped; no file mutation began."),
        result = authority() => result?,
    }
    // Final gate acquisition happens at physical begin, without blocking after
    // this live check. Dispatch/spawn gates also refuse a newly stopped runtime.
    Ok(())
}

async fn check_waiting(
    lifecycle: &RuntimeLifecycle,
    authority: &LiveAuthority,
    abandoned: &mut tokio::sync::oneshot::Receiver<()>,
) -> Result<()> {
    tokio::select! {
        biased;
        _ = abandoned => anyhow::bail!("File mutation caller left before begin."),
        result = check(lifecycle, authority) => result,
    }
}

fn busy(error: &anyhow::Error) -> bool {
    error.downcast_ref::<rustix::io::Errno>() == Some(&rustix::io::Errno::WOULDBLOCK)
}

/// Per-runtime handshakes, absent from production; no process-global starvation
/// or sleep-based guesses in the regression fixtures.
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    CapacityWait,
    LeaseWait,
    Begun,
}

#[cfg(any(test, feature = "test-support"))]
pub struct Probe {
    stage: Stage,
    reached: tokio::sync::Notify,
    release: tokio::sync::Semaphore,
}

#[cfg(any(test, feature = "test-support"))]
impl Probe {
    pub fn new(stage: Stage) -> Arc<Self> {
        Arc::new(Self {
            stage,
            reached: tokio::sync::Notify::new(),
            release: tokio::sync::Semaphore::new(0),
        })
    }
    pub async fn reached(&self) {
        self.reached.notified().await;
    }
    pub fn release(&self) {
        self.release.add_permits(1);
    }
    async fn pause(&self, stage: Stage) {
        if stage == self.stage {
            self.reached.notify_one();
            self.release
                .acquire()
                .await
                .expect("fixture probe open")
                .forget();
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
async fn checkpoint(lifecycle: &RuntimeLifecycle, stage: Stage) {
    if let Some(probe) = lifecycle.file_effect_probe() {
        probe.pause(stage).await;
    }
}
