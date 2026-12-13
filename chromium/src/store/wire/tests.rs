use super::*;
use serde_json::json;

const TARGET: &str = "0123456789ABCDEF0123456789ABCDEF";
const ID: &str = "abcdefghijklmnopabcdefghijklmnop";
const TOKEN: &str = "FEDCBA9876543210FEDCBA9876543210";
const DELAY: Duration = Duration::from_millis(500);

fn model(sites: bool) -> Value {
    let mut v = json!({
        "v":1, "target":TARGET, "id":ID, "version":"1.2", "title":"Add \"Clock: 雪\"?",
        "accept":"Add", "cancel":"Cancel", "heading":"It can:",
        "warnings":[{"message":"Read your data", "details":"• first\n• second"},
                    {"message":"Other", "details":""}]
    });
    if sites {
        v["sites"] =
            json!({"heading":"Site access", "on_click":"On click", "all_sites":"All sites"});
    }
    v
}

fn pair() -> (Channel, OwnedFd) {
    let (fd, peer) =
        net::socketpair(AddressFamily::UNIX, SocketType::SEQPACKET, FLAGS, None).unwrap();
    (
        Channel {
            fd,
            phase: Phase::Waiting,
            prompt: None,
            reported: false,
        },
        peer,
    )
}

fn write(peer: &OwnedFd, bytes: &[u8]) {
    assert_eq!(
        net::send(peer, bytes, SendFlags::NOSIGNAL).unwrap(),
        bytes.len()
    );
}

fn report(channel: &mut Channel) -> Value {
    let mut reply = json!({"state":"closed"});
    channel.report(&mut reply);
    reply
}

fn presented(sites: bool) -> (Channel, OwnedFd) {
    let (mut channel, peer) = pair();
    assert_eq!(report(&mut channel), json!({"state":"armed"}));
    let mut expected = model(sites);
    write(&peer, expected.to_string().as_bytes());
    channel.advance(2, TARGET, ID, Duration::ZERO).unwrap();
    assert!(channel.modal());
    assert!(channel.act("shown", TARGET, ID, Duration::ZERO).is_err());
    for key in ["v", "target"] {
        expected.as_object_mut().unwrap().remove(key);
    }
    assert_eq!(
        report(&mut channel),
        json!({"state":"prompt", "prompt":expected})
    );
    channel.act("shown", TARGET, ID, Duration::ZERO).unwrap();
    assert_eq!(
        receive(&peer).unwrap(),
        format!("shown {TARGET} {ID}").as_bytes()
    );
    (channel, peer)
}

#[test]
fn explicit_site_choice_only_after_reported_enable_then_hold_until_eof() {
    for (sites, choice, wrong) in [
        (true, "on_click", "accept_no_choice"),
        (true, "all_sites", "accept_no_choice"),
        (false, "no_choice", "accept_all_sites"),
    ] {
        let (mut channel, peer) = presented(sites);
        let action = format!("accept_{choice}");
        assert!(channel.act(&action, TARGET, ID, DELAY).is_err());
        write(&peer, format!("enable {TOKEN}").as_bytes());
        channel.advance(2, TARGET, ID, DELAY).unwrap();
        assert!(channel.act(&action, TARGET, ID, DELAY).is_err());
        let reply = report(&mut channel);
        assert_eq!(reply["state"], "enabled");
        assert!(!reply.to_string().contains(TOKEN));
        assert!(channel.act(wrong, TARGET, ID, DELAY).is_err());
        channel.act(&action, TARGET, ID, DELAY).unwrap();
        assert_eq!(
            receive(&peer).unwrap(),
            format!("accept {TOKEN} {choice}").as_bytes()
        );
        assert_eq!(report(&mut channel), json!({"state":"closed"}));
        channel.act(&action, TARGET, ID, DELAY).unwrap();
        quiet(&peer).unwrap();
        drop(peer);
        assert!(channel.advance(2, TARGET, ID, DELAY).is_err());
    }
}

#[test]
fn cancel_is_terminal_and_enable_is_strict() {
    let (mut channel, peer) = presented(false);
    channel.act("cancel", TARGET, ID, Duration::ZERO).unwrap();
    assert_eq!(receive(&peer).unwrap(), b"cancel");
    assert_eq!(report(&mut channel), json!({"state":"closed"}));
    for (token, when) in [
        (TOKEN.to_string(), Duration::from_millis(499)),
        (TOKEN.to_lowercase(), DELAY),
        (format!("{TOKEN}\n"), DELAY),
        (TOKEN[1..].into(), DELAY),
    ] {
        let (mut channel, peer) = presented(false);
        write(&peer, format!("enable {token}").as_bytes());
        assert!(channel.advance(2, TARGET, ID, when).is_err());
    }
}

#[test]
fn rejects_mismatched_malformed_duplicate_and_truncated_records() {
    let valid = model(true);
    let bytes = valid.to_string();
    assert!(prompt(bytes.as_bytes(), "other", ID).is_err());
    assert!(prompt(bytes.as_bytes(), TARGET, "other").is_err());
    for (key, bad) in [
        ("v", json!(1.0)),
        ("heading", Value::Null),
        ("warnings", json!([])),
        ("sites", json!({"heading":"Sites"})),
        ("extra", json!(true)),
        (
            "warnings",
            json!([{"message":"m","details":"","other":false}]),
        ),
    ] {
        let mut v = valid.clone();
        v[key] = bad;
        assert!(prompt(v.to_string().as_bytes(), TARGET, ID).is_err());
    }
    let duplicate = bytes.replace("\"message\":", "\"message\":\"hidden\",\"message\":");
    assert!(prompt(duplicate.as_bytes(), TARGET, ID).is_err());
    let mut empty = valid.clone();
    empty["warnings"] = json!([]);
    empty.as_object_mut().unwrap().remove("heading");
    assert!(prompt(empty.to_string().as_bytes(), TARGET, ID).is_ok());
    for payload in [vec![0xff], vec![b'x'; MAX_PACKET + 1], bytes.into_bytes()] {
        let (mut channel, peer) = pair();
        write(&peer, &payload);
        if payload.starts_with(b"{") {
            write(&peer, &payload);
        }
        assert!(channel.advance(2, TARGET, ID, Duration::ZERO).is_err());
    }
}

#[test]
fn abstract_name_collision_and_child_credentials() {
    let uid = geteuid().as_raw();
    assert!(matches_child(4321, uid, 4321));
    assert!(!matches_child(4321, uid ^ 1, 4321));
    assert!(!matches_child(4321, uid, 4322));
    assert!(!matches_child(1, uid, 1));

    let broker = crate::store::Broker::launch(true, &mut vec![]).unwrap();
    let name = broker.name.unwrap();
    let addr = SocketAddrUnix::new_abstract_name(name.as_bytes()).unwrap();
    let peer = net::socket_with(AddressFamily::UNIX, SocketType::SEQPACKET, FLAGS, None).unwrap();
    let mut channel = Channel::listen(&name).unwrap();
    assert!(Channel::listen(&name).is_err());
    net::connect(&peer, &addr).unwrap();
    // The same process has matching SO_PEERCRED but isn't its own child.
    assert!(channel
        .advance(std::process::id(), TARGET, ID, Duration::ZERO)
        .is_err());
    assert!(Channel::listen(&name).is_ok());
}
