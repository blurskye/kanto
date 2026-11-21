//! The registered event route with real authentication and disposable storage.
use super::*;
use crate::{auth::http::HttpState, resources::RuntimeResources};
use dioxus::server::axum::{
    body::{to_bytes, Body},
    http::{HeaderMap, Request, StatusCode},
    response::Response,
    Router,
};
use futures_util::StreamExt;
use kanto_runtime::{
    attention::{OutsideSource, Watcher},
    storage::installed::DurableStore,
};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tower::ServiceExt;

const WAIT: Duration = Duration::from_secs(5);

struct Fixture {
    resources: RuntimeResources,
    security: HttpState,
    app: Router,
    token: String,
    other: String,
    chat: i64,
    reads: Arc<AtomicUsize>,
    watcher: Option<Watcher>,
}
impl Fixture {
    async fn new() -> Self {
        let root = std::env::temp_dir().join(format!("kanto-events-api-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let store = DurableStore::connect(&format!(
            "sqlite://{}",
            root.join("fixture.sqlite3").display()
        ))
        .await
        .unwrap();
        store.migrate().await.unwrap();
        let identity = store.identity();
        identity
            .create_initial_admin("owner", "owner", "fixture-hash", 0)
            .await
            .unwrap();
        sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('other','other','admin',true,0,0)")
            .execute(store.database.sqlite_pool().unwrap())
            .await
            .unwrap();
        let token = identity.issue_session("owner", now()).await.unwrap().token;
        let other = identity.issue_session("other", now()).await.unwrap().token;
        let chat = store.create_chat("Fixture").await.unwrap();
        let resources = RuntimeResources::from_store(store, &root).unwrap();
        let security = HttpState::new(&resources.store, root, "http://localhost").unwrap();
        let app = crate::host::router(
            crate::host::headless_frontend(),
            resources.clone(),
            security.clone(),
        );
        Self {
            resources,
            security,
            app,
            token,
            other,
            chat,
            reads: Arc::new(AtomicUsize::new(0)),
            watcher: None,
        }
    }
    /// Starts the machine's watcher the way the daemon does, and waits until its first
    /// read of everyone is done so what follows is news.
    async fn watching(mut self) -> Self {
        let real = crate::attention::outside_source(&self.resources, None);
        let reads = self.reads.clone();
        let counted: OutsideSource = Arc::new(move |principal| {
            reads.fetch_add(1, Ordering::SeqCst);
            real(principal)
        });
        self.watcher = Some(Watcher::start(&self.resources, counted));
        self.until_reads(1).await;
        self.resources.store.database.signals().touch("owner");
        self.until_reads(2).await;
        self
    }
    async fn until_reads(&self, at_least: usize) {
        tokio::time::timeout(WAIT, async {
            while self.reads.load(Ordering::SeqCst) < at_least {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the watcher never read");
    }
    fn request(&self, token: Option<&str>, path: &str, body: Value) -> Request<Body> {
        let mut request = Request::builder()
            .method("POST")
            .uri(path)
            .header("host", "localhost")
            .header("content-type", "application/json");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        request
            .body(Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap()
    }
    async fn post(&self, token: Option<&str>, path: &str, body: Value) -> Response {
        self.app
            .clone()
            .oneshot(self.request(token, path, body))
            .await
            .unwrap()
    }
    async fn connect(&self, token: &str) -> impl futures_util::Stream<Item = AppEvent> {
        let response = self.post(Some(token), "/api/events", json!({})).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("application/stream+json"));
        response.into_body().into_data_stream().map(|chunk| {
            dioxus::fullstack::decode_stream_frame::<AppEvent, dioxus::fullstack::JsonEncoding>(
                chunk.unwrap(),
            )
            .unwrap()
        })
    }
    async fn ask(&self, id: &str) {
        let pool = self.resources.store.database.sqlite_pool().unwrap();
        let run = format!("run-{id}");
        sqlx::query("insert into agent_runs(id,chat_id,request_json,status,lifecycle_status) values($1,$2,$3,'running','running')")
            .bind(&run)
            .bind(self.chat)
            .bind(json!({"execution_principal":"owner"}).to_string())
            .execute(pool)
            .await
            .unwrap();
        let questions =
            json!([{"question":"Which color?", "options":[{"label":"Red"},{"label":"Blue"}]}]);
        sqlx::query("insert into pending_questions(id,chat_id,run_id,tool_call_id,questions_json,created_at,status) values($1,$2,$3,'call',$4,$5,'pending')")
            .bind(id)
            .bind(self.chat)
            .bind(&run)
            .bind(questions.to_string())
            .bind(now())
            .execute(pool)
            .await
            .unwrap();
        // The agent's own writer touches the person; a fixture insert has to say so.
        self.resources.store.database.signals().touch("owner");
    }
    async fn answer(&self, id: &str) {
        let response = self
            .post(
                Some(&self.token),
                "/api/agent/run/question/answer",
                json!({"question_id": id, "answers": [["Red"]]}),
            )
            .await;
        assert!(response.status().is_success(), "{:?}", response.status());
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.resources.data_dir);
    }
}
fn now() -> i64 {
    kanto_runtime::storage::unix_timestamp()
        .unwrap()
        .try_into()
        .unwrap()
}
async fn next(stream: &mut (impl futures_util::Stream<Item = AppEvent> + Unpin)) -> AppEvent {
    tokio::time::timeout(WAIT, stream.next())
        .await
        .expect("no event arrived")
        .expect("the stream ended")
}

#[tokio::test]
async fn the_stream_needs_a_signed_in_person() {
    let f = Fixture::new().await;
    for token in [None, Some("not-a-session")] {
        let response = f.post(token, "/api/events", json!({})).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn a_question_being_asked_and_answered_is_pushed_and_a_reconnect_starts_current() {
    let f = Fixture::new().await.watching().await;
    let mut stream = f.connect(&f.token).await;
    assert_eq!(
        next(&mut stream).await,
        AppEvent::AttentionChanged { count: 0 }
    );
    assert_eq!(
        next(&mut stream).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::All
        }
    );

    f.ask("q1").await;
    assert_eq!(
        next(&mut stream).await,
        AppEvent::AttentionChanged { count: 1 }
    );

    // A device that connects now is told the count before anything else.
    let mut late = f.connect(&f.token).await;
    assert_eq!(
        next(&mut late).await,
        AppEvent::AttentionChanged { count: 1 }
    );
    assert_eq!(
        next(&mut late).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::All
        }
    );

    f.answer("q1").await;
    assert_eq!(
        next(&mut stream).await,
        AppEvent::AttentionChanged { count: 0 }
    );
    assert_eq!(
        next(&mut late).await,
        AppEvent::AttentionChanged { count: 0 }
    );

    let mut again = f.connect(&f.token).await;
    assert_eq!(
        next(&mut again).await,
        AppEvent::AttentionChanged { count: 0 }
    );
    assert_eq!(
        next(&mut again).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::All
        }
    );
}

#[tokio::test]
async fn dismiss_questions_pushes_the_change_once_and_conflicts_after_answer() {
    use kanto_contracts::runs::questions::{
        PendingQuestion, QuestionDismissConflict, QuestionStatus,
    };

    let f = Fixture::new().await.watching().await;
    let mut stream = f.connect(&f.token).await;
    assert_eq!(
        next(&mut stream).await,
        AppEvent::AttentionChanged { count: 0 }
    );
    assert_eq!(
        next(&mut stream).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::All
        }
    );

    f.ask("q1").await;
    assert_eq!(
        next(&mut stream).await,
        AppEvent::AttentionChanged { count: 1 }
    );
    let path = "/api/agent/run/question/dismiss";
    let input = json!({"run_id":"run-q1","question_id":"q1"});
    assert_eq!(
        f.post(Some(&f.other), path, input.clone()).await.status(),
        StatusCode::FORBIDDEN
    );
    for _ in 0..2 {
        let response = f.post(Some(&f.token), path, input.clone()).await;
        assert_eq!(response.status(), StatusCode::OK);
        let stored: PendingQuestion =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(stored.status, QuestionStatus::Dismissed);
        assert_eq!(stored.answers, None);
    }
    assert_eq!(
        next(&mut stream).await,
        AppEvent::AttentionChanged { count: 0 }
    );
    let events =
        kanto_runtime::runs::events::events_after(&f.resources.store.database, "run-q1", 0)
            .await
            .unwrap();
    assert_eq!(events.len(), 1);

    f.ask("q2").await;
    f.answer("q2").await;
    let response = f
        .post(
            Some(&f.token),
            path,
            json!({"run_id":"run-q2","question_id":"q2"}),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_slice::<QuestionDismissConflict>(
            &to_bytes(response.into_body(), 65536).await.unwrap()
        )
        .unwrap(),
        QuestionDismissConflict::QuestionNotPending
    );
}

#[tokio::test]
async fn nobody_hears_about_another_persons_things() {
    let f = Fixture::new().await.watching().await;
    let mut other = f.connect(&f.other).await;
    assert_eq!(
        next(&mut other).await,
        AppEvent::AttentionChanged { count: 0 }
    );
    assert_eq!(
        next(&mut other).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::All
        }
    );
    let mut owner = f.connect(&f.token).await;
    assert_eq!(
        next(&mut owner).await,
        AppEvent::AttentionChanged { count: 0 }
    );
    assert_eq!(
        next(&mut owner).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::All
        }
    );
    f.ask("q1").await;
    assert_eq!(
        next(&mut owner).await,
        AppEvent::AttentionChanged { count: 1 }
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(600), other.next())
            .await
            .is_err(),
        "another person's stream heard something"
    );
}

#[tokio::test]
async fn committed_account_edits_and_deletion_only_reach_their_owner() {
    let f = Fixture::new().await;
    let db = &f.resources.store.database;
    kanto_runtime::storage::db::queries::providers::reserve_account(
        db,
        "owner",
        &kanto_runtime::providers::accounts::ProviderAccount {
            id: "account-push".into(),
            provider_id: "custom".into(),
            label: "Fixture".into(),
            method: "api_key".into(),
            region: String::new(),
            enabled: true,
            credential_present: false,
        },
        1,
    )
    .await
    .unwrap();
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    let edit = json!({"request": {
        "id": "account-push", "provider_id": "custom", "label": "Renamed", "enabled": true,
        "method": "api_key", "region": "", "operation_id": "rename-push", "expected_revision": 0
    }});
    assert!(!f
        .post(
            Some(&f.other),
            "/api/provider/accounts/update",
            edit.clone()
        )
        .await
        .status()
        .is_success());
    assert!(f
        .post(
            Some(&f.token),
            "/api/provider/accounts/update",
            edit.clone()
        )
        .await
        .status()
        .is_success());
    assert_eq!(
        next(&mut owner).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::Accounts
        }
    );
    assert!(!f
        .post(Some(&f.token), "/api/provider/accounts/update", edit)
        .await
        .status()
        .is_success());
    assert!(
        tokio::time::timeout(Duration::from_millis(100), owner.next())
            .await
            .is_err()
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(100), other.next())
            .await
            .is_err()
    );
    let pause = json!({"request": {
        "id": "account-push", "provider_id": "custom", "label": "Renamed", "enabled": false,
        "method": "api_key", "region": "", "operation_id": "pause-push", "expected_revision": 1
    }});
    assert!(f
        .post(Some(&f.token), "/api/provider/accounts/update", pause)
        .await
        .status()
        .is_success());
    for domain in [ChangeDomain::Accounts, ChangeDomain::Catalog] {
        assert_eq!(next(&mut owner).await, AppEvent::DataChanged { domain });
    }
    assert!(f
        .post(
            Some(&f.token),
            "/api/provider/accounts/delete",
            json!({"provider_id":"custom","account_id":"account-push"})
        )
        .await
        .status()
        .is_success());
    for domain in [ChangeDomain::Accounts, ChangeDomain::Catalog] {
        assert_eq!(next(&mut owner).await, AppEvent::DataChanged { domain });
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(100), owner.next())
            .await
            .is_err()
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(100), other.next())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn sidebar_project_creation_only_reaches_its_owner_once() {
    use kanto_contracts::projects::ProjectTarget;
    let f = Fixture::new().await;
    let root = std::env::temp_dir().join(format!("kanto-project-push-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    let target = ProjectTarget::Create {
        title: "Private".into(),
        path: root.to_str().unwrap().into(),
    };
    assert!(f
        .post(
            Some(&f.token),
            "/api/projects/open",
            json!({"target":target,"chat_id":null})
        )
        .await
        .status()
        .is_success());
    let project = kanto_runtime::storage::db::queries::projects::list_authorized(
        &f.resources.store.database,
        "owner",
    )
    .await
    .unwrap()
    .remove(0);
    assert_eq!(
        next(&mut owner).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::Sidebar
        }
    );
    assert!(!f
        .post(
            Some(&f.other),
            "/api/projects/open",
            json!({"target":ProjectTarget::Saved(project.id),"chat_id":null})
        )
        .await
        .status()
        .is_success());
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
    std::fs::remove_dir(root).unwrap();
}

#[tokio::test]
async fn sidebar_shared_chat_creation_reaches_each_authorized_viewer_once() {
    let f = Fixture::new().await;
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    for (path, body) in [
        ("/api/app/chat/create", json!({"title":"New chat"})),
        (
            "/api/conversations/goal/create",
            json!({"value":"Finish work"}),
        ),
    ] {
        assert!(f
            .post(Some(&f.token), path, body)
            .await
            .status()
            .is_success());
        for stream in [&mut owner, &mut other] {
            assert_eq!(
                next(stream).await,
                AppEvent::DataChanged {
                    domain: ChangeDomain::Sidebar
                }
            );
            assert!(
                tokio::time::timeout(Duration::from_millis(100), stream.next())
                    .await
                    .is_err()
            );
        }
    }
}

#[tokio::test]
async fn sidebar_chat_creation_and_forks_only_reach_authorized_viewers_after_commit() {
    use kanto_runtime::storage::db::queries::{conversations, projects};
    let f = Fixture::new().await;
    let db = &f.resources.store.database;
    let mut tx = db.transaction().await.unwrap();
    let project = projects::create_owned_project(&mut tx, "Private", "/tmp/private", "owner")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(f
        .post(
            Some(&f.token),
            "/api/bots/create",
            json!({"draft":{"name":"Teammate","agent_id":"agent"}})
        )
        .await
        .status()
        .is_success());
    let bot = kanto_runtime::storage::db::queries::bots::list(db, "owner")
        .await
        .unwrap()
        .remove(0);
    kanto_runtime::storage::db::queries::bots::set_chat_bot(db, "owner", f.chat, &bot.id)
        .await
        .unwrap();
    let mut tx = db.transaction().await.unwrap();
    let cutoff = kanto_runtime::storage::db::queries::runs::chat_admission::insert_user_message(
        &mut tx,
        f.chat,
        "First message",
        None,
        &[],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    let created = conversations::create_chat_in_project(db, "Project chat", Some(project))
        .await
        .unwrap();
    assert!(conversations::list_chats(db)
        .await
        .unwrap()
        .iter()
        .any(|chat| chat.id == created));
    assert_eq!(
        next(&mut owner).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::Sidebar
        }
    );
    let body = json!({"chat_id":f.chat,"through_message_id":cutoff});
    assert!(!f
        .post(Some(&f.other), "/api/app/chat/fork", body.clone())
        .await
        .status()
        .is_success());
    assert!(f
        .post(Some(&f.token), "/api/app/chat/fork", body)
        .await
        .status()
        .is_success());
    assert_eq!(
        next(&mut owner).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::Sidebar
        }
    );
    assert!(!f
        .post(
            Some(&f.token),
            "/api/app/chat/fork",
            json!({"chat_id":f.chat,"through_message_id":cutoff+999})
        )
        .await
        .status()
        .is_success());
    let mut tx = db.transaction().await.unwrap();
    let discarded = conversations::insert_fork(&mut tx, "Discarded", None)
        .await
        .unwrap();
    conversations::copy_fork_bots(&mut tx, discarded, f.chat)
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), owner.next())
            .await
            .is_err()
    );
    tx.rollback().await.unwrap();
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn sidebar_chat_edits_placement_and_moves_only_reach_authorized_viewers_once() {
    use kanto_runtime::storage::db::queries::{conversations, projects};
    let f = Fixture::new().await;
    let db = &f.resources.store.database;
    let mut tx = db.transaction().await.unwrap();
    let first = projects::create_owned_project(&mut tx, "First", "/tmp/first", "owner")
        .await
        .unwrap();
    let second = projects::create_owned_project(&mut tx, "Second", "/tmp/second", "owner")
        .await
        .unwrap();
    conversations::set_chat_project(&mut tx, Some(first), f.chat)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let anchor = conversations::create_chat_in_project(db, "Anchor", Some(first))
        .await
        .unwrap();
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    for (path, request) in [
        (
            "/api/conversations/edit",
            json!({"chat_id":f.chat,"expected_title":"Fixture","expected_project_id":first,"action":{"Rename":{"title":"Renamed"}}}),
        ),
        (
            "/api/conversations/place",
            json!({"chat_id":f.chat,"anchor_id":anchor,"after":true,"revision":1}),
        ),
        (
            "/api/conversations/project",
            json!({"chat_id":f.chat,"project_id":second,"expected_project_id":first}),
        ),
        (
            "/api/conversations/edit",
            json!({"chat_id":f.chat,"expected_title":"Renamed","expected_project_id":second,"action":{"Delete":{"last_message_id":0}}}),
        ),
    ] {
        let body = json!({"request":request});
        if path != "/api/conversations/place" {
            assert!(!f
                .post(Some(&f.other), path, body.clone())
                .await
                .status()
                .is_success());
        }
        assert!(f
            .post(Some(&f.token), path, body.clone())
            .await
            .status()
            .is_success());
        assert_eq!(
            next(&mut owner).await,
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar
            }
        );
        assert!(!f
            .post(Some(&f.token), path, body)
            .await
            .status()
            .is_success());
        assert!(
            tokio::time::timeout(Duration::from_millis(100), owner.next())
                .await
                .is_err()
        );
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(100), other.next())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn sidebar_messages_only_reach_authorized_viewers_after_commit() {
    use kanto_runtime::storage::db::queries::{conversations, projects, runs::chat_admission};
    let f = Fixture::new().await;
    let db = &f.resources.store.database;
    let mut tx = db.transaction().await.unwrap();
    let project = projects::create_owned_project(&mut tx, "Private", "/tmp/private", "owner")
        .await
        .unwrap();
    conversations::set_chat_project(&mut tx, Some(project), f.chat)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    let mut tx = db.transaction().await.unwrap();
    chat_admission::insert_user_message(&mut tx, f.chat, "Not sent", None, &[])
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), owner.next())
            .await
            .is_err()
    );
    tx.rollback().await.unwrap();
    for text in ["First message", "Second message"] {
        let mut tx = db.transaction().await.unwrap();
        chat_admission::insert_user_message(&mut tx, f.chat, text, None, &[])
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            next(&mut owner).await,
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar
            }
        );
    }
    assert_eq!(conversations::load_chat(db, f.chat).await.unwrap().len(), 2);
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn sidebar_chat_order_rollback_emits_nothing() {
    let f = Fixture::new().await;
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    let mut tx = f.resources.store.database.transaction().await.unwrap();
    kanto_runtime::storage::db::queries::conversations::sidebar::write_position(&mut tx, f.chat, 0)
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), owner.next())
            .await
            .is_err()
    );
    tx.rollback().await.unwrap();
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn sidebar_bot_edits_and_membership_only_reach_their_owner_once() {
    let f = Fixture::new().await;
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    let draft = json!({"name":"Teammate","agent_id":"agent"});
    assert!(f
        .post(Some(&f.token), "/api/bots/create", json!({"draft":draft}))
        .await
        .status()
        .is_success());
    let changed = AppEvent::DataChanged {
        domain: ChangeDomain::Sidebar,
    };
    assert_eq!(next(&mut owner).await, changed);
    let bot = kanto_runtime::storage::db::queries::bots::list(&f.resources.store.database, "owner")
        .await
        .unwrap()
        .remove(0);
    for (path, body) in [
        (
            "/api/bots/update",
            json!({"request":{"id":bot.id,"expected_revision":1,"draft":draft}}),
        ),
        (
            "/api/chats/bots/add",
            json!({"chat_id":f.chat,"bot_id":bot.id}),
        ),
        (
            "/api/chats/bots/remove",
            json!({"chat_id":f.chat,"bot_id":bot.id}),
        ),
        ("/api/bots/delete", json!({"id":bot.id})),
    ] {
        assert!(!f
            .post(Some(&f.other), path, body.clone())
            .await
            .status()
            .is_success());
        assert!(f
            .post(Some(&f.token), path, body.clone())
            .await
            .status()
            .is_success());
        assert_eq!(next(&mut owner).await, changed);
        // Repeated additions are harmless; stale edits and missing records are refused.
        f.post(Some(&f.token), path, body).await;
        assert!(
            tokio::time::timeout(Duration::from_millis(100), owner.next())
                .await
                .is_err()
        );
    }
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn committed_pool_changes_only_reach_their_owner_once() {
    use kanto_contracts::providers::pools::{ListPools, PoolDraft};
    let f = Fixture::new().await;
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    let draft = PoolDraft {
        slug: "push-pool".into(),
        label: "Fixture".into(),
        ..Default::default()
    };
    assert!(f
        .post(
            Some(&f.token),
            "/api/provider/pools/save",
            json!({"request":{"pool_id":null,"expected_revision":0,"draft":draft}})
        )
        .await
        .status()
        .is_success());
    assert_eq!(
        next(&mut owner).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::Pools
        }
    );
    let pool = kanto_runtime::providers::pools::list(
        &f.resources.store.database,
        "owner",
        ListPools {
            after: None,
            limit: 10,
        },
    )
    .await
    .unwrap()
    .pools
    .remove(0);
    for (path, request) in [
        (
            "save",
            json!({"pool_id":pool.id,"expected_revision":1,"draft":draft}),
        ),
        (
            "duplicate",
            json!({"source":{"pool_id":pool.id,"expected_revision":2},"slug":"copy","label":"Copy"}),
        ),
        ("retire", json!({"pool_id":pool.id,"expected_revision":2})),
    ] {
        assert!(f
            .post(
                Some(&f.token),
                &format!("/api/provider/pools/{path}"),
                json!({"request":request})
            )
            .await
            .status()
            .is_success());
        assert_eq!(
            next(&mut owner).await,
            AppEvent::DataChanged {
                domain: ChangeDomain::Pools
            }
        );
    }
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn refused_pool_changes_publish_nothing() {
    use kanto_contracts::providers::pools::{PoolDraft, SavePool};
    let f = Fixture::new().await;
    let pool = kanto_runtime::providers::pools::save(
        &f.resources.store.database,
        "owner",
        SavePool {
            pool_id: None,
            expected_revision: 0,
            draft: PoolDraft {
                slug: "push-pool".into(),
                label: "Fixture".into(),
                ..Default::default()
            },
        },
    )
    .await
    .unwrap();
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    for (token, revision) in [(&f.token, 0), (&f.other, 1)] {
        for (path, request) in [
            (
                "save",
                json!({"pool_id":pool.id,"expected_revision":revision,"draft":pool.configuration}),
            ),
            (
                "duplicate",
                json!({"source":{"pool_id":pool.id,"expected_revision":revision},"slug":"copy","label":"Copy"}),
            ),
            (
                "retire",
                json!({"pool_id":pool.id,"expected_revision":revision}),
            ),
        ] {
            assert!(!f
                .post(
                    Some(token),
                    &format!("/api/provider/pools/{path}"),
                    json!({"request":request})
                )
                .await
                .status()
                .is_success());
        }
    }
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn committed_secret_changes_only_reach_their_owner_once() {
    let f = Fixture::new().await;
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    let definition = json!({"name":"Private name", "project_id":null, "expires_at":null,
        "consumers":[{"kind":"hook_environment", "id":"private-hook", "slot":"TOKEN"}]});
    for (path, request) in [
        (
            "save",
            json!({"id":"secret-push", "expected_revision":null, "definition":definition, "replacement":"private value"}),
        ),
        (
            "save",
            json!({"id":"secret-push", "expected_revision":1, "definition":{
            "name":"New private name", "project_id":null, "expires_at":null,
            "consumers":[{"kind":"hook_environment", "id":"private-hook", "slot":"TOKEN"}]
        }, "replacement":null}),
        ),
        (
            "save",
            json!({"id":"secret-push", "expected_revision":2, "definition":definition, "replacement":"new private value"}),
        ),
        (
            "revoke",
            json!({"reference":{"id":"secret-push", "revision":3}}),
        ),
        (
            "delete",
            json!({"reference":{"id":"secret-push", "revision":4}}),
        ),
    ] {
        assert!(f
            .post(
                Some(&f.token),
                &format!("/api/settings/secrets/{path}"),
                json!({"request":request})
            )
            .await
            .status()
            .is_success());
        assert_eq!(
            next(&mut owner).await,
            AppEvent::DataChanged {
                domain: ChangeDomain::Secrets
            }
        );
    }
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn refused_secret_changes_publish_nothing() {
    let f = Fixture::new().await;
    let request = json!({"id":"secret-push", "expected_revision":null,
        "definition":{"name":"Private name", "project_id":null, "expires_at":null,
            "consumers":[{"kind":"hook_environment", "id":"private-hook", "slot":"TOKEN"}]},
        "replacement":"private value"});
    assert!(f
        .post(
            Some(&f.token),
            "/api/settings/secrets/save",
            json!({"request":request})
        )
        .await
        .status()
        .is_success());
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    for token in [&f.token, &f.other] {
        assert!(!f
            .post(
                Some(token),
                "/api/settings/secrets/save",
                json!({"request":request})
            )
            .await
            .status()
            .is_success());
    }
    for (token, revision) in [(&f.token, 2), (&f.other, 1)] {
        for path in ["revoke", "delete"] {
            assert!(!f
                .post(
                    Some(token),
                    &format!("/api/settings/secrets/{path}"),
                    json!({"request":{"reference":{"id":"secret-push", "revision":revision}}})
                )
                .await
                .status()
                .is_success());
        }
    }
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn committed_extension_changes_only_reach_their_owner_once() {
    let f = Fixture::new().await;
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    for (path, body) in [
        (
            "install",
            json!({"request":{"expected_revision":null,"bundle":{
                "kind":"instructions","id":"rules","name":"Rules","version":"1","text":"Private instructions"
            }}}),
        ),
        (
            "configure",
            json!({"request":{"reference":{"id":"rules","revision":1},
            "enabled":true,"granted_tools":[],"instructions_granted":true}}),
        ),
        (
            "rollback",
            json!({"request":{"reference":{"id":"rules","revision":2},"version_revision":1}}),
        ),
        (
            "uninstall",
            json!({"reference":{"id":"rules","revision":3}}),
        ),
    ] {
        assert!(f
            .post(
                Some(&f.token),
                &format!("/api/settings/extensions/{path}"),
                body
            )
            .await
            .status()
            .is_success());
        assert_eq!(
            next(&mut owner).await,
            AppEvent::DataChanged {
                domain: ChangeDomain::Extensions
            }
        );
    }
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn refused_extension_changes_publish_nothing() {
    let f = Fixture::new().await;
    let install = json!({"request":{"expected_revision":null,"bundle":{
        "kind":"instructions","id":"rules","name":"Rules","version":"1","text":"Private instructions"
    }}});
    assert!(f
        .post(
            Some(&f.token),
            "/api/settings/extensions/install",
            install.clone()
        )
        .await
        .status()
        .is_success());
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    for (token, revision) in [(&f.token, 2), (&f.other, 1)] {
        let reference = json!({"id":"rules","revision":revision});
        for (path, body) in [
            ("install", install.clone()),
            (
                "configure",
                json!({"request":{"reference":reference,
                "enabled":true,"granted_tools":[],"instructions_granted":true}}),
            ),
            (
                "rollback",
                json!({"request":{"reference":reference,"version_revision":1}}),
            ),
            ("uninstall", json!({"reference":reference})),
        ] {
            assert!(!f
                .post(
                    Some(token),
                    &format!("/api/settings/extensions/{path}"),
                    body
                )
                .await
                .status()
                .is_success());
        }
    }
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn run_changes_reach_the_person_who_started_the_run() {
    let f = Fixture::new().await;
    let mut stream = f.connect(&f.token).await;
    assert_eq!(
        next(&mut stream).await,
        AppEvent::AttentionChanged { count: 0 }
    );
    assert_eq!(
        next(&mut stream).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::All
        }
    );
    let database = &f.resources.store.database;
    database.signals().publish(
        "owner",
        AppEvent::RunChanged {
            run_id: "run-1".into(),
            chat_id: f.chat,
            status: kanto_contracts::runs::RunLifecycleState::Running,
            step: Some("Reading files".into()),
        },
    );
    database.signals().publish(
        "other",
        AppEvent::RunSettled {
            run_id: "someone-elses".into(),
        },
    );
    database.signals().publish(
        "owner",
        AppEvent::RunSettled {
            run_id: "run-1".into(),
        },
    );
    assert!(matches!(
        next(&mut stream).await,
        AppEvent::RunChanged { run_id, .. } if run_id == "run-1"
    ));
    assert_eq!(
        next(&mut stream).await,
        AppEvent::RunSettled {
            run_id: "run-1".into()
        }
    );
}

#[tokio::test]
async fn a_lagged_stream_rereads_attention_and_invalidates_all_without_losing_its_context() {
    let f = Fixture::new().await;
    let mut stream = f.connect(&f.token).await;
    assert_eq!(
        next(&mut stream).await,
        AppEvent::AttentionChanged { count: 0 }
    );
    assert_eq!(
        next(&mut stream).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::All
        }
    );
    f.ask("missed").await;
    let signals = f.resources.store.database.signals();
    for _ in 0..1024 {
        signals.publish(
            "other",
            AppEvent::DataChanged {
                domain: ChangeDomain::Secrets,
            },
        );
    }
    signals.publish(
        "owner",
        AppEvent::DataChanged {
            domain: ChangeDomain::Catalog,
        },
    );
    assert_eq!(
        next(&mut stream).await,
        AppEvent::AttentionChanged { count: 1 }
    );
    assert_eq!(
        next(&mut stream).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::All
        }
    );
    assert_eq!(
        next(&mut stream).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::Catalog
        }
    );
}

#[tokio::test]
async fn an_open_stream_ends_when_shutdown_starts() {
    let f = Fixture::new().await;
    let mut stream = f.connect(&f.token).await;
    next(&mut stream).await;
    f.resources.handles.lifecycle.request_stop();
    assert!(tokio::time::timeout(WAIT, stream.next())
        .await
        .expect("the stream stayed open after shutdown started")
        .is_none());
}

/// The stream's own state with a short beat, so a heartbeat needs no twenty second wait.
async fn quick(f: &Fixture) -> Live {
    let principal = f
        .resources
        .store
        .identity()
        .authenticate(&f.token, now())
        .await
        .unwrap()
        .unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        format!("Bearer {}", f.token).parse().unwrap(),
    );
    let (mut parts, ()) = Request::new(()).into_parts();
    parts.extensions.insert(f.resources.clone());
    Live {
        receiver: f.resources.store.database.signals().subscribe(),
        person: "owner".into(),
        guard: ContinuationAuthority::capture(f.security.clone(), headers, principal.clone(), None),
        principal,
        connectors: None,
        beat: heartbeat(Duration::from_millis(50)),
        pending: Default::default(),
        context: dioxus::fullstack::FullstackContext::new(parts),
    }
}

#[tokio::test]
async fn a_quiet_stream_sends_a_heartbeat() {
    let f = Fixture::new().await;
    let mut live = quick(&f).await;
    assert_eq!(live.next().await, Some(AppEvent::Heartbeat));
    assert_eq!(live.next().await, Some(AppEvent::Heartbeat));
}

#[tokio::test]
async fn a_revoked_session_stops_hearing_at_the_next_beat() {
    let f = Fixture::new().await;
    let mut live = quick(&f).await;
    f.resources
        .store
        .identity()
        .revoke_session(&f.token)
        .await
        .unwrap();
    assert_eq!(live.next().await, None);
}

#[tokio::test]
async fn committed_hook_changes_only_reach_their_owner() {
    let f = Fixture::new().await;
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    let save = json!({"request": {
        "id": "hook-push", "mutation_id": "save-hook-push", "expected_revision": 0,
        "draft": {
            "schema_version": 1, "name": "Fixture", "event": "before_tool",
            "scope": {"kind": "machine"},
            "filter": {"tool_kinds": [], "file_globs": [], "outcomes": []},
            "action": {"kind": "check", "check": {"kind": "file_revision_unchanged"}},
            "timeout_seconds": 1, "failure_policy": "required", "order": 0
        }
    }});
    assert!(f
        .post(Some(&f.token), "/api/hooks/save", save.clone())
        .await
        .status()
        .is_success());
    assert_eq!(
        next(&mut owner).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::Hooks
        }
    );
    // A retry, a foreign removal and an import rolled back after its first write stay quiet.
    assert!(f
        .post(Some(&f.token), "/api/hooks/save", save.clone())
        .await
        .status()
        .is_success());
    let remove = json!({"request": {"id": "hook-push", "mutation_id": "remove-hook-push", "expected_revision": 1, "confirmed": true}});
    assert!(!f
        .post(Some(&f.other), "/api/hooks/delete", remove.clone())
        .await
        .status()
        .is_success());
    let mut first = save["request"].clone();
    first["id"] = json!("import-hook");
    first["mutation_id"] = json!("import-hook");
    let mut second = first.clone();
    second["id"] = json!("foreign-hook");
    second["mutation_id"] = json!("foreign-hook");
    second["draft"]["scope"] = json!({"kind": "bot", "bot_id": "foreign-bot"});
    assert!(!f
        .post(
            Some(&f.token),
            "/api/hooks/import",
            json!({"request": {"definitions": [first, second]}})
        )
        .await
        .status()
        .is_success());
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
    let response = f.post(Some(&f.token), "/api/hooks/list", json!({})).await;
    let rows: Vec<kanto_contracts::hooks::HookDefinition> =
        serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "hook-push");
    assert!(!rows[0].enabled);
    assert!(f
        .post(Some(&f.token), "/api/hooks/delete", remove.clone())
        .await
        .status()
        .is_success());
    assert_eq!(
        next(&mut owner).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::Hooks
        }
    );
    assert!(f
        .post(Some(&f.token), "/api/hooks/delete", remove)
        .await
        .status()
        .is_success());
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn committed_quota_changes_only_reach_their_owner() {
    use kanto_contracts::providers::quota::SubjectSnapshot;
    let f = Fixture::new().await;
    let db = &f.resources.store.database;
    kanto_runtime::storage::db::queries::providers::reserve_account(
        db,
        "owner",
        &kanto_runtime::providers::accounts::ProviderAccount {
            id: "quota-push".into(),
            provider_id: "custom".into(),
            label: "Fixture".into(),
            method: "api_key".into(),
            region: String::new(),
            enabled: true,
            credential_present: false,
        },
        1,
    )
    .await
    .unwrap();
    let revision: i64 = sqlx::query_scalar("update provider_account_scopes set valid=true where account_id='quota-push' returning revision")
        .fetch_one(db.sqlite_pool().unwrap()).await.unwrap();
    let quota = SubjectSnapshot {
        provider_id: "custom".into(),
        account_id: "quota-push".into(),
        revision: revision as u64,
        observed_at: 100,
        fresh_until: 110,
        verified_subject: None,
        ordinary_usage_allowed: Some(true),
        windows: vec![],
        benefits: None,
        available_reset_count: None,
        source: "fixture".into(),
    };
    let mut owner = f.connect(&f.token).await;
    let mut other = f.connect(&f.other).await;
    for stream in [&mut owner, &mut other] {
        next(stream).await;
        next(stream).await;
    }
    let usage = kanto_runtime::providers::usage_reporting::UsageReporting::new(db.clone());
    assert!(usage.record_quota("other", &quota).await.is_err());
    usage.record_quota("owner", &quota).await.unwrap();
    assert_eq!(
        next(&mut owner).await,
        AppEvent::DataChanged {
            domain: ChangeDomain::Usage
        }
    );
    assert!(usage.record_quota("owner", &quota).await.is_err());
    for stream in [&mut owner, &mut other] {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.next())
                .await
                .is_err()
        );
    }
}
