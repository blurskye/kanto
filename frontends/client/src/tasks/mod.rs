//! Task controls share the captured machine/principal session of every client.
mod controls;
use crate::connection::{ClientError, ClientSession, Reply};
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use crate::service::{ServiceConnection, Transport};
use kanto_contracts::tasks::controls::{SteerTask, SteeringReceipt, TaskResult};
use kanto_contracts::tasks::{SubmitTask, TaskHandle, TaskPage, TaskView};
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use serde_json::json;
use std::future::Future;
pub trait TaskControlConnection {
    fn task_operation_id(&self) -> impl Future<Output = Result<String, ClientError>>;
    fn steer_task(
        &self,
        input: SteerTask,
    ) -> impl Future<Output = Result<SteeringReceipt, ClientError>>;
    fn task_steering(
        &self,
        id: i64,
        after: i64,
    ) -> impl Future<Output = Result<Vec<SteeringReceipt>, ClientError>>;
    fn task_result(&self, id: i64)
        -> impl Future<Output = Result<Option<TaskResult>, ClientError>>;
}
pub trait TaskConnection {
    fn submit_task(
        &self,
        input: SubmitTask,
    ) -> impl Future<Output = Result<TaskHandle, ClientError>>;
    fn tasks(&self, before: Option<i64>) -> impl Future<Output = Result<TaskPage, ClientError>>;
    fn task(&self, id: i64) -> impl Future<Output = Result<TaskView, ClientError>>;
    fn cancel_task(&self, id: i64) -> impl Future<Output = Result<TaskView, ClientError>>;
}
impl<C: TaskConnection> ClientSession<C> {
    pub async fn submit_task(&self, input: SubmitTask) -> Reply<TaskHandle> {
        self.reply(self.connection().submit_task(input).await)
    }
    pub async fn tasks(&self, before: Option<i64>) -> Reply<TaskPage> {
        self.reply(self.connection().tasks(before).await)
    }
    pub async fn task(&self, id: i64) -> Reply<TaskView> {
        self.reply(self.connection().task(id).await)
    }
    pub async fn cancel_task(&self, id: i64) -> Reply<TaskView> {
        self.reply(self.connection().cancel_task(id).await)
    }
}
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
fn valid(handle: &TaskHandle) -> bool {
    handle.task_id > 0
        && handle.chat_id > 0
        && !handle.run_id.is_empty()
        && handle.run_id.len() <= 128
}
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: Transport> TaskConnection for ServiceConnection<T> {
    async fn submit_task(&self, input: SubmitTask) -> Result<TaskHandle, ClientError> {
        let caller = input.request.chat_id;
        let handle: TaskHandle = self
            .json(
                kanto_contracts::daemon::admission::SUBMIT_TASK,
                json!({"input":input}),
            )
            .await
            .map_err(|error| match error {
                ClientError::Rejected(404) => ClientError::Incompatible,
                other => other,
            })?;
        if !valid(&handle) || handle.chat_id == caller {
            return Err(ClientError::InvalidResponse);
        }
        Ok(handle)
    }
    async fn tasks(&self, before: Option<i64>) -> Result<TaskPage, ClientError> {
        if before.is_some_and(|id| id <= 0) {
            return Err(ClientError::InvalidRequest);
        }
        let page: TaskPage = self
            .json("/api/tasks/list", json!({"before_task_id":before}))
            .await?;
        let mut previous = before.unwrap_or(i64::MAX);
        for task in &page.tasks {
            if !valid(&task.handle)
                || task.handle.task_id >= previous
                || task.objective_preview.chars().count() > 512
            {
                return Err(ClientError::InvalidResponse);
            }
            previous = task.handle.task_id;
        }
        if page.tasks.len() > 32
            || page
                .next_before
                .is_some_and(|id| page.tasks.last().map(|task| task.handle.task_id) != Some(id))
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(page)
    }
    async fn task(&self, id: i64) -> Result<TaskView, ClientError> {
        if id <= 0 {
            return Err(ClientError::InvalidRequest);
        }
        let task: TaskView = self
            .json("/api/tasks/inspect", json!({"task_id":id}))
            .await?;
        if !valid(&task.handle) || task.handle.task_id != id {
            return Err(ClientError::InvalidResponse);
        }
        Ok(task)
    }
    async fn cancel_task(&self, id: i64) -> Result<TaskView, ClientError> {
        if id <= 0 {
            return Err(ClientError::InvalidRequest);
        }
        let task: TaskView = self
            .json("/api/tasks/cancel", json!({"task_id":id}))
            .await?;
        if !valid(&task.handle) || task.handle.task_id != id {
            return Err(ClientError::InvalidResponse);
        }
        Ok(task)
    }
}

#[cfg(all(
    test,
    any(
        feature = "native-client",
        feature = "browser-client",
        feature = "iroh-client",
        feature = "in-process-client"
    )
))]
mod tests;
