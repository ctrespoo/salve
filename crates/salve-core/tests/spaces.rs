//! Matrix Space edits on an isolated homeserver.
#![cfg(windows)]
mod support;
use salve_api::*;
use serde_json::{Value, json};
use support::{Device, Raw, register, request, say, see, sign_in};

fn category(owner: &mut Device, space: &RoomId, name: &str) -> RoomId {
    owner.room(Command::CreateCategory { community: space.clone(), name: name.into() })
}

fn channel(space: &RoomId, category: Option<&RoomId>, name: &str) -> Command {
    Command::CreateChannel {
        community: space.clone(),
        category: category.cloned(),
        name: name.into(),
        kind: ChannelKind::Announcements,
        access: Access::InviteOnly,
    }
}

fn in_category(device: &mut Device, space: &RoomId, category: Option<&RoomId>, ids: &[&RoomId]) {
    device.wait("current Space hierarchy", |s| {
        let item = s.community(space)?.categories.iter().find(|item| item.id.as_ref() == category)?;
        item.channels.iter().map(|c| &c.id).eq(ids.iter().copied()).then_some(())
    });
}

fn order(space: &RoomId, category: Option<&RoomId>, a: &RoomId, b: &RoomId) -> Command {
    Command::OrganizeSpace {
        community: space.clone(),
        change: SpaceChange::PlaceBefore {
            category: category.cloned(),
            later: b.clone(),
            earlier: a.clone(),
        },
    }
}

fn relocate(space: &RoomId, id: &RoomId, from: Option<&RoomId>, to: Option<&RoomId>) -> Command {
    Command::OrganizeSpace {
        community: space.clone(),
        change: SpaceChange::MoveChannel { channel: id.clone(), from: from.cloned(), to: to.cloned() },
    }
}

fn link(parent: &RoomId, kind: &str, child: &RoomId) -> String {
    format!("/rooms/{}/state/m.space.{kind}/{}", parent.as_str(), child.as_str())
}

fn state_of(raw: &Raw, room: &RoomId, key: &str) -> Value {
    raw.get(&format!("/rooms/{}/state/{key}", room.as_str()))
}

/// The guest joins through an invitation, which also opens the community's channels to it.
fn enter(owner: &mut Device, guest: &mut Device, account: &Account, space: &RoomId) {
    owner.ok(Command::Invite { room: space.clone(), users: vec![account.user_id.clone()] });
    guest.wait("invitation", |s| s.community(space).map(|_| ()));
    guest.ok(Command::Join(space.clone()));
    guest.wait("joined", |s| (s.community(space)?.membership == Membership::Joined).then_some(()));
}

fn promote(owner: &mut Device, admin: &mut Device, account: &Account, space: &RoomId) {
    let user = account.user_id.clone();
    owner.ok(Command::SetRole { room: space.clone(), user, role: Role::Admin });
    admin.wait("admin role", |s| s.community(space)?.permissions.manage_channels.then_some(()));
}

#[test]
#[ignore = "requires infra/dev"]
fn a_promoted_admin_creates_rooms_that_keep_the_creator_and_protected_levels() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let (owner_name, admin_name) = (format!("founder{tag}"), format!("deputy{tag}"));
    let (mut owner, founder) = register("founder", &owner_name);
    let (mut admin, deputy) = register("deputy", &admin_name);
    let space =
        owner.room(Command::CreateCommunity { name: "Club".into(), avatar: None, default_channels: None });
    enter(&mut owner, &mut admin, &deputy, &space);
    promote(&mut owner, &mut admin, &deputy, &space);

    let news = category(&mut admin, &space, "News");
    admin.wait("new category", |s| {
        let categories = &s.community(&space)?.categories;
        categories.iter().any(|item| item.id.as_ref() == Some(&news)).then_some(())
    });
    let chat = admin.room(Command::CreateChannel {
        community: space.clone(),
        category: Some(news.clone()),
        name: "chat".into(),
        kind: ChannelKind::Text,
        access: Access::Community,
    });

    let raw = Raw::login(&admin_name);
    let founder_id = founder.user_id.as_str();
    for room in [&news, &chat] {
        assert_eq!(state_of(&raw, room, "m.room.create")["room_version"], "12");
        assert_eq!(state_of(&raw, room, "m.room.power_levels")["users"][founder_id], 100);
    }
    let levels = state_of(&raw, &chat, "m.room.power_levels");
    for kind in ["power_levels", "history_visibility", "encryption", "server_acl"] {
        assert_eq!(levels["events"][format!("m.room.{kind}")], 100, "{kind}");
    }
    assert!(levels["events"]["m.room.tombstone"].as_i64() > Some(100), "{levels}");

    // The community creator is an ordinary admin here and cannot replace the channel.
    let founder = Raw::login(&owner_name);
    request("POST", &format!("/join/{}", chat.as_str()), &founder.token, &json!({}));
    assert_eq!(state_of(&founder, &chat, &format!("m.room.member/{founder_id}"))["membership"], "join");
    let tombstone = format!("/rooms/{}/state/m.room.tombstone", chat.as_str());
    let content = json!({ "body": "moved", "replacement_room": news.as_str() });
    assert_eq!(request("PUT", &tombstone, &founder.token, &content)["errcode"], "M_FORBIDDEN");
    admin.assert_one_reply_each();
    owner.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn community_removal_reaches_channels_the_admin_never_opened() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let (owner_name, admin_name) = (format!("keeper{tag}"), format!("warden{tag}"));
    let (mut owner, _) = register("keeper", &owner_name);
    let (mut admin, deputy) = register("warden", &admin_name);
    let (mut first, kicked) = register("first", &format!("kicked{tag}"));
    let (mut second, banned) = register("second", &format!("banned{tag}"));
    let space =
        owner.room(Command::CreateCommunity { name: "Club".into(), avatar: None, default_channels: None });
    enter(&mut owner, &mut admin, &deputy, &space);
    promote(&mut owner, &mut admin, &deputy, &space);
    let chat = owner.room(Command::CreateChannel {
        community: space.clone(),
        category: None,
        name: "chat".into(),
        kind: ChannelKind::Text,
        access: Access::Community,
    });
    admin.ok(Command::Join(chat.clone()));
    enter(&mut owner, &mut first, &kicked, &space);
    enter(&mut owner, &mut second, &banned, &space);

    let mut raw = Raw::login(&owner_name);
    let member = |raw: &Raw, user: &UserId| {
        state_of(raw, &chat, &format!("m.room.member/{}", user.as_str()))["membership"].clone()
    };
    assert_eq!(member(&raw, &kicked.user_id), "join");
    assert_eq!(member(&raw, &banned.user_id), "join");
    // Lazy loading gives a new client the members behind recent messages. Leave only the owner's.
    raw.text(&chat, "latest");

    drop(admin);
    let (mut admin, _) = sign_in("warden-second", &admin_name);
    admin.wait("community and its channel", |s| {
        let community = s.community(&space)?;
        (community.permissions.kick && community.has_channel(&chat) && s.room(&chat).is_some()).then_some(())
    });
    admin.ok(Command::Kick { room: space.clone(), user: kicked.user_id.clone(), reason: None });
    admin.ok(Command::Ban { room: space.clone(), user: banned.user_id.clone(), reason: None });
    assert_eq!(member(&raw, &kicked.user_id), "leave");
    assert_eq!(member(&raw, &banned.user_id), "ban");
    admin.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn reorganize_existing_channels_without_changing_access_or_losing_messages() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let name = format!("sort{tag}");
    let (mut owner, _) = register("organizer", &name);
    let raw = Raw::login(&name);
    let space =
        owner.room(Command::CreateCommunity { name: "Club".into(), avatar: None, default_channels: None });
    let first = category(&mut owner, &space, "News");
    let second = category(&mut owner, &space, "Visitors");
    let a = owner.room(channel(&space, Some(&first), "updates"));
    let b = owner.room(channel(&space, Some(&first), "news"));
    let c = owner.room(channel(&space, Some(&first), "bulletins"));
    in_category(&mut owner, &space, Some(&first), &[&a, &b, &c]);

    let path = link(&first, "child", &c);
    let mut original = raw.get(&path);
    assert_eq!(original["chat.salve.announcements"], true);
    original["suggested"] = true.into();
    original["org.example.feature"] = json!({"index": 7});
    assert!(request("PUT", &path, &raw.token, &original)["event_id"].is_string());
    let move_up = order(&space, Some(&first), &b, &c);
    owner.ok(move_up.clone());
    in_category(&mut owner, &space, Some(&first), &[&a, &c, &b]);
    assert_eq!(owner.call(move_up).unwrap_err().kind, FailureKind::SpaceChanged);
    let ordered = raw.get(&path);
    assert_ne!(ordered["order"], original["order"]);
    original["order"] = ordered["order"].clone();
    assert_eq!(ordered, original, "only the order key should change");

    owner.ok(order(&space, None, &first, &second));
    owner.wait("second category first", |s| {
        (s.community(&space)?.categories.first()?.id.as_ref() == Some(&second)).then_some(())
    });
    owner.ok(Command::OpenTimeline(c.clone()));
    say(&mut owner, &c, "persist across a move");
    let original_id = see(&mut owner, &c, "persist across a move").event;
    let room_state = |key: &str| raw.get(&format!("/rooms/{}/state/{key}", c.as_str()));
    let state = || {
        ["m.room.join_rules", "m.room.power_levels", "m.room.encryption", "m.room.history_visibility"]
            .map(room_state)
    };
    let before = state();
    assert_eq!(before[0]["join_rule"], "invite");
    assert_eq!(before[2]["algorithm"], "m.megolm.v1.aes-sha2");
    let change = relocate(&space, &c, Some(&first), Some(&second));
    owner.ok(change.clone());
    in_category(&mut owner, &space, Some(&first), &[&a, &b]);
    in_category(&mut owner, &space, Some(&second), &[&c]);
    assert_eq!(owner.call(change).unwrap_err().kind, FailureKind::SpaceChanged);
    assert_eq!(raw.get(&path), json!({}));
    assert_eq!(raw.get(&link(&second, "child", &c)), ordered);
    assert_eq!(raw.get(&link(&c, "parent", &first)), json!({}));
    assert_eq!(raw.get(&link(&c, "parent", &second))["canonical"], true);
    assert_eq!(state(), before);

    // Simulate a connection loss after inserting the new destination.
    let copied = link(&space, "child", &c);
    assert!(request("PUT", &copied, &raw.token, &ordered)["event_id"].is_string());
    owner.ok(relocate(&space, &c, Some(&second), None));
    in_category(&mut owner, &space, None, &[&c]);
    in_category(&mut owner, &space, Some(&second), &[]);
    assert_eq!(raw.get(&copied), ordered);
    assert_eq!(raw.get(&link(&c, "parent", &space))["canonical"], true);
    assert_eq!(state(), before);
    owner.ok(Command::CloseTimeline(c.clone()));
    owner.ok(Command::OpenTimeline(c.clone()));
    assert_eq!(see(&mut owner, &c, "persist across a move").event, original_id);
    owner.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn reject_foreign_categories_and_unauthorized_edits() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let (mut owner, _) = register("owner", &format!("edit{tag}"));
    let (mut guest, visitor) = register("guest", &format!("visitor{tag}"));
    let space =
        |name: &str| Command::CreateCommunity { name: name.into(), avatar: None, default_channels: None };
    let club = owner.room(space("Club"));
    let outside = owner.room(space("Another community"));
    let foreign = category(&mut owner, &outside, "Foreign");
    let local = category(&mut owner, &club, "Local");
    let id = owner.room(channel(&club, None, "notices"));
    assert_eq!(
        owner.call(channel(&club, Some(&foreign), "wrong")).unwrap_err().kind,
        FailureKind::SpaceChanged
    );
    assert_eq!(
        owner.call(relocate(&club, &id, None, Some(&foreign))).unwrap_err().kind,
        FailureKind::SpaceChanged
    );
    assert!(owner.call(relocate(&club, &local, None, Some(&local))).is_err());
    owner.ok(Command::Invite { room: club.clone(), users: vec![visitor.user_id] });
    guest.wait("invitation", |s| s.community(&club).map(|_| ()));
    guest.ok(Command::Join(club.clone()));
    guest.wait("joined", |s| (s.community(&club)?.membership == Membership::Joined).then_some(()));
    assert_eq!(
        guest.call(relocate(&club, &id, None, Some(&local))).unwrap_err().kind,
        FailureKind::PermissionDenied
    );
    assert_eq!(guest.call(channel(&club, None, "denied")).unwrap_err().kind, FailureKind::PermissionDenied);
    in_category(&mut owner, &club, None, &[&id]);
    in_category(&mut owner, &club, Some(&local), &[]);
    in_category(&mut owner, &outside, Some(&foreign), &[]);
    guest.assert_one_reply_each();
    owner.assert_one_reply_each();
}
