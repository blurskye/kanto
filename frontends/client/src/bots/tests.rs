use super::*;
use crate::service::Body;
use serde_json::Value;
use std::cell::RefCell;

struct Bytes(Option<Vec<u8>>);
impl Body for Bytes {
    async fn chunk(&mut self) -> Result<Option<Vec<u8>>, ClientError> {
        Ok(self.0.take())
    }
}
struct Fixture {
    requests: RefCell<Vec<(String, Value)>>,
    reply: Result<Value, ClientError>,
}
impl Transport for Fixture {
    type Body = Bytes;
    async fn post(
        &self,
        path: &str,
        body: Value,
        _: crate::service::Deadline,
    ) -> Result<Bytes, ClientError> {
        self.requests.borrow_mut().push((path.to_owned(), body));
        Ok(Bytes(Some(
            serde_json::to_vec(&self.reply.clone()?).unwrap(),
        )))
    }
}
fn ready<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
    {
        std::task::Poll::Ready(value) => value,
        _ => panic!("fixture must be ready"),
    }
}
fn bot() -> Bot {
    Bot {
        id: "bot".into(),
        name: "Teammate".into(),
        icon: "agent".into(),
        avatar_seed: String::new(),
        instructions: "  exact\r\n雪\n".into(),
        agent_id: "agent".into(),
        model_selection: None,
        provider: String::new(),
        model: String::new(),
        thinking_variant: String::new(),
        engine: Default::default(),
        secrets: Vec::new(),
        ask_first: vec![],
        projects: Default::default(),
        revision: 8,
        created_at: 1,
    }
}
fn request() -> UpdateBot {
    UpdateBot {
        id: "bot".into(),
        expected_revision: 7,
        draft: NewBot {
            name: "Teammate".into(),
            instructions: "  exact\r\n雪\n".into(),
            agent_id: "agent".into(),
            ask_first: vec![kanto_contracts::bots::BotScope::Messages],
            secrets: Vec::new(),
            ..Default::default()
        },
    }
}
fn endpoint(reply: Result<Value, ClientError>) -> ServiceConnection<Fixture> {
    ServiceConnection(Fixture {
        requests: RefCell::default(),
        reply,
    })
}

#[test]
fn bot_updates_send_the_editors_revision_without_a_latest_read() {
    let connection = endpoint(Ok(serde_json::to_value(bot()).unwrap()));
    let request = request();
    assert_eq!(
        ready(connection.update_bot(request.clone())).unwrap(),
        bot()
    );
    let requests = connection.0.requests.borrow();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "/api/bots/update");
    assert_eq!(requests[0].1, json!({"request": request}));
    assert_eq!(requests[0].1["request"]["expected_revision"], 7);
    assert_eq!(
        requests[0].1["request"]["draft"]["instructions"],
        "  exact\r\n雪\n"
    );
    assert_eq!(
        requests[0].1["request"]["draft"]["ask_first"],
        json!(["messages"])
    );
}

#[test]
fn bot_updates_preserve_conflicts_without_retrying() {
    let connection = endpoint(Err(ClientError::Conflict));
    assert_eq!(
        ready(connection.update_bot(request())),
        Err(ClientError::Conflict)
    );
    let requests = connection.0.requests.borrow();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "/api/bots/update");
    assert_eq!(requests[0].1["request"]["expected_revision"], 7);
}

#[test]
fn bot_updates_reject_wrong_resource_or_revision_acknowledgements() {
    for (id, revision) in [("other", 8), ("bot", 7), ("bot", 9), ("bot", 0)] {
        let mut saved = bot();
        saved.id = id.into();
        saved.revision = revision;
        let connection = endpoint(Ok(serde_json::to_value(saved).unwrap()));
        assert_eq!(
            ready(connection.update_bot(request())),
            Err(ClientError::InvalidResponse)
        );
    }
}

#[test]
fn bot_creation_does_not_need_an_expected_revision() {
    let mut created = bot();
    created.revision = 1;
    let connection = endpoint(Ok(serde_json::to_value(&created).unwrap()));
    let draft = request().draft;
    assert_eq!(
        ready(connection.create_bot(draft.clone())).unwrap(),
        created
    );
    let requests = connection.0.requests.borrow();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "/api/bots/create");
    assert_eq!(requests[0].1, json!({"draft": draft}));
    assert!(requests[0].1["draft"].get("expected_revision").is_none());
}

#[test]
fn bot_changes_use_their_own_routes_and_bodies() {
    let target = BotChangeTarget {
        bot_id: "bot".into(),
        project_id: "project".into(),
    };
    let change = BotChange {
        bot_id: "bot".into(),
        project_id: "project".into(),
        path: "/copy".into(),
        method: kanto_contracts::bots::CopyMethod::Worktree,
        branch: Some("bot/teammate".into()),
        files: 2,
        added: 3,
        removed: 1,
        paths: vec!["a".into(), "b".into()],
        chat_id: Some(4),
        updated_at: 5,
    };
    let connection = endpoint(Ok(json!([change])));
    assert_eq!(ready(connection.bot_changes()).unwrap(), vec![change]);
    let connection = endpoint(Ok(Value::Null));
    ready(connection.discard_bot_changes(target.clone())).unwrap();
    let connection_merge = endpoint(Ok(json!("Merged 2 files.")));
    assert_eq!(
        ready(connection_merge.merge_bot_changes(target.clone())).unwrap(),
        "Merged 2 files."
    );
    assert_eq!(
        connection.0.requests.borrow()[0],
        (
            "/api/bots/changes/discard".to_owned(),
            json!({"target": target})
        )
    );
    assert_eq!(
        connection_merge.0.requests.borrow()[0],
        (
            "/api/bots/changes/merge".to_owned(),
            json!({"target": target})
        )
    );
}

#[test]
fn answers_bot_asks_by_id() {
    let connection = endpoint(Ok(Value::Null));
    ready(connection.answer_bot_ask("ask-1".into(), false)).unwrap();
    assert_eq!(
        connection.0.requests.borrow().as_slice(),
        &[("/api/bots/asks/ask-1".to_owned(), json!({"allow":false}))]
    );
}
