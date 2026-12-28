//! Addresses, room settings, avatars and device names. Set `SALVE_E2E=localhost:18008`.
#![cfg(windows)]
#![allow(dead_code)]

mod support;

use salve_api::*;
use support::{Device, data_dir};

fn register(name: &'static str, user: &str) -> Device {
    let server = std::env::var("SALVE_E2E").expect("set SALVE_E2E=localhost:18008").into();
    let mut device = Device::start(name, &data_dir(name));
    device.ok(Command::Register {
        server,
        user: user.into(),
        password: Secret::new("Senha-de-teste-123"),
        token: None,
    });
    device.signed_in();
    device.online();
    device
}

#[test]
#[ignore = "requires infra/dev"]
fn links_room_settings_avatar_and_device_name() {
    let tag = std::time::UNIX_EPOCH.elapsed().expect("clock").as_secs() % 1_000_000;
    let mut ana = register("ana", &format!("ana{tag}"));
    let mut rui = register("rui", &format!("rui{tag}"));

    let community =
        ana.room(Command::CreateCommunity { name: "Praça".into(), avatar: None, default_channels: None });
    ana.wait("community", |state| state.community(&community).map(|_| ()));
    let open = ana.room(Command::CreateChannel {
        community: community.clone(),
        category: None,
        name: "aberto".into(),
        kind: ChannelKind::Text,
        access: Access::Public,
    });
    ana.wait("channel", |state| state.room(&open).map(|_| ()));

    ana.ok(Command::UpdateRoom {
        room: open.clone(),
        name: Some("portaria".into()),
        topic: Some("public admission".into()),
        access: None,
    });
    ana.wait("name and topic", |state| {
        let room = state.room(&open)?;
        (&*room.name == "portaria" && room.topic.as_deref() == Some("public admission")).then_some(())
    });

    let Outcome::Link(link) = ana.ok(Command::MakeInviteLink(open.clone())) else {
        panic!("expected a link")
    };
    assert_eq!(rui.room(Command::JoinByAddress(link)), open);
    rui.wait("open channel link", |state| state.room(&open).map(|_| ()));
    let bad = rui.call(Command::JoinByAddress("isto não é um endereço".into())).expect_err("invalid");
    assert_eq!(bad.kind, FailureKind::NotFound);

    for mode in [NotifyMode::Muted, NotifyMode::MentionsOnly, NotifyMode::All] {
        ana.ok(Command::SetNotifications { room: open.clone(), mode });
        ana.wait("notification mode", |state| (state.room(&open)?.notify == mode).then_some(()));
    }

    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(32, 32).write_to(&mut bytes, image::ImageFormat::Png).expect("in-memory PNG");
    ana.ok(Command::SetAvatar(Some(Upload {
        file_name: "eu.png".into(),
        mime: "image/png".into(),
        bytes: bytes.into_inner().into(),
    })));
    let avatar = ana.wait("avatar", |state| match &state.session {
        Some(SessionState::SignedIn(account)) => account.avatar.clone(),
        _ => None,
    });
    assert!(matches!(ana.ok(Command::LoadMedia(avatar)), Outcome::Media(data) if !data.is_empty()));

    let account = ana.signed_in();
    let initial = ana.ok(Command::LoadProfileStyle);
    let style = ProfileStyle { bio: "Dia de sol ☀".into(), cover: ProfileCover::Ocean };
    if matches!(initial, Outcome::ProfileStyle(Some(_))) {
        eprintln!("== custom profile field supported");
        assert_eq!(
            ana.ok(Command::SetProfileStyle(style.clone())),
            Outcome::ProfileStyle(Some(style.clone()))
        );
        assert_eq!(ana.ok(Command::LoadProfileStyle), Outcome::ProfileStyle(Some(style.clone())));
        let Outcome::Profile(profile) = rui.ok(Command::LoadProfile(account.user_id.clone())) else {
            panic!("expected the other account's profile")
        };
        assert_eq!(profile.style, style);
        ana.ok(Command::SetProfileStyle(ProfileStyle::default()));
        assert_eq!(ana.ok(Command::LoadProfileStyle), Outcome::ProfileStyle(Some(ProfileStyle::default())));
    } else {
        eprintln!("== provider without the custom field");
        assert_eq!(initial, Outcome::ProfileStyle(None));
        let failure = ana.call(Command::SetProfileStyle(style)).expect_err("unsupported field");
        assert_eq!(failure.kind, FailureKind::ProviderUnsupported);
    }
    let Outcome::Profile(profile) = rui.ok(Command::LoadProfile(account.user_id)) else {
        panic!("expected the base profile")
    };
    assert_eq!(profile.style, ProfileStyle::default());
    let device = account.device_id;
    ana.ok(Command::RenameDevice { device: device.clone(), name: "Notebook da Ana".into() });
    ana.wait("renamed device", |state| {
        let devices = &state.security.as_ref()?.devices;
        devices.iter().any(|d| d.id == device && &*d.name == "Notebook da Ana").then_some(())
    });

    ana.assert_one_reply_each();
    rui.assert_one_reply_each();
    ana.ok(Command::SignOut);
    rui.ok(Command::SignOut);
}
