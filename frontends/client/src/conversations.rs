//! Typed conversation operations. The runtime owns validation and persistence.
#[cfg(all(test, feature = "in-process-client"))]
mod access_tests;
pub mod drafts;
use crate::connection::ClientError;
use crate::service::{ServiceConnection, Transport};
use kanto_contracts::conversations::sessions::*;
use kanto_contracts::runs::access::{AccessScope, ChatAccessChoice};
use serde_json::json;
use std::future::Future;
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: Transport> ServiceConnection<T> {
    pub async fn steer_chat(
        &self,
        chat_id: i64,
        text: String,
        attachments: Vec<String>,
        client_id: String,
    ) -> Result<(), SteerChatError> {
        let input = kanto_contracts::conversations::steering::SteerChat {
            text,
            attachments,
            client_id,
        };
        if chat_id <= 0 || !input.valid() {
            return Err(SteerChatError::Request(ClientError::InvalidRequest));
        }
        self.json(&format!("/api/chats/{chat_id}/steer"), json!(input))
            .await
            .map_err(|error| match error {
                // This route reserves 409 for NoActiveRun.
                ClientError::Conflict => SteerChatError::NoActiveRun,
                other => SteerChatError::Request(other),
            })
    }

    pub async fn mark_seen(&self, chat_id: i64, through: i64) -> Result<(), ClientError> {
        use crate::service::{Deadline, MAX_RESPONSE, UNARY_DEADLINE};
        if chat_id <= 0 || through <= 0 {
            return Err(ClientError::InvalidRequest);
        }
        self.request_json(
            "PUT",
            &format!("/api/chats/{chat_id}/seen"),
            json!(MarkChatSeen { through }),
            Deadline::Unary(UNARY_DEADLINE),
            MAX_RESPONSE,
        )
        .await
    }

    pub async fn load_todos(
        &self,
        chat_id: i64,
    ) -> Result<Vec<kanto_contracts::todos::Todo>, ClientError> {
        if chat_id <= 0 {
            return Err(ClientError::InvalidRequest);
        }
        let todos: Vec<kanto_contracts::todos::Todo> = self
            .json("/api/conversations/todos", json!({"chat_id": chat_id}))
            .await?;
        kanto_contracts::todos::parse(&json!({"todos": todos}))
            .map_err(|_| ClientError::InvalidResponse)
    }

    /// Read every sidebar page for native clients that display a complete list.
    pub async fn all_chats(&self) -> Result<Vec<StoredChatSummary>, ClientError> {
        self.all_chats_with_revision().await.map(|(chats, _)| chats)
    }

    /// Keep the ordering revision from the same snapshot as the loaded rows.
    pub async fn all_chats_with_revision(
        &self,
    ) -> Result<(Vec<StoredChatSummary>, i64), ClientError> {
        use kanto_contracts::conversations::browse::{ChatGroup, ChatPageRequest};
        let mut chats = Vec::new();
        let mut after = None;
        let mut revision = None;
        loop {
            let page = self
                .chat_page(ChatPageRequest {
                    group: ChatGroup::All,
                    query: String::new(),
                    after: after.clone(),
                    limit: 100,
                })
                .await?;
            if page.revision < 0
                || revision.is_some_and(|revision| revision != page.revision)
                || page.next.as_ref().is_some_and(|next| {
                    next.revision != page.revision || Some(next) == after.as_ref()
                })
            {
                return Err(ClientError::StaleContext);
            }
            revision = Some(page.revision);
            chats.extend(page.chats);
            after = page.next;
            if after.is_none() {
                return Ok((chats, page.revision));
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SteerChatError {
    NoActiveRun,
    Request(ClientError),
}

pub trait ConversationConnection {
    fn edit_chat(
        &self,
        request: kanto_contracts::conversations::edit::ChatEdit,
    ) -> impl Future<Output = Result<(), ClientError>>;
    fn transcript_page(
        &self,
        request: kanto_contracts::conversations::transcript::TranscriptRequest,
    ) -> impl Future<
        Output = Result<kanto_contracts::conversations::transcript::TranscriptPage, ClientError>,
    >;
    fn content_page(
        &self,
        request: kanto_contracts::conversations::transcript::ContentRequest,
    ) -> impl Future<Output = Result<kanto_contracts::conversations::transcript::ContentPage, ClientError>>;
    fn tool_presentation(
        &self,
        chat_id: i64,
        message_id: i64,
    ) -> impl Future<Output = Result<Option<String>, ClientError>>;
    fn chat_page(
        &self,
        request: kanto_contracts::conversations::browse::ChatPageRequest,
    ) -> impl Future<Output = Result<kanto_contracts::conversations::browse::ChatPage, ClientError>>;
    fn place_chat(
        &self,
        request: kanto_contracts::conversations::browse::ChatPlacement,
    ) -> impl Future<Output = Result<i64, ClientError>>;
    fn list_chats(&self) -> impl Future<Output = Result<Vec<StoredChatSummary>, ClientError>>;
    fn move_chat(
        &self,
        request: ChatProjectChange,
    ) -> impl Future<Output = Result<(), ClientError>>;
    fn create_chat(&self, title: String) -> impl Future<Output = Result<i64, ClientError>>;
    fn fork_chat(
        &self,
        chat_id: i64,
        through_message_id: i64,
    ) -> impl Future<Output = Result<StoredChatSummary, ClientError>>;
    fn load_chat(
        &self,
        chat_id: i64,
    ) -> impl Future<Output = Result<Vec<StoredMessage>, ClientError>>;
    fn load_chat_runtime(
        &self,
        chat_id: i64,
    ) -> impl Future<Output = Result<Option<ChatRuntimeSelection>, ClientError>>;
    fn load_chat_context_usage(
        &self,
        chat_id: i64,
    ) -> impl Future<Output = Result<Option<ChatContextUsage>, ClientError>>;
    fn load_default_runtime(
        &self,
    ) -> impl Future<Output = Result<Option<DefaultRuntimeSelection>, ClientError>>;
    /// Change only the next-send access choice. Older/fake adapters must fail
    /// honestly; they cannot acknowledge by saving a stale runtime selection.
    fn save_chat_access(
        &self,
        _chat_id: i64,
        _scope: AccessScope,
    ) -> impl Future<Output = Result<(), ClientError>> {
        async { Err(ClientError::Incompatible) }
    }
    fn save_chat_runtime(
        &self,
        selection: ChatRuntimeSelection,
    ) -> impl Future<Output = Result<(), ClientError>>;
    fn list_projects(&self) -> impl Future<Output = Result<Vec<StoredProject>, ClientError>>;
    fn create_project(
        &self,
        title: String,
        location: Option<String>,
    ) -> impl Future<Output = Result<i64, ClientError>>;
}
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: Transport> ConversationConnection for ServiceConnection<T> {
    async fn edit_chat(
        &self,
        request: kanto_contracts::conversations::edit::ChatEdit,
    ) -> Result<(), ClientError> {
        if !request.valid() {
            return Err(ClientError::InvalidRequest);
        }
        self.json("/api/conversations/edit", json!({"request":request}))
            .await
    }
    async fn transcript_page(
        &self,
        request: kanto_contracts::conversations::transcript::TranscriptRequest,
    ) -> Result<kanto_contracts::conversations::transcript::TranscriptPage, ClientError> {
        if !request.valid() {
            return Err(ClientError::InvalidRequest);
        }
        let page: kanto_contracts::conversations::transcript::TranscriptPage = self
            .json("/api/conversations/transcript", json!({"request":request}))
            .await?;
        if page.entries.len() > usize::from(request.limit)
            || page.entries.iter().any(|e| {
                e.message.chat_id != request.chat_id
                    || e.message.id <= 0
                    || e.message.id > request.through
                    || e.message.id >= request.before.unwrap_or(i64::MAX)
                    || e.message.provider_payload_json.is_some()
                    || e.failed_run.as_ref().is_some_and(|notice| {
                        e.message.role != "error"
                            || e.usage_limit.is_some()
                            || notice.run_id.trim().is_empty()
                    })
            })
            || page
                .entries
                .windows(2)
                .any(|w| w[0].message.id >= w[1].message.id)
            || page
                .next_before
                .is_some_and(|id| page.entries.first().is_none_or(|e| e.message.id != id))
        {
            return Err(ClientError::InvalidResponse);
        }
        if let Some(project) = &page.project {
            if project.record.as_ref().is_some_and(|r| r.id <= 0)
                || project.directory.as_ref().is_some_and(|d| {
                    d.id.is_empty() || d.record_id != project.record.as_ref().map(|r| r.id)
                })
            {
                return Err(ClientError::InvalidResponse);
            }
        }
        Ok(page)
    }
    async fn content_page(
        &self,
        request: kanto_contracts::conversations::transcript::ContentRequest,
    ) -> Result<kanto_contracts::conversations::transcript::ContentPage, ClientError> {
        if !request.valid() {
            return Err(ClientError::InvalidRequest);
        }
        let page: kanto_contracts::conversations::transcript::ContentPage = self
            .json("/api/conversations/content", json!({"request":request}))
            .await?;
        if !page.valid_for(&request) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(page)
    }
    async fn tool_presentation(
        &self,
        chat_id: i64,
        message_id: i64,
    ) -> Result<Option<String>, ClientError> {
        if chat_id <= 0 || message_id <= 0 {
            return Err(ClientError::InvalidRequest);
        }
        self.json(
            "/api/conversations/presentation",
            json!({"chat_id":chat_id,"message_id":message_id}),
        )
        .await
    }
    async fn chat_page(
        &self,
        request: kanto_contracts::conversations::browse::ChatPageRequest,
    ) -> Result<kanto_contracts::conversations::browse::ChatPage, ClientError> {
        if !request.valid() {
            return Err(ClientError::InvalidRequest);
        }
        let page: kanto_contracts::conversations::browse::ChatPage = self
            .json("/api/conversations/page", json!({"request":request}))
            .await?;
        if page.chats.len() > usize::from(request.limit) || page.chats.iter().any(|c| c.id <= 0) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(page)
    }
    async fn place_chat(
        &self,
        request: kanto_contracts::conversations::browse::ChatPlacement,
    ) -> Result<i64, ClientError> {
        if !request.valid() {
            return Err(ClientError::InvalidRequest);
        }
        let expected = request
            .revision
            .checked_add(1)
            .ok_or(ClientError::InvalidRequest)?;
        let revision: i64 = self
            .json("/api/conversations/place", json!({"request":request}))
            .await?;
        if revision != expected {
            return Err(ClientError::InvalidResponse);
        }
        Ok(revision)
    }
    async fn list_chats(&self) -> Result<Vec<StoredChatSummary>, ClientError> {
        self.json("/api/app/chats", json!({})).await
    }
    async fn move_chat(&self, request: ChatProjectChange) -> Result<(), ClientError> {
        if !request.valid() {
            return Err(ClientError::InvalidRequest);
        }
        self.json("/api/conversations/project", json!({"request":request}))
            .await
    }
    async fn create_chat(&self, title: String) -> Result<i64, ClientError> {
        let id = self
            .json("/api/app/chat/create", json!({"title":title}))
            .await?;
        if id <= 0 {
            return Err(ClientError::InvalidResponse);
        }
        Ok(id)
    }
    async fn fork_chat(
        &self,
        chat_id: i64,
        through_message_id: i64,
    ) -> Result<StoredChatSummary, ClientError> {
        if chat_id <= 0 || through_message_id <= 0 {
            return Err(ClientError::InvalidRequest);
        }
        let fork: StoredChatSummary = self
            .json(
                "/api/app/chat/fork",
                json!({"chat_id":chat_id,"through_message_id":through_message_id}),
            )
            .await?;
        if fork.id <= 0 || fork.id == chat_id {
            return Err(ClientError::InvalidResponse);
        }
        Ok(fork)
    }
    async fn load_chat(&self, chat_id: i64) -> Result<Vec<StoredMessage>, ClientError> {
        if chat_id <= 0 {
            return Err(ClientError::InvalidRequest);
        }
        let rows: Vec<StoredMessage> = self
            .json("/api/app/chat/load", json!({"chat_id":chat_id}))
            .await?;
        if rows.iter().any(|m| m.chat_id != chat_id) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(rows)
    }
    async fn load_default_runtime(&self) -> Result<Option<DefaultRuntimeSelection>, ClientError> {
        self.json("/api/app/runtime/default/load", json!({})).await
    }
    async fn list_projects(&self) -> Result<Vec<StoredProject>, ClientError> {
        self.json("/api/app/projects", json!({})).await
    }
    async fn create_project(
        &self,
        title: String,
        location: Option<String>,
    ) -> Result<i64, ClientError> {
        let id = self
            .json(
                "/api/app/project/create",
                json!({"title":title,"location":location}),
            )
            .await?;
        if id <= 0 {
            return Err(ClientError::InvalidResponse);
        }
        Ok(id)
    }
    async fn load_chat_runtime(
        &self,
        chat_id: i64,
    ) -> Result<Option<ChatRuntimeSelection>, ClientError> {
        if chat_id <= 0 {
            return Err(ClientError::InvalidRequest);
        }
        let row: Option<ChatRuntimeSelection> = self
            .json("/api/app/chat/runtime/load", json!({"chat_id":chat_id}))
            .await?;
        if row.as_ref().is_some_and(|r| r.chat_id != chat_id) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(row)
    }
    async fn load_chat_context_usage(
        &self,
        chat_id: i64,
    ) -> Result<Option<ChatContextUsage>, ClientError> {
        if chat_id <= 0 {
            return Err(ClientError::InvalidRequest);
        }
        let row: Option<ChatContextUsage> = self
            .json("/api/app/chat/context-usage", json!({"chat_id":chat_id}))
            .await?;
        if row.as_ref().is_some_and(|r| r.chat_id != chat_id) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(row)
    }
    async fn save_chat_access(&self, chat_id: i64, scope: AccessScope) -> Result<(), ClientError> {
        if chat_id <= 0 {
            return Err(ClientError::InvalidRequest);
        }
        let request = ChatAccessChoice {
            chat_id,
            access_scope: scope,
        };
        self.json("/api/conversations/access", json!({"request": request}))
            .await
    }
    async fn save_chat_runtime(&self, selection: ChatRuntimeSelection) -> Result<(), ClientError> {
        self.json("/api/app/chat/runtime/save", json!({"selection":selection}))
            .await
    }
}
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: Transport> ServiceConnection<T> {
    pub async fn load_app_preferences(
        &self,
    ) -> Result<kanto_contracts::configuration::AppPreferences, ClientError> {
        self.json("/api/app/preferences/load", json!({})).await
    }
    pub async fn list_agents(
        &self,
    ) -> Result<Vec<kanto_contracts::configuration::StoredAgent>, ClientError> {
        self.json("/api/app/agents", json!({})).await
    }
}

#[cfg(all(test, feature = "in-process-client"))]
mod transcript_tests {
    use super::*;
    use crate::in_process::{InProcessBody, InProcessConnection};
    use kanto_contracts::conversations::transcript::{ContentPage, ContentRequest};

    #[tokio::test]
    async fn complete_native_listing_follows_the_cursor_past_one_hundred_chats() {
        use kanto_contracts::conversations::browse::{ChatCursor, ChatPage, ChatPageRequest};
        let connection = InProcessConnection::from_dispatch(move |path, body, _| {
            assert_eq!(path, "/api/conversations/page");
            let request: ChatPageRequest = serde_json::from_value(body["request"].clone()).unwrap();
            let first = request.after.is_none();
            if let Some(cursor) = request.after {
                assert_eq!(cursor.id, 100);
            }
            let page = ChatPage {
                chats: (if first { 1..=100 } else { 101..=101 })
                    .map(|id| StoredChatSummary {
                        id,
                        title: format!("Chat {id}"),
                        updated_at: "today".into(),
                        seen_through: None,
                        last_message_id: None,
                        project_id: Some(id % 2 + 1),
                        bot_ids: Vec::new(),
                        limited: false,
                        resets_at: None,
                        stop: None,
                    })
                    .collect(),
                next: first.then(|| ChatCursor {
                    bucket: 0,
                    position: 100,
                    updated_at: "today".into(),
                    id: 100,
                    revision: 4,
                }),
                revision: 4,
            };
            let bytes = serde_json::to_vec(&page).unwrap();
            Box::pin(async move { Ok(InProcessBody::from_bytes(bytes)) })
        });
        let (chats, revision) = connection.all_chats_with_revision().await.unwrap();
        assert_eq!(revision, 4);
        assert_eq!(chats.len(), 101);
        assert_eq!(chats.last().unwrap().id, 101);
    }

    #[tokio::test]
    async fn placement_forwards_the_anchor_and_rejects_stale_or_mismatched_replies() {
        use kanto_contracts::conversations::browse::ChatPlacement;
        for (reply, expected) in [
            (Ok(5), Ok(5)),
            (Ok(4), Err(ClientError::InvalidResponse)),
            (Err(ClientError::Conflict), Err(ClientError::Conflict)),
        ] {
            let connection = InProcessConnection::from_dispatch(move |path, body, _| {
                assert_eq!(path, "/api/conversations/place");
                assert_eq!(
                    body["request"],
                    json!({"chat_id":7,"anchor_id":9,"after":true,"revision":4})
                );
                let reply = reply.clone();
                Box::pin(async move {
                    reply.map(|revision| {
                        InProcessBody::from_bytes(revision.to_string().into_bytes())
                    })
                })
            });
            assert_eq!(
                connection
                    .place_chat(ChatPlacement {
                        chat_id: 7,
                        anchor_id: 9,
                        after: true,
                        revision: 4,
                    })
                    .await,
                expected
            );
        }
    }

    #[tokio::test]
    async fn current_todos_are_read_without_loading_transcript_pages() {
        let connection = InProcessConnection::from_dispatch(move |path, body, _| {
            assert_eq!(path, "/api/conversations/todos");
            assert_eq!(body["chat_id"], 7);
            Box::pin(async {
                Ok(InProcessBody::from_bytes(
                    br#"[{"content":"Still pending","status":"pending"}]"#.to_vec(),
                ))
            })
        });
        let todos = connection.load_todos(7).await.unwrap();
        assert_eq!(todos.len(), 1);
        assert_eq!(todos[0].content, "Still pending");
    }

    #[tokio::test]
    async fn transcript_page_preserves_failed_run_id_and_retry_eligibility() {
        use kanto_contracts::conversations::transcript::{FailedRunNotice, TranscriptRequest};

        let connection = InProcessConnection::from_dispatch(move |path, body, _| {
            assert_eq!(path, "/api/conversations/transcript");
            assert_eq!(body["request"]["chat_id"], 7);
            let entry = |id, retry_allowed| {
                json!({
                    "message": {"id": id, "chat_id": 7, "role": "error", "content": "Failed."},
                    "content_chars": 7,
                    "presentation_deferred": false,
                    "failed_run": {"run_id": format!("run-{id}"), "retry_allowed": retry_allowed},
                })
            };
            let reply = json!({"entries": [entry(9, false), entry(11, true)]}).to_string();
            Box::pin(async move { Ok(InProcessBody::from_bytes(reply.into_bytes())) })
        });
        let page = connection
            .transcript_page(TranscriptRequest {
                chat_id: 7,
                before: None,
                through: 11,
                limit: 20,
            })
            .await
            .unwrap();
        assert_eq!(page.entries.len(), 2);
        for (entry, (id, retry_allowed)) in page
            .entries
            .iter()
            .zip([("run-9", false), ("run-11", true)])
        {
            assert_eq!(
                entry.failed_run,
                Some(FailedRunNotice {
                    run_id: id.into(),
                    retry_allowed,
                })
            );
        }
    }

    #[tokio::test]
    async fn typed_content_reads_reject_gaps_and_keep_the_exact_captured_target() {
        for (text, valid) in [("中文🙂é", true), ("中文🙂", false), ("", false)] {
            let text = text.to_owned();
            let connection = InProcessConnection::from_dispatch(move |path, body, streaming| {
                assert_eq!(path, "/api/conversations/content");
                assert!(!streaming);
                let request: ContentRequest =
                    serde_json::from_value(body["request"].clone()).unwrap();
                assert_eq!(
                    (request.chat_id, request.message_id, request.offset),
                    (7, 90, 4096)
                );
                let bytes = serde_json::to_vec(&ContentPage {
                    text: text.clone(),
                    total_chars: 4100,
                })
                .unwrap();
                Box::pin(async move { Ok(InProcessBody::from_bytes(bytes)) })
            });
            let result = connection
                .content_page(ContentRequest {
                    chat_id: 7,
                    message_id: 90,
                    offset: 4096,
                })
                .await;
            assert_eq!(result.is_ok(), valid);
            if !valid {
                assert_eq!(result, Err(ClientError::InvalidResponse));
            }
        }
    }
}
