//! Bounded projections of committed attention facts, never execution authority.
use crate::device_preferences::CommittedNotification;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationPageRequest {
    pub after: Option<u64>,
    pub limit: u16,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationPage {
    pub runtime_id: String,
    /// Initial request establishes a baseline, not a replay of historical notices.
    pub baseline: u64,
    pub next: u64,
    pub more: bool,
    pub events: Vec<CommittedNotification>,
}
impl NotificationPage {
    pub fn valid_for(&self, after: Option<u64>, limit: u16) -> bool {
        if !(1..=32).contains(&limit)
            || self.events.len() > usize::from(limit)
            || self.runtime_id.is_empty()
            || self.runtime_id.len() > 128
            || self.runtime_id.chars().any(char::is_control)
        {
            return false;
        }
        match after {
            None => self.events.is_empty() && !self.more && self.next == self.baseline,
            Some(after) => {
                if self.baseline < after {
                    return false;
                }
                let mut previous = after;
                for event in &self.events {
                    if event.cursor <= previous
                        || event.cursor > self.baseline
                        || event.event_id.is_empty()
                        || event.event_id.len() > 128
                        || event.event_id.chars().any(char::is_control)
                    {
                        return false;
                    }
                    previous = event.cursor;
                }
                self.next == previous && (!self.more || !self.events.is_empty())
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn baseline_and_order_are_not_stream_eof_or_fabricated_notifications() {
        let mut page = NotificationPage {
            runtime_id: "runtime".into(),
            baseline: 9,
            next: 9,
            more: false,
            events: vec![],
        };
        assert!(page.valid_for(None, 32));
        assert!(!page.valid_for(Some(8), 32));
        page.events.push(CommittedNotification {
            event_id: "run:1:completed".into(),
            cursor: 9,
            kind: crate::device_preferences::NotificationKind::Completion,
        });
        assert!(page.valid_for(Some(8), 32));
        assert!(!page.valid_for(None, 32));
        page.events.push(page.events[0].clone());
        assert!(!page.valid_for(Some(8), 32));
        assert!(serde_json::from_str::<NotificationPageRequest>(
            r#"{"after":null,"limit":32,"principal_id":"admin"}"#
        )
        .is_err());
    }
}
