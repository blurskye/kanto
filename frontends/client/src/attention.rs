//! What needs the owner: one polled list across runs, bots, schedules and accounts,
//! and the seen mark that removes a finished item on every device.
use crate::connection::{ClientError, ClientSession, Reply};
use kanto_contracts::attention::*;
use std::future::Future;

/// More rows than the runtime can send mean the reply is not from a Kanto runtime.
const MAX_ROWS: usize = 1000;

pub trait AttentionConnection {
    fn attention(&self) -> impl Future<Output = Result<AttentionFeed, ClientError>>;
    fn dismiss_attention(&self, event_id: String) -> impl Future<Output = Result<(), ClientError>>;
}
fn valid(feed: &AttentionFeed) -> bool {
    let mut ids = std::collections::BTreeSet::new();
    feed.rows.len() <= MAX_ROWS
        && usize::try_from(feed.count).is_ok_and(|count| count == feed.rows.len())
        && feed
            .rows
            .iter()
            .all(|row| valid_event_id(&row.event_id) && ids.insert(row.event_id.as_str()))
}
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: crate::service::Transport> AttentionConnection for crate::service::ServiceConnection<T> {
    async fn attention(&self) -> Result<AttentionFeed, ClientError> {
        let feed: AttentionFeed = self
            .json("/api/attention/list", serde_json::json!({}))
            .await?;
        if !valid(&feed) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(feed)
    }
    async fn dismiss_attention(&self, event_id: String) -> Result<(), ClientError> {
        if !valid_event_id(&event_id) {
            return Err(ClientError::InvalidRequest);
        }
        self.json::<()>(
            "/api/attention/dismiss",
            serde_json::json!({"event_id":event_id}),
        )
        .await
    }
}
impl<C: AttentionConnection> ClientSession<C> {
    pub async fn attention(&self) -> Reply<AttentionFeed> {
        self.reply(self.connection().attention().await)
    }
    pub async fn dismiss_attention(&self, event_id: String) -> Reply<()> {
        self.reply(self.connection().dismiss_attention(event_id).await)
    }
}

#[cfg(all(test, feature = "in-process-client"))]
mod tests {
    use super::*;
    use crate::in_process::{InProcessBody, InProcessConnection};

    fn feed(count: u32, ids: &[&str]) -> Vec<u8> {
        let rows = ids
            .iter()
            .map(|id| AttentionRow {
                event_id: (*id).into(),
                kind: AttentionKind::AccountSignIn {
                    account_id: "a".into(),
                    label: "A".into(),
                },
                bot_id: None,
                project_id: None,
                chat_id: None,
                since: 0,
                seen: false,
            })
            .collect();
        serde_json::to_vec(&AttentionFeed { rows, count }).unwrap()
    }
    fn connection(body: Vec<u8>) -> InProcessConnection {
        InProcessConnection::from_dispatch(move |path, request, stream| {
            assert_eq!(path, "/api/attention/list");
            assert_eq!(request, serde_json::json!({}));
            assert!(!stream);
            let body = body.clone();
            Box::pin(async move { Ok(InProcessBody::from_bytes(body)) })
        })
    }
    #[tokio::test]
    async fn a_feed_with_matching_count_and_unique_ids_is_accepted() {
        let c = connection(feed(1, &["account:a"]));
        assert_eq!(c.attention().await.unwrap().rows.len(), 1);
    }
    #[tokio::test]
    async fn a_wrong_count_or_repeated_event_is_refused() {
        for body in [
            feed(2, &["account:a"]),
            feed(2, &["account:a", "account:a"]),
        ] {
            let c = connection(body);
            assert_eq!(c.attention().await, Err(ClientError::InvalidResponse));
        }
    }
    #[tokio::test]
    async fn only_attention_events_can_be_dismissed() {
        let c = InProcessConnection::from_dispatch(|path, body, _| {
            assert_eq!(path, "/api/attention/dismiss");
            assert_eq!(body, serde_json::json!({"event_id":"run-failed:r"}));
            Box::pin(async { Ok(InProcessBody::from_bytes(b"null".to_vec())) })
        });
        c.dismiss_attention("run-failed:r".into()).await.unwrap();
        assert_eq!(
            c.dismiss_attention("whatever".into()).await,
            Err(ClientError::InvalidRequest)
        );
    }
}
