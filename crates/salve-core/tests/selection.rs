//! Validate multi-selection against the live timeline before changing any room.
#![cfg(windows)]
mod support;

use salve_api::*;
use support::{register, say, see};

#[test]
#[ignore = "requires infra/dev"]
fn forwards_in_display_order_and_reports_partial_delivery() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let (mut user, _) = register("selection", &format!("select{tag}"));
    let create = |name: &str| Command::CreateGroup { name: name.into(), avatar: None, invite: vec![] };
    let room = user.room(create("Source"));
    let copy = user.room(create("Earlier"));
    let other = user.room(create("Later"));
    for id in [&room, &copy, &other] {
        user.ok(Command::OpenTimeline(id.clone()));
    }
    let mut messages = Vec::new();
    let mut events = Vec::new();
    for note in ["one", "two", "three"] {
        say(&mut user, &room, note);
        let msg = user.wait("confirmed", |s| {
            let msg = s.text(&room, note)?;
            Some((msg.id, msg.event?))
        });
        messages.push(msg.0);
        events.push(msg.1);
    }
    let bookmark = |events, saved| Command::SetBookmarks { room: room.clone(), events, saved };
    assert!(user.call(bookmark(vec![events[0].clone(), EventId::new("invalid")], true)).is_err());
    user.ok(bookmark(events.clone(), true));
    user.wait("bookmarked together", |s| (s.room(&room)?.bookmarks.as_ref() == events).then_some(()));
    user.ok(bookmark(events, false));
    user.wait("cleared", |s| s.room(&room)?.bookmarks.is_empty().then_some(()));
    let forward = |messages, to| Command::Forward { from: room.clone(), messages, to };
    let duplicate = vec![messages[0].clone(), messages[0].clone()];
    assert!(user.call(forward(duplicate, vec![copy.clone()])).is_err());
    let stale = vec![messages[1].clone(), MessageId::new("stale")];
    assert!(user.call(forward(stale, vec![copy.clone()])).is_err());
    messages.reverse();
    let missing = RoomId::new("!missing:localhost");
    let to = vec![copy.clone(), missing.clone(), other.clone(), copy.clone()];
    let Outcome::PartialForward(report) = user.ok(forward(messages, to)) else { panic!("partial result") };
    assert_eq!(report.len(), 1);
    assert_eq!(report[0].room, missing);
    assert_eq!(report[0].positions, [1, 2, 3]);
    for dest in [&copy, &other] {
        see(&mut user, dest, "three");
        // A confirmed local message can briefly trail one that already arrived from the server.
        user.wait("only the three unique messages in timeline order", |s| {
            let text: Vec<_> = s
                .messages(dest)
                .filter_map(|m| match &m.body {
                    Body::Text(t) if m.event.is_some() => Some(t.to_string()),
                    _ => None,
                })
                .collect();
            (text == ["one", "two", "three"]).then_some(())
        });
    }
    user.assert_one_reply_each();
}
