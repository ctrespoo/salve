//! Two real encrypted clients. Neither participant has to type to refresh a receipt.
#![cfg(windows)]

mod support;
use salve_api::*;
use support::{Device, data_dir, join_and_open, register, register_at, say, see, sign_in};

#[test]
#[ignore = "requires infra/dev"]
fn two_member_group_reads_are_private_and_ignore_external_readers() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let name = format!("reading{tag}");
    let (mut owner, _) = register("group-owner", &format!("owner{tag}"));
    let (mut reader, account) = register("group-reader", &name);
    let room = owner.room(Command::CreateGroup {
        name: "Group".into(),
        avatar: None,
        invite: vec![account.user_id],
    });
    join_and_open(&mut owner, &mut reader, &room);
    let raw = support::Raw::login(&name);
    let mut sync = raw.get("/sync?timeout=0");
    for (text, manual) in [("visible", false), ("manual", true)] {
        say(&mut owner, &room, text);
        let event = see(&mut reader, &room, text).event.unwrap();
        reader.wait("group badge", |s| (s.room(&room)?.unread > 0).then_some(()));
        if manual {
            reader.ok(Command::MarkRead(room.clone()));
        } else {
            reader.ok(Command::ReadThrough { room: room.clone(), event: event.clone() });
        }
        reader.wait("group badge cleared", |s| (s.room(&room)?.unread == 0).then_some(()));
        let since = sync["next_batch"].as_str().unwrap();
        sync = raw.get(&format!("/sync?since={since}&timeout=1000"));
        let events = sync["rooms"]["join"][room.as_str()]["ephemeral"]["events"].as_array().unwrap();
        let mut markers =
            events.iter().filter(|e| e["type"] == "m.receipt").map(|e| &e["content"][event.as_str()]);
        assert!(markers.clone().any(|m| m["m.read.private"][&raw.user].is_object()));
        assert!(markers.all(|m| m["m.read"][&raw.user].is_null()));

        // Another Matrix client can still send a public receipt. Reload
        // after it so the assertions cover persisted positions too.
        support::request(
            "POST",
            &format!("/rooms/{room}/receipt/m.read/{event}"),
            &raw.token,
            &serde_json::json!({}),
        );
    }
    say(&mut reader, &room, "after receipts");
    see(&mut owner, &room, "after receipts");
    owner.ok(Command::CloseTimeline(room.clone()));
    owner.ok(Command::OpenTimeline(room.clone()));
    let last = see(&mut owner, &room, "manual");
    assert_eq!(last.delivery, Delivery::Sent);
    assert!(last.read_by.is_empty());
}

#[test]
#[ignore = "requires infra/dev"]
fn direct_delivery_and_read_without_a_reply() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let dir = data_dir("receipt-ana");
    let (mut ana, original) = register_at("receipt-ana", &format!("ana{tag}"), &dir);
    let (mut rui, rui_account) = register("receipt-rui", &format!("rui{tag}"));
    let room = ana.room(Command::StartDirect(rui_account.user_id.clone()));
    rui.wait("invite", |s| s.room(&room).map(|_| ()));
    rui.ok(Command::Join(room.clone()));
    for client in [&mut ana, &mut rui] {
        client.wait("both joined", |s| {
            let r = s.room(&room)?;
            (r.member_count == 2 && matches!(r.kind, RoomKind::Direct { .. })).then_some(())
        });
        client.ok(Command::OpenTimeline(room.clone()));
    }
    say(&mut ana, &room, "one");
    let first = see(&mut rui, &room, "one");
    say(&mut ana, &room, "two");
    let second = see(&mut rui, &room, "two");
    ana.wait("both delivered but unread", |s| {
        (s.text(&room, "one")?.delivery == Delivery::Delivered
            && s.text(&room, "two")?.delivery == Delivery::Delivered)
            .then_some(())
    });
    ana.assert_one_reply_each();
    drop(ana);
    std::thread::sleep(std::time::Duration::from_secs(2));
    let mut ana = Device::start("receipt-ana-restored", &dir);
    assert_eq!(ana.signed_in().user_id, original.user_id);
    ana.online();
    ana.wait("delivered preview survives restart", |s| {
        (s.room(&room)?.latest.as_ref()?.receipt == Some(Delivery::Delivered)).then_some(())
    });
    ana.ok(Command::OpenTimeline(room.clone()));
    ana.wait("delivery survives restart before a read receipt", |s| {
        (s.text(&room, "one")?.delivery == Delivery::Delivered
            && s.text(&room, "two")?.delivery == Delivery::Delivered)
            .then_some(())
    });
    rui.ok(Command::ReadThrough { room: room.clone(), event: first.event.unwrap() });
    ana.wait("read first only", |s| {
        (s.text(&room, "one")?.delivery == Delivery::Read { by: 1 }
            && s.text(&room, "two")?.delivery == Delivery::Delivered)
            .then_some(())
    });
    rui.ok(Command::ReadThrough { room: room.clone(), event: second.event.unwrap() });
    ana.wait("read without typing", |s| {
        let msg = s.text(&room, "two")?;
        (msg.delivery == Delivery::Read { by: 1 }
            && msg.read_by.iter().any(|r| r.person.id == rui_account.user_id && r.timestamp_ms.is_some()))
        .then_some(())
    });
    say(&mut ana, &room, "three");
    let third = see(&mut rui, &room, "three").event.unwrap();
    ana.wait("latest preview delivered", |s| {
        let latest = s.room(&room)?.latest.as_ref()?;
        (latest.event.as_ref() == Some(&third) && latest.receipt == Some(Delivery::Delivered)).then_some(())
    });
    ana.ok(Command::CloseTimeline(room.clone()));
    rui.ok(Command::ReadThrough { room: room.clone(), event: third.clone() });
    ana.wait("read in list with closed timeline", |s| {
        let latest = s.room(&room)?.latest.as_ref()?;
        (latest.event.as_ref() == Some(&third) && latest.receipt == Some(Delivery::Read { by: 1 }))
            .then_some(())
    });
    rui.wait("no remaining badge", |s| (s.room(&room)?.unread == 0).then_some(()));
    ana.ok(Command::OpenTimeline(room.clone()));
    ana.ok(Command::CreatePoll {
        room: room.clone(),
        poll: NewPoll {
            question: "Tomorrow?".into(),
            options: vec!["Yes".into(), "No".into()],
            hide_results: false,
            multiple: false,
        },
    });
    let poll = ana.wait("poll delivered", |s| {
        s.timelines.get(&room)?.items.iter().find_map(|item| {
            if let TimelineItem::Message(msg) = item
                && matches!(msg.body, Body::Poll(_))
                && msg.delivery == Delivery::Delivered
            {
                msg.event.clone()
            } else {
                None
            }
        })
    });
    rui.ok(Command::ReadThrough { room: room.clone(), event: poll.clone() });
    ana.wait("poll read", |s| {
        let latest = s.room(&room)?.latest.as_ref()?;
        (latest.event.as_ref() == Some(&poll) && latest.receipt == Some(Delivery::Read { by: 1 }))
            .then_some(())
    });
    ana.assert_one_reply_each();
    rui.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn private_receipts_clear_badges_without_disclosing_reads_or_typing() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let (mut ana, _) = register("private-ana", &format!("ana{tag}"));
    let username = format!("rui{tag}");
    let (mut rui, account) = register("private-rui", &username);
    let mut privacy = ChatPrivacy { public_read: false, acknowledge_delivery: false, show_typing: false };
    rui.ok(Command::SetChatPrivacy(privacy));
    let room = ana.room(Command::StartDirect(account.user_id.clone()));
    join_and_open(&mut ana, &mut rui, &room);
    say(&mut ana, &room, "private");
    let event = see(&mut rui, &room, "private").event.unwrap();
    rui.wait("unread", |s| (s.room(&room)?.unread > 0).then_some(()));
    rui.ok(Command::ReadThrough { room: room.clone(), event });
    rui.wait("privately read", |s| (s.room(&room)?.unread == 0).then_some(()));
    rui.ok(Command::SetTyping { room: room.clone(), typing: true });
    // Acknowledging the next message is independent of publishing its read position.
    privacy.acknowledge_delivery = true;
    rui.ok(Command::SetChatPrivacy(privacy));
    say(&mut ana, &room, "delivery only");
    let previous = see(&mut rui, &room, "delivery only").event.unwrap();
    ana.wait("delivery allowed", |s| {
        (s.text(&room, "delivery only")?.delivery == Delivery::Delivered).then_some(())
    });
    rui.ok(Command::MarkRead(room.clone()));
    rui.wait("privately marked read", |s| (s.room(&room)?.unread == 0).then_some(()));
    ana.assert_one_reply_each();
    assert!(!ana.state.typing.contains_key(&room));
    assert_eq!(ana.state.text(&room, "private").unwrap().delivery, Delivery::Sent);
    assert_eq!(ana.state.text(&room, "delivery only").unwrap().delivery, Delivery::Delivered);

    // A new message creates a local, implicit receipt in matrix-sdk-ui.
    // Only an explicit public receipt may turn the sender's checks gold.
    say(&mut rui, &room, "answer without a public receipt");
    see(&mut ana, &room, "answer without a public receipt");
    assert_eq!(ana.state.text(&room, "private").unwrap().delivery, Delivery::Sent);
    assert_eq!(ana.state.text(&room, "delivery only").unwrap().delivery, Delivery::Delivered);

    // A second device may explicitly acknowledge the previous message
    // after the reply, behind the SDK's local notification position.
    let other = support::Raw::login(&username);
    support::request(
        "POST",
        &format!("/rooms/{room}/receipt/m.read/{previous}"),
        &other.token,
        &serde_json::json!({}),
    );
    ana.wait("explicit receipt behind an implicit position", |s| {
        let msg = s.text(&room, "delivery only")?;
        (msg.delivery == Delivery::Read { by: 1 }
            && msg.read_by.iter().any(|r| r.person.id == account.user_id && r.timestamp_ms.is_some()))
        .then_some(())
    });
    ana.ok(Command::CloseTimeline(room.clone()));
    ana.ok(Command::OpenTimeline(room.clone()));
    ana.wait("restored receipt still points to the correct message", |s| {
        let msg = s.text(&room, "delivery only")?;
        (msg.delivery == Delivery::Read { by: 1 }
            && msg.read_by.iter().any(|r| r.person.id == account.user_id))
        .then_some(())
    });

    rui.ok(Command::SetChatPrivacy(ChatPrivacy::default()));
    rui.ok(Command::SetTyping { room: room.clone(), typing: true });
    ana.wait("typing enabled", |s| {
        s.typing.get(&room)?.iter().any(|p| p.id == account.user_id).then_some(())
    });
    rui.ok(Command::SetTyping { room: room.clone(), typing: false });
    say(&mut ana, &room, "public again");
    let last = see(&mut rui, &room, "public again").event.unwrap();
    rui.ok(Command::ReadThrough { room: room.clone(), event: last });
    ana.wait("read enabled", |s| {
        (s.text(&room, "public again")?.delivery == Delivery::Read { by: 1 }).then_some(())
    });
    ana.assert_one_reply_each();
    rui.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn fresh_device_acknowledges_an_existing_dm_before_opening_it() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let user = format!("newdevice{tag}");
    let name = format!("sender{tag}");
    let (mut sender, _) = register("existing-sender", &name);
    let (mut first, contact) = register("first-device", &user);
    let room = sender.room(Command::StartDirect(contact.user_id.clone()));
    first.wait("invite", |s| s.room(&room).map(|_| ()));
    first.ok(Command::Join(room.clone()));
    sender.wait("contact joined", |s| (s.room(&room)?.member_count == 2).then_some(()));
    drop(first);

    let (mut fresh, account) = sign_in("fresh-inbox", &user);
    assert_eq!(account.user_id, contact.user_id);
    fresh.wait("direct chat in the new inbox", |s| {
        matches!(s.room(&room)?.kind, RoomKind::Direct { .. }).then_some(())
    });
    sender.ok(Command::OpenTimeline(room.clone()));
    say(&mut sender, &room, "new device");
    let id = see(&mut sender, &room, "new device").event.unwrap();
    fresh.wait("decrypted in the inbox", |s| {
        let chat = s.room(&room)?;
        let preview = chat.latest.as_ref()?;
        (chat.unread > 0
            && preview.event.as_ref() == Some(&id)
            && matches!(&preview.content, PreviewContent::Text(body) if body.as_ref() == "new device"))
        .then_some(())
    });
    sender.wait("delivery without reading", |s| {
        (s.text(&room, "new device")?.delivery == Delivery::Delivered).then_some(())
    });
    assert!(fresh.state.timelines.is_empty());
    fresh.assert_one_reply_each();
    sender.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn inbox_sees_typing_without_opening_the_room_or_marking_it_read() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let (mut ana, _) = register("inbox-ana", &format!("ana{tag}"));
    let (mut rui, account) = register("inbox-rui", &format!("rui{tag}"));
    let room = ana.room(Command::StartDirect(account.user_id.clone()));
    rui.wait("invitation", |s| s.room(&room).map(|_| ()));
    rui.ok(Command::Join(room.clone()));
    for client in [&mut ana, &mut rui] {
        client.wait("both joined", |s| (s.room(&room)?.member_count == 2).then_some(()));
    }
    rui.ok(Command::OpenTimeline(room.clone()));
    say(&mut rui, &room, "still unread");
    ana.wait("unread", |s| (s.room(&room)?.unread > 0).then_some(()));
    rui.wait("delivery while the recipient stays in the inbox", |s| {
        (s.text(&room, "still unread")?.delivery == Delivery::Delivered).then_some(())
    });
    rui.ok(Command::SetTyping { room: room.clone(), typing: true });
    ana.wait("typing in an unopened room", |s| {
        (s.typing.get(&room)?.first()?.id == account.user_id).then_some(())
    });
    assert!(ana.state.timelines.is_empty());
    rui.ok(Command::SetTyping { room: room.clone(), typing: false });
    ana.wait("indicator cleared", |s| (!s.typing.contains_key(&room)).then_some(()));
    assert!(ana.state.room(&room).unwrap().unread > 0);
    assert!(rui.state.typing.is_empty());
    ana.ok(Command::SetIgnored { user: account.user_id, ignored: true });
    rui.ok(Command::SetTyping { room: room.clone(), typing: true });
    ana.assert_one_reply_each();
    assert!(ana.state.typing.is_empty());
    rui.ok(Command::SetTyping { room: room.clone(), typing: false });
    rui.assert_one_reply_each();
}
