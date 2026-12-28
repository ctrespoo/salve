//! A thread can be active alongside the live room in both directions.
#![cfg(windows)]

mod support;

use salve_api::*;
use support::{Device, State, register, say, see};

fn thread_message(state: &State, id: &ThreadId, expected: &str) -> Option<Message> {
    state.threads.get(id)?.items.iter().find_map(|item| {
        if let TimelineItem::Message(m) = item
            && matches!(&m.body, Body::Text(text) if text.as_ref() == expected)
            && m.event.is_some()
        {
            return Some((**m).clone());
        }
        None
    })
}

fn threads(
    device: &mut Device,
    room: &RoomId,
    filter: ThreadFilter,
    from: Option<std::sync::Arc<str>>,
) -> ThreadPage {
    match device.call(Command::ListThreads { room: room.clone(), filter, from }).unwrap() {
        Outcome::Threads(page) => page,
        _ => panic!("expected a thread list"),
    }
}

fn open(device: &mut Device, id: &ThreadId, root_text: &str) {
    device.ok(Command::OpenThread(id.clone()));
    let root = device.wait("thread root", |s| thread_message(s, id, root_text));
    assert_eq!(root.event.as_ref(), Some(&id.root));
}

fn reply(id: &ThreadId, text: &str) -> Command {
    Command::ReplyInThread { thread: id.clone(), text: text.into() }
}

#[test]
#[ignore = "requires infra/dev"]
fn encrypted_threads_preserve_the_main_timeline_and_reject_stale_actions() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let host = format!("thread{tag}");
    let (mut ana, _) = register("thread-ana", &host);
    let (mut leo, other) = register("thread-leo", &format!("leo{tag}"));
    let room =
        ana.room(Command::CreateGroup { name: "Rooftop".into(), invite: vec![other.user_id], avatar: None });
    leo.wait("invited", |s| s.room(&room).map(|_| ()));
    leo.ok(Command::Join(room.clone()));
    for client in [&mut ana, &mut leo] {
        client.wait("joined", |s| (s.room(&room)?.member_count == 2).then_some(()));
        client.ok(Command::OpenTimeline(room.clone()));
    }
    say(&mut ana, &room, "Where shall we meet?");
    say(&mut ana, &room, "Who is bringing food?");
    let first =
        ThreadId { room: room.clone(), root: see(&mut leo, &room, "Where shall we meet?").event.unwrap() };
    let second =
        ThreadId { room: room.clone(), root: see(&mut leo, &room, "Who is bringing food?").event.unwrap() };
    open(&mut leo, &first, "Where shall we meet?");
    assert!(leo.call(reply(&second, "wrong thread")).is_err());
    leo.ok(reply(&first, "At the beach"));
    let answer = see(&mut ana, &room, "At the beach");
    let relation = Some(ThreadRelation::Reply { root: first.root.clone() });
    assert_eq!(answer.thread, relation);
    let answer_id = answer.event.unwrap();
    let nested = ThreadId { room: room.clone(), root: answer_id.clone() };
    assert!(ana.call(Command::OpenThread(nested)).is_err());
    open(&mut ana, &first, "Where shall we meet?");
    ana.wait("first reply in thread", |s| thread_message(s, &first, "At the beach"));
    ana.ok(Command::ReadThread { thread: first.clone(), event: answer_id.clone() });
    leo.wait("thread-specific public receipt", |s| {
        let reply = thread_message(s, &first, "At the beach")?;
        (reply.delivery == Delivery::Read { by: 1 } && reply.read_by.iter().any(|r| r.timestamp_ms.is_some()))
            .then_some(())
    });
    let main = leo.state.text(&room, "At the beach").unwrap();
    assert!(!matches!(main.delivery, Delivery::Read { .. }));
    assert!(ana.call(Command::ReadThread { thread: first.clone(), event: second.root.clone() }).is_err());
    ana.ok(reply(&first, "Sounds good"));
    leo.wait("live encrypted update", |s| thread_message(s, &first, "Sounds good"));
    say(&mut leo, &room, "Main room message");
    assert!(see(&mut ana, &room, "Main room message").thread.is_none());
    assert!(thread_message(&ana.state, &first, "Main room message").is_none());
    assert!(thread_message(&ana.state, &first, "Who is bringing food?").is_none());
    let parent = ana.state.text(&room, "Where shall we meet?").unwrap();
    assert!(matches!(parent.thread, Some(ThreadRelation::Root { replies: 2.. })), "{:?}", parent.thread);
    let raw = support::Raw::login(&host);
    let stored = raw.get(&format!("/rooms/{}/event/{}", room.as_str(), answer_id.as_str()));
    assert_eq!(stored["type"], "m.room.encrypted");
    let rel = &stored["content"]["m.relates_to"];
    assert_eq!(rel["rel_type"], "m.thread");
    assert_eq!(rel["event_id"], first.root.as_str());
    assert_eq!(rel["m.in_reply_to"]["event_id"], first.root.as_str());
    assert_eq!(rel["is_falling_back"], true);

    open(&mut ana, &second, "Who is bringing food?");
    ana.ok(Command::CloseThread(first.clone()));
    assert!(ana.call(reply(&first, "stale reply")).is_err());
    ana.ok(reply(&second, "I have fruit"));
    let message = see(&mut leo, &room, "I have fruit");
    assert_eq!(message.thread, Some(ThreadRelation::Reply { root: second.root.clone() }));
    assert!(thread_message(&leo.state, &first, "I have fruit").is_none());
    let all = threads(&mut leo, &room, ThreadFilter::All, None);
    assert_eq!(all.items.len(), 2);
    assert_eq!(all.items[0].root.event, second.root);
    assert_eq!(all.items[0].root.content, PreviewContent::Text("Who is bringing food?".into()));
    assert_eq!(all.items[0].replies, 1);
    assert_eq!(all.items[0].latest.as_ref().unwrap().content, PreviewContent::Text("I have fruit".into()));
    let mine = threads(&mut leo, &room, ThreadFilter::Participated, None);
    assert_eq!(mine.items.len(), 1);
    assert_eq!(mine.items[0].root.event, first.root);
    assert_eq!(mine.items[0].replies, 2);
    // Viewing another thread does not make Leo a participant.
    open(&mut leo, &second, "Who is bringing food?");
    assert_eq!(threads(&mut leo, &room, ThreadFilter::Participated, None).items.len(), 1);
    leo.ok(Command::CloseThread(second.clone()));
    ana.ok(Command::CloseTimeline(room.clone()));
    assert!(
        ana.call(Command::ListThreads { room: room.clone(), filter: ThreadFilter::All, from: None }).is_err()
    );
    assert!(ana.call(reply(&second, "closed")).is_err());
    leo.ok(Command::CloseThread(first.clone()));
    assert!(leo.call(reply(&first, "closed")).is_err());
    say(&mut leo, &room, "Still here");
    see(&mut leo, &room, "Still here");
    for device in [&mut ana, &mut leo] {
        device.assert_one_reply_each();
    }
}

#[test]
#[ignore = "requires infra/dev"]
fn thread_pages_keep_order_and_do_not_reopen_after_close() {
    use serde_json::json;
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let user = format!("discussion{tag}");
    let (mut reader, _) = register("reader", &user);
    let mut writer = support::Raw::login(&user);
    let created = support::request(
        "POST",
        "/createRoom",
        &writer.token,
        &json!({"preset": "private_chat", "name": "Book club"}),
    );
    let room = RoomId::new(created["room_id"].as_str().unwrap());
    let root = writer.text(&room, "What are we reading?");
    let thread = ThreadId { room: room.clone(), root };
    let mut previous = thread.root.clone();
    let mut expected = Vec::new();
    for n in 1..=48 {
        previous = writer.message(
            &room,
            json!({
                "msgtype":"m.text", "body":format!("Book {n}"),
                "m.relates_to":{
                    "rel_type":"m.thread", "event_id":thread.root.as_str(),
                    "is_falling_back":true, "m.in_reply_to":{"event_id": previous.as_str()}
                }
            }),
        );
        expected.push(previous.clone());
        if n == 32 {
            writer.text(&room, "An unrelated message");
        }
    }
    reader.wait("room", |s| s.room(&room).map(|_| ()));
    reader.ok(Command::OpenTimeline(room.clone()));
    see(&mut reader, &room, "Book 48");
    // A quick dismissal can race with building the first page over HTTP.
    let opening = reader.send(Command::OpenThread(thread.clone()));
    reader.ok(Command::CloseThread(thread.clone()));
    if let Err(error) = reader.result(opening) {
        assert_eq!(error.kind, FailureKind::Cancelled);
    }
    assert!(reader.call(reply(&thread, "stale action")).is_err());
    reader.ok(Command::OpenThread(thread.clone()));
    reader.wait("latest reply", |s| thread_message(s, &thread, "Book 48"));
    for _ in 0..5 {
        let current = &reader.state.threads[&thread];
        if current.history == History::Complete {
            break;
        }
        let before = current.items.len();
        reader.ok(Command::LoadThreadHistory(thread.clone()));
        reader.wait("next page of replies", |s| {
            let t = s.threads.get(&thread)?;
            (t.items.len() > before || t.history == History::Complete).then_some(())
        });
    }
    assert_eq!(reader.state.threads[&thread].history, History::Complete);
    let timeline = &reader.state.completed_threads[&thread];
    let messages = timeline.items.iter().filter(|i| matches!(i, TimelineItem::Message(_))).count();
    assert_eq!(messages, expected.len() + 1, "first completed snapshot must contain the entire discussion");
    let first = timeline.items.iter().find_map(|item| match item {
        TimelineItem::Message(message) => message.event.as_ref(),
        _ => None,
    });
    assert_eq!(first, Some(&thread.root));
    let order: Vec<_> = timeline
        .items
        .iter()
        .filter_map(|item| match item {
            TimelineItem::Message(m) => m.event.as_ref().filter(|id| **id != thread.root),
            _ => None,
        })
        .map(|id| expected.iter().position(|expected| expected == id).map_or(0, |i| i + 1))
        .collect();
    assert_eq!(order, (1..=expected.len()).collect::<Vec<_>>(), "timeline order");
    assert!(thread_message(&reader.state, &thread, "What are we reading?").is_some());
    reader.ok(reply(&thread, "My next book"));
    let last = reader.wait("new reply after pagination", |s| thread_message(s, &thread, "My next book"));
    let newest = reader.state.threads[&thread].items.iter().rev().find_map(|item| match item {
        TimelineItem::Message(message) => message.event.as_ref(),
        _ => None,
    });
    assert_eq!(newest, last.event.as_ref());
    reader.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn older_threads_open_without_replacing_the_main_history() {
    use serde_json::json;
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let user = format!("topics{tag}");
    drop(register("topics", &user));
    let mut writer = support::Raw::login(&user);
    let created = support::request(
        "POST",
        "/createRoom",
        &writer.token,
        &json!({"preset": "private_chat", "name":"Cinema"}),
    );
    let room = RoomId::new(created["room_id"].as_str().unwrap());
    let mut roots = Vec::new();
    for i in 0..21 {
        let root = writer.text(&room, &format!("Film {i}"));
        writer.message(
            &room,
            json!({
                "msgtype":"m.text", "body":format!("Showing {i}"),
                "m.relates_to":{"rel_type":"m.thread","event_id":root.as_str(),"is_falling_back":true,
                    "m.in_reply_to":{"event_id":root.as_str()}}
            }),
        );
        roots.push(root);
    }
    for i in 0..55 {
        writer.text(&room, &format!("In the lobby {i}"));
    }
    // A device online throughout setup would already have the roots in its
    // live cache. This new device must get to them via the list instead.
    let mut reader = Device::start("late", &support::data_dir("late"));
    reader.ok(Command::SignInWithPassword {
        server: support::server(),
        user: user.as_str().into(),
        password: Secret::new(support::PASSWORD),
    });
    reader.signed_in();
    reader.online();
    reader.wait("room", |s| s.room(&room).map(|_| ()));
    reader.ok(Command::OpenTimeline(room.clone()));
    see(&mut reader, &room, "In the lobby 54");
    assert!(reader.state.text(&room, "Film 0").is_none());
    let first = threads(&mut reader, &room, ThreadFilter::All, None);
    assert_eq!(first.items.len(), 20);
    assert_eq!(first.items[0].root.event, roots[20]);
    assert!(first.next.is_some());
    let older = threads(&mut reader, &room, ThreadFilter::All, first.next);
    assert_eq!(older.items.len(), 1);
    assert_eq!(older.items[0].root.event, roots[0]);
    let id = ThreadId { room: room.clone(), root: roots[0].clone() };
    open(&mut reader, &id, "Film 0");
    reader.wait("old thread", |s| thread_message(s, &id, "Showing 0"));
    assert!(reader.state.text(&room, "Film 0").is_none());
    assert!(reader.state.timelines[&room].focus.is_none());
    assert!(reader.state.text(&room, "In the lobby 54").is_some());
    reader.assert_one_reply_each();
}
