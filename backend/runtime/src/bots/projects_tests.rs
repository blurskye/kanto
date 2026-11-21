//! Grant resolution, copies, refusals, save checks and the bot project tools.
use super::grants::GrantedRoot;
use super::*;
use crate::storage::db::migrations::canonical;
use crate::storage::db::queries;
use kanto_contracts::bots::{CopyMethod, GrantMode, NewBot, ProjectGrant};
use kanto_contracts::projects::ProjectDirectory;
use std::path::{Path, PathBuf};

pub(super) const OWNER: &str = "usr_owner";

pub(super) struct Fixture {
    pub(super) root: PathBuf,
    pub(super) database: Database,
    pub(super) owner: Principal,
}

impl Fixture {
    pub(super) async fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "kanto-bot-projects-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(root.join("data")).unwrap();
        let database = Database::connect("sqlite::memory:").await.unwrap();
        canonical::migrate(&database).await.unwrap();
        sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('usr_owner','owner','admin',1,1,1)")
            .execute(database.sqlite_pool().expect("sqlite fixture"))
            .await
            .unwrap();
        Self {
            root,
            database,
            owner: Principal::verified(OWNER.into(), "admin".into()),
        }
    }

    pub(super) fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }

    /// A folder with two tracked files, optionally a git checkout on `main`.
    pub(super) fn folder(&self, name: &str, git: bool) -> PathBuf {
        let folder = self.root.join(name);
        std::fs::create_dir_all(folder.join("src")).unwrap();
        std::fs::write(folder.join("README.md"), "hello\n").unwrap();
        std::fs::write(folder.join("src/main.rs"), "fn main() {}\n").unwrap();
        if git {
            run_git(&folder, &["init", "-q", "-b", "main"]);
            run_git(&folder, &["add", "."]);
            run_git(&folder, &["commit", "-q", "-m", "init"]);
        }
        folder
    }

    pub(super) async fn register(&self, folder: &Path) -> ProjectDirectory {
        Projects::new(self.database.clone())
            .register(&self.owner, folder.to_str().unwrap())
            .await
            .unwrap()
    }

    pub(super) async fn save_bot(&self, projects: BotProjects) -> Bot {
        let bot = bot_with(projects);
        queries::bots::insert(&self.database, OWNER, &bot)
            .await
            .unwrap();
        bot
    }

    pub(super) async fn set_method(&self, project: &ProjectDirectory, method: Option<&str>) {
        let current = queries::projects::bot_copy_method(&self.database, &project.id)
            .await
            .unwrap();
        let mut tx = self.database.write_transaction().await.unwrap();
        assert!(queries::projects::set_bot_copy_method(
            &mut tx,
            OWNER,
            &project.id,
            current.as_deref(),
            method
        )
        .await
        .unwrap());
        tx.commit().await.unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub(super) fn bot_with(projects: BotProjects) -> Bot {
    Bot {
        id: "bot_research".into(),
        name: "Research Bot".into(),
        icon: "agent".into(),
        avatar_seed: String::new(),
        instructions: String::new(),
        agent_id: "agent".into(),
        model_selection: None,
        provider: String::new(),
        model: String::new(),
        thinking_variant: String::new(),
        engine: kanto_contracts::bots::EngineConfig::Sandbox { network: false },
        secrets: Vec::new(),
        ask_first: vec![kanto_contracts::bots::BotScope::Commands],
        projects,
        revision: 1,
        created_at: 1,
    }
}

pub(super) fn grant(project: &ProjectDirectory, mode: GrantMode) -> ProjectGrant {
    ProjectGrant {
        project_id: project.id.clone(),
        mode,
    }
}

pub(super) fn run_git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Kanto Test",
            "-c",
            "user.email=test@example.test",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[tokio::test]
async fn grants_resolve_to_live_folders_and_copies() {
    let fixture = Fixture::new().await;
    let first = fixture.register(&fixture.folder("alpha", false)).await;
    let second = fixture.register(&fixture.folder("beta", false)).await;
    let data = fixture.data_dir();
    async fn resolve(fixture: &Fixture, bot: &Bot) -> Vec<GrantedRoot> {
        let projects = Projects::new(fixture.database.clone());
        grants::granted_roots(&projects, &fixture.owner, bot, &fixture.data_dir())
            .await
            .unwrap()
    }

    let live = bot_with(BotProjects::Some(vec![grant(&first, GrantMode::Live)]));
    assert_eq!(
        resolve(&fixture, &live).await,
        vec![GrantedRoot {
            project_id: first.id.clone(),
            name: first.label.clone(),
            path: PathBuf::from(&first.path),
            mode: GrantMode::Live,
        }]
    );

    let copied = bot_with(BotProjects::Some(vec![grant(&second, GrantMode::Copy)]));
    let roots = resolve(&fixture, &copied).await;
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].mode, GrantMode::Copy);
    assert_eq!(
        roots[0].path,
        grants::copy_path(&data, &copied.id, &second.id)
    );

    let everything_live = resolve(&fixture, &bot_with(BotProjects::All { copy: false })).await;
    assert_eq!(everything_live.len(), 2);
    assert!(everything_live
        .iter()
        .all(|root| root.mode == GrantMode::Live));

    let everything_copied = resolve(&fixture, &bot_with(BotProjects::All { copy: true })).await;
    assert_eq!(everything_copied.len(), 2);
    assert!(everything_copied
        .iter()
        .all(|root| root.mode == GrantMode::Copy));

    let removed = bot_with(BotProjects::Some(vec![ProjectGrant {
        project_id: "gone".into(),
        mode: GrantMode::Live,
    }]));
    assert!(resolve(&fixture, &removed).await.is_empty());
}

#[tokio::test]
async fn copy_method_prefers_the_project_then_the_machine_default() {
    let fixture = Fixture::new().await;
    let project = fixture.register(&fixture.folder("gamma", false)).await;
    let method = |id: &String| {
        let database = fixture.database.clone();
        let id = id.clone();
        async move { copies::method_for(&database, &id).await.unwrap() }
    };
    assert_eq!(method(&project.id).await, CopyMethod::Worktree);

    sqlx::query("update machine_configuration set payload=json_set(payload,'$.preferences.bots.copy_method','plain_copy') where id=1")
        .execute(fixture.database.sqlite_pool().expect("sqlite fixture"))
        .await
        .unwrap();
    assert_eq!(method(&project.id).await, CopyMethod::PlainCopy);

    fixture.set_method(&project, Some("worktree")).await;
    assert_eq!(method(&project.id).await, CopyMethod::Worktree);

    fixture.set_method(&project, None).await;
    assert_eq!(method(&project.id).await, CopyMethod::PlainCopy);
}

#[tokio::test]
async fn worktree_copies_sit_on_a_new_bot_branch_and_reopen_by_identity() {
    let fixture = Fixture::new().await;
    let folder = fixture.folder("delta", true);
    let project = fixture.register(&folder).await;
    let bot = fixture
        .save_bot(BotProjects::Some(vec![grant(&project, GrantMode::Copy)]))
        .await;
    let data = fixture.data_dir();
    grants::start_directory(&fixture.database, &data, OWNER, &bot, &project.id)
        .await
        .unwrap();
    let copy = grants::copy_path(&data, &bot.id, &project.id);
    assert!(copies::is_worktree(&copy));
    let branch = run_git(&copy, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert!(branch.trim().starts_with("bot/research-bot-"), "{branch}");
    // A later run reopens the recorded copy rather than making another.
    grants::start_directory(&fixture.database, &data, OWNER, &bot, &project.id)
        .await
        .unwrap();
    // The owner's checkout keeps its own branch.
    assert_eq!(
        run_git(&folder, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "main"
    );
}

#[tokio::test]
async fn worktree_copies_reuse_an_existing_bot_branch() {
    let fixture = Fixture::new().await;
    let folder = fixture.folder("eps", true);
    let project = fixture.register(&folder).await;
    let bot = bot_with(BotProjects::default());
    let branch = copies::branch_name(&bot, &project);
    run_git(&folder, &["branch", &branch]);
    let copy = copies::create(&fixture.database, &fixture.data_dir(), &bot, &project)
        .await
        .unwrap();
    assert_eq!(
        run_git(&copy, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        branch
    );
}

#[tokio::test]
async fn a_copy_is_never_made_over_an_existing_folder() {
    let fixture = Fixture::new().await;
    let project = fixture.register(&fixture.folder("theta-two", false)).await;
    let bot = bot_with(BotProjects::default());
    let path = grants::copy_path(&fixture.data_dir(), &bot.id, &project.id);
    std::fs::create_dir_all(&path).unwrap();
    let error = copies::create(&fixture.database, &fixture.data_dir(), &bot, &project)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("already in the way"));
}

#[tokio::test]
async fn plain_copies_keep_what_git_keeps_and_skip_ignored_files() {
    let fixture = Fixture::new().await;
    let folder = fixture.folder("zeta", true);
    std::fs::write(folder.join(".gitignore"), "target/\nsecret.txt\n").unwrap();
    std::fs::create_dir_all(folder.join("target")).unwrap();
    std::fs::write(folder.join("target/out.bin"), "built").unwrap();
    std::fs::write(folder.join("secret.txt"), "hidden").unwrap();
    run_git(&folder, &["add", ".gitignore"]);
    run_git(&folder, &["commit", "-q", "-m", "ignore rules"]);
    std::fs::write(folder.join("notes.txt"), "not yet committed").unwrap();
    let project = fixture.register(&folder).await;
    fixture.set_method(&project, Some("plain_copy")).await;
    let bot = bot_with(BotProjects::default());
    let copy = copies::create(&fixture.database, &fixture.data_dir(), &bot, &project)
        .await
        .unwrap();
    assert!(copy.join("src/main.rs").is_file());
    assert!(copy.join("notes.txt").is_file());
    assert!(copy.join(".gitignore").is_file());
    assert!(!copy.join("secret.txt").exists());
    assert!(!copy.join("target").exists());
    assert!(!copies::is_worktree(&copy));
}

#[tokio::test]
async fn folders_outside_git_fall_back_to_a_copy_that_honors_gitignore() {
    let fixture = Fixture::new().await;
    let folder = fixture.folder("theta", false);
    std::fs::write(folder.join(".gitignore"), "cache/\n").unwrap();
    std::fs::create_dir_all(folder.join("cache")).unwrap();
    std::fs::write(folder.join("cache/blob"), "cached").unwrap();
    let project = fixture.register(&folder).await;
    let bot = bot_with(BotProjects::default());
    // The default method is a worktree, but this folder has no git history.
    let copy = copies::create(&fixture.database, &fixture.data_dir(), &bot, &project)
        .await
        .unwrap();
    assert!(copy.join("README.md").is_file());
    assert!(copy.join(".gitignore").is_file());
    assert!(!copy.join("cache").exists());
    assert!(!copies::is_worktree(&copy));
}

#[tokio::test]
async fn a_copy_run_is_confined_to_the_copy_and_fails_closed_without_it() {
    let fixture = Fixture::new().await;
    let folder = fixture.folder("iota", false);
    let project = fixture.register(&folder).await;
    let bot = fixture
        .save_bot(BotProjects::Some(vec![grant(&project, GrantMode::Copy)]))
        .await;
    let data = fixture.data_dir();
    let directory = grants::start_directory(&fixture.database, &data, OWNER, &bot, &project.id)
        .await
        .unwrap();
    assert_eq!(directory.read("README.md").unwrap(), "hello\n");
    // The live folder has the same file, but the run cannot reach it by any path.
    assert!(directory.read("../iota/README.md").is_err());
    assert!(directory.write("../escape.txt", "x").is_err());
    assert!(!folder.join("escape.txt").exists());

    // Later calls reopen the copy recorded at run start.
    let again = grants::current_directory(&fixture.database, OWNER, &bot.id, &project.id)
        .await
        .unwrap();
    assert_eq!(again.read("README.md").unwrap(), "hello\n");

    // A copy that disappears stops the run instead of falling back to the live folder.
    std::fs::remove_dir_all(grants::copy_path(&data, &bot.id, &project.id)).unwrap();
    assert!(
        grants::current_directory(&fixture.database, OWNER, &bot.id, &project.id)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_bot_run_loses_a_project_whose_grant_was_removed() {
    let fixture = Fixture::new().await;
    let project = fixture.register(&fixture.folder("rho", false)).await;
    let bot = fixture
        .save_bot(BotProjects::Some(vec![grant(&project, GrantMode::Live)]))
        .await;
    assert!(
        grants::current_directory(&fixture.database, OWNER, &bot.id, &project.id)
            .await
            .is_ok()
    );
    queries::bots::update(
        &fixture.database,
        OWNER,
        &UpdateBot {
            id: bot.id.clone(),
            expected_revision: bot.revision,
            draft: NewBot {
                name: bot.name.clone(),
                icon: bot.icon.clone(),
                agent_id: bot.agent_id.clone(),
                ..Default::default()
            },
        },
    )
    .await
    .unwrap();
    let error = grants::current_directory(&fixture.database, OWNER, &bot.id, &project.id)
        .await
        .err()
        .expect("a revoked grant must not open its folder");
    assert_eq!(error.to_string(), "This bot can't use that project.");
}

#[tokio::test]
async fn admission_names_a_project_the_bot_cannot_use() {
    let fixture = Fixture::new().await;
    let project = fixture.register(&fixture.folder("kappa", false)).await;
    let ungranted = bot_with(BotProjects::default());
    let error = grants::ensure_granted(&fixture.database, &fixture.owner, &ungranted, &project.id)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "This bot can't use kappa.");
    let granted = bot_with(BotProjects::All { copy: false });
    grants::ensure_granted(&fixture.database, &fixture.owner, &granted, &project.id)
        .await
        .unwrap();
}

#[tokio::test]
async fn project_tools_list_open_and_diff_the_grants() {
    let fixture = Fixture::new().await;
    let git_folder = fixture.folder("lambda", true);
    let plain_folder = fixture.folder("mu", false);
    let plain_copy_folder = fixture.folder("nu", false);
    let worktree = fixture.register(&git_folder).await;
    let live = fixture.register(&plain_folder).await;
    let plain = fixture.register(&plain_copy_folder).await;
    fixture.set_method(&plain, Some("plain_copy")).await;
    let bot = fixture
        .save_bot(BotProjects::Some(vec![
            grant(&worktree, GrantMode::Copy),
            grant(&live, GrantMode::Live),
            grant(&plain, GrantMode::Copy),
        ]))
        .await;
    let data = fixture.data_dir();
    let database = &fixture.database;

    let listed = project_tools::list(database, &data, OWNER, &bot)
        .await
        .unwrap();
    assert!(listed.contains("- lambda at "));
    assert!(listed.contains("(copy)"));
    assert!(listed.contains("- mu at "));
    assert!(listed.contains("(live)"));

    let current = Some(worktree.id.as_str());
    let opened = project_tools::open(database, &data, OWNER, &bot, "lambda", current)
        .await
        .unwrap();
    assert!(opened.starts_with("Working in lambda (copy)."));
    let no_project = project_tools::open(database, &data, OWNER, &bot, "mu", None)
        .await
        .unwrap_err();
    assert_eq!(
        no_project.to_string(),
        "This run has no project. Start a run in mu to work there."
    );
    let other = project_tools::open(database, &data, OWNER, &bot, "mu", current)
        .await
        .unwrap_err();
    assert_eq!(
        other.to_string(),
        "This run already works in another project. Start a new run to use mu."
    );
    let unknown = project_tools::open(database, &data, OWNER, &bot, "xi", None)
        .await
        .unwrap_err();
    assert_eq!(unknown.to_string(), "This bot can't use xi.");

    assert_eq!(
        project_tools::diff(database, &data, OWNER, &bot, "mu")
            .await
            .unwrap(),
        "This project works in place, so there is no copy to diff."
    );
    assert_eq!(
        project_tools::diff(database, &data, OWNER, &bot, "lambda")
            .await
            .unwrap(),
        "This copy has not been made yet. Start a run in it first."
    );

    grants::start_directory(database, &data, OWNER, &bot, &worktree.id)
        .await
        .unwrap();
    let copy = grants::copy_path(&data, &bot.id, &worktree.id);
    std::fs::write(copy.join("README.md"), "changed\n").unwrap();
    std::fs::write(copy.join("added.txt"), "new\n").unwrap();
    let diff = project_tools::diff(database, &data, OWNER, &bot, "lambda")
        .await
        .unwrap();
    assert!(diff.contains("+changed"));
    assert!(diff.contains("New files:\nadded.txt"));

    grants::start_directory(database, &data, OWNER, &bot, &plain.id)
        .await
        .unwrap();
    assert_eq!(
        project_tools::diff(database, &data, OWNER, &bot, "nu")
            .await
            .unwrap(),
        "Plain copies can't show a diff."
    );
}

#[tokio::test]
async fn saving_a_bot_checks_its_granted_projects() {
    let fixture = Fixture::new().await;
    let project = fixture.register(&fixture.folder("xi", false)).await;
    let draft = |projects: BotProjects| NewBot {
        name: "Helper".into(),
        agent_id: "agent".into(),
        projects,
        ..Default::default()
    };
    let missing = crate::bots::create(
        &fixture.database,
        &fixture.owner,
        &draft(BotProjects::Some(vec![ProjectGrant {
            project_id: "missing".into(),
            mode: GrantMode::Live,
        }])),
    )
    .await
    .unwrap_err();
    assert_eq!(missing.to_string(), "Choose a project that still exists.");

    let twice = crate::bots::create(
        &fixture.database,
        &fixture.owner,
        &draft(BotProjects::Some(vec![
            grant(&project, GrantMode::Live),
            grant(&project, GrantMode::Copy),
        ])),
    )
    .await
    .unwrap_err();
    assert_eq!(
        twice.to_string(),
        "A project can be granted to a bot only once."
    );

    let saved = crate::bots::create(
        &fixture.database,
        &fixture.owner,
        &draft(BotProjects::Some(vec![grant(&project, GrantMode::Copy)])),
    )
    .await
    .unwrap();
    assert_eq!(
        saved.projects,
        BotProjects::Some(vec![grant(&project, GrantMode::Copy)])
    );
    let update = UpdateBot {
        id: saved.id.clone(),
        expected_revision: saved.revision,
        draft: draft(BotProjects::All { copy: true }),
    };
    let updated = crate::bots::update(&fixture.database, &fixture.owner, &update)
        .await
        .unwrap();
    assert_eq!(updated.projects, BotProjects::All { copy: true });
}

#[cfg(unix)]
#[tokio::test]
async fn plain_copies_never_follow_a_folder_link_out_of_the_project() {
    let fixture = Fixture::new().await;
    // src/main.rs is tracked, then src becomes a link to a folder outside the project.
    let folder = fixture.folder("kappa-two", true);
    let outside = fixture.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("main.rs"), "outside the project\n").unwrap();
    std::fs::remove_dir_all(folder.join("src")).unwrap();
    std::os::unix::fs::symlink(&outside, folder.join("src")).unwrap();
    let project = fixture.register(&folder).await;
    fixture.set_method(&project, Some("plain_copy")).await;
    let bot = bot_with(BotProjects::default());
    let copy = copies::create(&fixture.database, &fixture.data_dir(), &bot, &project)
        .await
        .unwrap();
    assert!(copy.join("README.md").is_file());
    assert!(!copy.join("src/main.rs").exists());
}

#[test]
fn branch_names_are_git_safe() {
    assert_eq!(copies::branch_segment("Research Bot!"), "research-bot");
    assert_eq!(copies::branch_segment("  ..  "), "bot");
}

/// Runs one shell command the way a bot run does: the sandbox binds the folder of
/// the run's lease, which is the one its grant resolved to.
async fn run_sandboxed(
    fixture: &Fixture,
    bot: &Bot,
    project: &ProjectDirectory,
    command: &str,
) -> Option<std::process::Output> {
    let engine =
        crate::execution::engine::for_engine(&bot.engine, Some(&bot.id), &fixture.data_dir())
            .unwrap();
    if engine.health().is_err() {
        eprintln!("SKIPPED sandboxed grant check: bubblewrap is not installed");
        return None;
    }
    let directory = grants::start_directory(
        &fixture.database,
        &fixture.data_dir(),
        OWNER,
        bot,
        &project.id,
    )
    .await
    .unwrap();
    let lease = directory.mutation_lease().unwrap();
    let place = crate::execution::command::place_of_lease(&lease).unwrap();
    let argv = engine.shell_argv(&place, command).unwrap();
    Some(
        std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .output()
            .unwrap(),
    )
}

#[tokio::test]
async fn a_sandboxed_command_on_a_copy_grant_writes_the_copy_and_cannot_see_the_live_folder() {
    let fixture = Fixture::new().await;
    let folder = fixture.folder("sigma", false);
    let project = fixture.register(&folder).await;
    let bot = fixture
        .save_bot(BotProjects::Some(vec![grant(&project, GrantMode::Copy)]))
        .await;
    let Some(write) = run_sandboxed(&fixture, &bot, &project, "echo changed > README.md").await
    else {
        return;
    };
    assert!(
        write.status.success(),
        "{}",
        String::from_utf8_lossy(&write.stderr)
    );
    let copy = grants::copy_path(&fixture.data_dir(), &bot.id, &project.id);
    assert_eq!(
        std::fs::read_to_string(copy.join("README.md")).unwrap(),
        "changed\n"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("README.md")).unwrap(),
        "hello\n"
    );

    let peek = run_sandboxed(
        &fixture,
        &bot,
        &project,
        &format!("cat '{}'", folder.join("README.md").display()),
    )
    .await
    .unwrap();
    assert!(!peek.status.success(), "the live folder is not bound");
}

#[tokio::test]
async fn a_sandboxed_command_on_a_live_grant_writes_the_live_folder() {
    let fixture = Fixture::new().await;
    let folder = fixture.folder("tau", false);
    let project = fixture.register(&folder).await;
    let bot = fixture
        .save_bot(BotProjects::Some(vec![grant(&project, GrantMode::Live)]))
        .await;
    let Some(write) = run_sandboxed(&fixture, &bot, &project, "echo changed > README.md").await
    else {
        return;
    };
    assert!(
        write.status.success(),
        "{}",
        String::from_utf8_lossy(&write.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("README.md")).unwrap(),
        "changed\n"
    );
    assert!(!grants::copy_path(&fixture.data_dir(), &bot.id, &project.id).exists());
}

#[tokio::test]
async fn group_chat_refuses_a_bot_without_a_grant_to_the_chats_project() {
    let fixture = Fixture::new().await;
    let project = fixture.register(&fixture.folder("sigma", false)).await;
    let chat = queries::conversations::create_chat(&fixture.database, "Team")
        .await
        .unwrap();
    crate::projects::selection::select(
        &fixture.database,
        &fixture.owner,
        kanto_contracts::projects::ProjectTarget::Directory(project.path.clone()),
        Some(chat),
    )
    .await
    .unwrap();
    let granted = create(
        &fixture.database,
        &fixture.owner,
        &NewBot {
            name: "Granted".into(),
            icon: "agent".into(),
            agent_id: "agent".into(),
            projects: BotProjects::Some(vec![grant(&project, GrantMode::Live)]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let ungranted = create(
        &fixture.database,
        &fixture.owner,
        &NewBot {
            name: "Ungranted".into(),
            icon: "agent".into(),
            agent_id: "agent".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    chat_bots::add(&fixture.database, &fixture.owner, chat, &granted.id)
        .await
        .unwrap();
    let error = chat_bots::add(&fixture.database, &fixture.owner, chat, &ungranted.id)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "This bot can't use sigma.");
    assert_eq!(
        queries::bots::chat_bots(&fixture.database, chat)
            .await
            .unwrap()
            .len(),
        1,
        "a refused bot is not added"
    );
}
