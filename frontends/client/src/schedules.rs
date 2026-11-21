//! Schedules use the selected authenticated HTTP/Iroh/in-process transport.
use crate::connection::{ClientError, ClientSession, Reply};
use kanto_contracts::schedules::*;
use std::future::Future;

pub trait SchedulesConnection {
    fn list_schedules(
        &self,
        after: Option<String>,
    ) -> impl Future<Output = Result<SchedulePage, ClientError>>;
    fn load_schedule(&self, id: String) -> impl Future<Output = Result<ScheduleView, ClientError>>;
    fn schedule_operation_id(&self) -> impl Future<Output = Result<String, ClientError>>;
    fn resolve_schedule_time(
        &self,
        request: ResolveScheduleTime,
    ) -> impl Future<Output = Result<ResolvedScheduleTime, ClientError>>;
    fn save_schedule(
        &self,
        request: SaveSchedule,
    ) -> impl Future<Output = Result<ScheduleView, ClientError>>;
    fn pause_schedule(
        &self,
        request: PauseSchedule,
    ) -> impl Future<Output = Result<ScheduleView, ClientError>>;
    fn retire_schedule(
        &self,
        request: ScheduleMutation,
    ) -> impl Future<Output = Result<ScheduleView, ClientError>>;
    fn run_schedule_now(
        &self,
        request: RunScheduleNow,
    ) -> impl Future<Output = Result<OccurrenceView, ClientError>>;
    fn schedule_activity(
        &self,
        id: String,
        before: Option<i64>,
    ) -> impl Future<Output = Result<OccurrencePage, ClientError>>;
    fn schedule_support(&self) -> impl Future<Output = Result<ScheduleSupport, ClientError>>;
}
fn check_view(view: ScheduleView, id: &str, revision: i64) -> Result<ScheduleView, ClientError> {
    if view.id != id || view.revision != revision {
        Err(ClientError::InvalidResponse)
    } else {
        Ok(view)
    }
}
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: crate::service::Transport> SchedulesConnection for crate::service::ServiceConnection<T> {
    async fn list_schedules(&self, after: Option<String>) -> Result<SchedulePage, ClientError> {
        let page: SchedulePage = self
            .json(
                "/api/settings/schedules/list",
                serde_json::json!({"after":after}),
            )
            .await?;
        if page.schedules.len() > PAGE_SIZE || page.schedules.iter().any(|v| v.revision < 1) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(page)
    }
    async fn load_schedule(&self, id: String) -> Result<ScheduleView, ClientError> {
        let view: ScheduleView = self
            .json("/api/settings/schedules/load", serde_json::json!({"id":id}))
            .await?;
        if view.id != id || view.revision < 1 {
            return Err(ClientError::InvalidResponse);
        }
        Ok(view)
    }
    async fn resolve_schedule_time(
        &self,
        request: ResolveScheduleTime,
    ) -> Result<ResolvedScheduleTime, ClientError> {
        let result: ResolvedScheduleTime = self
            .json(
                "/api/settings/schedules/resolve-time",
                serde_json::json!({"request":request}),
            )
            .await?;
        if result.request != request {
            return Err(ClientError::InvalidResponse);
        }
        Ok(result)
    }
    async fn schedule_operation_id(&self) -> Result<String, ClientError> {
        let id: String = self
            .json(
                "/api/settings/schedules/operation-id",
                serde_json::json!({}),
            )
            .await?;
        if id.len() != 36 || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
            return Err(ClientError::InvalidResponse);
        }
        Ok(id)
    }
    async fn save_schedule(&self, request: SaveSchedule) -> Result<ScheduleView, ClientError> {
        let revision = request
            .expected_revision
            .checked_add(1)
            .ok_or(ClientError::InvalidRequest)?;
        let view = self
            .json(
                "/api/settings/schedules/save",
                serde_json::json!({"request":request}),
            )
            .await?;
        check_view(view, &request.id, revision)
    }
    async fn pause_schedule(&self, request: PauseSchedule) -> Result<ScheduleView, ClientError> {
        let revision = request
            .target
            .expected_revision
            .checked_add(1)
            .ok_or(ClientError::InvalidRequest)?;
        let view: ScheduleView = self
            .json(
                "/api/settings/schedules/pause",
                serde_json::json!({"request":request}),
            )
            .await?;
        if view.definition.paused != request.paused {
            return Err(ClientError::InvalidResponse);
        }
        check_view(view, &request.target.id, revision)
    }
    async fn retire_schedule(
        &self,
        request: ScheduleMutation,
    ) -> Result<ScheduleView, ClientError> {
        let revision = request
            .expected_revision
            .checked_add(1)
            .ok_or(ClientError::InvalidRequest)?;
        let view: ScheduleView = self
            .json(
                "/api/settings/schedules/retire",
                serde_json::json!({"request":request}),
            )
            .await?;
        if !view.retired {
            return Err(ClientError::InvalidResponse);
        }
        check_view(view, &request.id, revision)
    }
    async fn run_schedule_now(
        &self,
        request: RunScheduleNow,
    ) -> Result<OccurrenceView, ClientError> {
        let view: OccurrenceView = self
            .json(
                "/api/settings/schedules/run-now",
                serde_json::json!({"request":request}),
            )
            .await?;
        if view.schedule_id != request.target.id
            || view.schedule_revision != request.target.expected_revision
            || !view.manual
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(view)
    }
    async fn schedule_activity(
        &self,
        id: String,
        before: Option<i64>,
    ) -> Result<OccurrencePage, ClientError> {
        let page: OccurrencePage = self
            .json(
                "/api/settings/schedules/activity",
                serde_json::json!({"id":id,"before":before}),
            )
            .await?;
        if page.occurrences.len() > PAGE_SIZE
            || page.occurrences.iter().any(|v| v.schedule_id != id)
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(page)
    }
    async fn schedule_support(&self) -> Result<ScheduleSupport, ClientError> {
        self.json("/api/settings/schedules/support", serde_json::json!({}))
            .await
    }
}
impl<C: SchedulesConnection> ClientSession<C> {
    pub async fn list_schedules(&self, after: Option<String>) -> Reply<SchedulePage> {
        self.reply(self.connection().list_schedules(after).await)
    }
    pub async fn load_schedule(&self, id: String) -> Reply<ScheduleView> {
        self.reply(self.connection().load_schedule(id).await)
    }
    pub async fn schedule_operation_id(&self) -> Reply<String> {
        self.reply(self.connection().schedule_operation_id().await)
    }
    pub async fn resolve_schedule_time(
        &self,
        request: ResolveScheduleTime,
    ) -> Reply<ResolvedScheduleTime> {
        self.reply(self.connection().resolve_schedule_time(request).await)
    }
    pub async fn save_schedule(&self, request: SaveSchedule) -> Reply<ScheduleView> {
        self.reply(self.connection().save_schedule(request).await)
    }
    pub async fn pause_schedule(&self, request: PauseSchedule) -> Reply<ScheduleView> {
        self.reply(self.connection().pause_schedule(request).await)
    }
    pub async fn retire_schedule(&self, request: ScheduleMutation) -> Reply<ScheduleView> {
        self.reply(self.connection().retire_schedule(request).await)
    }
    pub async fn run_schedule_now(&self, request: RunScheduleNow) -> Reply<OccurrenceView> {
        self.reply(self.connection().run_schedule_now(request).await)
    }
    pub async fn schedule_activity(
        &self,
        id: String,
        before: Option<i64>,
    ) -> Reply<OccurrencePage> {
        self.reply(self.connection().schedule_activity(id, before).await)
    }
    pub async fn schedule_support(&self) -> Reply<ScheduleSupport> {
        self.reply(self.connection().schedule_support().await)
    }
}

#[cfg(all(test, feature = "in-process-client"))]
mod tests {
    use super::*;
    use crate::in_process::{InProcessBody, InProcessConnection};
    #[tokio::test]
    async fn activity_is_typed_bounded_and_scoped_not_a_generic_command() {
        let c = InProcessConnection::from_dispatch(|path, body, stream| {
            assert_eq!(path, "/api/settings/schedules/activity");
            assert_eq!(body, serde_json::json!({"id":"s","before":7}));
            assert!(!stream);
            Box::pin(async {
                Ok(InProcessBody::from_bytes(
                    serde_json::to_vec(&OccurrencePage {
                        occurrences: vec![],
                        next_before: None,
                    })
                    .unwrap(),
                ))
            })
        });
        assert_eq!(
            c.schedule_activity("s".into(), Some(7))
                .await
                .unwrap()
                .occurrences
                .len(),
            0
        );
    }
    #[tokio::test]
    async fn a_b_a_rejects_schedule_reply_even_when_labels_return() {
        let c = InProcessConnection::from_dispatch(|_, _, _| {
            Box::pin(async {
                Ok(InProcessBody::from_bytes(
                    serde_json::to_vec(&SchedulePage {
                        schedules: vec![],
                        next_after: None,
                    })
                    .unwrap(),
                ))
            })
        });
        let context = crate::connection::ResourceContext {
            runtime_id: "A".into(),
            principal_id: "owner".into(),
            project_directory_id: None,
        };
        let a = ClientSession::new(c.clone(), context.clone());
        let reply = a.list_schedules(None).await;
        let _b = ClientSession::new(
            c.clone(),
            crate::connection::ResourceContext {
                runtime_id: "B".into(),
                ..context.clone()
            },
        );
        let returning = ClientSession::new(c, context);
        assert_eq!(
            reply.into_current(&returning),
            Err(ClientError::StaleContext)
        );
    }
}
