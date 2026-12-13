use super::messages::{byte_ranges, Messages};
use super::results::*;
use super::*;
use kanto_contracts::bots::Bot;
use kanto_contracts::conversations::message_search::{
    MessageMatchRange, MessageSearchCursor, MessageSearchHit, MessageSearchPage, MessageSearchRole,
};
use kanto_contracts::conversations::sessions::{StoredChatSummary, StoredProject};
use std::collections::{HashMap, HashSet};

/// 2026-12-10 18:50 UTC, the mock's fixture clock.
const NOW: i64 = 1796928600;

fn chat(id: i64, title: &str, minutes_ago: i64) -> StoredChatSummary {
    StoredChatSummary {
        started_by: None,
        running_since: None,
        queued: false,
        unread: 0,
        order: None,
        id,
        title: title.into(),
        updated_at: (NOW - minutes_ago * 60).to_string(),
        seen_through: None,
        last_message_id: None,
        project_id: None,
        bot_ids: Vec::new(),
        limited: false,
        resets_at: None,
        stop: None,
    }
}

fn with_bots(mut chat: StoredChatSummary, bots: &[&str]) -> StoredChatSummary {
    chat.bot_ids = bots.iter().map(|bot| (*bot).to_owned()).collect();
    chat
}

fn in_project(mut chat: StoredChatSummary, project: i64) -> StoredChatSummary {
    chat.project_id = Some(project);
    chat
}

fn bot(id: &str, name: &str) -> Bot {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": name, "icon": "", "instructions": "",
        "agent_id": "", "provider": "", "model": "",
        "thinking_variant": "", "created_at": 0
    }))
    .unwrap()
}

fn project(id: i64, title: &str, location: Option<&str>) -> StoredProject {
    StoredProject {
        made_by: None,
        id,
        title: title.into(),
        location: location.map(Into::into),
    }
}

struct Fixture {
    projects: Vec<StoredProject>,
    bots: Vec<Bot>,
    running: HashMap<String, String>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            projects: vec![
                project(1, "Kanto", Some("~/dev/kanto")),
                project(2, "Windowing lab", Some("~/research/lab")),
            ],
            bots: vec![bot("forge", "Forge"), bot("scout", "Scout")],
            running: HashMap::from([("scout".to_owned(), "Running · Price check".to_owned())]),
        }
    }

    fn lists(&self) -> Lists<'_> {
        Lists {
            projects: &self.projects,
            bots: &self.bots,
            running: &self.running,
            now: NOW,
            new_chat_keys: Some("Ctrl+Shift+O".into()),
            settings_keys: Some("Ctrl+,".into()),
        }
    }
}

/// A message hit as the daemon returns it, its ranges in Unicode scalars.
fn hit(
    message_id: i64,
    chat_id: i64,
    chat_title: &str,
    snippet: &str,
    matches: &[(u32, u32)],
) -> MessageSearchHit {
    MessageSearchHit {
        chat_id,
        chat_title: chat_title.into(),
        message_id,
        role: MessageSearchRole::User,
        created_at: Some(NOW - message_id),
        snippet: snippet.into(),
        matches: matches
            .iter()
            .map(|&(start, end)| MessageMatchRange { start, end })
            .collect(),
    }
}

fn messages(query: &str, hits: Vec<MessageSearchHit>, more: bool) -> Messages {
    let next = more
        .then(|| hits.last().map(MessageSearchHit::cursor))
        .flatten();
    Messages {
        query: query.into(),
        hits,
        next,
    }
}

fn grouped(query: &str, chats: &[StoredChatSummary], lists: &Lists) -> Vec<Group> {
    found(query, chats, &Messages::default(), lists)
}

fn titles(group: &Group) -> Vec<&str> {
    group.hits.iter().map(|hit| hit.title.as_str()).collect()
}

fn group<'a>(groups: &'a [Group], name: &str) -> &'a Group {
    groups
        .iter()
        .find(|group| group.name == name)
        .unwrap_or_else(|| panic!("no {name} group"))
}

#[test]
fn tab_cycles_the_chips_both_ways_and_wraps() {
    assert_eq!(Filter::All.cycle(false), Filter::Chats);
    assert_eq!(Filter::Messages.cycle(false), Filter::All);
    assert_eq!(Filter::All.cycle(true), Filter::Messages);
    assert_eq!(Filter::Bots.cycle(true), Filter::Chats);
    let labels: Vec<_> = FILTERS.iter().map(|filter| filter.label()).collect();
    assert_eq!(labels, ["All", "Chats", "Bots", "Projects", "Messages"]);
}

#[test]
fn matches_ignore_case_and_cover_every_occurrence() {
    assert_eq!(marks("Window windows", "window"), [0..6, 7..13]);
    assert_eq!(marks("splitWINDOW", " Window "), [5..11]);
    assert!(marks("anything", "  ").is_empty());
    assert!(marks("pipe", "pipeline").is_empty());
    // Byte ranges stay on character boundaries.
    let text = "Über café ünder";
    let found = marks(text, "ü");
    assert_eq!(found.len(), 2);
    assert_eq!(&text[found[0].clone()], "Ü");
    assert_eq!(&text[found[1].clone()], "ü");
}

#[test]
fn the_daemons_ranges_become_byte_ranges_of_the_snippet() {
    // Scalar offsets, an ellipsis and an umlaut before the match.
    let snippet = "…über window";
    assert_eq!(
        byte_ranges(snippet, &[MessageMatchRange { start: 6, end: 12 }]),
        [9..15]
    );
    assert_eq!(&snippet[9..15], "window");
    // A range past the snippet, or an empty one, is dropped.
    let odd = [
        MessageMatchRange { start: 6, end: 40 },
        MessageMatchRange { start: 2, end: 2 },
    ];
    assert!(byte_ranges(snippet, &odd).is_empty());
}

#[test]
fn a_query_groups_chats_bots_projects_and_messages() {
    let fixture = Fixture::new();
    let chats = vec![
        in_project(chat(1, "Fix the window layout", 5), 1),
        // Found by its messages: neither its title nor its project says "window".
        chat(2, "Review the pipeline", 60),
        // Found by its project's name only: not a message hit.
        in_project(chat(3, "Sample review", 30), 2),
        with_bots(chat(4, "Window team", 2), &["forge", "scout"]),
        // A bot's own thread is found through the bot, not as a chat.
        with_bots(chat(5, "window thread", 1), &["forge"]),
    ];
    let found_messages = messages(
        "window",
        vec![
            hit(
                9,
                2,
                "Review the pipeline",
                "Windows with too few",
                &[(0, 6)],
            ),
            hit(
                8,
                2,
                "Review the pipeline",
                "…the window export",
                &[(5, 11)],
            ),
        ],
        false,
    );
    let groups = found("window", &chats, &found_messages, &fixture.lists());
    let names: Vec<_> = groups.iter().map(|group| group.name).collect();
    assert_eq!(names, ["Chats", "Bots and teams", "Projects", "Messages"]);

    let chats_group = group(&groups, "Chats");
    assert_eq!(titles(chats_group), ["Fix the window layout"]);
    let hit = &chats_group.hits[0];
    assert_eq!(hit.chip.as_deref(), Some("Kanto"));
    assert_eq!(hit.meta, "5m");
    assert_eq!(hit.marks, [8..14]);
    assert_eq!(
        hit.target,
        Target::Chat {
            id: 1,
            title: "Fix the window layout".into()
        }
    );

    let bots = group(&groups, "Bots and teams");
    assert_eq!(titles(bots), ["Window team"]);
    assert_eq!(bots.hits[0].meta, "Team \u{b7} 2 bots");

    let projects = group(&groups, "Projects");
    assert_eq!(titles(projects), ["Windowing lab"]);
    assert_eq!(projects.hits[0].meta, "~/research/lab");
    assert_eq!(projects.hits[0].target, Target::Project(2));

    let message_group = group(&groups, "Messages");
    assert_eq!(
        titles(message_group),
        ["Windows with too few", "…the window export"]
    );
    let first = &message_group.hits[0];
    assert!(first.snippet);
    assert_eq!(first.meta, "Review the pipeline");
    assert_eq!(first.marks, [0..6]);
    // The ellipsis is one scalar and three bytes.
    assert_eq!(message_group.hits[1].marks, [7..13]);
    assert_eq!(
        first.target,
        Target::Chat {
            id: 2,
            title: "Review the pipeline".into()
        }
    );
    assert!(!message_group.paged);
}

#[test]
fn bots_say_what_they_run() {
    let fixture = Fixture::new();
    let groups = grouped("o", &[chat(7, "Plan", 3)], &fixture.lists());
    let bots = group(&groups, "Bots and teams");
    let metas: Vec<_> = bots.hits.iter().map(|hit| hit.meta.as_str()).collect();
    assert_eq!(metas, ["Bot", "Running · Price check"]);
    assert_eq!(bots.hits[0].target, Target::Bot("forge".into()));
}

#[test]
fn an_earlier_querys_messages_narrow_until_the_new_ones_come() {
    let fixture = Fixture::new();
    let earlier = messages(
        "win",
        vec![
            hit(3, 1, "Plan", "a window seat", &[(2, 5)]),
            hit(2, 1, "Plan", "we win", &[(3, 6)]),
        ],
        true,
    );
    // Typing on to "wind": the hits that still match stay, marked here; no paging for them.
    let groups = found("wind", &[], &earlier, &fixture.lists());
    let rows = group(&groups, "Messages");
    assert_eq!(titles(rows), ["a window seat"]);
    assert_eq!(rows.hits[0].marks, [2..6]);
    assert!(!rows.paged);
    // The query's own hits with more pages: counted with a plus, read on when shown whole.
    let groups = found("win", &[], &earlier, &fixture.lists());
    let rows = group(&groups, "Messages");
    assert_eq!(rows.hits[0].marks, [2..5]);
    assert!(rows.paged);
    let all = shown(groups.clone(), Filter::All, true, &HashSet::new());
    let all: Vec<_> = all
        .into_iter()
        .filter(|shown| shown.group.name == "Messages")
        .collect();
    assert_eq!(all[0].count(), "2+");
    assert!(
        all[0].pages_on(),
        "two rows fit under All, so it is already whole"
    );
    let whole = shown(groups, Filter::Messages, true, &HashSet::new());
    assert!(whole[0].pages_on());
}

#[test]
fn a_later_page_appends_and_a_new_query_replaces() {
    let mut read = Messages::default();
    let first = MessageSearchPage {
        hits: vec![hit(5, 1, "Plan", "window", &[(0, 6)])],
        next: Some(MessageSearchCursor {
            created_at: Some(NOW - 5),
            message_id: 5,
        }),
    };
    read.take("window", None, first.clone());
    let after = read.next;
    read.take(
        "window",
        after,
        MessageSearchPage {
            hits: vec![hit(4, 2, "Trip", "windows", &[(0, 6)])],
            next: None,
        },
    );
    assert_eq!(read.hits.len(), 2);
    assert_eq!(read.next, None);
    read.take("door", None, MessageSearchPage::default());
    assert!(read.hits.is_empty());
    assert_eq!(read.query, "door");
}

#[test]
fn groups_show_five_then_show_all_and_a_chip_shows_its_typed_group_whole() {
    let fixture = Fixture::new();
    let chats: Vec<_> = (1..=7)
        .map(|id| chat(id, &format!("Window {id}"), id))
        .collect();
    let groups = grouped("window", &chats, &fixture.lists());

    let all = shown(groups.clone(), Filter::All, true, &HashSet::new());
    let chats_shown = &all[0];
    assert_eq!(chats_shown.group.name, "Chats");
    assert_eq!((chats_shown.group.hits.len(), chats_shown.total), (5, 7));
    assert!(chats_shown.more);
    assert!(chats_shown.group.counted());
    // Newest first.
    assert_eq!(chats_shown.group.hits[0].title, "Window 1");

    let expanded = HashSet::from(["Chats"]);
    let all = shown(groups.clone(), Filter::All, true, &expanded);
    assert_eq!(all[0].group.hits.len(), 7);
    assert!(!all[0].more);

    let only = shown(groups.clone(), Filter::Chats, true, &HashSet::new());
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].group.hits.len(), 7);
    assert!(!only[0].more);

    assert!(shown(groups, Filter::Messages, true, &HashSet::new()).is_empty());
}

#[test]
fn an_empty_query_lists_recent_work_and_quick_actions() {
    let fixture = Fixture::new();
    let chats = vec![
        in_project(chat(1, "Push the branch", 1), 1),
        with_bots(chat(2, "", 0), &["forge"]),
        with_bots(chat(3, "Launch crew", 90), &["forge", "scout"]),
        chat(4, "Older", 3 * 24 * 60),
        chat(5, "Five", 10),
        chat(6, "Six", 20),
        chat(7, "Oldest", 30 * 24 * 60),
    ];
    let groups = recent(&chats, false, &fixture.lists());
    let names: Vec<_> = groups.iter().map(|group| group.name).collect();
    assert_eq!(names, ["Recent", "Quick actions"]);
    let recent_group = &groups[0];
    assert!(!recent_group.counted());
    assert_eq!(
        titles(recent_group),
        [
            "Forge",
            "Push the branch",
            "Five",
            "Six",
            "Launch crew",
            "Older"
        ]
    );
    let metas: Vec<_> = recent_group
        .hits
        .iter()
        .map(|hit| hit.meta.as_str())
        .collect();
    assert_eq!(
        metas,
        [
            "Bot \u{b7} now",
            "Chat \u{b7} 1m",
            "Chat \u{b7} 10m",
            "Chat \u{b7} 20m",
            "Team \u{b7} 1h",
            "Chat \u{b7} 3d"
        ]
    );
    assert_eq!(recent_group.hits[1].chip.as_deref(), Some("Kanto"));
    assert_eq!(recent_group.hits[0].lead, Lead::Bots(vec!["forge".into()]));
    assert_eq!(
        recent_group.hits[0].target,
        Target::Chat {
            id: 2,
            title: "Untitled chat".into()
        }
    );

    // An empty field shows Recent (five, then Show all) and Quick actions under any chip.
    for filter in FILTERS {
        let shown_recent = shown(groups.clone(), filter, false, &HashSet::new());
        assert_eq!(shown_recent.len(), 2, "{filter:?}");
        assert_eq!(
            (shown_recent[0].group.hits.len(), shown_recent[0].total),
            (5, 6)
        );
        assert!(shown_recent[0].more);
    }

    let actions = &groups[1];
    assert_eq!(titles(actions), ["New chat", "New bot", "Open settings"]);
    assert_eq!(actions.hits[0].meta, "Ctrl+Shift+O");
    assert_eq!(actions.hits[2].meta, "Ctrl+,");
}

#[test]
fn open_draft_recovery_is_offered_only_while_drafts_wait() {
    let fixture = Fixture::new();
    let groups = recent(&[], true, &fixture.lists());
    // No chats yet: no Recent heading, only the actions.
    assert_eq!(groups.len(), 1);
    assert_eq!(
        titles(&groups[0]),
        [
            "New chat",
            "New bot",
            "Open draft recovery",
            "Open settings"
        ]
    );
    assert_eq!(
        groups[0].hits[2].target,
        Target::Action(Action::DraftRecovery)
    );
    let groups = recent(&[], false, &fixture.lists());
    assert!(!titles(&groups[0]).contains(&"Open draft recovery"));
}

#[test]
fn the_empty_list_says_why() {
    assert_eq!(empty_words("  "), "Nothing here yet");
    assert_eq!(empty_words(" zzz "), "Nothing matches \u{201c}zzz\u{201d}");
    let fixture = Fixture::new();
    assert!(grouped("zzz", &[], &fixture.lists()).is_empty());
}

#[test]
fn the_palette_holds_the_sidebar_mark_while_it_lives() {
    let mark = std::rc::Rc::new(());
    let names = Names::new(&[], &[]).holding(&mark);
    let copy = names.clone();
    assert_eq!(std::rc::Rc::strong_count(&mark), 3);
    drop(names);
    drop(copy);
    assert_eq!(std::rc::Rc::strong_count(&mark), 1);
}

#[gpui::test]
fn rows_and_quick_actions_say_what_to_open(cx: &mut gpui::TestAppContext) {
    let session = Session {
        machine: None,
        connection: kanto_client::http::HttpConnection::new("http://127.0.0.1:9", "test")
            .unwrap()
            .into(),
        runtime_id: "test".into(),
    };
    let search = cx.new(|cx| Search::new(session, Names::new(&[], &[]), cx));
    let said = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = said.clone();
    cx.update(|cx| {
        cx.subscribe(&search, move |_, event: &SearchEvent, _| {
            log.borrow_mut().push(match event {
                SearchEvent::Open(id, title) => format!("open {id} {title}"),
                SearchEvent::NewChatWithBot(bot) => format!("bot {}", bot.id),
                SearchEvent::NewChatIn(id) => format!("new chat in {id}"),
                SearchEvent::NewChat => "new chat".into(),
                SearchEvent::NewBot => "new bot".into(),
                SearchEvent::Settings => "settings".into(),
                SearchEvent::DraftRecovery => "draft recovery".into(),
                SearchEvent::Close => "close".into(),
            })
        })
        .detach()
    });
    search.update(cx, |search, cx| {
        for target in [
            Target::Chat {
                id: 4,
                title: "Plan".into(),
            },
            Target::Project(2),
            Target::Action(Action::NewChat),
            Target::Action(Action::NewBot),
            Target::Action(Action::DraftRecovery),
            Target::Action(Action::Settings),
        ] {
            search.activate(target, cx);
        }
    });
    cx.run_until_parked();
    assert_eq!(
        *said.borrow(),
        [
            "open 4 Plan",
            "new chat in 2",
            "new chat",
            "new bot",
            "draft recovery",
            "settings"
        ]
    );
}

#[test]
fn temporary_search_failures_back_off_after_quiet_retries() {
    for error in [
        ClientError::Offline,
        ClientError::Rejected(408),
        ClientError::Rejected(429),
        ClientError::Rejected(503),
    ] {
        assert!(retry_delay(&error, 1).is_some());
        assert_eq!(
            retry_delay(&error, QUIET_RETRIES + 1),
            Some(RECONNECT_DELAY)
        );
        assert_eq!(retry_delay(&error, 100), Some(RECONNECT_DELAY));
    }
}

#[test]
fn permanent_search_failures_do_not_retry() {
    assert_eq!(retry_delay(&ClientError::Forbidden, 1), None);
    assert_eq!(retry_delay(&ClientError::InvalidRequest, 1), None);
}

#[test]
fn three_still_loading_rows_only_while_pending() {
    assert_eq!(loading_rows(true), &[0.68, 0.47, 0.58]);
    assert!(loading_rows(false).is_empty());
}
