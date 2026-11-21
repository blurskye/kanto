//! Network work runs on a tokio runtime owned by the app. GPUI awaits the
//! results on its own executor, so typing and painting never wait on I/O.

use gpui::{App, Global, Task};
use std::future::Future;

/// Handle to the tokio runtime that drives kanto-client's HTTP futures.
pub struct Runtime(pub tokio::runtime::Handle);

impl Global for Runtime {}

struct OwnedTask<T>(tokio::task::JoinHandle<T>);
impl<T> Drop for OwnedTask<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Run view-owned work on Tokio. Dropping the GPUI task drops its network work.
/// Detached callers retain the task until it finishes.
pub fn spawn<T>(cx: &App, future: impl Future<Output = T> + Send + 'static) -> Task<T>
where
    T: Send + 'static,
{
    let handle = cx.global::<Runtime>().0.clone();
    cx.background_executor().spawn(async move {
        let mut task = OwnedTask(handle.spawn(future));
        match (&mut task.0).await {
            Ok(output) => output,
            // The runtime is dropped only as the app shuts down, when nothing waits for the
            // answer any more. The task then simply never finishes.
            Err(error) if error.is_cancelled() => std::future::pending().await,
            // A request that panicked is a bug, so its panic carries on to the caller.
            Err(error) => std::panic::resume_unwind(error.into_panic()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dropping_view_work_drops_a_quiet_reader() {
        let (started, ready) = tokio::sync::oneshot::channel();
        let (closed, dropped) = tokio::sync::oneshot::channel::<()>();
        let task = OwnedTask(tokio::spawn(async move {
            let _body = closed;
            let _ = started.send(());
            std::future::pending::<()>().await;
        }));
        ready.await.unwrap();
        drop(task);
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(1), dropped)
                .await
                .unwrap()
                .is_err()
        );
    }
}

/// Run `work` on the tokio runtime, then apply its result to the view that started it.
pub fn run<V: 'static, T: Send + 'static>(
    cx: &mut gpui::Context<V>,
    work: impl Future<Output = Result<T, String>> + Send + 'static,
    done: impl FnOnce(&mut V, Result<T, String>, &mut gpui::Context<V>) + 'static,
) {
    let pending = spawn(cx, work);
    cx.spawn(async move |this, cx| {
        let result = pending.await;
        this.update(cx, |page, cx| done(page, result, cx)).ok();
    })
    .detach();
}
