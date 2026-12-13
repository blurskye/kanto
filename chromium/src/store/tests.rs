use super::*;

const ID: &str = "abcdefghijklmnopabcdefghijklmnop";
const OWNER: &str = "1234567890abcdef1234567890abcdef";
const REQUEST: &str = "ffeeddccbbaa99887766554433221100";

fn command() -> Value {
    json!({"op":"store","id":1,"action":"arm","tab":3,"owner":OWNER,"request":REQUEST,"extension":ID})
}

#[test]
fn strict_private_command_and_listing() {
    let mut args = Vec::new();
    assert!(Broker::launch(false, &mut args).unwrap().name.is_none());
    assert!(args.is_empty());
    let name = Broker::launch(true, &mut args).unwrap().name.unwrap();
    assert!(hex_token(&name));
    assert_eq!(
        args,
        [OsString::from(format!("--kanto-store-approval={name}"))]
    );
    assert!(parse(&command()).is_ok());
    for (key, bad) in [
        ("owner", json!(OWNER.to_uppercase())),
        ("request", json!(OWNER)),
        ("tab", json!(0)),
        ("tab", json!(4294967297u64)),
        ("tab", Value::Null),
        ("extension", json!("q".repeat(32))),
        ("action", json!("accept")),
        ("challenge", json!("injected")),
        ("prompt", json!({})),
    ] {
        let mut value = command();
        value[key] = bad;
        let error = parse(&value).err().unwrap();
        assert!(!error.to_string().contains(OWNER));
    }
    assert!(listing(
        &format!("https://chromewebstore.google.com/detail/x/{ID}?hl=en"),
        ID
    ));
    for url in [
        format!("http://chromewebstore.google.com/detail/x/{ID}"),
        format!("https://chromewebstore.google.com.example.org/detail/x/{ID}"),
        format!("https://chromewebstore.google.com/detail/x/other?next=/{ID}"),
        format!("https://chromewebstore.google.com/detail/x/{ID}/"),
    ] {
        assert!(!listing(&url, ID));
    }
}

#[test]
fn expiry_never_renews_an_expired_lease_or_listener() {
    let sec = Duration::from_secs;
    assert!(!valid_time(sec(3), sec(0), true));
    assert!(!valid_time(sec(5), sec(4), true));
    assert!(valid_time(sec(5), sec(4), false));
    assert!(!valid_time(sec(7), sec(4), false));
    assert!(!valid_time(sec(120), sec(119), false));
}

fn armed() -> (Broker, broadcast::Sender<Value>) {
    let broker = Broker::launch(true, &mut vec![]).unwrap();
    let (tx, events) = broadcast::channel(4);
    *broker.current.lock().unwrap() = Some(Intent {
        identity: parse(&command()).unwrap().0,
        pid: 2,
        target: "ABC".into(),
        session: "session".into(),
        url: format!("https://chromewebstore.google.com/detail/x/{ID}"),
        events,
        clock: Clock::start().unwrap(),
        last_poll: Duration::ZERO,
        channel: Channel::listen(broker.name.as_ref().unwrap()).unwrap(),
    });
    (broker, tx)
}

#[test]
fn arm_allows_human_input_but_not_automation_and_revokes_on_focus_or_tab_loss() {
    for interrupt in [
        json!({"op":"focus","focused":false}),
        json!({"op":"select_tab","tab":2}),
        json!({"op":"live","active":false}),
    ] {
        let (mut broker, _events) = armed();
        assert!(broker.guard(&command(), false).is_err());
        assert!(broker.guard(&json!({"op":"input"}), true).is_ok());
        for op in ["wait_for", "click", "press", "choose_files"] {
            assert!(broker.guard(&json!({"op":op}), true).is_err());
        }
        broker.guard(&interrupt, true).unwrap();
        assert!(broker.current.lock().unwrap().is_none());
    }
}

#[test]
fn request_cannot_resume_under_a_new_lease_or_target() {
    let mut fresh = Broker::launch(true, &mut vec![]).unwrap();
    let identity = parse(&command()).unwrap().0;
    fresh.reserve(&identity).unwrap();
    fresh.revoke();
    assert!(fresh.reserve(&identity).is_err());

    let url = format!("https://chromewebstore.google.com/detail/x/{ID}");
    let page = Page {
        tab: 3,
        target: "ABC",
        session: "session",
        url: &url,
    };
    for change in [
        "owner",
        "extension",
        "tab",
        "request",
        "session",
        "target",
        "pid",
    ] {
        let (broker, _events) = armed();
        let mut reply = json!({"state":"closed"});
        broker.respond(&identity, "poll", Some(page), Some(2), &mut reply);
        assert_eq!(reply, json!({"state":"armed"}));
        let mut other = parse(&command()).unwrap().0;
        let mut active = page;
        let mut pid = 2;
        match change {
            "owner" => other.owner = "a".repeat(32),
            "extension" => other.extension = "b".repeat(32),
            "tab" => other.tab = 4,
            "request" => other.request = "c".repeat(32),
            "session" => active.session = "new",
            "target" => active.target = "DEF",
            _ => pid = 3,
        }
        let mut reply = json!({"state":"closed"});
        broker.respond(&other, "poll", Some(active), Some(pid), &mut reply);
        assert_eq!(reply, json!({"state":"closed"}));
        assert!(broker.current.lock().unwrap().is_none());
    }
}

#[tokio::test]
async fn same_document_navigation_closes_listener_without_commands() {
    let (broker, events) = armed();
    broker.watch(REQUEST.into());
    events
        .send(
            json!({"method":"Page.navigatedWithinDocument","sessionId":"session",
                       "params":{"frameId":"ABC"}}),
        )
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while broker.current.lock().unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(Channel::listen(broker.name.as_ref().unwrap()).is_ok());
}
