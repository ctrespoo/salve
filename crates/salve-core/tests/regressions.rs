//! Regressions found during manual testing. Set `SALVE_E2E=localhost:18008`.
#![cfg(windows)]
#![allow(dead_code)]

#[path = "support/proxy.rs"]
mod proxy;
mod support;

use proxy::Proxy;
use salve_api::*;
use serde_json::{Value, json};
use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};
use support::{
    Device, Raw, channel_names, data_dir, now_ms, png, register, register_on, request, say, see, server,
    sign_in, step,
};

/// Use unique names on each run because the shared Synapse instance retains state.
fn unique(name: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let tag = std::time::UNIX_EPOCH.elapsed().expect("clock").as_secs() % 10_000_000;
    format!("{name}{tag}x{}", NEXT.fetch_add(1, Ordering::SeqCst))
}

fn community(name: &str, with_default_channels: bool) -> Command {
    Command::CreateCommunity {
        name: name.into(),
        avatar: None,
        default_channels: with_default_channels.then(Default::default),
    }
}

fn pause(seconds: u64) {
    std::thread::sleep(Duration::from_secs(seconds));
}

#[test]
#[ignore = "requires infra/dev"]
fn community_with_default_channels() {
    let name = unique("owner");
    let (mut ana, _) = register("ana", &name);

    step("community with initial channels");
    let command = community("Club", true);
    let club = ana.room(command);
    ana.wait("three channels", |state| {
        let community = state.community(&club)?;
        let channels: usize = community.categories.iter().map(|c| c.channels.len()).sum();
        (channels == 3).then_some(())
    });
    ana.wait("channel rooms", |state| (state.rooms.len() == 3).then_some(()));
    pause(2);
    ana.wait("nothing", |_| Some(()));
    let rooms: Vec<_> =
        ana.state.rooms.iter().map(|room| (room.name.to_string(), room.kind.clone())).collect();
    assert_eq!(rooms.len(), 3, "unexpected room in {rooms:?}");
    let raw = Raw::login(&name);
    assert_eq!(raw.get("/joined_rooms")["joined_rooms"].as_array().map(Vec::len), Some(4));
}

#[test]
#[ignore = "requires infra/dev"]
fn a_channel_that_fails_is_reported_and_leaves_no_nameless_room() {
    let name = unique("failure");
    let proxy = Proxy::start(server().to_string());
    let (mut ana, _) = register_on(proxy.address.as_str().into(), "ana", &name, &data_dir("ana"));

    let command = community("Midway", true);
    proxy.fail(r#""name":"announcements""#, 403);
    let outcome = ana.ok(command);
    let Outcome::Community { id: club, missing } = outcome else { panic!("{outcome:?}") };
    assert_eq!(missing.iter().map(|name| &**name).collect::<Vec<_>>(), ["announcements"]);
    pause(3);
    ana.wait("nothing", |_| Some(()));
    assert_eq!(channel_names(&ana, &club).len(), 2);
    assert!(ana.state.rooms.iter().all(|room| !room.name.is_empty()), "{:?}", ana.state.rooms);
    let raw = Raw::login(&name);
    assert_eq!(raw.get("/joined_rooms")["joined_rooms"].as_array().map(Vec::len), Some(3));
}

#[test]
#[ignore = "requires infra/dev"]
fn who_accepts_sees_the_members_and_the_channel_names() {
    let (ana_name, rui_name) = (unique("ana"), unique("rui"));
    let (mut ana, ana_account) = register("ana", &ana_name);
    let (mut rui, rui_account) = register("rui", &rui_name);
    let both = [ana_account.user_id, rui_account.user_id.clone()];

    step("group");
    let group = ana.room(Command::CreateGroup {
        name: "Pedal".into(),
        avatar: None,
        invite: vec![rui_account.user_id.clone()],
    });
    rui.wait("invitation", |state| state.room(&group).map(|_| ()));
    // Refresh the list opened during the invitation after the user accepts.
    rui.ok(Command::WatchMembers(group.clone()));
    rui.ok(Command::UnwatchMembers(group.clone()));
    rui.ok(Command::Join(group.clone()));
    rui.ok(Command::OpenTimeline(group.clone()));
    rui.ok(Command::WatchMembers(group.clone()));
    pause(5);
    rui.wait("members", |state| state.members.contains_key(&group).then_some(()));
    let listed: Vec<_> = rui.state.members[&group].iter().map(|m| (m.person.id.clone(), m.state)).collect();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(both.iter().all(|id| listed.contains(&(id.clone(), MemberState::Joined))), "{listed:?}");

    step("community");
    let command = community("District", true);
    let club = ana.room(command);
    ana.wait("channels", |state| (state.rooms.len() == 4).then_some(()));
    ana.ok(Command::Invite { room: club.clone(), users: vec![rui_account.user_id] });
    rui.wait("invitation", |state| state.community(&club).map(|_| ()));
    rui.ok(Command::Join(club.clone()));
    rui.wait("channels listed", |state| (state.rooms.len() == 4).then_some(()));
    let check = |device: &Device| {
        let names = channel_names(device, &club);
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(names.iter().all(|name| !name.is_empty()), "{names:?}");
        let rooms: Vec<_> = device.state.rooms.iter().map(|r| (r.name.clone(), r.kind.clone())).collect();
        assert!(rooms.iter().all(|(name, _)| !name.is_empty() && &**name != "Empty Room"), "{rooms:?}");
    };
    check(&rui);
    pause(5);
    rui.wait("nothing", |_| Some(()));
    check(&rui);
}

fn complete(device: &mut Device, room: &RoomId, what: &str) {
    device.ok(Command::OpenTimeline(room.clone()));
    pause(2);
    device.wait("timeline", |state| state.timelines.get(room).map(|_| ()));
    if device.state.timelines[room].history != History::Complete {
        device.ok(Command::LoadOlder(room.clone()));
    }
    device.wait(&format!("beginning of {what}"), |state| {
        (state.timelines[room].history == History::Complete).then_some(())
    });
}

#[test]
#[ignore = "requires infra/dev"]
fn short_conversations_reach_their_start() {
    let (ana_name, rui_name) = (unique("ana"), unique("rui"));
    let (mut ana, _) = register("ana", &ana_name);
    let (mut rui, rui_account) = register("rui", &rui_name);

    step("new group");
    let group = ana.room(Command::CreateGroup { name: "New".into(), avatar: None, invite: vec![] });
    complete(&mut ana, &group, "new group");

    step("short direct chat");
    let direct = ana.room(Command::StartDirect(rui_account.user_id));
    rui.wait("invitation", |state| state.room(&direct).map(|_| ()));
    rui.ok(Command::Join(direct.clone()));
    ana.ok(Command::OpenTimeline(direct.clone()));
    for text in ["one", "two", "three"] {
        say(&mut ana, &direct, text);
    }
    see(&mut ana, &direct, "three");
    complete(&mut ana, &direct, "chat");
    complete(&mut rui, &direct, "new member's chat");

    step("new channel");
    let command = community("Praça", true);
    let club = ana.room(command);
    let general = ana.wait("channel", |state| state.channel(&club, "general").map(|c| c.id.clone()));
    complete(&mut ana, &general, "new channel");

    step("long history loads page by page to the beginning");
    let mut raw = Raw::login(&ana_name);
    let long = raw.create_room(&json!({ "name": "Long" }));
    for number in 0..120 {
        raw.text(&long, &format!("m{number}"));
    }
    let (mut late, _) = sign_in("late", &ana_name);
    late.wait("room", |state| state.room(&long).map(|_| ()));
    late.ok(Command::OpenTimeline(long.clone()));
    pause(3);
    for _ in 0..8 {
        late.wait("timeline", |state| state.timelines.get(&long).map(|_| ()));
        if late.state.timelines[&long].history == History::Complete {
            break;
        }
        let before = late.state.messages(&long).count();
        late.ok(Command::LoadOlder(long.clone()));
        late.wait("older messages or the beginning", |state| {
            let grew = state.messages(&long).count() > before;
            (grew || state.timelines[&long].history == History::Complete).then_some(())
        });
    }
    late.wait("start of history", |state| {
        (state.timelines[&long].history == History::Complete && state.messages(&long).count() == 120)
            .then_some(())
    });
}

#[test]
#[ignore = "requires infra/dev"]
fn the_list_orders_by_activity_and_shows_previews() {
    let ana_name = unique("ana");
    let (mut ana, _) = register("ana", &ana_name);
    let mut raw = Raw::login(&ana_name);
    let token = raw.token.clone();
    let create = |name: &str| {
        let response = request("POST", "/createRoom", &token, &json!({ "name": name }));
        RoomId::new(response["room_id"].as_str().expect("room"))
    };

    step("long conversation ending with events without previews");
    let busy = create("Six o'clock café");
    for number in 0..60 {
        raw.text(&busy, &format!("m{number}"));
    }
    for number in 0..25 {
        let path = format!("/rooms/{}/state/m.room.topic", busy.as_str());
        request("PUT", &path, &raw.token, &json!({ "topic": format!("topic {number}") }));
    }

    step("a new group appears first with its creation time");
    pause(1);
    let before = now_ms() - 30_000;
    let group =
        ana.room(Command::CreateGroup { name: "Pedal".into(), avatar: Some(png(32, 32)), invite: vec![] });
    let ordered = |state: &support::State| {
        let room = state.room(&group)?;
        room.avatar.as_ref()?;
        (state.rooms.first()?.id == group && room.active_ms >= before).then_some(())
    };
    ana.wait("group with photo at the top", ordered);

    step("first login on a different device");
    let (mut late, _) = sign_in("late", &ana_name);
    late.wait("group at the top and preview in the other chat", |state| {
        ordered(state)?;
        let preview = state.room(&busy)?.latest.as_ref()?;
        (preview.content == PreviewContent::Text("m59".into())).then_some(())
    });
}

#[test]
#[ignore = "requires infra/dev"]
fn formatted_messages_arrive_as_markdown() {
    let (ana_name, rui_name) = (unique("ana"), unique("rui"));
    let (mut ana, ana_account) = register("ana", &ana_name);
    ana.ok(Command::SetDisplayName("Ana Lima".into()));
    let (mut rui, rui_account) = register("rui", &rui_name);
    let group = ana.room(Command::CreateGroup {
        name: "Photos".into(),
        avatar: None,
        invite: vec![rui_account.user_id],
    });
    rui.wait("invitation", |state| state.room(&group).map(|_| ()));
    rui.ok(Command::Join(group.clone()));
    rui.ok(Command::OpenTimeline(group.clone()));
    ana.ok(Command::OpenTimeline(group.clone()));

    step("Salve preserves its own outgoing text");
    let typed = "**bold** and 2 * 3\n\n- one\n- two";
    say(&mut ana, &group, typed);
    see(&mut rui, &group, typed);

    step("Bridged HTML");
    // The server accepts plaintext events in encrypted rooms. Check how the client handles one.
    let mut raw = Raw::login(&ana_name);
    let user = ana_account.user_id.as_str();
    let html = format!(
        "<mx-reply><blockquote>quoted</blockquote></mx-reply><p>List 🎉</p><ul><li>crème</li><li>café</li></ul>\
         <pre><code>let a = 1;\n</code></pre><blockquote><p>she said</p></blockquote>\
         <p><a href=\"https://matrix.to/#/{user}\">{user}</a> ok</p>"
    );
    raw.message(
        &group,
        json!({
            "msgtype": "m.text", "body": format!("List {user}"),
            "format": "org.matrix.custom.html", "formatted_body": html,
            "m.mentions": { "user_ids": [user] },
        }),
    );
    let markdown = "List 🎉\n\n- crème\n- café\n\n```\nlet a = 1;\n```\n\n> she said\n\n@Ana Lima ok";
    let message = see(&mut rui, &group, markdown);
    assert_eq!(&*message.mentions[0].name, "Ana Lima");
    rui.wait("preview without markup", |state| {
        let preview = state.room(&group)?.latest.as_ref()?;
        let PreviewContent::Text(text) = &preview.content else { return None };
        (text.contains("List 🎉")
            && text.contains("• crème")
            && text.contains("@Ana Lima")
            && !text.contains('`'))
        .then_some(())
    });
}

/// Reproduce a ring from Salve or Element Call with membership and both notification formats.
struct Ringer {
    raw: Raw,
    room: RoomId,
    sent: u32,
}

impl Ringer {
    fn send(&mut self, kind: &str, content: &Value) -> String {
        self.sent += 1;
        let path = format!("/rooms/{}/send/{kind}/{}{}", self.room.as_str(), now_ms(), self.sent);
        request("PUT", &path, &self.raw.token, content)["event_id"].as_str().expect("event").to_owned()
    }

    fn member(raw: &Raw, room: &RoomId, joined: bool) -> String {
        let key = format!("_{}_TEST_m.call", raw.user);
        let path = format!("/rooms/{}/state/org.matrix.msc3401.call.member/{key}", room.as_str());
        let content = if joined {
            json!({ "application": "m.call", "call_id": "", "device_id": "TEST", "expires": 60_000,
                    "focus_active": { "type": "livekit", "focus_selection": "multi_sfu" },
                    "foci_preferred": [] })
        } else {
            json!({})
        };
        request("PUT", &path, &raw.token, &content)["event_id"].as_str().expect("state").to_owned()
    }

    fn ring(&mut self, lifetime: u64) -> String {
        let membership = Self::member(&self.raw, &self.room, true);
        let notification = self.send(
            "org.matrix.msc4075.rtc.notification",
            &json!({ "notification_type": "ring", "sender_ts": now_ms(), "lifetime": lifetime,
                     "m.mentions": { "room": true }, "m.call.intent": "audio",
                     "m.relates_to": { "rel_type": "m.reference", "event_id": membership } }),
        );
        self.send(
            "org.matrix.msc4075.call.notify",
            &json!({ "application": "m.call", "call_id": "", "notify_type": "ring",
                     "m.mentions": { "room": true } }),
        );
        notification
    }

    fn hang_up(&self) {
        Self::member(&self.raw, &self.room, false);
    }
}

fn expect_calls(device: &mut Device, room: &RoomId, expected: &[CallOutcome]) {
    device.wait(&format!("calls {expected:?}"), |state| {
        let items = state.timelines.get(room)?.items.iter();
        let found: Vec<CallOutcome> = items
            .filter_map(|item| match item {
                TimelineItem::Notice { notice: Notice::Call(outcome), .. } => Some(*outcome),
                _ => None,
            })
            .collect();
        (found == expected).then_some(())
    });
}

#[test]
#[ignore = "requires infra/dev"]
fn unanswered_calls_are_missed_or_declined() {
    use CallOutcome::{Declined, Missed, Started};
    let (ana_name, rui_name) = (unique("ana"), unique("rui"));
    let (mut rui, rui_account) = register("rui", &rui_name);
    let (_ana, _) = register("ana", &ana_name);
    let raw = Raw::login(&ana_name);
    let room = raw.create_room(
        &json!({ "name": "Rings", "preset": "trusted_private_chat", "invite": [rui_account.user_id.as_str()] }),
    );
    rui.wait("invitation", |state| state.room(&room).map(|_| ()));
    rui.ok(Command::Join(room.clone()));
    let rui_raw = Raw::login(&rui_name);
    let mut ana = Ringer { raw, room: room.clone(), sent: 0 };

    step("unanswered call with the chat closed");
    ana.ring(4_000);
    pause(6);
    ana.hang_up();
    rui.wait("missed call mention", |state| state.room(&room).filter(|r| r.mentions > 0).map(|_| ()));
    pause(2);
    rui.ok(Command::OpenTimeline(room.clone()));
    expect_calls(&mut rui, &room, &[Missed]);
    rui.ok(Command::MarkRead(room.clone()));
    rui.wait("counter reset", |state| {
        state.room(&room).filter(|r| r.mentions == 0 && r.unread == 0).map(|_| ())
    });
    pause(5);
    rui.wait("nothing", |_| Some(()));
    assert_eq!(rui.state.room(&room).map(|r| r.mentions), Some(0), "count stays cleared");

    step("a ringing call transitions to missed while the chat is open");
    ana.ring(5_000);
    expect_calls(&mut rui, &room, &[Missed, Started]);
    expect_calls(&mut rui, &room, &[Missed, Missed]);
    ana.hang_up();

    step("caller hung up early");
    ana.ring(30_000);
    expect_calls(&mut rui, &room, &[Missed, Missed, Started]);
    ana.hang_up();
    expect_calls(&mut rui, &room, &[Missed, Missed, Missed]);

    step("refused");
    let notification = ana.ring(30_000);
    let decline = json!({ "m.relates_to": { "rel_type": "m.reference", "event_id": notification } });
    let mut callee = Ringer { raw: rui_raw, room: room.clone(), sent: 100 };
    callee.send("org.matrix.msc4310.rtc.decline", &decline);
    expect_calls(&mut rui, &room, &[Missed, Missed, Missed, Declined]);
    ana.hang_up();

    step("answered");
    ana.ring(4_000);
    Ringer::member(&callee.raw, &room, true);
    ana.hang_up();
    callee.hang_up();
    pause(6);
    expect_calls(&mut rui, &room, &[Missed, Missed, Missed, Declined, Started]);
}

/// By the time acceptance completes, the UI must have seen the joined room.
fn accept(device: &mut Device, room: &RoomId) {
    device.ok(Command::Join(room.clone()));
    let membership = device.state.room(room).map(|room| &room.membership);
    let community = device.state.community(room).map(|community| &community.membership);
    assert_eq!(membership.or(community), Some(&Membership::Joined), "the response arrived before the lists");
}

#[test]
#[ignore = "requires infra/dev"]
fn accepted_invites_arrive_complete() {
    let (mut ana, _) = register("ana", &unique("ana"));
    let (mut rui, rui_account) = register("rui", &unique("rui"));

    step("a new direct chat includes the first message preview");
    let direct = ana.room(Command::StartDirect(rui_account.user_id.clone()));
    ana.wait("chat", |state| state.room(&direct).map(|_| ()));
    ana.ok(Command::OpenTimeline(direct.clone()));
    say(&mut ana, &direct, "hi, how are you?");
    see(&mut ana, &direct, "hi, how are you?");
    rui.wait("invitation", |state| state.room(&direct).map(|_| ()));
    accept(&mut rui, &direct);
    let preview = rui.wait("preview", |state| state.room(&direct)?.latest.clone());
    assert_eq!(preview.content, PreviewContent::Text("hi, how are you?".into()));

    step("the community stays invited until its channels arrive");
    let club = ana.room(community("Club", true));
    ana.wait("channels", |state| (state.rooms.len() == 4).then_some(()));
    ana.ok(Command::Invite { room: club.clone(), users: vec![rui_account.user_id] });
    rui.wait("invitation", |state| state.community(&club).map(|_| ()));
    let before = rui.state.community_history.len();
    accept(&mut rui, &club);
    for communities in &rui.state.community_history[before..] {
        let club = communities.iter().find(|community| community.id == club);
        let club = club.expect("community stays visible");
        let channels = club.categories.iter().flat_map(|category| category.channels.iter());
        if club.membership == Membership::Joined {
            let joined = channels.filter(|channel| channel.access == ChannelAccess::Joined).count();
            assert_eq!(joined, 3, "{club:?}");
        }
    }
    assert_eq!(rui.state.rooms.len(), 4, "channels already listed");
    rui.assert_one_reply_each();
}
