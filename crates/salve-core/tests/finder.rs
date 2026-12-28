//! Cross-room search over real encrypted and unencrypted Matrix history.
#![cfg(windows)]
mod support;
use salve_api::*;
use serde_json::json;
use std::sync::Arc;
use support::{Device, Raw, register, say, see};

fn find(user: &mut Device, request: FindRequest) -> MatchPage {
    match user.ok(Command::FindMessages(request)) {
        Outcome::Matches(page) => page,
        _ => panic!("expected search results"),
    }
}

#[test]
#[ignore = "requires infra/dev"]
fn scans_encrypted_conversations_with_edits_saves_cancellation_and_no_read_side_effects() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let name = format!("finder{tag}");
    let (mut user, _) = register("finder", &name);
    let encrypted = user.room(Command::CreateGroup { name: "Private".into(), invite: vec![], avatar: None });
    user.ok(Command::OpenTimeline(encrypted.clone()));
    say(&mut user, &encrypted, "Ensaio de verão");
    let secret = see(&mut user, &encrypted, "Ensaio de verão").event.unwrap();
    user.ok(Command::CloseTimeline(encrypted.clone()));
    let mut raw = Raw::login(&name);
    let created = support::request(
        "POST",
        "/createRoom",
        &raw.token,
        &json!({"preset":"private_chat","name":"Rehearsal"}),
    );
    let room = RoomId::new(created["room_id"].as_str().unwrap());
    let old = raw.text(&room, "Concert in March");
    let replaced = raw.text(&room, "Verão wrong address");
    for i in 0..67 {
        raw.text(&room, &format!("Practice {i}"));
    }
    for (root, text) in [(&old, "Show de verão"), (&replaced, "Correct address")] {
        raw.message(
            &room,
            json!({
                "msgtype":"m.text","body":format!("* {text}"),
                "m.new_content":{"msgtype":"m.text","body":text},
                "m.relates_to":{"rel_type":"m.replace","event_id":root.as_str()}
            }),
        );
    }
    let recent = raw.text(&room, "VERÃO na laje");
    user.wait("available", |s| s.room(&room).map(|_| ()));
    user.ok(Command::SetUnread { room: room.clone(), unread: true });
    user.wait("unread", |s| s.room(&room)?.marked_unread.then_some(()));
    let rooms: Arc<[RoomId]> =
        Arc::from([room.clone(), encrypted.clone(), room.clone(), RoomId::new("!missing:localhost")]);
    let start =
        |source, text: &str| FindRequest::Start { rooms: Arc::clone(&rooms), text: text.into(), source };
    let first = find(&mut user, start(SearchSource::History, "  verao "));
    assert_eq!((first.checked, first.total, first.unavailable), (3, 3, 1));
    assert_eq!(first.items.len(), 2);
    assert!(first.items.iter().any(|m| m.message.event == secret && m.room == encrypted));
    assert!(first.items.iter().any(|m| m.message.event == recent && m.room == room));
    let cursor = first.next.unwrap();
    let more = find(&mut user, FindRequest::Next(cursor));
    assert_eq!(more.items.len(), 1);
    assert_eq!(more.items[0].message.event, old);
    assert_eq!(more.items[0].message.content, PreviewContent::Text("Show de verão".into()));
    assert!(user.call(Command::FindMessages(FindRequest::Next(cursor))).is_err());
    assert!(user.state.room(&room).unwrap().marked_unread);
    assert!(!user.state.timelines.contains_key(&room));
    for (id, event) in [(&encrypted, &secret), (&room, &recent)] {
        user.ok(Command::SetBookmarks { room: id.clone(), events: vec![event.clone()], saved: true });
        user.wait("bookmarked", |s| s.room(id)?.bookmarks.contains(event).then_some(()));
    }
    let saved = find(&mut user, start(SearchSource::Bookmarks, ""));
    assert_eq!(saved.items.len(), 2);
    let saved = find(&mut user, start(SearchSource::Bookmarks, "LAJE"));
    assert_eq!(saved.items.len(), 1);
    assert_eq!(saved.items[0].message.event, recent);
    let stale = find(&mut user, start(SearchSource::History, "concert")).next.unwrap();
    user.ok(Command::FindMessages(FindRequest::Close));
    assert!(user.call(Command::FindMessages(FindRequest::Next(stale))).is_err());
    user.assert_one_reply_each();
}
