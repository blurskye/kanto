//! The palette's message rows: the daemon's message search over what people and agents wrote
//! (never worker chats), each hit an ~80-character snippet with its match ranges, at most two
//! a chat, newest first, in cursor pages.

use kanto_client::connection::ClientError;
use kanto_client::conversations::ConversationConnection;
use kanto_client::native::NativeConnection;
use kanto_contracts::conversations::message_search::{
    MessageMatchRange, MessageSearchCursor, MessageSearchHit, MessageSearchPage,
    MessageSearchRequest,
};
use std::ops::Range;

/// Hits a page asks for; the first page also sets how many "Show all" offers before paging on.
pub(crate) const PAGE: u16 = 50;
/// The mock lists at most two messages of one chat.
const PER_CHAT: u16 = 2;

/// The message hits read so far for one query.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Messages {
    /// The trimmed query these hits answer.
    pub query: String,
    pub hits: Vec<MessageSearchHit>,
    /// Where the next page starts; `None` once every hit is read.
    pub next: Option<MessageSearchCursor>,
}

impl Messages {
    /// A page read for `query` after `after`: the first page replaces, a later one appends.
    pub(crate) fn take(
        &mut self,
        query: &str,
        after: Option<MessageSearchCursor>,
        page: MessageSearchPage,
    ) {
        if after.is_none() || self.query != query {
            self.query = query.to_owned();
            self.hits.clear();
        }
        self.hits.extend(page.hits);
        self.next = page.next;
    }
}

pub(crate) async fn read_page(
    connection: NativeConnection,
    query: String,
    after: Option<MessageSearchCursor>,
) -> Result<MessageSearchPage, ClientError> {
    let request = MessageSearchRequest {
        query,
        limit: PAGE,
        per_chat: PER_CHAT,
        after,
    };
    crate::net::retry_read(|| connection.search_messages(request.clone())).await
}

/// The daemon's ranges (Unicode scalar offsets into the snippet) as byte ranges, dropping any
/// that don't fit the snippet.
pub(crate) fn byte_ranges(snippet: &str, ranges: &[MessageMatchRange]) -> Vec<Range<usize>> {
    let bounds: Vec<usize> = snippet
        .char_indices()
        .map(|(at, _)| at)
        .chain(std::iter::once(snippet.len()))
        .collect();
    ranges
        .iter()
        .filter_map(|range| {
            let start = *bounds.get(range.start as usize)?;
            let end = *bounds.get(range.end as usize)?;
            (start < end).then_some(start..end)
        })
        .collect()
}
