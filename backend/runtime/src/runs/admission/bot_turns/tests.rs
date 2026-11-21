//! Group chats end to end: a message that @mentions two bots runs one turn for each, in
//! order, each with its own bot, secrets and engine, and each reading the other's reply.
use super::super::original_authority::tests::{fixture, intent, terminal};
use super::super::{admit_agent_chat, AdmissionScope};
use crate::bots::chat_bots;
use crate::runs::service;
use kanto_contracts::bots::NewBot;

fn draft(name: &str, secret: &str) -> NewBot {
    NewBot {
        name: name.into(),
        icon: "agent".into(),
        agent_id: "coding".into(),
        provider: "custom".into(),
        model: "original-model".into(),
        secrets: vec![secret.into()],
        ..Default::default()
    }
}

async fn rows(database: &crate::storage::db::Database, chat: i64) -> Vec<(String, Option<String>)> {
    sqlx::query_as("select role,bot_id from messages where chat_id=$1 and role in ('user','assistant') order by id")
        .bind(chat)
        .fetch_all(database.sqlite_pool().expect("sqlite fixture"))
        .await
        .unwrap()
}

#[tokio::test]
async fn group_chat_message_with_two_mentions_runs_one_turn_per_bot_in_order() {
    let f = fixture().await;
    let database = &f.resources.store.database;
    let owner = f.caller.principal().clone();
    let ada = crate::bots::create(database, &owner, &draft("Ada", "ADA_KEY"))
        .await
        .unwrap();
    let bob = crate::bots::create(database, &owner, &draft("Bob", "BOB_KEY"))
        .await
        .unwrap();
    let context = f.context();

    // Ada starts the chat on her own.
    let mut first = intent();
    first.prompt = "hello".into();
    first.bot_id = Some(ada.id.clone());
    let first = admit_agent_chat(&context, &owner, first, AdmissionScope::Conversation)
        .await
        .unwrap();
    terminal(database, &first.run_id).await;
    chat_bots::add(database, &owner, first.chat_id, &bob.id)
        .await
        .unwrap();

    // One message names Bob and then Ada: Bob answers now, Ada after him.
    let mut second = intent();
    second.chat_id = first.chat_id;
    second.prompt = "@Bob look at this, then @Ada summarise".into();
    let second = admit_agent_chat(&context, &owner, second, AdmissionScope::Conversation)
        .await
        .unwrap();
    let (_, bobs, ..) = service::load_execution(database, &second.run_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bobs.bot_id(), Some(bob.id.as_str()));
    assert_eq!(bobs.secret_names, ["BOB_KEY"]);
    assert_eq!(bobs.later_bots, [ada.id.clone()]);
    terminal(database, &second.run_id).await;

    super::reconcile(&context).await;
    let waiting: i64 = sqlx::query_scalar("select count(*) from chat_bot_turns")
        .fetch_one(database.sqlite_pool().expect("sqlite fixture"))
        .await
        .unwrap();
    assert_eq!(waiting, 0, "Ada's turn left the queue when it started");
    let third: String = sqlx::query_scalar(
        "select id from agent_runs where chat_id=$1 and id not in ($2,$3) order by rowid desc limit 1",
    )
    .bind(first.chat_id)
    .bind(&first.run_id)
    .bind(&second.run_id)
    .fetch_one(database.sqlite_pool().expect("sqlite fixture"))
    .await
    .unwrap();
    terminal(database, &third).await;
    let (_, adas, ..) = service::load_execution(database, &third)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(adas.bot_id(), Some(ada.id.as_str()));
    assert_eq!(
        adas.secret_names,
        ["ADA_KEY"],
        "one bot's secrets never reach another"
    );
    assert_eq!(adas.answers_run.as_deref(), Some(second.run_id.as_str()));
    assert!(adas.later_bots.is_empty());

    // The message is saved once; each reply carries the bot that wrote it.
    assert_eq!(
        rows(database, first.chat_id).await,
        [
            ("user".into(), None),
            ("assistant".into(), Some(ada.id.clone())),
            ("user".into(), None),
            ("assistant".into(), Some(bob.id.clone())),
            ("assistant".into(), Some(ada.id.clone())),
        ]
    );

    // Bots read each other's replies as named text, not as their own history.
    let bodies = f.bodies.lock().unwrap().clone();
    assert_eq!(bodies.len(), 3);
    let for_bob = bodies[1].to_string();
    assert!(for_bob.contains("Ada, another bot in this chat, said"));
    let for_ada = bodies[2].to_string();
    assert!(for_ada.contains("Bob, another bot in this chat, said"));
    assert!(!for_ada.contains("Ada, another bot in this chat"));
    f.close().await;
}

#[tokio::test]
async fn group_chat_new_message_replaces_replies_still_owed_to_the_last_one() {
    let f = fixture().await;
    let database = &f.resources.store.database;
    let owner = f.caller.principal().clone();
    let ada = crate::bots::create(database, &owner, &draft("Ada", "ADA_KEY"))
        .await
        .unwrap();
    let bob = crate::bots::create(database, &owner, &draft("Bob", "BOB_KEY"))
        .await
        .unwrap();
    let context = f.context();
    let mut first = intent();
    first.prompt = "hello".into();
    first.bot_id = Some(ada.id.clone());
    let first = admit_agent_chat(&context, &owner, first, AdmissionScope::Conversation)
        .await
        .unwrap();
    terminal(database, &first.run_id).await;
    chat_bots::add(database, &owner, first.chat_id, &bob.id)
        .await
        .unwrap();
    let mut second = intent();
    second.chat_id = first.chat_id;
    second.prompt = "@Bob first, then @Ada".into();
    let second = admit_agent_chat(&context, &owner, second, AdmissionScope::Conversation)
        .await
        .unwrap();
    terminal(database, &second.run_id).await;
    // Before Ada's turn starts, the person writes again and names nobody.
    let mut third = intent();
    third.chat_id = first.chat_id;
    third.prompt = "never mind".into();
    let third = admit_agent_chat(&context, &owner, third, AdmissionScope::Conversation)
        .await
        .unwrap();
    terminal(database, &third.run_id).await;
    super::reconcile(&context).await;
    let runs: i64 = sqlx::query_scalar("select count(*) from agent_runs where chat_id=$1")
        .bind(first.chat_id)
        .fetch_one(database.sqlite_pool().expect("sqlite fixture"))
        .await
        .unwrap();
    assert_eq!(runs, 3, "the old message's second bot no longer answers");
    f.close().await;
}
