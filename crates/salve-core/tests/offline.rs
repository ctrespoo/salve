//! Fila de envio sem rede: para o Synapse de `infra/dev`, envia, religa e confere a entrega.
//! Rode sozinho (`--test offline`), com `SALVE_E2E=localhost:18008`.
#![cfg(windows)]
#![allow(dead_code)]

mod support;

use salve_api::*;
use support::{Device, data_dir};

const CONTAINER: &str = "salve-dev-core-synapse";

fn wslc(action: &str) {
    let status = std::process::Command::new("wslc").args([action, CONTAINER]).status();
    assert!(status.is_ok_and(|status| status.success()), "wslc {action} falhou");
}

/// Religa o provedor mesmo se o teste falhar no meio.
struct Stopped;

impl Stopped {
    fn now() -> Self {
        wslc("stop");
        Self
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        wslc("start");
    }
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn messages_written_offline_are_sent_later() {
    let server: std::sync::Arc<str> =
        std::env::var("SALVE_E2E").expect("defina SALVE_E2E=localhost:18008").into();
    let user = format!("offline{}", std::time::UNIX_EPOCH.elapsed().expect("relógio").as_secs());
    let dir = data_dir("offline");
    let mut device = Device::start("offline", &dir);
    device.ok(Command::Register {
        server,
        user: user.into(),
        password: Secret::new("Senha-de-teste-123"),
        token: None,
    });
    device.signed_in();
    device.online();
    let room = device.room(Command::CreateGroup { name: "Fila".into(), invite: Vec::new() });
    device.wait("grupo", |state| state.room(&room).map(|_| ()));
    device.ok(Command::OpenTimeline(room.clone()));
    device.ok(Command::SendText { room: room.clone(), text: "antes".into(), reply_to: None });
    device.wait("enviada", |state| {
        matches!(state.text(&room, "antes")?.delivery, Delivery::Sent).then_some(())
    });

    let stopped = Stopped::now();
    device.wait("sem conexão", |state| (state.connection == Some(Connection::Offline)).then_some(()));
    device.ok(Command::SendText { room: room.clone(), text: "no escuro".into(), reply_to: None });
    let queued = device
        .wait("na fila", |state| state.text(&room, "no escuro").filter(|m| m.delivery == Delivery::Queued));

    // Fecha e reabre sem rede: a conta e a mensagem pendente continuam no aparelho.
    device.assert_one_reply_each();
    drop(device);
    std::thread::sleep(std::time::Duration::from_secs(2));
    let mut device = Device::start("offline (reaberto)", &dir);
    device.signed_in();
    device.wait("sala sem rede", |state| state.room(&room).map(|_| ()));
    device.ok(Command::OpenTimeline(room.clone()));
    device.wait("pendente após reabrir", |state| state.text(&room, "no escuro").map(|_| ()));
    assert_eq!(queued.delivery, Delivery::Queued);

    drop(stopped);
    device.online();
    device.wait("entregue", |state| {
        matches!(state.text(&room, "no escuro")?.delivery, Delivery::Sent).then_some(())
    });
    device.assert_one_reply_each();
}
