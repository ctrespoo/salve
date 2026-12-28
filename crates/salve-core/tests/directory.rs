//! Discovery stays on the fixture homeserver. Neither listing nor knocking
//! grants access to the room's history.
#![cfg(windows)]

mod support;

use salve_api::*;
use serde_json::json;
use support::{Device, Raw, register, request};

fn lookup(user: &mut Device, name: &str) -> DirectoryPage {
    let Outcome::Directory(page) = user.ok(Command::BrowseDirectory { query: name.into(), from: None })
    else {
        panic!("expected room directory")
    };
    page
}

fn admin(device: &mut Device, id: &RoomId, change: DirectoryChange) -> RoomDirectory {
    let Outcome::RoomDirectory(page) = device.ok(Command::ManageDirectory { room: id.clone(), change })
    else {
        panic!("expected room directory settings")
    };
    page
}

#[test]
#[ignore = "requires infra/dev"]
fn discover_request_cancel_decline_approve_and_join() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let username = format!("host{tag}");
    let (mut host, _) = register("host", &username);
    let (mut guest, account) = register("guest", &format!("guest{tag}"));
    let raw = Raw::login(&username);
    let name = format!("Quintal {tag}");
    let response = request(
        "POST",
        "/createRoom",
        &raw.token,
        &json!({
            "preset":"public_chat", "room_alias_name":format!("garden{tag}"), "room_version":"10",
            "name":name, "topic":"A garden for the neighbourhood"
        }),
    );
    let room = RoomId::new(response["room_id"].as_str().expect("public test room"));
    host.wait("room visible", |s| s.room(&room).map(|_| ()));
    use DirectoryChange::*;
    let details = admin(&mut host, &room, Inspect);
    assert!(!details.listed);
    let server = details.server;
    let local: std::sync::Arc<str> = format!("garden{tag}a").into();
    let address: std::sync::Arc<str> = format!("#{local}:{server}").into();
    let cmd = |change| Command::ManageDirectory { room: room.clone(), change };
    assert_eq!(host.call(cmd(AddAlias("bad:server".into()))).unwrap_err().kind, FailureKind::InvalidAlias);
    assert_eq!(
        host.call(cmd(RemoveAlias("#a:example.org".into()))).unwrap_err().kind,
        FailureKind::InvalidAlias
    );
    let details = admin(&mut host, &room, AddAlias(local.clone()));
    assert!(!details.listed);
    assert!(details.aliases.unwrap().iter().any(|a| a.address == address));
    assert_eq!(host.call(cmd(AddAlias(local))).unwrap_err().kind, FailureKind::AliasTaken);
    assert_eq!(host.ok(cmd(CopyAlias(address.clone()))), Outcome::Link(address.clone()));
    let primary = |primary| SetPrimary { address: address.clone(), primary };
    assert_eq!(admin(&mut host, &room, primary(true)).primary.as_ref(), Some(&address));
    assert_eq!(host.call(cmd(RemoveAlias(address.clone()))).unwrap_err().kind, FailureKind::InvalidAlias);
    assert!(admin(&mut host, &room, primary(false)).primary.is_none());
    let details = admin(&mut host, &room, RemoveAlias(address.clone()));
    assert!(!details.aliases.unwrap().iter().any(|a| a.address == address));
    assert_eq!(host.call(cmd(CopyAlias(address))).unwrap_err().kind, FailureKind::NotFound);
    assert!(admin(&mut host, &room, SetListed(true)).listed);
    let state = request("GET", &format!("/directory/list/room/{room}"), &raw.token, &json!(null));
    assert_eq!(state["visibility"], "public");
    // Directory statistics are indexed asynchronously on Synapse.
    let mut listing = lookup(&mut guest, &name);
    for _ in 0..20 {
        if !listing.items.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        listing = lookup(&mut guest, &name);
    }
    assert_eq!(listing.items.len(), 1);
    let entry = &listing.items[0];
    assert_eq!(entry.id, room);
    assert_eq!(&*entry.name, name);
    assert_eq!(entry.action, DirectoryAction::Join);
    assert!(entry.members > 0 && !entry.space);
    assert!(guest.state.room(&room).is_none());
    assert_eq!(lookup(&mut host, &name).items[0].action, DirectoryAction::Open);
    host.ok(Command::UpdateRoom {
        room: room.clone(),
        name: None,
        topic: None,
        access: Some(Access::Request),
    });
    host.wait("knocks enabled", |s| (s.room(&room)?.access == Some(Access::Request)).then_some(()));
    host.ok(Command::WatchMembers(room.clone()));
    let request_invite = |requested| Command::SetInviteRequest { room: room.clone(), requested };
    let respond =
        |accept| Command::RespondToRequest { room: room.clone(), user: account.user_id.clone(), accept };
    let member = |s: &support::State| {
        s.members.get(&room)?.iter().find(|m| m.person.id == account.user_id).map(|m| m.state)
    };
    for _ in 0..20 {
        if lookup(&mut guest, &name).items.first().is_some_and(|v| v.action == DirectoryAction::RequestInvite)
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    assert_eq!(lookup(&mut guest, &name).items[0].action, DirectoryAction::RequestInvite);
    guest.ok(request_invite(true));
    host.wait("incoming request", |s| (member(s) == Some(MemberState::Requesting)).then_some(()));
    assert_eq!(lookup(&mut guest, &name).items[0].action, DirectoryAction::Requested);
    guest.ok(request_invite(false));
    host.wait("withdrawn", |s| member(s).is_none().then_some(()));
    guest.ok(request_invite(true));
    host.wait("request once more", |s| (member(s) == Some(MemberState::Requesting)).then_some(()));
    host.ok(respond(false));
    host.wait("declined", |s| member(s).is_none().then_some(()));
    assert!(guest.state.room(&room).is_none());
    guest.ok(request_invite(true));
    host.wait("ready to invite", |s| (member(s) == Some(MemberState::Requesting)).then_some(()));
    host.ok(respond(true));
    guest.wait("approved", |s| matches!(s.room(&room)?.membership, Membership::Invited { .. }).then_some(()));
    guest.ok(Command::Join(room.clone()));
    host.wait("joined", |s| (member(s) == Some(MemberState::Joined)).then_some(()));
    guest.wait("membership synced", |s| (s.room(&room)?.membership == Membership::Joined).then_some(()));
    assert_eq!(guest.call(request_invite(false)).unwrap_err().kind, FailureKind::NotFound);
    assert_eq!(host.call(respond(false)).unwrap_err().kind, FailureKind::NotFound);
    assert_eq!(lookup(&mut guest, &name).items[0].action, DirectoryAction::Open);
    assert_eq!(guest.call(cmd(SetListed(false))).unwrap_err().kind, FailureKind::PermissionDenied);
    assert!(admin(&mut host, &room, Inspect).listed);
    assert!(!admin(&mut host, &room, SetListed(false)).listed);
    assert_eq!(host.state.room(&room).unwrap().access, Some(Access::Request));
    host.ok(Command::UpdateRoom {
        room: room.clone(),
        name: None,
        topic: None,
        access: Some(Access::InviteOnly),
    });
    assert_eq!(host.call(cmd(SetListed(true))).unwrap_err().kind, FailureKind::PermissionDenied);
    assert_eq!(
        host.call(cmd(AddAlias("gardenprivate".into()))).unwrap_err().kind,
        FailureKind::PermissionDenied
    );
    host.assert_one_reply_each();
    guest.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn space_members_may_request_a_channel_but_never_auto_join_it() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let (mut owner, _) = register("owner", &format!("owns{tag}"));
    let (mut user, visitor) = register("member", &format!("member{tag}"));
    let space =
        owner.room(Command::CreateCommunity { name: "Corrida".into(), avatar: None, default_channels: None });
    owner.wait("space created", |s| s.community(&space).map(|_| ()));
    let channel = |name: &str, access| Command::CreateChannel {
        community: space.clone(),
        category: None,
        name: name.into(),
        kind: ChannelKind::Text,
        access,
    };
    let joined = owner.room(channel("geral", Access::Community));
    let room = owner.room(channel("treinos", Access::Request));
    owner.wait("private channel ready", |s| {
        let r = s.room(&room)?;
        (r.encryption == Encryption::Encrypted && r.access == Some(Access::Request)).then_some(())
    });
    owner.ok(Command::Invite { room: space.clone(), users: vec![visitor.user_id.clone()] });
    user.wait("invited to space", |s| s.community(&space).map(|_| ()));
    user.ok(Command::Join(space.clone()));
    user.wait("general channel autojoined", |s| {
        (s.room(&joined)?.membership == Membership::Joined).then_some(())
    });
    let channel_access = |s: &support::State| s.channel(&space, "treinos").map(|c| c.access);
    user.wait("requestable channel", |s| {
        (channel_access(s) == Some(ChannelAccess::CanRequest)).then_some(())
    });
    assert!(user.state.room(&room).is_none());
    user.ok(Command::SetInviteRequest { room: room.clone(), requested: true });
    user.wait("channel awaiting approval", |s| {
        (channel_access(s) == Some(ChannelAccess::Requested)).then_some(())
    });
    assert!(user.state.room(&room).is_none());
    owner.ok(Command::RespondToRequest { room: room.clone(), user: visitor.user_id, accept: true });
    user.wait("invited to private channel", |s| {
        (channel_access(s) == Some(ChannelAccess::CanJoin)).then_some(())
    });
    user.ok(Command::Join(room.clone()));
    user.wait("channel accepted", |s| (channel_access(s) == Some(ChannelAccess::Joined)).then_some(()));
    owner.assert_one_reply_each();
    user.assert_one_reply_each();
}
