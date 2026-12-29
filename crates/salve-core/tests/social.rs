//! Disposable accounts on the loopback lab with presence and custom fields disabled.
#![cfg(windows)]
#[path = "support/art.rs"]
mod art;
mod support;

use salve_api::*;
use support::{Device, join_and_open, now_ms, register};

#[test]
#[ignore = "requires infra/dev/social.ps1"]
fn profile_media_roundtrip_and_static_fallback() {
    assert_eq!(support::server().as_ref(), "127.0.0.1:18018");
    let user = format!("gif{}", now_ms());
    let (mut device, account) = register("art", &user);
    let file = art::gif();
    device.ok(Command::SetAvatar(Some(file.clone())));
    let raw = support::Raw::login(&user);
    let basic = raw.get(&format!("/profile/{}", account.user_id.as_str()));
    let standard = ProfileMediaId::new(basic["avatar_url"].as_str().unwrap());
    let Outcome::ProfileFrames(frames) =
        device.ok(Command::LoadProfileImage { slot: ProfileSlot::Banner, id: standard.clone() })
    else {
        panic!("expected static avatar")
    };
    assert_eq!(frames.len(), 1);
    let mut style = ProfileStyle::default();
    for (slot, upload, count) in
        [(ProfileSlot::AvatarGif, file, 2), (ProfileSlot::Banner, support::png(48, 24), 1)]
    {
        let Outcome::ProfileUpload { slot: received, id } =
            device.ok(Command::UploadProfileImage { slot, file: upload })
        else {
            panic!("missing upload")
        };
        assert_eq!(slot, received);
        assert_ne!(id, standard);
        let Outcome::ProfileFrames(art) = device.ok(Command::LoadProfileImage { slot, id: id.clone() })
        else {
            panic!("missing media")
        };
        assert_eq!(art.len(), count);
        match slot {
            ProfileSlot::AvatarGif => style.avatar_gif = Some(id),
            ProfileSlot::Banner => style.banner = Some(id),
        }
    }
    device.ok(Command::SetDeviceStyle(style.clone()));
    assert_eq!(device.ok(Command::LoadDeviceStyle), Outcome::DeviceStyle(style));
    for id in art::rejected(&standard) {
        let slow = id.as_str().ends_with("salve-slow");
        let started = std::time::Instant::now();
        assert_eq!(
            device.call(Command::LoadProfileImage { slot: ProfileSlot::Banner, id }).unwrap_err().kind,
            FailureKind::InvalidProfileImage
        );
        if slow {
            assert!(
                (11..16).contains(&started.elapsed().as_secs()),
                "expected timeout before slow body arrives"
            );
        }
    }
    assert_eq!(raw.get(&format!("/profile/{}", account.user_id.as_str()))["avatar_url"], standard.as_str());
}

#[test]
#[ignore = "requires infra/dev/social.ps1"]
fn account_local_copy_survives_restart_without_publication() {
    assert_eq!(support::server().as_ref(), "127.0.0.1:18018");
    let dir = support::data_dir("profile-social");
    let user = format!("palette{}", now_ms());
    let (mut a, account) = support::register_at("social-style", &user, &dir);
    let style = ProfileStyle {
        palette: ProfilePalette::Lagoon,
        decoration: ProfileDecoration::Wave,
        gradient: true,
        fields: ["🎨".into()].into(),
        ..Default::default()
    };
    assert_eq!(a.ok(Command::LoadProfileStyle), Outcome::ProfileStyle(None));
    assert_eq!(
        a.call(Command::SetProfileStyle(style.clone())).unwrap_err().kind,
        FailureKind::ProviderUnsupported
    );
    assert_eq!(a.ok(Command::SetDeviceStyle(style.clone())), Outcome::DeviceStyle(style.clone()));
    let other = support::Raw::login(&user);
    assert!(
        other
            .get(&format!("/profile/{}", account.user_id.as_str()))
            .get("io.github.ctrespoo.salve.profile")
            .is_none()
    );
    mode(&mut a, Availability::Invisible);
    let sharing = SocialSharing { presence: true, profile: true };
    a.ok(Command::SetSocialSharing(sharing));
    drop(a);
    let mut reopened = Device::start("style-restored", &dir);
    assert_eq!(reopened.signed_in().user_id, account.user_id);
    reopened.online();
    assert_eq!(reopened.state.sharing, sharing);
    assert_eq!(reopened.state.own_presence.as_ref().unwrap().mode, Availability::Invisible);
    assert_eq!(reopened.ok(Command::LoadDeviceStyle), Outcome::DeviceStyle(style));
    reopened.ok(Command::SetDeviceStyle(ProfileStyle::default()));
    assert_eq!(reopened.ok(Command::LoadDeviceStyle), Outcome::DeviceStyle(ProfileStyle::default()));
}

#[test]
#[ignore = "requires infra/dev/social.ps1"]
fn public_edits_preserve_future_fields_and_never_copy_local_text() {
    assert_eq!(support::server().as_ref(), "127.0.0.1:18018");
    let name = format!("public{}", now_ms());
    let (mut device, account) = support::register_on(
        "127.0.0.1:18019".into(),
        "public-style",
        &name,
        &support::data_dir("public-style"),
    );
    let raw = support::Raw::login(&name);
    let field = "io.github.ctrespoo.salve.profile";
    let path = format!("/profile/{}/{field}", account.user_id.as_str());
    device.ok(Command::SetDeviceStyle(ProfileStyle { bio: "local only".into(), ..Default::default() }));
    support::request(
        "PUT",
        &path,
        &raw.token,
        &serde_json::json!({(field):{"bio":"legacy","cover":"mar","future":true}}),
    );
    let Outcome::ProfileStyle(Some(mut style)) = device.ok(Command::LoadProfileStyle) else {
        panic!("expected public support")
    };
    assert_eq!(style.bio.as_ref(), "legacy");
    assert_eq!(style.cover, ProfileCover::Ocean);
    style.bio = "".into();
    style.cover = ProfileCover::Auto;
    style.decoration = ProfileDecoration::Spark;
    device.ok(Command::SetProfileStyle(style.clone()));
    let saved = raw.get(&path);
    assert_eq!(saved[field]["future"], true);
    assert_eq!(saved[field]["bio"], "");
    assert_eq!(device.ok(Command::LoadProfileStyle), Outcome::ProfileStyle(Some(style)));
    support::request("PUT", &path, &raw.token, &serde_json::json!({(field):{"bio":"legacy"}}));
    device.ok(Command::SetProfileStyle(ProfileStyle::default()));
    assert!(raw.get(&format!("/profile/{}", account.user_id.as_str())).get(field).is_none());
}

#[test]
#[ignore = "requires infra/dev/social.ps1"]
fn fresh_sign_in_can_focus_a_card_before_members_are_loaded() {
    assert_eq!(support::server().as_ref(), "127.0.0.1:18018");
    cold_card(Command::WatchMembers);
    cold_card(Command::OpenTimeline);
}

fn cold_card(load: fn(RoomId) -> Command) {
    use serde_json::json;

    let tag = now_ms();
    let name = format!("viewer{tag}");
    let viewer = support::Raw::register(&name);
    let (mut peer, account) = register("peer", &format!("peer{tag}"));
    let room = viewer.create_room(&json!({
        "preset": "trusted_private_chat", "is_direct": true, "invite": [account.user_id.as_str()],
        "initial_state": [{"type": "m.room.encryption", "state_key": "",
                          "content": {"algorithm": "m.megolm.v1.aes-sha2"}}]
    }));
    let direct = format!("/user/{}/account_data/m.direct", viewer.user);
    support::request("PUT", &direct, &viewer.token, &json!({(account.user_id.as_str()): [room.as_str()]}));
    peer.wait("invited", |s| s.room(&room).map(|_| ()));
    peer.ok(Command::Join(room.clone()));
    peer.wait("direct chat", |s| (s.room(&room)?.member_count == 2).then_some(()));
    peer.ok(Command::OpenTimeline(room.clone()));
    peer.ok(Command::SetContact { user: UserId::new(viewer.user), saved: true });
    let style = ProfileStyle { bio: "hello".into(), ..Default::default() };
    peer.ok(Command::SetDeviceStyle(style.clone()));
    let sharing = SocialSharing { presence: true, profile: true };
    peer.ok(Command::SetSocialSharing(sharing));
    peer.ok(visible());
    mode(&mut peer, Availability::Busy);

    // Sliding sync initially includes one event and its sender. Keep the
    // peer's join out of that slice, as in an existing conversation.
    let topic = format!("/rooms/{}/state/m.room.topic/", room.as_str());
    let changed = support::request("PUT", &topic, &viewer.token, &json!({"topic": "existing conversation"}));
    assert!(changed["event_id"].is_string());
    let (mut fresh, _) = support::sign_in("fresh", &name);
    fresh.wait("direct chat", |s| (s.room(&room)?.member_count == 2).then_some(()));
    fresh.ok(Command::SetContact { user: account.user_id.clone(), saved: true });
    fresh.ok(Command::SetSocialSharing(sharing));
    fresh.ok(focus(&room, &account.user_id, true));
    fresh.assert_one_reply_each();
    assert!(fresh.state.signals.is_empty());
    fresh.ok(load(room));
    fresh.wait("both signals without reopening the card", |s| {
        let signals = || s.signals.iter().filter(|signal| signal.user == account.user_id);
        (signals().any(|signal| signal.presence == Some(Presence::Busy))
            && signals().any(|signal| signal.style.as_ref() == Some(&style)))
        .then_some(())
    });
}

#[test]
#[ignore = "requires infra/dev/social.ps1"]
fn card_only_contact_style_is_independent_of_presence() {
    assert_eq!(support::server().as_ref(), "127.0.0.1:18018");
    let tag = now_ms();
    let (mut a, first) = register("card-a", &format!("carda{tag}"));
    let (mut b, second) = register("card-b", &format!("cardb{tag}"));
    let room = a.room(Command::StartDirect(second.user_id.clone()));
    join_and_open(&mut a, &mut b, &room);
    let style =
        ProfileStyle { bio: "hello".into(), decoration: ProfileDecoration::Wave, ..Default::default() };
    b.ok(Command::SetDeviceStyle(style.clone()));
    for (device, user) in [(&mut a, &second.user_id), (&mut b, &first.user_id)] {
        device.ok(Command::SetContact { user: user.clone(), saved: true });
        device.ok(Command::SetSocialSharing(SocialSharing { presence: false, profile: true }));
        device.ok(visible());
    }
    a.ok(focus(&room, &second.user_id, false));
    a.assert_one_reply_each();
    assert!(a.state.signals.is_empty());
    a.ok(focus(&room, &second.user_id, true));
    let received = |device: &mut Device| {
        device.wait("temporary card", |s| {
            let signal = s.signals.first()?;
            (signal.style.as_ref() == Some(&style) && signal.presence.is_none()).then_some(())
        })
    };
    received(&mut a);
    a.ok(visible());
    a.wait("close card", |s| s.signals.is_empty().then_some(()));
    b.ok(Command::SetSocialSharing(SocialSharing::default()));
    a.ok(focus(&room, &second.user_id, true));
    received(&mut a);
    a.ok(Command::SetIgnored { user: second.user_id, ignored: true });
    a.wait("blocked user cleared", |s| s.signals.is_empty().then_some(()));
    assert!(a.state.notifications.is_empty() && b.state.notifications.is_empty());
}

#[test]
#[ignore = "requires infra/dev/social.ps1"]
fn a_newer_contact_schema_cannot_reuse_a_previous_grant() {
    let tag = now_ms();
    let name = format!("booka{tag}");
    let (mut a, first) = register("book-a", &name);
    let (mut b, second) = register("book-b", &format!("bookb{tag}"));
    let room = a.room(Command::StartDirect(second.user_id.clone()));
    join_and_open(&mut a, &mut b, &room);
    for (device, user) in [(&mut a, &second.user_id), (&mut b, &first.user_id)] {
        device.ok(Command::SetContact { user: user.clone(), saved: true });
        device.ok(Command::SetSocialSharing(SocialSharing { presence: true, profile: false }));
        device.ok(visible());
    }
    a.ok(focus(&room, &second.user_id, false));
    a.wait("original grant", |s| (!s.signals.is_empty()).then_some(()));
    let raw = support::Raw::login(&name);
    let path = format!("/user/{}/account_data/io.github.ctrespoo.salve.contacts", raw.user);
    let newer = serde_json::json!({"users":[second.user_id.as_str()],"v":3});
    support::request("PUT", &path, &raw.token, &newer);
    a.wait("clear stale signals", |s| s.signals.is_empty().then_some(()));
    assert!(a.state.contacts.contains(&second.user_id));
    assert!(a.call(Command::SetContact { user: second.user_id, saved: false }).is_err());
    assert_eq!(raw.get(&path), newer);
}

fn visible() -> Command {
    Command::SocialFocus { foreground: true, targets: Default::default() }
}

fn focus(room: &RoomId, user: &UserId, card: bool) -> Command {
    Command::SocialFocus {
        foreground: true,
        targets: [SocialTarget { room: room.clone(), user: user.clone(), card }].into(),
    }
}

fn mode(device: &mut Device, mode: Availability) {
    if let Err(err) = device.call(Command::SetPresence { mode, status: None }) {
        assert_eq!(err.kind, FailureKind::PresenceUnconfirmed);
    }
}

#[test]
#[ignore = "requires infra/dev/social.ps1"]
fn social_without_provider_support() {
    assert_eq!(support::server().as_ref(), "127.0.0.1:18018");
    let tag = now_ms();
    let (mut a, first) = register("social-a", &format!("first{tag}"));
    let (mut b, second) = register("social-b", &format!("second{tag}"));
    let room = a.room(Command::StartDirect(second.user_id.clone()));
    join_and_open(&mut a, &mut b, &room);
    for (device, user) in [(&mut a, &second.user_id), (&mut b, &first.user_id)] {
        assert_eq!(device.state.sharing, SocialSharing::default());
        device.ok(Command::SetContact { user: user.clone(), saved: true });
        device.ok(visible());
    }
    let sharing = SocialSharing { presence: true, profile: false };
    b.ok(Command::SetSocialSharing(sharing));
    mode(&mut b, Availability::Busy);
    a.ok(Command::SetSocialSharing(sharing));
    a.ok(focus(&room, &second.user_id, false));
    let sees = |a: &mut Device, presence| {
        a.wait("complementary availability", |state| {
            let signal = state.signals.first()?;
            (signal.user == second.user_id && signal.presence == Some(presence)).then_some(())
        })
    };
    sees(&mut a, Presence::Busy);
    a.ok(focus(&room, &second.user_id, true));
    mode(&mut b, Availability::Away);
    sees(&mut a, Presence::Away);
    mode(&mut b, Availability::Invisible);
    a.assert_one_reply_each();
    assert_eq!(a.state.signals[0].presence, Some(Presence::Away));
    a.ok(Command::SetContact { user: second.user_id.clone(), saved: false });
    a.wait("forget observation", |state| state.signals.is_empty().then_some(()));
    b.assert_one_reply_each();
    for device in [&a, &b] {
        assert!(device.state.notifications.is_empty());
        assert_eq!(device.state.room(&room).unwrap().unread, 0);
        assert_eq!(device.state.messages(&room).count(), 0);
    }
}
