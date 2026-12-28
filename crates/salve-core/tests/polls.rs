//! Cross-device votes in an encrypted Matrix group, with no Salve server.
#![cfg(windows)]

mod support;

use salve_api::*;
use std::sync::Arc;
use support::{Device, register};

fn poll(
    device: &mut Device,
    room: &RoomId,
    question: &str,
    check: impl Fn(&Poll) -> bool,
) -> (EventId, Poll) {
    device.wait(question, |state| {
        state.messages(room).find_map(|m| {
            if let Body::Poll(p) = &m.body
                && p.question.as_ref() == question
                && check(p)
            {
                Some((m.event.clone()?, p.clone()))
            } else {
                None
            }
        })
    })
}

#[test]
#[ignore = "requires infra/dev"]
fn encrypted_group_poll_tracks_votes_changes_retractions_and_closure() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let (mut host, _) = register("poll-host", &format!("ana{tag}"));
    let (mut guest, account) = register("poll-guest", &format!("leo{tag}"));
    let room = host.room(Command::CreateGroup {
        name: "Meetup".into(),
        avatar: None,
        invite: vec![account.user_id],
    });
    guest.wait("invite", |s| s.room(&room).map(|_| ()));
    guest.ok(Command::Join(room.clone()));
    for device in [&mut host, &mut guest] {
        device.wait("both joined and encrypted", |s| {
            let r = s.room(&room)?;
            (r.member_count == 2 && r.encryption == Encryption::Encrypted).then_some(())
        });
        device.ok(Command::OpenTimeline(room.clone()));
    }
    let create = |question: &str, multiple, hide_results| Command::CreatePoll {
        room: room.clone(),
        poll: NewPoll {
            question: question.into(),
            options: vec!["Saturday".into(), "Sunday".into()],
            multiple,
            hide_results,
        },
    };
    let vote = |event: &EventId, answers: Vec<Arc<str>>| Command::Vote {
        room: room.clone(),
        event: event.clone(),
        answers,
    };
    let close = |event: &EventId| Command::EndPoll {
        room: room.clone(),
        event: event.clone(),
        fallback: "Poll ended".into(),
    };

    host.ok(create("Choose one", false, false));
    let (event, p) = poll(&mut guest, &room, "Choose one", |p| p.voters == Some(0));
    assert_eq!(p.max_selections, 1);
    host.ok(Command::SetPinned { room: room.clone(), event: event.clone(), pinned: true });
    guest.wait("poll pin", |s| s.room(&room)?.pinned.contains(&event).then_some(()));
    for command in [
        Command::LoadPinned(room.clone()),
        Command::SearchMessages { room: room.clone(), query: "CHOOSE ONE".into(), from: None },
    ] {
        let Outcome::Messages(result) = guest.ok(command) else { panic!("missing results") };
        assert_eq!(result.items.len(), 1);
        assert_eq!(result.items[0].event, event);
        assert_eq!(result.items[0].content, PreviewContent::Text("📊 Choose one".into()));
    }
    let a = p.options[0].id.clone();
    let b = p.options[1].id.clone();
    assert!(guest.call(vote(&event, vec![a.clone(), b.clone()])).is_err());
    assert!(guest.call(vote(&event, vec!["missing".into()])).is_err());
    assert_eq!(guest.call(close(&event)).unwrap_err().kind, FailureKind::PermissionDenied);
    guest.ok(vote(&event, vec![a.clone()]));
    poll(&mut host, &room, "Choose one", |p| p.options[0].votes == Some(1) && !p.options[0].selected);
    guest.ok(vote(&event, vec![b]));
    poll(&mut host, &room, "Choose one", |p| p.options[0].votes == Some(0) && p.options[1].votes == Some(1));
    guest.ok(vote(&event, vec![]));
    poll(&mut host, &room, "Choose one", |p| p.voters == Some(0));
    host.ok(close(&event));
    poll(&mut guest, &room, "Choose one", |p| p.closed);
    assert!(guest.call(vote(&event, vec![a])).is_err());

    host.ok(create("Choose both", true, true));
    let (event, p) = poll(&mut guest, &room, "Choose both", |p| p.voters.is_none());
    assert_eq!(p.max_selections, 2);
    guest.ok(vote(&event, p.options.iter().map(|o| o.id.clone()).collect()));
    poll(&mut guest, &room, "Choose both", |p| p.options.iter().all(|o| o.selected && o.votes.is_none()));
    host.ok(close(&event));
    for device in [&mut host, &mut guest] {
        poll(device, &room, "Choose both", |p| {
            p.closed && p.voters == Some(1) && p.options.iter().all(|o| o.votes == Some(1))
        });
        device.assert_one_reply_each();
    }
}
