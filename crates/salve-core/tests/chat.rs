//! Search, navigation, pins, mentions, presence, chat preferences, forwarding and ignored users. Set
//! `SALVE_E2E=localhost:18008`.
#![cfg(windows)]
#![allow(dead_code)]

mod support;

use salve_api::*;
use serde_json::json;
use std::sync::Arc;
use support::{Device, PASSWORD, Raw, data_dir, register, say, see, server, step};

fn found(device: &mut Device, command: Command) -> FoundMessages {
    match device.ok(command) {
        Outcome::Messages(found) => found,
        other => panic!("expected messages, got {other:?}"),
    }
}

fn search(device: &mut Device, room: &RoomId, query: &str, from: Option<Arc<str>>) -> FoundMessages {
    found(device, Command::SearchMessages { room: room.clone(), query: query.into(), from })
}

fn texts(found: &FoundMessages) -> Vec<String> {
    found
        .items
        .iter()
        .map(|item| match &item.content {
            PreviewContent::Text(text) => text.to_string(),
            other => format!("{other:?}"),
        })
        .collect()
}

fn notices(device: &Device, room: &RoomId) -> Vec<Notice> {
    let timeline = device.state.timelines.get(room);
    let items = timeline.into_iter().flat_map(|timeline| timeline.items.iter());
    items
        .filter_map(|item| match item {
            TimelineItem::Notice { notice, .. } => Some(notice.clone()),
            _ => None,
        })
        .collect()
}

fn has_divider(device: &Device, room: &RoomId) -> bool {
    device.state.timelines[room].items.contains(&TimelineItem::NewMessages)
}

fn png(width: u32, height: u32) -> Upload {
    let picture =
        image::RgbImage::from_fn(width, height, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 7]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut bytes, image::ImageFormat::Png).expect("in-memory PNG");
    Upload { file_name: "foto.png".into(), mime: "image/png".into(), bytes: bytes.into_inner().into() }
}

#[test]
#[ignore = "requires infra/dev"]
fn search_focus_pins_mentions_presence_settings_forward_and_ignore() {
    let tag = std::time::UNIX_EPOCH.elapsed().expect("clock").as_secs() % 1_000_000;
    let (ana_name, rui_name, bia_name) = (format!("ana{tag}c"), format!("rui{tag}c"), format!("bia{tag}c"));
    let (mut ana, ana_account) = register("ana", &ana_name);
    let (mut rui, rui_account) = register("rui", &rui_name);
    let (mut bia, bia_account) = register("bia", &bia_name);
    let ana_id = ana_account.user_id;
    let rui_id = rui_account.user_id;
    let bia_id = bia_account.user_id;
    let mut ana_raw = Raw::login(&ana_name);
    let rui_raw = Raw::login(&rui_name);

    step("presence");
    let direct = ana.room(Command::StartDirect(rui_id.clone()));
    rui.wait("invitation", |state| state.room(&direct).map(|_| ()));
    rui.ok(Command::Join(direct.clone()));
    let online = |room: &Room| matches!(room.kind, RoomKind::Direct { presence: Presence::Online, .. });
    ana.wait("online presence", |state| state.room(&direct).filter(|room| online(room)).map(|_| ()));
    rui.wait("online presence", |state| state.room(&direct).filter(|room| online(room)).map(|_| ()));
    ana.ok(Command::WatchMembers(direct.clone()));
    ana.wait("member presence", |state| {
        let members = state.members.get(&direct)?;
        members.iter().all(|member| member.presence == Presence::Online).then_some(())
    });
    ana.ok(Command::UnwatchMembers(direct.clone()));

    step("public room, permissions and settings");
    let community =
        ana.room(Command::CreateCommunity { name: "Praça".into(), avatar: None, default_channels: None });
    ana.wait("community", |state| {
        state.community(&community).filter(|c| c.access == Some(Access::InviteOnly)).map(|_| ())
    });
    let open = ana.room(Command::CreateChannel {
        community: community.clone(),
        category: None,
        name: "aberto".into(),
        kind: ChannelKind::Text,
        access: Access::Public,
    });
    // A snapshot can arrive before the new room has received its full state.
    let room = ana.wait("channel", |state| {
        state.room(&open).filter(|room| room.permissions.pin && room.access.is_some()).cloned()
    });
    assert!(room.permissions.enable_encryption && room.permissions.mention_everyone);
    assert_eq!(room.access, Some(Access::Public));
    assert_eq!(room.history, Some(HistoryAccess::Everything));
    let link = match ana.ok(Command::MakeInviteLink(open.clone())) {
        Outcome::Link(link) => link,
        other => panic!("{other:?}"),
    };
    rui.room(Command::JoinByAddress(link.clone()));
    bia.room(Command::JoinByAddress(link));
    let guest = rui.wait("channel", |state| state.room(&open).cloned());
    assert!(!guest.permissions.pin && !guest.permissions.enable_encryption);
    assert!(!guest.permissions.mention_everyone);

    step("mentions, reactions and read receipts");
    ana.ok(Command::OpenTimeline(open.clone()));
    rui.ok(Command::OpenTimeline(open.clone()));
    bia.ok(Command::OpenTimeline(open.clone()));
    let person = |id: &UserId, name: &str| Person { id: id.clone(), name: name.into(), avatar: None };
    let cite = format!("oi @{rui_name}, veja @sala");
    ana.ok(Command::SendText {
        room: open.clone(),
        text: cite.as_str().into(),
        mentions: Mentions { people: vec![person(&rui_id, &rui_name)], everyone: true },
        reply_to: None,
    });
    let seen = see(&mut rui, &open, &cite);
    assert!(seen.mentions_me);
    assert_eq!(seen.mentions.iter().map(|p| &p.id).collect::<Vec<_>>(), [&rui_id]);
    let for_bia = see(&mut bia, &open, &cite);
    assert!(for_bia.mentions_me, "a room mention reaches every member");
    rui.wait("mention notification", |state| {
        state.notifications.iter().any(|n| n.room == open && n.mention).then_some(())
    });
    let event = seen.event.clone().expect("event");
    let path = format!("/rooms/{}/event/{}", open.as_str(), event.as_str());
    let stored = ana_raw.get(&path);
    assert_eq!(stored["content"]["m.mentions"]["user_ids"], json!([rui_id.as_str()]), "{stored}");
    assert_eq!(stored["content"]["m.mentions"]["room"], json!(true));
    let html = stored["content"]["formatted_body"].as_str().expect("HTML");
    assert!(html.contains("https://matrix.to/#/@"), "{html}");

    // The format used by Element puts only the name in the text and the user ID in the link.
    let pill = format!("<a href=\"https://matrix.to/#/{}\">{rui_name}</a>: chegou", rui_id.as_str());
    ana_raw.message(
        &open,
        json!({
            "msgtype": "m.text",
            "body": format!("{rui_name}: chegou"),
            "format": "org.matrix.custom.html",
            "formatted_body": pill,
        }),
    );
    let element = see(&mut rui, &open, &format!("@{rui_name}: chegou"));
    assert!(element.mentions_me);
    assert_eq!(&*element.mentions[0].name, rui_name.as_str());

    rui.ok(Command::ToggleReaction { room: open.clone(), message: seen.id, key: "👍".into() });
    ana.wait("reaction sender", |state| {
        let message = state.text(&open, &cite)?;
        let reaction = message.reactions.first()?;
        (&*reaction.people[0].name == rui_name.as_str() && !reaction.mine).then_some(())
    });
    say(&mut ana, &open, "quem leu?");
    see(&mut rui, &open, "quem leu?");
    rui.ok(Command::MarkRead(open.clone()));
    ana.wait("read by", |state| {
        let message = state.text(&open, "quem leu?")?;
        message.read_by.iter().any(|receipt| receipt.person.id == rui_id).then_some(())
    });

    step("unread divider and m.fully_read");
    rui.ok(Command::CloseTimeline(open.clone()));
    say(&mut ana, &open, "nova 1");
    say(&mut ana, &open, "nova 2");
    rui.wait("unread", |state| state.room(&open).filter(|r| r.unread >= 2).map(|_| ()));
    rui.ok(Command::OpenTimeline(open.clone()));
    let last = see(&mut rui, &open, "nova 2").event.expect("event");
    assert!(has_divider(&rui, &open), "{:?}", rui.state.timelines[&open].items);
    rui.ok(Command::MarkRead(open.clone()));
    rui.wait("divider disappears", |state| {
        (!state.timelines[&open].items.contains(&TimelineItem::NewMessages)).then_some(())
    });
    let fully_read = format!("/user/{}/rooms/{}/account_data/m.fully_read", rui_raw.user, open.as_str());
    assert_eq!(rui_raw.get(&fully_read)["event_id"], json!(last.as_str()));
    rui.wait("reset", |state| state.room(&open).filter(|r| r.unread == 0).map(|_| ()));

    step("unread, favorite and notifications");
    rui.ok(Command::SetUnread { room: open.clone(), unread: true });
    rui.wait("marked", |state| state.room(&open).filter(|r| r.marked_unread).map(|_| ()));
    rui.ok(Command::MarkRead(open.clone()));
    rui.wait("unmarked", |state| state.room(&open).filter(|r| !r.marked_unread).map(|_| ()));
    rui_raw.account_data(&open, "m.marked_unread", &json!({ "unread": true }));
    rui.wait("marked on another device", |state| state.room(&open).filter(|r| r.marked_unread).map(|_| ()));
    rui.ok(Command::SetUnread { room: open.clone(), unread: false });
    for favourite in [true, false] {
        rui.ok(Command::SetFavourite { room: open.clone(), favourite });
        rui.wait("favorite", |state| state.room(&open).filter(|r| r.favourite == favourite).map(|_| ()));
    }
    for mode in [NotifyMode::Muted, NotifyMode::MentionsOnly, NotifyMode::All] {
        rui.ok(Command::SetNotifications { room: open.clone(), mode });
        rui.wait("mode", |state| state.room(&open).filter(|r| r.notify == mode).map(|_| ()));
    }

    step("search");
    let old = ana_raw.text(&open, "Ação antiga no começo");
    let replaced = ana_raw.text(&open, "ação substituída antes da busca");
    for number in 0..110 {
        ana_raw.text(&open, &format!("filler {number}"));
    }
    for number in 0..26 {
        ana_raw.text(&open, &format!("acao recente {number}"));
    }
    // Place the replacement on the first page and the original on a later page.
    ana_raw.message(
        &open,
        json!({
            "msgtype": "m.text",
            "body": "* nova versão",
            "m.new_content": {"msgtype": "m.text", "body": "nova versão"},
            "m.relates_to": {"rel_type": "m.replace", "event_id": replaced.as_str()}
        }),
    );
    say(&mut ana, &open, "texto antes de editar");
    let target = see(&mut ana, &open, "texto antes de editar");
    ana.ok(Command::EditMessage {
        room: open.clone(),
        message: target.id,
        text: "ÇEDILHA depois de editar".into(),
        mentions: Mentions::default(),
    });
    see(&mut rui, &open, "ÇEDILHA depois de editar");
    let edited = search(&mut rui, &open, "cedilha", None);
    assert_eq!(texts(&edited), ["ÇEDILHA depois de editar"]);
    let before = search(&mut rui, &open, "antes de editar", None);
    assert!(before.items.is_empty(), "superseded text still found in {before:?}");
    let first = search(&mut rui, &open, "AÇÃO", None);
    assert_eq!(first.items.len(), 26, "{:?}", texts(&first));
    assert_eq!(texts(&first)[0], "acao recente 25", "newest first");
    assert_eq!(&*first.items[0].sender.name, ana_name.as_str());
    // A fresh search must not reuse edits from an earlier one.
    let current = see(&mut ana, &open, "ÇEDILHA depois de editar");
    let again = |text: &str| Command::EditMessage {
        room: open.clone(),
        message: current.id.clone(),
        text: text.into(),
        mentions: Mentions::default(),
    };
    ana.ok(again("editada outra vez"));
    see(&mut rui, &open, "editada outra vez");
    assert_eq!(texts(&search(&mut rui, &open, "outra vez", None)), ["editada outra vez"]);
    ana.ok(again("ÇEDILHA depois de editar"));
    see(&mut rui, &open, "ÇEDILHA depois de editar");
    // Changing filters or running a second search must preserve pending edits for the first one.
    let gallery = found(
        &mut rui,
        Command::BrowseShared { room: open.clone(), filter: SharedFilter::PhotosAndVideos, from: None },
    );
    assert!(gallery.items.is_empty());
    let next = first.next.expect("more history available");
    let second = search(&mut rui, &open, "AÇÃO", Some(next));
    assert_eq!(texts(&second), ["Ação antiga no começo"]);
    assert_eq!(second.items[0].event, old);
    assert_eq!(second.next, None);
    assert!(search(&mut rui, &open, "  ", None).items.is_empty());

    step("focus on an earlier message");
    // A new device has not received the history yet.
    let mut phone = Device::start("celular", &data_dir("celular"));
    phone.ok(Command::SignInWithPassword {
        server: server(),
        user: rui_name.as_str().into(),
        password: Secret::new(PASSWORD),
    });
    phone.signed_in();
    phone.online();
    phone.wait("channel", |state| state.room(&open).map(|_| ()));
    phone.ok(Command::OpenTimeline(open.clone()));
    see(&mut phone, &open, "ÇEDILHA depois de editar");
    phone.ok(Command::FocusMessage { room: open.clone(), event: old.clone() });
    let focused = phone.wait("focus", |state| {
        let timeline = state.timelines.get(&open)?;
        (timeline.focus.as_ref() == Some(&old) && state.text(&open, "Ação antiga no começo").is_some())
            .then(|| Arc::clone(timeline))
    });
    assert!(phone.state.text(&open, "acao recente 25").is_none());
    assert_eq!(focused.newer, History::Idle);
    let mut pages = 0;
    let mut seen = None;
    while phone.state.timelines[&open].focus.is_some() {
        seen = phone.state.messages(&open).last().and_then(|message| message.event.clone());
        phone.ok(Command::LoadNewer(open.clone()));
        pages += 1;
        assert!(pages < 20, "did not return to live view");
        // The updated snapshot arrives after the response.
        std::thread::sleep(std::time::Duration::from_millis(400));
        phone.ok(Command::SetTyping { room: open.clone(), typing: false });
    }
    let latest = phone.wait("live view", |state| {
        state.text(&open, "ÇEDILHA depois de editar")?;
        state.timelines.get(&open).cloned()
    });
    assert_eq!(latest.newer, History::Complete);
    let seen = seen.expect("processed at least one page");
    assert!(phone.state.messages(&open).any(|m| m.event.as_ref() == Some(&seen)), "no gap in {pages} pages");
    phone.ok(Command::FocusMessage { room: open.clone(), event: old.clone() });
    phone.ok(Command::FocusLatest(open.clone()));
    phone.wait("back to live view", |state| {
        let timeline = state.timelines.get(&open)?;
        (timeline.focus.is_none() && state.text(&open, "ÇEDILHA depois de editar").is_some()).then_some(())
    });
    phone.ok(Command::FocusMessage { room: open.clone(), event: old.clone() });
    phone.wait("focus", |state| state.timelines[&open].focus.as_ref().map(|_| ()));
    say(&mut phone, &open, "escrevi do passado");
    phone.wait("sending returns to live view", |state| {
        (state.timelines[&open].focus.is_none() && state.text(&open, "escrevi do passado").is_some())
            .then_some(())
    });
    let missing = EventId::new("$inexistente");
    phone.call(Command::FocusMessage { room: open.clone(), event: missing }).expect_err("missing");

    phone.assert_one_reply_each();
    phone.ok(Command::SignOut);

    step("pinned messages and a link");
    ana.ok(Command::SetPinned { room: open.clone(), event: old.clone(), pinned: true });
    let edited_event = edited.items[0].event.clone();
    ana.ok(Command::SetPinned { room: open.clone(), event: edited_event, pinned: true });
    ana.wait("pins", |state| state.room(&open).filter(|r| r.pinned.len() == 2).map(|_| ()));
    ana.wait("pinned message", |state| {
        state.text(&open, "ÇEDILHA depois de editar").filter(|m| m.pinned).map(|_| ())
    });
    let pinned = found(&mut rui, Command::LoadPinned(open.clone()));
    assert_eq!(texts(&pinned), ["ÇEDILHA depois de editar", "Ação antiga no começo"]);
    ana.ok(Command::SetPinned { room: open.clone(), event: old.clone(), pinned: false });
    ana.wait("unpinned", |state| state.room(&open).filter(|r| r.pinned.len() == 1).map(|_| ()));
    let Outcome::Link(link) = rui.ok(Command::MakeMessageLink { room: open.clone(), event: old.clone() })
    else {
        panic!("expected a link")
    };
    assert!(link.starts_with("https://matrix.to/#/!") && link.contains(&old.as_str()[1..8]), "{link}");
    assert_eq!(rui.room(Command::JoinByAddress(link)), open);

    step("forward from an encrypted room to an open one");
    let group =
        ana.room(Command::CreateGroup { name: "Segredo".into(), avatar: None, invite: vec![rui_id.clone()] });
    rui.wait("invitation", |state| state.room(&group).map(|_| ()));
    rui.ok(Command::Join(group.clone()));
    ana.wait("Rui joined", |state| state.room(&group).filter(|r| r.member_count == 2).map(|_| ()));
    ana.ok(Command::OpenTimeline(group.clone()));
    let photo = png(1200, 900);
    ana.ok(Command::SendFile { room: group.clone(), file: photo.clone(), caption: None, reply_to: None });
    let sent = ana.wait("photo", |state| {
        state.messages(&group).find(|m| matches!(m.body, Body::Image(_)) && m.event.is_some()).cloned()
    });
    ana.ok(Command::Forward { from: group.clone(), messages: vec![sent.id], to: vec![open.clone()] });
    let forwarded = bia.wait("forwarded photo", |state| {
        state.messages(&open).find_map(|m| match &m.body {
            Body::Image(media) => m.event.clone().map(|event| (event, media.clone())),
            _ => None,
        })
    });
    let stored = ana_raw.get(&format!("/rooms/{}/event/{}", open.as_str(), forwarded.0.as_str()));
    assert_eq!(stored["type"], "m.room.message");
    let text = stored.to_string();
    assert!(stored["content"]["url"].is_string() && stored["content"]["file"].is_null(), "{text}");
    assert!(stored["content"]["info"]["thumbnail_file"].is_null(), "{text}");
    assert!(!text.contains("\"key_ops\"") && !text.contains("\"iv\""), "missing keys for {text}");
    let Outcome::Media(bytes) = bia.ok(Command::LoadMedia(forwarded.1.id)) else { panic!("media") };
    assert_eq!(&*bytes, &*photo.bytes);

    step("search and a deleted pin in an encrypted room");
    rui.ok(Command::OpenTimeline(group.clone()));
    say(&mut ana, &group, "Segredo Guardado");
    see(&mut rui, &group, "Segredo Guardado");
    assert_eq!(texts(&search(&mut rui, &group, "segredo guardado", None)), ["Segredo Guardado"]);
    let doomed = see(&mut ana, &group, "Segredo Guardado");
    let doomed_event = doomed.event.clone().expect("event");
    ana.ok(Command::SetPinned { room: group.clone(), event: doomed_event, pinned: true });
    ana.ok(Command::DeleteMessage { room: group.clone(), message: doomed.id, reason: None });
    rui.wait("deleted pin", |state| {
        state.room(&group).filter(|r| r.pinned.len() == 1)?;
        state.text(&group, "Segredo Guardado").is_none().then_some(())
    });
    let pinned = found(&mut rui, Command::LoadPinned(group.clone()));
    assert_eq!(texts(&pinned), ["Deleted"]);

    step("report");
    rui.ok(Command::Report { room: open.clone(), event: Some(old.clone()), reason: "teste".into() });
    rui.ok(Command::Report { room: open.clone(), event: None, reason: "teste".into() });

    step("ignore user and profile");
    say(&mut bia, &open, "sou a bia");
    see(&mut rui, &open, "sou a bia");
    rui.ok(Command::SetIgnored { user: bia_id.clone(), ignored: true });
    rui.wait("list", |state| (state.ignored.len() == 1 && state.ignored[0].id == bia_id).then_some(()));
    rui.wait("message disappears", |state| {
        (state.text(&open, "sou a bia").is_none() && state.text(&open, "escrevi do passado").is_some())
            .then_some(())
    });
    let Outcome::Profile(profile) = rui.ok(Command::LoadProfile(bia_id.clone())) else { panic!("profile") };
    assert!(profile.ignored && !profile.verified, "{profile:?}");
    assert!(profile.shared_rooms.contains(&open));
    rui.ok(Command::SetIgnored { user: bia_id.clone(), ignored: false });
    rui.wait("empty list", |state| state.ignored.is_empty().then_some(()));
    rui.wait("message reappears", |state| state.text(&open, "sou a bia").map(|_| ()));
    let Outcome::Profile(profile) = rui.ok(Command::LoadProfile(ana_id.clone())) else { panic!("profile") };
    assert_eq!(profile.presence, Presence::Online);
    assert!(profile.shared_rooms.contains(&direct) && profile.shared_rooms.contains(&group));

    step("ignore two users in a row");
    let both =
        [&bia_id, &ana_id].map(|user| rui.send(Command::SetIgnored { user: user.clone(), ignored: true }));
    for request in both {
        rui.result(request).expect("ignore");
    }
    std::thread::sleep(std::time::Duration::from_secs(2));
    let path = format!("/user/{}/account_data/m.ignored_user_list", rui_raw.user);
    let ignored = rui_raw.get(&path);
    assert_eq!(ignored["ignored_users"].as_object().map(serde_json::Map::len), Some(2), "{ignored}");
    assert_eq!(rui.state.ignored.len(), 2);
    for user in [&bia_id, &ana_id] {
        rui.ok(Command::SetIgnored { user: user.clone(), ignored: false });
    }
    rui.wait("nobody", |state| state.ignored.is_empty().then_some(()));

    step("name, avatar, settings and encryption");
    let avatar = Some(png(300, 100));
    ana.ok(Command::SetRoomAvatar { room: open.clone(), image: avatar });
    let avatar = ana.wait("room avatar", |state| state.room(&open)?.avatar.clone());
    let Outcome::Media(bytes) = ana.ok(Command::LoadMedia(avatar)) else { panic!("media") };
    let small = image::load_from_memory(&bytes).expect("image");
    assert_eq!(small.width(), small.height(), "square avatar");
    ana.ok(Command::SetRoomAvatar { room: open.clone(), image: None });
    ana.wait("no photo", |state| state.room(&open).filter(|r| r.avatar.is_none()).map(|_| ()));
    ana.ok(Command::UpdateRoom {
        room: open.clone(), name: Some("praça".into()), topic: None, access: None
    });
    ana.ok(Command::SetHistoryAccess { room: open.clone(), history: HistoryAccess::SinceJoined });
    ana.wait("history", |state| {
        state.room(&open).filter(|r| r.history == Some(HistoryAccess::SinceJoined)).map(|_| ())
    });
    bia.ok(Command::SetDisplayName("Bia B.".into()));
    ana.ok(Command::Ban { room: open.clone(), user: bia_id.clone(), reason: None });
    ana.ok(Command::Unban { room: open.clone(), user: bia_id.clone() });
    ana.ok(Command::EnableEncryption(open.clone()));
    ana.wait("encrypted", |state| {
        state.room(&open).filter(|r| r.encryption == Encryption::Encrypted).map(|_| ())
    });
    let expected = |seen: &[Notice]| {
        let renamed = Notice::RoomRenamed { old: Some("aberto".into()), new: "praça".into() };
        [
            Notice::RoomAvatarChanged,
            renamed,
            Notice::SettingsChanged,
            Notice::PinsChanged,
            Notice::EncryptionEnabled,
        ]
        .iter()
        .all(|wanted| seen.contains(wanted))
            && seen
                .iter()
                .any(|n| matches!(n, Notice::NameChanged { new: Some(new), .. } if &**new == "Bia B."))
            && seen.iter().any(|n| matches!(n, Notice::Unbanned(person) if person.id == bia_id))
    };
    let started = std::time::Instant::now();
    while !expected(&notices(&ana, &open)) {
        ana.ok(Command::SetTyping { room: open.clone(), typing: false });
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(started.elapsed().as_secs() < 30, "notifications received {:?}", notices(&ana, &open));
    }

    step("rejected invitation");
    let refused =
        ana.room(Command::CreateGroup { name: "Recusa".into(), avatar: None, invite: vec![bia_id.clone()] });
    ana.ok(Command::OpenTimeline(refused.clone()));
    bia.wait("invitation", |state| state.room(&refused).map(|_| ()));
    bia.ok(Command::Leave(refused.clone()));
    let started = std::time::Instant::now();
    while !notices(&ana, &refused).contains(&Notice::InviteDeclined) {
        ana.ok(Command::SetTyping { room: refused.clone(), typing: false });
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(started.elapsed().as_secs() < 30, "notifications received {:?}", notices(&ana, &refused));
    }

    step("presence after leaving");
    rui.ok(Command::SignOut);
    ana.wait("offline", |state| {
        let room = state.room(&direct)?;
        matches!(room.kind, RoomKind::Direct { presence: Presence::Offline, .. }).then_some(())
    });

    ana.assert_one_reply_each();
    rui.assert_one_reply_each();
    bia.assert_one_reply_each();
    ana.ok(Command::SignOut);
    bia.ok(Command::SignOut);
    step("done");
}

#[test]
#[ignore = "requires infra/dev"]
fn encrypted_spoilers_keep_hidden_words_out_of_mentions_previews_and_search() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let (mut lia, _) = register("spoiler-author", &format!("lia{tag}"));
    let (mut bia, guest) = register("spoiler-reader", &format!("bia{tag}"));
    let room = lia.room(Command::StartDirect(guest.user_id.clone()));
    bia.wait("invitation", |state| state.room(&room).map(|_| ()));
    bia.ok(Command::Join(room.clone()));
    for client in [&mut lia, &mut bia] {
        client.wait("joined", |state| (state.room(&room)?.member_count == 2).then_some(()));
        client.ok(Command::OpenTimeline(room.clone()));
    }
    let text = format!("Final ||a vitória foi de {} e da Lia|| hoje", guest.user_id);
    say(&mut lia, &room, &text);
    let expected = "Final [Spoiler] hoje";
    let msg = bia.wait("decrypted spoiler", |state| {
        state.messages(&room).find(|m| !m.mine && m.event.is_some()).cloned()
    });
    assert!(!msg.mentions_me && msg.mentions.is_empty());
    assert!(
        matches!(&msg.body, Body::Spoiler {preview, source} if &**preview == expected && **source == text)
    );
    bia.wait("hidden inbox preview", |state| {
        let last = state.room(&room)?.latest.as_ref()?;
        (last.event == msg.event && matches!(&last.content, PreviewContent::Text(s) if &**s == expected))
            .then_some(())
    });
    assert!(search(&mut bia, &room, "vitória", None).items.is_empty());
    assert_eq!(texts(&search(&mut bia, &room, "Final", None)), [expected]);
    let mine = lia.wait("own spoiler", |state| {
        state.messages(&room).find(|m| m.event == msg.event).map(|m| m.id.clone())
    });
    lia.ok(Command::EditMessage {
        room: room.clone(),
        message: mine,
        text: "Final ||outra versão|| amanhã".into(),
        mentions: Mentions::default(),
    });
    bia.wait("replacement stays hidden", |state| {
        state
            .messages(&room)
            .find(|m| {
                m.edited
                    && matches!(&m.body, Body::Spoiler {preview,source}
            if &**preview == "Final [Spoiler] amanhã" && source.contains("outra versão"))
            })
            .map(|_| ())
    });
}

#[test]
#[ignore = "requires infra/dev"]
fn jump_by_date_uses_the_first_decrypted_message_and_skips_state_and_reactions() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let (mut lia, _) = register("date-author", &format!("lia{tag}"));
    let (mut bia, guest) = register("date-reader", &format!("bia{tag}"));
    let room = lia.room(Command::StartDirect(guest.user_id));
    bia.wait("invitation", |state| state.room(&room).map(|_| ()));
    bia.ok(Command::Join(room.clone()));
    for client in [&mut lia, &mut bia] {
        client.wait("joined", |state| (state.room(&room)?.member_count == 2).then_some(()));
        client.ok(Command::OpenTimeline(room.clone()));
    }
    say(&mut lia, &room, "one");
    let first = see(&mut bia, &room, "one");
    bia.ok(Command::ToggleReaction { room: room.clone(), message: first.id, key: "🌿".into() });
    say(&mut lia, &room, "two");
    let second = see(&mut bia, &room, "two");
    let mut lookup = |timestamp_ms| {
        let Outcome::MessageAt(event) = bia.ok(Command::FindByDate { room: room.clone(), timestamp_ms })
        else {
            panic!("expected a date lookup")
        };
        event
    };
    assert_eq!(lookup(0), first.event);
    assert_eq!(lookup(first.timestamp_ms as u64), first.event);
    assert_eq!(lookup(first.timestamp_ms as u64 + 1), second.event);
    assert_eq!(lookup(second.timestamp_ms as u64 + 86_400_000), None);
}

#[test]
#[ignore = "requires infra/dev"]
fn encrypted_photo_caption_can_be_added_edited_hidden_and_removed_without_losing_the_photo() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let (mut lia, _) = register("photo-author", &format!("lia{tag}"));
    let (mut bia, guest) = register("photo-reader", &format!("bia{tag}"));
    let room = lia.room(Command::StartDirect(guest.user_id));
    bia.wait("invitation", |state| state.room(&room).map(|_| ()));
    bia.ok(Command::Join(room.clone()));
    for client in [&mut lia, &mut bia] {
        client.wait("joined", |state| (state.room(&room)?.member_count == 2).then_some(()));
        client.ok(Command::OpenTimeline(room.clone()));
    }
    let photo = png(65, 33);
    lia.ok(Command::SendFile {
        room: room.clone(),
        file: photo.clone(),
        caption: Some("Placar ||2 a 1||".into()),
        reply_to: None,
    });
    let first = bia.wait("encrypted image", |state| {
        state.messages(&room).find(|m| matches!(m.body, Body::Image(_))).cloned()
    });
    let Body::Image(original) = first.body else { panic!("image") };
    assert_eq!(original.caption.as_deref(), Some("Placar [Spoiler]"));
    assert_eq!(original.spoiler_source.as_deref(), Some("Placar ||2 a 1||"));
    assert_eq!(texts(&search(&mut bia, &room, "placar", None)), ["Placar [Spoiler]"]);
    assert!(search(&mut bia, &room, "2 a 1", None).items.is_empty());
    for (text, visible, source) in [
        ("Nova legenda", Some("Nova legenda"), None),
        (
            "https://salve.invalid/ ||https://hidden.invalid/||",
            Some("https://salve.invalid/ [Spoiler]"),
            Some("https://salve.invalid/ ||https://hidden.invalid/||"),
        ),
        ("", None, None),
        ("O vencedor foi ||o azul||", Some("O vencedor foi [Spoiler]"), Some("O vencedor foi ||o azul||")),
    ] {
        let message = lia.wait("editable media", |state| {
            state
                .messages(&room)
                .find(|m| m.event == first.event && m.can_edit && m.change.is_none())
                .map(|m| m.id.clone())
        });
        lia.ok(Command::EditMessage {
            room: room.clone(),
            message,
            text: text.into(),
            mentions: Mentions::default(),
        });
        let media = bia.wait("updated caption", |state| {
            state.messages(&room).find_map(|m| match &m.body {
                Body::Image(v) if m.event == first.event && m.edited && v.caption.as_deref() == visible => {
                    Some(v.clone())
                }
                _ => None,
            })
        });
        assert_eq!(media.spoiler_source.as_deref(), source);
        assert!(search(&mut bia, &room, "placar", None).items.is_empty());
        let gallery = found(
            &mut bia,
            Command::BrowseShared { room: room.clone(), filter: SharedFilter::PhotosAndVideos, from: None },
        );
        assert_eq!(gallery.items.len(), 1);
        assert_eq!(gallery.items[0].content, PreviewContent::Image);
        assert_eq!(gallery.items[0].attachment.as_ref().unwrap().caption.as_deref(), visible);
        let links = found(
            &mut bia,
            Command::BrowseShared { room: room.clone(), filter: SharedFilter::Links, from: None },
        );
        if text.starts_with("https://") {
            assert_eq!(texts(&links), ["https://salve.invalid/ [Spoiler]"]);
            assert!(links.items[0].attachment.is_none());
            assert!(search(&mut bia, &room, "hidden.invalid", None).items.is_empty());
        } else {
            assert!(links.items.is_empty());
        }
        assert_eq!(media.file_name, original.file_name);
        let Outcome::Media(bytes) = bia.ok(Command::LoadMedia(media.id)) else { panic!("download") };
        assert_eq!(bytes.len(), photo.bytes.len());
        assert!(bytes.as_ref() == photo.bytes.as_ref());
    }
}

#[test]
#[ignore = "requires infra/dev"]
fn encrypted_emote_keeps_its_type_across_replies_edits_and_spoilers() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let (mut lia, _) = register("action-author", &format!("lia{tag}"));
    let (mut bia, guest) = register("action-reader", &format!("bia{tag}"));
    let room = lia.room(Command::StartDirect(guest.user_id));
    bia.wait("invitation", |state| state.room(&room).map(|_| ()));
    bia.ok(Command::Join(room.clone()));
    for client in [&mut lia, &mut bia] {
        client.wait("joined", |state| (state.room(&room)?.member_count == 2).then_some(()));
        client.ok(Command::OpenTimeline(room.clone()));
    }
    say(&mut bia, &room, "Oi!");
    let original = see(&mut lia, &room, "Oi!");
    lia.ok(Command::SendEmote {
        room: room.clone(),
        text: "acena de volta".into(),
        mentions: Mentions::default(),
        reply_to: original.event.clone(),
    });
    let incoming = see(&mut bia, &room, "acena de volta");
    assert!(incoming.emote);
    assert_eq!(incoming.reply_to.as_ref().map(|r| &r.event), original.event.as_ref());
    let mine = lia.wait("own editable action", |state| {
        state.messages(&room).find(|m| m.can_edit && m.event == incoming.event).map(|m| m.id.clone())
    });
    lia.ok(Command::EditMessage {
        room: room.clone(),
        message: mine,
        text: "comemora ||o gol||".into(),
        mentions: Mentions::default(),
    });
    bia.wait("edited action", |state| {
        state.messages(&room).find(|m| m.event == incoming.event && m.edited && m.emote &&
            matches!(&m.body,Body::Spoiler{preview,source} if &**preview == "comemora [Spoiler]" && &**source == "comemora ||o gol||")).map(|_|())
    });
    assert!(search(&mut bia, &room, "gol", None).items.is_empty());
}

#[test]
#[ignore = "requires infra/dev"]
fn encrypted_location_is_a_static_reply_with_a_searchable_label_and_private_preview() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let (mut lia, _) = register("place-author", &format!("lia{tag}"));
    let (mut bia, guest) = register("place-reader", &format!("bia{tag}"));
    let room = lia.room(Command::StartDirect(guest.user_id));
    bia.wait("invitation", |state| state.room(&room).map(|_| ()));
    bia.ok(Command::Join(room.clone()));
    for client in [&mut lia, &mut bia] {
        client.wait("joined", |state| (state.room(&room)?.member_count == 2).then_some(()));
        client.ok(Command::OpenTimeline(room.clone()));
    }
    say(&mut bia, &room, "Onde?");
    let original = see(&mut lia, &room, "Onde?");
    let place = Place { point: GeoPoint::new(-22.91, -43.17).unwrap(), label: "Quiosque".into() };
    lia.ok(Command::SendLocation {
        room: room.clone(),
        place: place.clone(),
        reply_to: original.event.clone(),
    });
    let reply = bia.wait("decrypted location", |state| {
        state
            .messages(&room)
            .find(|m| matches!(&m.body, Body::Location(point) if point == &place))
            .map(|m| m.reply_to.as_ref().map(|r| r.event.clone()))
    });
    assert_eq!(reply, original.event);
    bia.wait("generic location preview", |state| {
        matches!(state.room(&room)?.latest.as_ref()?.content, PreviewContent::Location).then_some(())
    });
    assert_eq!(texts(&search(&mut bia, &room, "Quiosque", None)), ["Quiosque"]);
}
