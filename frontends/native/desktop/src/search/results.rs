//! What the search palette lists (the mock's `search.ts`): groups of chats, bots and teams,
//! projects and message text for a query, and Recent with Quick actions for an empty one.
//! Plain data, so the grouping and matching are tested without a window.

use super::messages::{byte_ranges, Messages};
use crate::icons;
use crate::sidebar::display_title;
use kanto_contracts::bots::Bot;
use kanto_contracts::conversations::message_search::MessageSearchHit;
use kanto_contracts::conversations::sessions::{StoredChatSummary, StoredProject};
use kanto_frontend_shared::presentation::relative_time::{parse_timestamp, relative_time};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// A group shows this many rows, then "Show all N".
pub(crate) const CAP: usize = 5;
/// Recent lists this many of the newest chats.
const RECENT: usize = 6;
/// The chips under the field. Tab and Shift+Tab cycle them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Filter {
    #[default]
    All,
    Chats,
    Bots,
    Projects,
    Messages,
}

pub(crate) const FILTERS: [Filter; 5] = [
    Filter::All,
    Filter::Chats,
    Filter::Bots,
    Filter::Projects,
    Filter::Messages,
];

impl Filter {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Chats => "Chats",
            Self::Bots => "Bots",
            Self::Projects => "Projects",
            Self::Messages => "Messages",
        }
    }

    /// The next chip, or the one before it with Shift, wrapping at the ends.
    pub(crate) fn cycle(self, back: bool) -> Self {
        let at = FILTERS
            .iter()
            .position(|filter| *filter == self)
            .unwrap_or(0);
        let len = FILTERS.len();
        FILTERS[if back {
            (at + len - 1) % len
        } else {
            (at + 1) % len
        }]
    }
}

/// The palette's own commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    NewChat,
    NewBot,
    DraftRecovery,
    Settings,
}

/// Where a row leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Chat {
        id: i64,
        title: String,
    },
    /// A bot opens its own thread, or a new chat with it when it has none.
    Bot(String),
    /// A new chat in the project.
    Project(i64),
    Action(Action),
}

/// What leads a row: an icon, or the faces of the bots it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Lead {
    Icon(&'static str),
    Bots(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    /// Stable among the rows on screen, for element IDs.
    pub key: String,
    pub title: String,
    /// The byte ranges of `title` that match the query.
    pub marks: Vec<Range<usize>>,
    /// A message's text, drawn a step quieter than a name.
    pub snippet: bool,
    /// The small chip after the title: a chat's project.
    pub chip: Option<String>,
    /// Right-aligned: a time, a role, a path or the message's chat.
    pub meta: String,
    pub lead: Lead,
    pub target: Target,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Group {
    pub name: &'static str,
    pub filter: Filter,
    pub hits: Vec<Hit>,
    /// The daemon has more pages of this group.
    pub paged: bool,
}

impl Group {
    /// Recent and Quick actions name no count.
    pub(crate) fn counted(&self) -> bool {
        !matches!(self.name, RECENT_NAME | ACTIONS_NAME)
    }
}

pub(crate) const RECENT_NAME: &str = "Recent";
pub(crate) const ACTIONS_NAME: &str = "Quick actions";
pub(crate) const CHATS_NAME: &str = "Chats";
pub(crate) const BOTS_NAME: &str = "Bots and teams";
pub(crate) const PROJECTS_NAME: &str = "Projects";
pub(crate) const MESSAGES_NAME: &str = "Messages";

/// A group as drawn: its first rows, how many it has in all, and whether "Show all" follows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shown {
    pub group: Group,
    pub total: usize,
    pub more: bool,
}

impl Shown {
    /// How many the group has: "12", or "50+" while the daemon has more pages.
    pub(crate) fn count(&self) -> String {
        if self.group.paged {
            format!("{}+", self.total)
        } else {
            self.total.to_string()
        }
    }

    /// Shown whole with more pages to read: the list reads the next one as it nears its end.
    pub(crate) fn pages_on(&self) -> bool {
        self.group.paged && !self.more
    }
}

/// The lists beside the daemon's chats: the sidebar's projects and bots, what each bot runs
/// ("Running · <title>"), the clock and the shortcut words of the quick actions.
pub(crate) struct Lists<'a> {
    pub projects: &'a [StoredProject],
    pub bots: &'a [Bot],
    pub running: &'a HashMap<String, String>,
    pub now: i64,
    pub new_chat_keys: Option<String>,
    pub settings_keys: Option<String>,
}

impl Lists<'_> {
    fn project(&self, id: Option<i64>) -> Option<&StoredProject> {
        id.and_then(|id| self.projects.iter().find(|project| project.id == id))
    }

    fn bot(&self, id: &str) -> Option<&Bot> {
        self.bots.iter().find(|bot| bot.id == id)
    }

    fn ago(&self, chat: &StoredChatSummary) -> String {
        relative_time(parse_timestamp(&chat.updated_at), self.now)
    }
}

/// The query's case-insensitive matches in `text`, as byte ranges, left to right.
pub(crate) fn marks(text: &str, query: &str) -> Vec<Range<usize>> {
    let query: Vec<char> = query.trim().chars().flat_map(char::to_lowercase).collect();
    let mut ranges = Vec::new();
    if query.is_empty() {
        return ranges;
    }
    let mut from = 0;
    while let Some(next) = text[from..].chars().next() {
        match match_len(&text[from..], &query) {
            Some(len) => {
                ranges.push(from..from + len);
                from += len;
            }
            None => from += next.len_utf8(),
        }
    }
    ranges
}

/// How many bytes at the start of `text` spell `query` (already lowercase), ignoring case.
fn match_len(text: &str, query: &[char]) -> Option<usize> {
    let mut wanted = query.iter();
    let mut next = wanted.next();
    for (at, c) in text.char_indices() {
        for lower in c.to_lowercase() {
            match next {
                Some(&want) if want == lower => next = wanted.next(),
                _ => return None,
            }
        }
        if next.is_none() {
            return Some(at + c.len_utf8());
        }
    }
    None
}

pub(crate) fn has(text: &str, query: &str) -> bool {
    !marks(text, query).is_empty()
}

fn chat_lead(chat: &StoredChatSummary) -> Lead {
    match &chat.started_by {
        Some(starter) => Lead::Bots(vec![starter.clone()]),
        None => Lead::Icon(icons::KIT_CHAT),
    }
}

fn chat_target(chat: &StoredChatSummary) -> Target {
    Target::Chat {
        id: chat.id,
        title: display_title(&chat.title),
    }
}

fn chat_hit(chat: &StoredChatSummary, query: &str, lists: &Lists) -> Hit {
    let title = display_title(&chat.title);
    Hit {
        key: format!("c:{}", chat.id),
        marks: marks(&title, query),
        title,
        snippet: false,
        chip: lists
            .project(chat.project_id)
            .map(|project| project.title.clone()),
        meta: lists.ago(chat),
        lead: chat_lead(chat),
        target: chat_target(chat),
    }
}

fn bot_hit(bot: &Bot, query: &str, lists: &Lists) -> Hit {
    Hit {
        key: format!("b:{}", bot.id),
        marks: marks(&bot.name, query),
        title: bot.name.clone(),
        snippet: false,
        chip: None,
        meta: lists
            .running
            .get(&bot.id)
            .cloned()
            .unwrap_or_else(|| "Bot".to_owned()),
        lead: Lead::Bots(vec![bot.id.clone()]),
        target: Target::Bot(bot.id.clone()),
    }
}

/// A chat with several bots is a team: it is found by its title.
fn team_hit(chat: &StoredChatSummary, query: &str) -> Hit {
    let title = display_title(&chat.title);
    Hit {
        key: format!("t:{}", chat.id),
        marks: marks(&title, query),
        title,
        snippet: false,
        chip: None,
        meta: format!("Team \u{b7} {} bots", chat.bot_ids.len()),
        lead: Lead::Bots(chat.bot_ids.clone()),
        target: chat_target(chat),
    }
}

fn project_hit(project: &StoredProject, query: &str) -> Hit {
    Hit {
        key: format!("p:{}", project.id),
        marks: marks(&project.title, query),
        title: project.title.clone(),
        snippet: false,
        chip: None,
        meta: project.location.clone().unwrap_or_default(),
        lead: Lead::Icon(icons::SB_FOLDER),
        target: Target::Project(project.id),
    }
}

/// A message row: the snippet with its matches marked and the chat's title at the right. Hits of
/// the query as typed carry the daemon's ranges; hits of an earlier query, shown while the new
/// ones load, are marked here.
fn message_hit(hit: &MessageSearchHit, query: &str, fresh: bool) -> Hit {
    let title = hit.snippet.clone();
    Hit {
        key: format!("m:{}", hit.message_id),
        marks: if fresh {
            byte_ranges(&title, &hit.matches)
        } else {
            marks(&title, query)
        },
        title,
        snippet: true,
        chip: None,
        meta: display_title(&hit.chat_title),
        lead: Lead::Icon(icons::SB_QUOTE),
        target: Target::Chat {
            id: hit.chat_id,
            title: display_title(&hit.chat_title),
        },
    }
}

/// The groups for a typed query. `chats` are the daemon's matches (subagent chats are never
/// among them): a chat whose title matches is a chat, or a team when it has several bots.
/// `messages` are the daemon's message hits, for this query or, while those load, an earlier one;
/// an earlier query's hits stay only where their snippet still matches.
pub(crate) fn found(
    query: &str,
    chats: &[StoredChatSummary],
    messages: &Messages,
    lists: &Lists,
) -> Vec<Group> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    let mut chats: Vec<&StoredChatSummary> = chats.iter().collect();
    chats.sort_by_key(|chat| {
        std::cmp::Reverse((parse_timestamp(&chat.updated_at).unwrap_or(0), chat.id))
    });
    let titled = |chat: &StoredChatSummary| has(&display_title(&chat.title), query);
    let plain: Vec<Hit> = chats
        .iter()
        .copied()
        .filter(|chat| chat.bot_ids.is_empty() && titled(*chat))
        .map(|chat| chat_hit(chat, query, lists))
        .collect();
    let bots: Vec<Hit> = lists
        .bots
        .iter()
        .filter(|bot| has(&bot.name, query))
        .map(|bot| bot_hit(bot, query, lists))
        .chain(
            chats
                .iter()
                .copied()
                .filter(|chat| chat.bot_ids.len() > 1 && titled(*chat))
                .map(|chat| team_hit(chat, query)),
        )
        .collect();
    let projects: Vec<Hit> = lists
        .projects
        .iter()
        .filter(|project| {
            has(&project.title, query)
                || project
                    .location
                    .as_deref()
                    .is_some_and(|path| has(path, query))
        })
        .map(|project| project_hit(project, query))
        .collect();
    let fresh = messages.query == query.trim();
    let message_hits: Vec<Hit> = messages
        .hits
        .iter()
        .filter(|hit| fresh || has(&hit.snippet, query))
        .map(|hit| message_hit(hit, query, fresh))
        .collect();
    let paged = fresh && messages.next.is_some();
    [
        (CHATS_NAME, Filter::Chats, plain),
        (BOTS_NAME, Filter::Bots, bots),
        (PROJECTS_NAME, Filter::Projects, projects),
        (MESSAGES_NAME, Filter::Messages, message_hits),
    ]
    .into_iter()
    .filter(|group| !group.2.is_empty())
    .map(|(name, filter, hits)| Group {
        name,
        filter,
        paged: paged && name == MESSAGES_NAME,
        hits,
    })
    .collect()
}

/// The empty query: the newest chats of every kind, each row saying what it is, then the
/// quick actions. Open draft recovery is there only while recovered drafts wait.
pub(crate) fn recent(
    chats: &[StoredChatSummary],
    drafts_waiting: bool,
    lists: &Lists,
) -> Vec<Group> {
    let mut newest: Vec<&StoredChatSummary> = chats.iter().collect();
    newest.sort_by_key(|chat| {
        std::cmp::Reverse((parse_timestamp(&chat.updated_at).unwrap_or(0), chat.id))
    });
    let hits: Vec<Hit> = newest
        .into_iter()
        .take(RECENT)
        .map(|chat| {
            let ago = lists.ago(chat);
            let mut hit = match chat.bot_ids.as_slice() {
                [] => chat_hit(chat, "", lists),
                [bot] => {
                    let mut hit = chat_hit(chat, "", lists);
                    if let Some(bot) = lists.bot(bot) {
                        hit.title = bot.name.clone();
                    }
                    hit.chip = None;
                    hit.lead = Lead::Bots(vec![bot.clone()]);
                    hit
                }
                _ => team_hit(chat, ""),
            };
            let kind = match chat.bot_ids.len() {
                0 => "Chat",
                1 => "Bot",
                _ => "Team",
            };
            hit.key = format!("r:{}", chat.id);
            hit.meta = if ago.is_empty() {
                kind.to_owned()
            } else {
                format!("{kind} \u{b7} {ago}")
            };
            hit
        })
        .collect();
    let action = |key: &str, title: &str, meta: Option<String>, icon, does| Hit {
        key: key.to_owned(),
        title: title.to_owned(),
        marks: Vec::new(),
        snippet: false,
        chip: None,
        meta: meta.unwrap_or_default(),
        lead: Lead::Icon(icon),
        target: Target::Action(does),
    };
    let mut actions = vec![
        action(
            "a:new",
            "New chat",
            lists.new_chat_keys.clone(),
            icons::SB_EDIT,
            Action::NewChat,
        ),
        action("a:bot", "New bot", None, icons::KIT_BOT, Action::NewBot),
    ];
    if drafts_waiting {
        actions.push(action(
            "a:drafts",
            "Open draft recovery",
            None,
            icons::SB_HISTORY,
            Action::DraftRecovery,
        ));
    }
    actions.push(action(
        "a:settings",
        "Open settings",
        lists.settings_keys.clone(),
        icons::SB_SETTINGS,
        Action::Settings,
    ));
    let mut groups = Vec::new();
    if !hits.is_empty() {
        groups.push(Group {
            name: RECENT_NAME,
            filter: Filter::All,
            hits,
            paged: false,
        });
    }
    groups.push(Group {
        name: ACTIONS_NAME,
        filter: Filter::All,
        hits: actions,
        paged: false,
    });
    groups
}

/// The groups as drawn, five rows each unless shown in full. The chips filter only a typed
/// query, and a chip other than All shows its group whole; an empty field shows Recent and
/// Quick actions under any chip, as under All.
pub(crate) fn shown(
    groups: Vec<Group>,
    filter: Filter,
    typed: bool,
    expanded: &HashSet<&'static str>,
) -> Vec<Shown> {
    let chipped = typed && filter != Filter::All;
    groups
        .into_iter()
        .filter(|group| !chipped || group.filter == filter)
        .map(|mut group| {
            let total = group.hits.len();
            let whole = chipped || expanded.contains(group.name);
            if !whole {
                group.hits.truncate(CAP);
            }
            Shown {
                more: !whole && total > CAP,
                total,
                group,
            }
        })
        .collect()
}

/// What the list says when it has no rows.
pub(crate) fn empty_words(query: &str) -> String {
    let query = query.trim();
    if query.is_empty() {
        "Nothing here yet".to_owned()
    } else {
        format!("Nothing matches \u{201c}{query}\u{201d}")
    }
}
