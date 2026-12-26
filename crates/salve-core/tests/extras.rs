//! Endereços, ajustes de sala, avatar e nome de aparelho. Rode com `SALVE_E2E=localhost:18008`.
#![cfg(windows)]
#![allow(dead_code)]

mod support;

use salve_api::*;
use support::{Device, data_dir};

fn register(name: &'static str, user: &str) -> Device {
    let server = std::env::var("SALVE_E2E").expect("defina SALVE_E2E=localhost:18008").into();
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
#[ignore = "precisa do ambiente de infra/dev"]
fn links_room_settings_avatar_and_device_name() {
    let tag = std::time::UNIX_EPOCH.elapsed().expect("relógio").as_secs() % 1_000_000;
    let mut ana = register("ana", &format!("ana{tag}"));
    let mut rui = register("rui", &format!("rui{tag}"));

    let community = ana.room(Command::CreateCommunity {
        name: "Praça".into(),
        avatar: None,
        with_default_channels: false,
    });
    ana.wait("comunidade", |state| state.community(&community).map(|_| ()));
    let open = ana.room(Command::CreateChannel {
        community: community.clone(),
        category: None,
        name: "aberto".into(),
        kind: ChannelKind::Text,
        access: Access::Public,
    });
    ana.wait("canal", |state| state.room(&open).map(|_| ()));

    ana.ok(Command::UpdateRoom {
        room: open.clone(),
        name: Some("portaria".into()),
        topic: Some("entrada livre".into()),
        access: None,
    });
    ana.wait("nome e assunto", |state| {
        let room = state.room(&open)?;
        (&*room.name == "portaria" && room.topic.as_deref() == Some("entrada livre")).then_some(())
    });

    let Outcome::Link(link) = ana.ok(Command::MakeInviteLink(open.clone())) else {
        panic!("esperava um link")
    };
    assert_eq!(rui.room(Command::JoinByAddress(link)), open);
    rui.wait("canal pelo link", |state| state.room(&open).map(|_| ()));
    let bad = rui.call(Command::JoinByAddress("isto não é um endereço".into())).expect_err("inválido");
    assert_eq!(bad.kind, FailureKind::NotFound);

    ana.ok(Command::SetMuted { room: open.clone(), muted: true });
    ana.wait("silenciado", |state| state.room(&open)?.muted.then_some(()));
    ana.ok(Command::SetMuted { room: open.clone(), muted: false });
    ana.wait("com som", |state| (!state.room(&open)?.muted).then_some(()));

    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(32, 32).write_to(&mut bytes, image::ImageFormat::Png).expect("PNG em memória");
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

    let device = ana.signed_in().device_id;
    ana.ok(Command::RenameDevice { device: device.clone(), name: "Notebook da Ana".into() });
    ana.wait("aparelho renomeado", |state| {
        let devices = &state.security.as_ref()?.devices;
        devices.iter().any(|d| d.id == device && &*d.name == "Notebook da Ana").then_some(())
    });

    ana.assert_one_reply_each();
    rui.assert_one_reply_each();
    ana.ok(Command::SignOut);
    rui.ok(Command::SignOut);
}
