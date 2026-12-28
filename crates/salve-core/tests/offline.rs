//! Exercise the offline send queue by cutting the connection to Synapse, sending a message and confirming
//! delivery after reconnection. Set `SALVE_E2E=localhost:18008`.
#![cfg(windows)]
#![allow(dead_code)]

#[path = "support/proxy.rs"]
mod proxy;
mod support;

use proxy::Proxy;
use salve_api::*;
use support::{Device, data_dir, register_on, server};

#[test]
#[ignore = "requires infra/dev"]
fn messages_written_offline_are_sent_later() {
    let proxy = Proxy::start(server().to_string());
    let user = format!("offline{}", std::time::UNIX_EPOCH.elapsed().expect("clock").as_secs());
    let dir = data_dir("offline");
    let (mut device, _) = register_on(proxy.address.as_str().into(), "offline", &user, &dir);
    device.ok(Command::SetDisplayName("Lia Alves".into()));
    let room = device.room(Command::CreateGroup { name: "Queue".into(), avatar: None, invite: Vec::new() });
    device.wait("group", |state| state.room(&room).map(|_| ()));
    device.ok(Command::OpenTimeline(room.clone()));
    device.ok(Command::SendText {
        room: room.clone(),
        text: "before".into(),
        mentions: Default::default(),
        reply_to: None,
    });
    device
        .wait("sent", |state| matches!(state.text(&room, "before")?.delivery, Delivery::Sent).then_some(()));

    proxy.cut(true);
    device.wait("disconnected", |state| (state.connection == Some(Connection::Offline)).then_some(()));
    device.ok(Command::SendText {
        room: room.clone(),
        text: "in the dark".into(),
        mentions: Default::default(),
        reply_to: None,
    });
    device
        .wait("queued", |state| state.text(&room, "in the dark").filter(|m| m.delivery == Delivery::Queued));

    // Reopen offline and verify the device retained the account and pending message.
    device.assert_one_reply_each();
    drop(device);
    std::thread::sleep(std::time::Duration::from_secs(2));
    let mut device = Device::start("offline (reopened)", &dir);
    assert_eq!(device.signed_in().display_name.as_ref(), "Lia Alves");
    device.wait("room offline", |state| state.room(&room).map(|_| ()));
    device.ok(Command::OpenTimeline(room.clone()));
    device.wait("pending after reopening", |state| {
        state.text(&room, "in the dark").filter(|m| m.delivery == Delivery::Queued)
    });

    proxy.cut(false);
    device.online();
    device.wait("delivered", |state| {
        matches!(state.text(&room, "in the dark")?.delivery, Delivery::Sent).then_some(())
    });
    device.assert_one_reply_each();
}
