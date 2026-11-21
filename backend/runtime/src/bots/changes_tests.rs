//! Bot copy changes with disposable git repositories: list, discard and merge.
use super::projects_tests::{grant, run_git, Fixture, OWNER};
use super::*;
use kanto_contracts::bots::{BotChange, BotChangeTarget, BotProjects, CopyMethod, GrantMode};
use kanto_contracts::projects::ProjectDirectory;
use std::path::PathBuf;

struct Setup {
    fixture: Fixture,
    folder: PathBuf,
    project: ProjectDirectory,
    bot: Bot,
    copy: PathBuf,
}

impl Setup {
    /// A git project with one bot that works in a copy of it, made the way a run makes it.
    async fn new(name: &str, method: &str) -> Self {
        let fixture = Fixture::new().await;
        let folder = fixture.folder(name, true);
        let project = fixture.register(&folder).await;
        fixture.set_method(&project, Some(method)).await;
        let bot = fixture
            .save_bot(BotProjects::Some(vec![grant(&project, GrantMode::Copy)]))
            .await;
        grants::start_directory(
            &fixture.database,
            &fixture.data_dir(),
            OWNER,
            &bot,
            &project.id,
        )
        .await
        .unwrap();
        let copy = grants::copy_path(&fixture.data_dir(), &bot.id, &project.id);
        Self {
            fixture,
            folder,
            project,
            bot,
            copy,
        }
    }

    fn target(&self) -> BotChangeTarget {
        BotChangeTarget {
            bot_id: self.bot.id.clone(),
            project_id: self.project.id.clone(),
        }
    }

    async fn changes(&self) -> Vec<BotChange> {
        changes::list(&self.fixture.database, &self.fixture.owner)
            .await
            .unwrap()
    }

    async fn discard(&self) -> anyhow::Result<()> {
        changes::discard(&self.fixture.database, &self.fixture.owner, &self.target()).await
    }

    async fn merge(&self) -> anyhow::Result<String> {
        changes::merge(&self.fixture.database, &self.fixture.owner, &self.target()).await
    }

    /// Two edited files, as a bot run leaves a copy.
    fn edit_two_files(&self) {
        std::fs::write(self.copy.join("README.md"), "hello\nworld\n").unwrap();
        std::fs::write(self.copy.join("src/main.rs"), "fn other() {}\n").unwrap();
    }
}

#[tokio::test]
async fn attention_tracks_owned_copy_revisions_until_dismissed_or_resolved() {
    use crate::attention::{dismiss, feed, Outside};
    use kanto_contracts::attention::AttentionKind;

    let setup = Setup::new("attention", "worktree").await;
    let db = &setup.fixture.database;
    let owner = &setup.fixture.owner;
    let pending = |result: kanto_contracts::attention::AttentionFeed| {
        result
            .rows
            .into_iter()
            .filter(|row| matches!(row.kind, AttentionKind::Changes { .. }))
            .map(|row| row.event_id)
            .collect::<Vec<_>>()
    };
    setup.edit_two_files();
    let first = pending(feed(db, owner, Outside::default(), 0).await.unwrap());
    assert_eq!(first.len(), 1);
    assert_eq!(
        pending(feed(db, owner, Outside::default(), 0).await.unwrap()),
        first
    );
    crate::storage::db::test_support::seed_user(db, "usr_other").await;
    let stranger = Principal::verified("usr_other".into(), "admin".into());
    assert!(pending(feed(db, &stranger, Outside::default(), 0).await.unwrap()).is_empty());
    dismiss(db, owner, &first[0], 0).await.unwrap();
    assert!(pending(feed(db, owner, Outside::default(), 0).await.unwrap()).is_empty());
    std::fs::write(
        setup.copy.join("README.md"),
        "a different edit
",
    )
    .unwrap();
    let second = pending(feed(db, owner, Outside::default(), 0).await.unwrap());
    assert_eq!(second.len(), 1);
    assert_ne!(first, second);
    setup.discard().await.unwrap();
    assert!(pending(feed(db, owner, Outside::default(), 0).await.unwrap()).is_empty());
}

fn merges(folder: &std::path::Path) -> usize {
    run_git(folder, &["rev-list", "--merges", "--count", "HEAD"])
        .trim()
        .parse()
        .unwrap()
}

#[tokio::test]
async fn bot_changes_list_the_files_a_worktree_copy_changed() {
    let setup = Setup::new("changes-list", "worktree").await;
    assert!(setup.changes().await.is_empty());

    setup.edit_two_files();
    let pool = setup
        .fixture
        .database
        .sqlite_pool()
        .expect("sqlite fixture");
    let record: i64 =
        sqlx::query_scalar("insert into projects(title,location) values('Work','x') returning id")
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query(
        "insert into project_directories(principal_id,project_id,directory_id) values($1,$2,$3)",
    )
    .bind(OWNER)
    .bind(record)
    .bind(&setup.project.id)
    .execute(pool)
    .await
    .unwrap();
    let chat: i64 =
        sqlx::query_scalar("insert into chats(title,project_id) values('Work',$1) returning id")
            .bind(record)
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query("insert into chat_bots(chat_id,bot_id,position) values($1,$2,0)")
        .bind(chat)
        .bind(&setup.bot.id)
        .execute(pool)
        .await
        .unwrap();
    let listed = setup.changes().await;
    assert_eq!(listed.len(), 1);
    let change = &listed[0];
    assert_eq!(change.bot_id, setup.bot.id);
    assert_eq!(change.project_id, setup.project.id);
    assert_eq!(change.path, setup.copy.to_string_lossy());
    assert_eq!(change.method, CopyMethod::Worktree);
    assert!(change.branch.as_deref().unwrap().starts_with("bot/"));
    assert_eq!((change.files, change.added, change.removed), (2, 2, 1));
    let mut paths = change.paths.clone();
    paths.sort();
    assert_eq!(paths, ["README.md", "src/main.rs"]);
    assert_eq!(change.chat_id, Some(chat));
    assert!(change.updated_at > 0);

    // A new file counts, and so does work the bot already committed.
    std::fs::write(setup.copy.join("notes.txt"), "one\ntwo\n").unwrap();
    run_git(&setup.copy, &["add", "README.md"]);
    run_git(&setup.copy, &["commit", "-q", "-m", "bot commit"]);
    let change = setup.changes().await.remove(0);
    assert_eq!((change.files, change.added, change.removed), (3, 4, 1));

    // Only six names are listed, however many files changed.
    for index in 0..8 {
        std::fs::write(setup.copy.join(format!("extra-{index}.txt")), "x\n").unwrap();
    }
    let change = setup.changes().await.remove(0);
    assert_eq!(change.files, 11);
    assert_eq!(change.paths.len(), 6);
}

#[tokio::test]
async fn bot_changes_discard_empties_the_list_and_resets_the_copy() {
    let setup = Setup::new("changes-discard", "worktree").await;
    setup.edit_two_files();
    std::fs::write(setup.copy.join("scratch.txt"), "tmp\n").unwrap();
    run_git(&setup.copy, &["commit", "-q", "-am", "bot commit"]);
    std::fs::write(setup.copy.join("later.txt"), "tmp\n").unwrap();
    assert_eq!(setup.changes().await.len(), 1);

    setup.discard().await.unwrap();
    assert!(setup.changes().await.is_empty());
    assert_eq!(
        std::fs::read_to_string(setup.copy.join("README.md")).unwrap(),
        "hello\n"
    );
    assert!(!setup.copy.join("later.txt").exists());
    // The copy is still the recorded folder, so a run can reopen it.
    grants::start_directory(
        &setup.fixture.database,
        &setup.fixture.data_dir(),
        OWNER,
        &setup.bot,
        &setup.project.id,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn bot_changes_merge_lands_a_merge_commit_in_the_project() {
    let setup = Setup::new("changes-merge", "worktree").await;
    setup.edit_two_files();
    let message = setup.merge().await.unwrap();
    assert!(message.contains("2 files"), "{message}");
    assert!(message.contains("Research Bot"), "{message}");
    assert_eq!(merges(&setup.folder), 1);
    let subject = run_git(&setup.copy, &["log", "-2", "--format=%s", "--no-merges"]);
    assert!(subject.contains("Bot Research Bot: 2 files"), "{subject}");
    assert_eq!(
        std::fs::read_to_string(setup.folder.join("README.md")).unwrap(),
        "hello\nworld\n"
    );
    assert_eq!(
        run_git(&setup.folder, &["status", "--porcelain"]).trim(),
        ""
    );
    // The copy now sits on the merged project, and nothing is left to review.
    assert_eq!(
        run_git(&setup.copy, &["rev-parse", "HEAD"]),
        run_git(&setup.folder, &["rev-parse", "HEAD"])
    );
    assert!(setup.changes().await.is_empty());
    assert!(setup
        .merge()
        .await
        .unwrap_err()
        .to_string()
        .contains("no changes"));
}

#[tokio::test]
async fn bot_changes_merge_refuses_a_project_with_uncommitted_changes() {
    let setup = Setup::new("changes-dirty", "worktree").await;
    setup.edit_two_files();
    std::fs::write(setup.folder.join("README.md"), "owner is editing\n").unwrap();
    let error = setup.merge().await.unwrap_err().to_string();
    assert!(error.contains("uncommitted changes"), "{error}");
    assert_eq!(merges(&setup.folder), 0);
    // Nothing moved: the owner's edit and the bot's work are both still there.
    assert_eq!(
        std::fs::read_to_string(setup.folder.join("README.md")).unwrap(),
        "owner is editing\n"
    );
    assert_eq!(setup.changes().await[0].files, 2);
    assert_eq!(
        run_git(&setup.copy, &["rev-list", "--count", "HEAD"]).trim(),
        "1"
    );
}

#[tokio::test]
async fn bot_changes_merge_conflicts_leave_the_project_unchanged() {
    let setup = Setup::new("changes-conflict", "worktree").await;
    std::fs::write(setup.copy.join("README.md"), "bot says hi\n").unwrap();
    std::fs::write(setup.folder.join("README.md"), "owner says hi\n").unwrap();
    run_git(&setup.folder, &["commit", "-q", "-am", "owner edit"]);
    let before = run_git(&setup.folder, &["rev-parse", "HEAD"]);

    let error = setup.merge().await.unwrap_err().to_string();
    assert!(error.contains("conflicts in README.md"), "{error}");
    assert_eq!(run_git(&setup.folder, &["rev-parse", "HEAD"]), before);
    assert_eq!(
        run_git(&setup.folder, &["status", "--porcelain"]).trim(),
        ""
    );
    assert_eq!(merges(&setup.folder), 0);
    // The bot's work was committed on its branch, so nothing is lost.
    assert_eq!(setup.changes().await[0].files, 1);
}

#[tokio::test]
async fn bot_changes_plain_copies_list_and_discard_but_never_merge() {
    let setup = Setup::new("changes-plain", "plain_copy").await;
    assert!(!copies::is_worktree(&setup.copy));
    assert!(setup.changes().await.is_empty());
    setup.edit_two_files();
    std::fs::write(setup.copy.join("new.txt"), "a\nb\nc\n").unwrap();

    let change = setup.changes().await.remove(0);
    assert_eq!(change.method, CopyMethod::PlainCopy);
    assert_eq!(change.branch, None);
    assert_eq!((change.files, change.added, change.removed), (3, 5, 1));

    let error = setup.merge().await.unwrap_err().to_string();
    assert_eq!(error, "Merge needs a Git worktree copy.");
    assert_eq!(merges(&setup.folder), 0);

    setup.discard().await.unwrap();
    assert!(setup.changes().await.is_empty());
    assert_eq!(
        std::fs::read_to_string(setup.copy.join("README.md")).unwrap(),
        "hello\n"
    );
    assert!(!setup.copy.join("new.txt").exists());
    // The remade folder is recorded, so a run reopens it.
    grants::start_directory(
        &setup.fixture.database,
        &setup.fixture.data_dir(),
        OWNER,
        &setup.bot,
        &setup.project.id,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn bot_changes_refuse_other_owners_live_grants_and_swapped_folders() {
    let setup = Setup::new("changes-refuse", "worktree").await;
    setup.edit_two_files();
    let stranger = Principal::verified("usr_other".into(), "admin".into());
    let database = &setup.fixture.database;
    assert!(changes::list(database, &stranger).await.unwrap().is_empty());
    let error = changes::discard(database, &stranger, &setup.target())
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("not available"), "{error}");

    let unknown = BotChangeTarget {
        bot_id: setup.bot.id.clone(),
        project_id: "missing".into(),
    };
    let error = changes::merge(database, &setup.fixture.owner, &unknown)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("can't use"), "{error}");

    // A copy folder that was swapped for another is not touched.
    let aside = setup.copy.with_extension("aside");
    std::fs::rename(&setup.copy, &aside).unwrap();
    std::fs::create_dir_all(&setup.copy).unwrap();
    assert!(setup.changes().await.is_empty());
    let error = setup.discard().await.unwrap_err().to_string();
    assert!(error.contains("no longer the folder"), "{error}");
    assert!(aside.join("README.md").is_file());
}

#[tokio::test]
async fn bot_changes_merge_and_discard_wait_for_an_active_run() {
    let setup = Setup::new("changes-busy", "worktree").await;
    setup.edit_two_files();
    let pool = setup
        .fixture
        .database
        .sqlite_pool()
        .expect("sqlite fixture");
    let chat: i64 = sqlx::query_scalar("insert into chats(title) values('Work') returning id")
        .fetch_one(pool)
        .await
        .unwrap();
    let request = serde_json::json!({"bot_id": setup.bot.id, "workspace_id": setup.project.id});
    let request = request.to_string();
    for (id, state) in [("done", "completed"), ("busy", "queued")] {
        sqlx::query("insert into agent_runs(id,chat_id,request_json,status,lifecycle_status) values($1,$2,$3,'running',$4)")
            .bind(id)
            .bind(chat)
            .bind(&request)
            .bind(state)
            .execute(pool)
            .await
            .unwrap();
    }
    // A settled run does not block anything; a queued one does.

    let message = "The bot is still working here. Try again when it finishes.";
    assert_eq!(setup.discard().await.unwrap_err().to_string(), message);
    assert_eq!(setup.merge().await.unwrap_err().to_string(), message);
    assert_eq!(merges(&setup.folder), 0);
    assert_eq!(
        std::fs::read_to_string(setup.copy.join("README.md")).unwrap(),
        "hello\nworld\n"
    );
    assert_eq!(setup.changes().await[0].files, 2);

    // Once the run settles, the same calls go through.
    sqlx::query("update agent_runs set lifecycle_status='failed' where id='busy'")
        .execute(pool)
        .await
        .unwrap();
    setup.discard().await.unwrap();
    assert!(setup.changes().await.is_empty());
}
