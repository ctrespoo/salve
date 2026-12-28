//! Personal chat organization syncs across a user's devices, outside the room.
#![cfg(windows)]

mod support;

use salve_api::*;
use support::{Device, PASSWORD, data_dir, register, say, see, server};

#[test]
#[ignore = "requires infra/dev"]
fn archive_and_pin_are_personal_and_independent_of_favourites_notifications_and_unreads() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let username = format!("ana{tag}");
    let (mut main, account) = register("archive-main", &username);
    let (mut friend, other) = register("archive-friend", &format!("leo{tag}"));
    let room = main.room(Command::StartDirect(other.user_id));
    friend.wait("invitation", |s| s.room(&room).map(|_| ()));
    friend.ok(Command::Join(room.clone()));
    for device in [&mut main, &mut friend] {
        device.wait("both joined", |s| {
            let current = s.room(&room)?;
            (current.member_count == 2 && matches!(current.kind, RoomKind::Direct { .. })).then_some(())
        });
    }
    main.ok(Command::SetFavourite { room: room.clone(), favourite: true });
    main.ok(Command::SetNotifications { room: room.clone(), mode: NotifyMode::Muted });
    main.wait("favourite and muted", |s| {
        let r = s.room(&room)?;
        (r.favourite && r.notify == NotifyMode::Muted).then_some(())
    });
    main.ok(Command::SetChatPinned { room: room.clone(), pinned: true });
    main.wait("pinned", |s| s.room(&room)?.chat_pinned.then_some(()));
    main.ok(Command::SetArchived { room: room.clone(), archived: true });
    main.wait("archived", |s| s.room(&room)?.archived.then_some(()));
    let mut second = Device::start("archive-second", &data_dir("archive-second"));
    second.ok(Command::SignInWithPassword {
        server: server(),
        user: username.into(),
        password: Secret::new(PASSWORD),
    });
    assert_eq!(second.signed_in().user_id, account.user_id);
    second.online();
    second.wait("archive on second device", |s| {
        let r = s.room(&room)?;
        (r.archived && r.chat_pinned && r.favourite && r.notify == NotifyMode::Muted).then_some(())
    });
    say(&mut friend, &room, "Still here");
    main.wait("new message stays archived", |s| {
        let r = s.room(&room)?;
        (r.archived && r.unread > 0).then_some(())
    });
    friend.wait("friend's latest message", |s| {
        let last = s.room(&room)?.latest.as_ref()?;
        (last.mine && !last.pending).then_some(())
    });
    let other_view = friend.state.room(&room).unwrap();
    assert!(!other_view.archived && !other_view.chat_pinned && !other_view.favourite);
    second.ok(Command::SetArchived { room: room.clone(), archived: false });
    main.wait("unarchive propagated", |s| {
        let r = s.room(&room)?;
        (!r.archived && r.chat_pinned && r.unread > 0 && r.favourite && r.notify == NotifyMode::Muted)
            .then_some(())
    });
    second.ok(Command::SetChatPinned { room: room.clone(), pinned: false });
    main.wait("unpin propagated", |s| {
        let r = s.room(&room)?;
        (!r.archived && !r.chat_pinned && r.unread > 0 && r.favourite && r.notify == NotifyMode::Muted)
            .then_some(())
    });
    for device in [&mut main, &mut second, &mut friend] {
        device.assert_one_reply_each();
    }
}

#[test]
#[ignore = "requires infra/dev"]
fn saved_messages_sync_privately_and_respect_edits_and_redactions() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let username = format!("sal{tag}");
    let (mut main, account) = register("saves-main", &username);
    let (mut friend, other) = register("saves-friend", &format!("mar{tag}"));
    let room = main.room(Command::StartDirect(other.user_id));
    friend.wait("invitation", |s| s.room(&room).map(|_| ()));
    friend.ok(Command::Join(room.clone()));
    for device in [&mut main, &mut friend] {
        device.wait("both joined", |s| {
            let current = s.room(&room)?;
            (current.member_count == 2 && matches!(current.kind, RoomKind::Direct { .. })).then_some(())
        });
        device.ok(Command::OpenTimeline(room.clone()));
    }
    say(&mut friend, &room, "tomorrow");
    say(&mut friend, &room, "cancelled");
    let first = see(&mut main, &room, "tomorrow").event.unwrap();
    let second = see(&mut main, &room, "cancelled").event.unwrap();
    let edit = see(&mut friend, &room, "tomorrow").id;
    let delete = see(&mut friend, &room, "cancelled").id;
    let save = |event: &EventId, saved| Command::SetBookmarks {
        room: room.clone(),
        events: vec![event.clone()],
        saved,
    };
    main.ok(save(&first, true));
    main.ok(save(&second, true));
    main.ok(save(&first, true));
    let expected = [second.clone(), first.clone()];
    main.wait("most recently saved first", |s| (s.room(&room)?.bookmarks.as_ref() == expected).then_some(()));
    assert!(main.state.room(&room).unwrap().pinned.is_empty());
    assert!(friend.state.room(&room).unwrap().bookmarks.is_empty());
    let mut laptop = Device::start("saves-laptop", &data_dir("saves-laptop"));
    laptop.ok(Command::SignInWithPassword {
        server: server(),
        user: username.into(),
        password: Secret::new(PASSWORD),
    });
    assert_eq!(laptop.signed_in().user_id, account.user_id);
    laptop.online();
    laptop.wait("saved on second device", |s| (s.room(&room)?.bookmarks.as_ref() == expected).then_some(()));
    friend.ok(Command::EditMessage {
        room: room.clone(),
        message: edit,
        text: "today".into(),
        mentions: Mentions::default(),
    });
    see(&mut main, &room, "today");
    friend.ok(Command::DeleteMessage { room: room.clone(), message: delete, reason: None });
    main.wait("message removed", |s| s.text(&room, "cancelled").is_none().then_some(()));
    let Outcome::Messages(page) = main.ok(Command::LoadBookmarks { room: room.clone(), from: None }) else {
        panic!("expected saved messages");
    };
    assert!(page.next.is_none());
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].event, second);
    assert_eq!(page.items[0].content, PreviewContent::Deleted);
    assert_eq!(page.items[1].event, first);
    assert_eq!(page.items[1].content, PreviewContent::Text("today".into()));
    laptop.ok(save(&first, false));
    main.wait("removed on second device", |s| {
        (s.room(&room)?.bookmarks.as_ref() == std::slice::from_ref(&second)).then_some(())
    });
    assert!(friend.state.room(&room).unwrap().bookmarks.is_empty());
    assert!(friend.state.room(&room).unwrap().pinned.is_empty());
    for device in [&mut main, &mut laptop, &mut friend] {
        device.assert_one_reply_each();
    }
}

#[test]
#[ignore = "requires infra/dev"]
fn adding_a_third_person_never_silently_reuses_a_direct_chat() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let username = format!("dm{tag}");
    let (mut main, _) = register("dm-host", &username);
    let (mut friend, other) = register("dm-friend", &format!("amigo{tag}"));
    let (mut visitor, third) = register("dm-visitor", &format!("outra{tag}"));
    let room = main.room(Command::StartDirect(other.user_id.clone()));
    friend.wait("invitation", |s| s.room(&room).map(|_| ()));
    friend.ok(Command::Join(room.clone()));
    for device in [&mut main, &mut friend] {
        device.wait("direct chats have no group administration", |s| {
            let current = s.room(&room)?;
            (matches!(current.kind, RoomKind::Direct { .. })
                && current.member_count == 2
                && !current.permissions.invite
                && !current.permissions.change_settings)
                .then_some(())
        });
    }
    for command in [
        Command::Invite { room: room.clone(), users: vec![third.user_id.clone()] },
        Command::UpdateRoom { room: room.clone(), name: None, topic: None, access: Some(Access::Public) },
        Command::SetHistoryAccess { room: room.clone(), history: HistoryAccess::Anyone },
        Command::SetRoomNickname { room: room.clone(), name: RoomNickname::new("Bia").unwrap() },
    ] {
        assert_eq!(main.call(command).unwrap_err().kind, FailureKind::PermissionDenied);
    }
    // Simulate the other Matrix client using the power levels of a trusted private chat.
    let raw = support::Raw::login(&username);
    support::request(
        "POST",
        &format!("/rooms/{}/invite", room.as_str()),
        &raw.token,
        &serde_json::json!({"user_id": third.user_id.as_str()}),
    );
    visitor.wait("external invitation", |s| s.room(&room).map(|_| ()));
    visitor.ok(Command::Join(room.clone()));
    for device in [&mut main, &mut friend] {
        device.wait("three members are displayed as a group", |s| {
            let current = s.room(&room)?;
            (matches!(current.kind, RoomKind::Group) && current.member_count == 3).then_some(())
        });
    }
    friend.ok(Command::Leave(room.clone()));
    main.wait("replacing a contact never restores the direct label", |s| {
        let current = s.room(&room)?;
        (matches!(current.kind, RoomKind::Group) && current.member_count == 2).then_some(())
    });
    let separate = main.room(Command::StartDirect(other.user_id));
    assert_ne!(separate, room);
    main.wait("separate private chat", |s| {
        matches!(s.room(&separate)?.kind, RoomKind::Direct { .. }).then_some(())
    });
    for device in [&mut main, &mut friend, &mut visitor] {
        device.assert_one_reply_each();
    }
}

#[test]
#[ignore = "requires infra/dev"]
fn local_drafts_survive_restarts_without_syncing_and_replies_use_event_ids() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let username = format!("draft{tag}");
    let dir = data_dir("composer-main");
    let (mut main, account) = support::register_at("composer-main", &username, &dir);
    let (mut friend, other) = register("composer-peer", &format!("peer{tag}"));
    let room = main.room(Command::StartDirect(other.user_id));
    friend.wait("invitation", |s| s.room(&room).map(|_| ()));
    friend.ok(Command::Join(room.clone()));
    for device in [&mut main, &mut friend] {
        device.wait("both joined", |s| (s.room(&room)?.member_count == 2).then_some(()));
        device.ok(Command::OpenTimeline(room.clone()));
    }
    say(&mut friend, &room, "Meet at the beach?");
    let event = see(&mut main, &room, "Meet at the beach?").event.unwrap();
    let draft = TextDraft {
        room: room.clone(),
        text: "  draft marker 67e0f8\nAté amanhã 🌊".into(),
        reply_to: Some(event.clone()),
    };
    assert!(!format!("{draft:?}").contains("draft marker"));
    let none = Outcome::TextDrafts(vec![]);
    let saved = Outcome::TextDrafts(vec![draft.clone()]);
    main.ok(Command::SaveTextDraft(draft.clone()));
    assert_eq!(main.ok(Command::LoadTextDrafts), saved);
    assert_eq!(friend.ok(Command::LoadTextDrafts), none);
    let mut second = Device::start("composer-second", &data_dir("composer-second"));
    second.ok(Command::SignInWithPassword {
        server: server(),
        user: username.into(),
        password: Secret::new(PASSWORD),
    });
    assert_eq!(second.signed_in().user_id, account.user_id);
    second.online();
    second.wait("second device sees room", |s| s.room(&room).map(|_| ()));
    assert_eq!(second.ok(Command::LoadTextDrafts), none);
    assert!(friend.state.text(&room, &draft.text).is_none());
    main.assert_one_reply_each();
    drop(main);
    std::thread::sleep(std::time::Duration::from_secs(2));

    // Inspect only this fixture's newly created profile and its sidecar files.
    fn assert_no_plaintext(path: &std::path::Path) {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                assert_no_plaintext(&path);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                let marker = b"draft marker 67e0f8";
                assert!(!bytes.windows(marker.len()).any(|window| window == marker));
            }
        }
    }
    assert_no_plaintext(dir.path());
    let mut main = Device::start("composer-restored", &dir);
    assert_eq!(main.signed_in().user_id, account.user_id);
    assert_eq!(main.ok(Command::LoadTextDrafts), saved);
    main.online();
    main.ok(Command::OpenTimeline(room.clone()));
    main.ok(Command::SendText {
        room: room.clone(),
        text: "Tomorrow!".into(),
        mentions: Mentions::default(),
        reply_to: draft.reply_to.clone(),
    });
    let reply = see(&mut friend, &room, "Tomorrow!");
    assert_eq!(reply.reply_to.unwrap().event, event);
    let first = main.send(Command::SaveTextDraft(draft));
    let last =
        main.send(Command::SaveTextDraft(TextDraft { room: room.clone(), text: "".into(), reply_to: None }));
    main.result(first).unwrap();
    main.result(last).unwrap();
    assert_eq!(main.ok(Command::LoadTextDrafts), none);
    for device in [&mut main, &mut friend, &mut second] {
        device.assert_one_reply_each();
    }
}

#[test]
#[ignore = "requires infra/dev"]
fn personal_notes_reuse_one_encrypted_room_and_lock_if_someone_is_invited() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let username = format!("notes{tag}");
    let (mut main, account) = register("notes-main", &username);
    let open = Command::StartDirect(account.user_id.clone());
    let first = main.send(open.clone());
    let second = main.send(open.clone());
    let Outcome::Room(room) = main.result(first).unwrap() else { panic!("Expected a room") };
    assert_eq!(main.result(second).unwrap(), Outcome::Room(room.clone()));
    let mut laptop = Device::start("notes-laptop", &data_dir("notes-laptop"));
    laptop.ok(Command::SignInWithPassword {
        server: server(),
        user: username.clone().into(),
        password: Secret::new(PASSWORD),
    });
    assert_eq!(laptop.signed_in().user_id, account.user_id);
    laptop.online();
    for device in [&mut main, &mut laptop] {
        device.wait("personal notes", |s| {
            let r = s.room(&room)?;
            (matches!(r.kind, RoomKind::Notes { isolated: true })
                && r.member_count == 1
                && r.encryption == Encryption::Encrypted
                && r.access == Some(Access::InviteOnly)
                && r.history == Some(HistoryAccess::SinceJoined)
                && r.permissions.send
                && !r.permissions.invite
                && !r.permissions.join_call
                && !r.permissions.change_settings)
                .then_some(())
        });
        assert_eq!(device.room(open.clone()), room);
        device.ok(Command::OpenTimeline(room.clone()));
    }
    say(&mut main, &room, "private checklist");
    let note = see(&mut laptop, &room, "private checklist");
    assert!(note.mine);
    let (mut visitor, other) = register("notes-visitor", &format!("guest{tag}"));
    let forbidden = Command::Invite { room: room.clone(), users: vec![other.user_id.clone()] };
    assert_eq!(main.call(forbidden).unwrap_err().kind, FailureKind::PermissionDenied);
    let raw = support::Raw::login(&username);
    let stored = raw.get(&format!("/rooms/{}/event/{}", room.as_str(), note.event.unwrap().as_str()));
    assert_eq!(stored["type"], "m.room.encrypted");
    assert!(!stored.to_string().contains("private checklist"));
    // Another client of this user can bypass the UI's no-invite rule.
    support::request(
        "POST",
        &format!("/rooms/{}/invite", room.as_str()),
        &raw.token,
        &serde_json::json!({"user_id":other.user_id.as_str()}),
    );
    visitor.wait("a foreign invitation is never personal", |s| {
        let r = s.room(&room)?;
        (!r.kind.is_notes()).then_some(())
    });
    for device in [&mut main, &mut laptop] {
        device.wait("stop writing on an access change", |s| {
            let r = s.room(&room)?;
            (matches!(r.kind, RoomKind::Notes { isolated: false }) && !r.permissions.send).then_some(())
        });
        let blocked = Command::SendText {
            room: room.clone(),
            text: "blocked".into(),
            mentions: Mentions::default(),
            reply_to: None,
        };
        assert_eq!(device.call(blocked).unwrap_err().kind, FailureKind::PermissionDenied);
    }
    visitor.ok(Command::Join(room.clone()));
    visitor.wait("another person's room cannot become my notes", |s| {
        let r = s.room(&room)?;
        (r.membership == Membership::Joined && !r.kind.is_notes()).then_some(())
    });
    let separate = main.room(open);
    assert_ne!(separate, room);
    laptop.wait("a fresh personal room", |s| {
        matches!(s.room(&separate)?.kind, RoomKind::Notes { isolated: true }).then_some(())
    });
    for device in [&mut main, &mut laptop, &mut visitor] {
        device.assert_one_reply_each();
    }
}

#[test]
#[ignore = "requires infra/dev"]
fn chat_lists_cross_devices_without_affecting_other_tags_or_members() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let username = format!("lists{tag}");
    let (mut main, account) = register("lists-main", &username);
    let (mut friend, other) = register("lists-friend", &format!("other{tag}"));
    let dm = main.room(Command::StartDirect(other.user_id.clone()));
    let group =
        main.room(Command::CreateGroup { name: "Quintal".into(), avatar: None, invite: vec![other.user_id] });
    for id in [&dm, &group] {
        friend.wait("invitation", |s| s.room(id).map(|_| ()));
        friend.ok(Command::Join(id.clone()));
        main.wait("both joined", |s| (s.room(id)?.member_count == 2).then_some(()));
    }
    let family = ChatList::new("Família 🏠").unwrap();
    let weekend = ChatList::new("Sábado à noite").unwrap();
    let edit = |name: &ChatList, add, remove| Command::EditChatList { list: name.clone(), add, remove };
    assert!(main.call(edit(&family, vec![dm.clone()], vec![dm.clone()])).is_err());
    assert!(main.call(edit(&family, vec![dm.clone(), RoomId::new("invalid")], vec![])).is_err());
    main.ok(Command::SetFavourite { room: dm.clone(), favourite: true });
    main.ok(edit(&family, vec![dm.clone(), group.clone()], vec![]));
    main.ok(edit(&weekend, vec![dm.clone()], vec![]));
    main.wait("independent lists", |s| {
        let r = s.room(&dm)?;
        (r.lists.contains(&family) && r.lists.contains(&weekend) && r.favourite).then_some(())
    });
    let mut second = Device::start("lists-second", &data_dir("lists-second"));
    second.ok(Command::SignInWithPassword {
        server: server(),
        user: username.into(),
        password: Secret::new(PASSWORD),
    });
    assert_eq!(second.signed_in().user_id, account.user_id);
    second.online();
    second.wait("lists on second device", |s| {
        (s.room(&dm)?.lists.len() == 2 && s.room(&group)?.lists.contains(&family)).then_some(())
    });
    second.ok(edit(&family, vec![], vec![dm.clone(), group.clone()]));
    main.wait("only chosen tags removed", |s| {
        let r = s.room(&dm)?;
        (r.favourite
            && r.lists.as_ref() == std::slice::from_ref(&weekend)
            && s.room(&group)?.lists.is_empty())
        .then_some(())
    });
    for id in [&dm, &group] {
        assert!(friend.state.room(id).unwrap().lists.is_empty());
    }
    for device in [&mut main, &mut second, &mut friend] {
        device.assert_one_reply_each();
    }
}

#[test]
#[ignore = "requires infra/dev"]
fn nickname_is_visible_to_peers_but_does_not_replace_the_account_or_other_memberships() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let (mut host, _) = register("alias-host", &format!("host{tag}"));
    let (mut guest, account) = register("alias-guest", &format!("guest{tag}"));
    guest.ok(Command::SetDisplayName("Luísa Silva".into()));
    let mut create = |name: &str| {
        let room = host.room(Command::CreateGroup {
            name: name.into(),
            avatar: None,
            invite: vec![account.user_id.clone()],
        });
        guest.wait("invitation", |s| s.room(&room).map(|_| ()));
        guest.ok(Command::Join(room.clone()));
        guest.wait("own membership name", |s| {
            (s.room(&room)?.nickname.as_deref() == Some("Luísa Silva")).then_some(())
        });
        host.wait("group of two", |s| (s.room(&room)?.member_count == 2).then_some(()));
        room
    };
    let first = create("Weekend");
    let other = create("Family");
    host.ok(Command::WatchMembers(first.clone()));
    host.ok(Command::OpenTimeline(first.clone()));
    guest.ok(Command::OpenTimeline(first.clone()));
    guest
        .ok(Command::SetRoomNickname {
            room: first.clone(), name: RoomNickname::new("  Lua 🌙  ").unwrap()
        });
    guest.wait("room sync returns nickname", |s| {
        (s.room(&first)?.nickname.as_deref() == Some("Lua 🌙")).then_some(())
    });
    host.wait("nickname appears in the other account's member list", |s| {
        s.members
            .get(&first)?
            .iter()
            .find(|member| member.person.id == account.user_id && &*member.person.name == "Lua 🌙")
            .map(|_| ())
    });
    say(&mut guest, &first, "Warmup");
    let message = see(&mut host, &first, "Warmup");
    assert_eq!(&*message.sender.name, "Lua 🌙");
    assert_eq!(message.sender.id, account.user_id);
    assert_eq!(guest.state.room(&other).unwrap().nickname.as_deref(), Some("Luísa Silva"));
    assert_eq!(guest.signed_in().display_name.as_ref(), "Luísa Silva");
    guest.ok(Command::SetRoomNickname {
        room: first.clone(),
        name: RoomNickname::new("Luísa Silva").unwrap(),
    });
    host.wait("profile name restored by member", |s| {
        s.members
            .get(&first)?
            .iter()
            .find(|member| member.person.id == account.user_id && &*member.person.name == "Luísa Silva")
            .map(|_| ())
    });
    guest.assert_one_reply_each();
    host.assert_one_reply_each();
}
