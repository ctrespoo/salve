//! O que a lista mostra enquanto salas são criadas e aceitas, e as chamadas perdidas. Rode com
//! `SALVE_E2E=localhost:18008`.
#![cfg(windows)]
#![allow(dead_code)]

#[path = "support/proxy.rs"]
mod proxy;
mod support;

use proxy::Proxy;
use salve_api::*;
use serde_json::json;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use support::{Device, PASSWORD, Raw, data_dir, server, step};

const SLOW: Duration = Duration::from_millis(1500);

fn account(tag: &'static str) -> (Proxy, Device, String) {
    let proxy = Proxy::start(server().to_string());
    let stamp = std::time::UNIX_EPOCH.elapsed().expect("relógio").as_millis();
    let user = format!("{tag}{stamp}");
    let mut device = Device::start(tag, &data_dir(tag));
    device.ok(Command::Register {
        server: proxy.address.as_str().into(),
        user: user.as_str().into(),
        password: Secret::new(PASSWORD),
        token: None,
    });
    device.signed_in();
    device.online();
    (proxy, device, user)
}

fn now_ms() -> i64 {
    i64::try_from(std::time::UNIX_EPOCH.elapsed().expect("relógio").as_millis()).expect("data")
}

fn channel_kinds(history: &[Arc<[Arc<Room>]>]) {
    for room in history.iter().flat_map(|rooms| rooms.iter()) {
        assert!(
            matches!(room.kind, RoomKind::Text | RoomKind::Announcements | RoomKind::Voice),
            "um canal apareceu como conversa solta: {:?} {:?}",
            room.name,
            room.kind
        );
    }
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn channels_being_created_are_never_loose_rooms() {
    let (proxy, mut device, _) = account("comunidade");
    proxy.delay("/createRoom", SLOW);
    proxy.delay("/state/", SLOW);

    step("comunidade com os canais iniciais, com 1,5 s de atraso");
    let started = Instant::now();
    let create = |name: &str| Command::CreateCommunity {
        name: name.into(),
        avatar: None,
        with_default_channels: true,
    };
    let outcome = device.ok(create("Devagar"));
    println!("criada em {:?}", started.elapsed());
    let Outcome::Community { id, missing } = outcome else { panic!("{outcome:?}") };
    assert!(missing.is_empty(), "{missing:?}");
    device.wait("três canais", |state| (state.rooms.len() == 3).then_some(()));
    let names: Vec<&str> = device.state.community(&id).expect("comunidade").categories[0]
        .channels
        .iter()
        .map(|c| &*c.name)
        .collect();
    assert_eq!(names, ["geral", "avisos", "Sala de voz"]);

    step("canal em categoria");
    let category = device.room(Command::CreateCategory { community: id.clone(), name: "Grupo".into() });
    device.wait("categoria", |state| {
        state.community(&id)?.categories.iter().any(|c| c.id.as_ref() == Some(&category)).then_some(())
    });
    let channel = device.room(Command::CreateChannel {
        community: id.clone(),
        category: Some(category),
        name: "trilhas".into(),
        kind: ChannelKind::Text,
        access: Access::Community,
    });
    device.wait("canal", |state| state.room(&channel).map(|_| ()));
    channel_kinds(&device.state.room_history);
    proxy.clear();

    step("canal que o provedor não cria vem em missing");
    proxy.fail(r#""name":"avisos""#, 500);
    let outcome = device.ok(create("Incompleta"));
    let Outcome::Community { id, missing } = outcome else { panic!("{outcome:?}") };
    assert_eq!(missing.iter().map(|name| &**name).collect::<Vec<_>>(), ["avisos"]);
    device.wait("dois canais", |state| {
        let channels = state.community(&id)?.categories.first()?.channels.len();
        (channels == 2 && state.rooms.len() == 6).then_some(())
    });
    channel_kinds(&device.state.room_history);
    device.assert_one_reply_each();
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn direct_conversations_never_look_like_groups() {
    let (_, mut ana, _) = account("ana");
    let (proxy, mut bia, _) = account("bia");
    let bia_id = bia.signed_in().user_id;

    step("conversa criada com atraso já chega como direta");
    proxy.delay("/account_data/m.direct", SLOW);
    let before = now_ms();
    let room = ana.room(Command::StartDirect(bia_id));
    ana.wait("conversa", |state| state.room(&room).map(|_| ()));
    let active = ana.state.room(&room).expect("sala").active_ms;
    assert!((before - 60_000..=now_ms() + 60_000).contains(&active), "hora incoerente: {active}");

    step("aceitar o convite com atraso não passa por grupo");
    bia.wait("convite", |state| state.room(&room).map(|_| ()));
    proxy.delay("/join", SLOW);
    bia.ok(Command::Join(room.clone()));
    bia.wait("entrou", |state| (state.room(&room)?.membership == Membership::Joined).then_some(()));
    std::thread::sleep(Duration::from_secs(3));
    bia.wait("eventos", |_| Some(()));
    for device in [&ana, &bia] {
        for rooms in &device.state.room_history {
            for found in rooms.iter().filter(|found| found.id == room) {
                assert!(matches!(found.kind, RoomKind::Direct { .. }), "{}: {:?}", device.name, found.kind);
            }
        }
    }
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn missed_calls_count_until_the_room_is_read() {
    let (_, mut ana, ana_user) = account("liga");
    let (_, mut bia, _) = account("atende");
    let bia_id = bia.signed_in().user_id;
    let room =
        ana.room(Command::CreateGroup { name: "Ligações".into(), avatar: None, invite: vec![bia_id] });
    bia.wait("convite", |state| state.room(&room).map(|_| ()));
    bia.ok(Command::Join(room.clone()));
    bia.wait("entrou", |state| (state.room(&room)?.membership == Membership::Joined).then_some(()));
    bia.ok(Command::MarkRead(room.clone()));

    let mut caller = Raw::login(&ana_user);
    let ring = |caller: &mut Raw| {
        let content = json!({
            "notification_type": "ring",
            "sender_ts": now_ms(),
            "lifetime": 5000,
            "m.mentions": { "room": true },
        });
        caller.send(&room, "org.matrix.msc4075.rtc.notification", content)
    };
    let outcome = |state: &support::State| state.room(&room)?.latest.as_ref().map(|l| l.content.clone());

    step("tocando, depois perdida");
    ring(&mut caller);
    bia.wait("tocando", |state| {
        (outcome(state)? == PreviewContent::Call(CallOutcome::Started)).then_some(())
    });
    bia.wait("perdida e contada", |state| {
        (outcome(state)? == PreviewContent::Call(CallOutcome::Missed) && state.room(&room)?.unread == 1)
            .then_some(())
    });
    std::thread::sleep(Duration::from_secs(2));
    bia.wait("eventos", |_| Some(()));
    assert_eq!(bia.state.room(&room).expect("sala").unread, 1, "contada uma vez só");
    assert_eq!(ana.state.room(&room).map_or(0, |found| found.unread), 0, "quem ligou não perdeu nada");

    step("marcar como lida zera; a seguinte volta a contar");
    bia.ok(Command::OpenTimeline(room.clone()));
    bia.ok(Command::MarkRead(room.clone()));
    bia.wait("lida", |state| (state.room(&room)?.unread == 0).then_some(()));
    ring(&mut caller);
    bia.wait("outra perdida", |state| (state.room(&room)?.unread == 1).then_some(()));
    bia.ok(Command::MarkRead(room.clone()));
    bia.wait("lida de novo", |state| (state.room(&room)?.unread == 0).then_some(()));
}
