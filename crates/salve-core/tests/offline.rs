//! Fila de envio sem rede: corta o caminho até o Synapse de `infra/dev`, envia, religa e confere a
//! entrega. Rode com `SALVE_E2E=localhost:18008`.
#![cfg(windows)]
#![allow(dead_code)]

mod support;

use salve_api::*;
use std::{
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use support::{Device, data_dir};

/// Repassador entre o núcleo e o provedor. Cortar aqui simula a falta de rede sem parar o servidor,
/// que pode estar em uso por outros testes.
struct Proxy {
    address: String,
    up: Arc<AtomicBool>,
    open: Arc<Mutex<Vec<TcpStream>>>,
}

impl Proxy {
    fn start(target: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("porta livre");
        let address = format!("localhost:{}", listener.local_addr().expect("endereço").port());
        let up = Arc::new(AtomicBool::new(true));
        let open = Arc::new(Mutex::new(Vec::new()));
        let (accepting, streams) = (Arc::clone(&up), Arc::clone(&open));
        let addresses = (target.clone(), address.clone());
        assert_eq!(addresses.0.len(), addresses.1.len(), "use SALVE_E2E=localhost:18008");
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                if !accepting.load(Ordering::SeqCst) {
                    continue;
                }
                let Ok(server) = TcpStream::connect(&target) else { continue };
                let (Ok(from_client), Ok(from_server)) = (client.try_clone(), server.try_clone()) else {
                    continue;
                };
                if let Ok(mut streams) = streams.lock() {
                    streams.extend(client.try_clone().ok());
                }
                let addresses = addresses.clone();
                std::thread::spawn(move || forward(from_client, server, Default::default()));
                std::thread::spawn(move || forward(from_server, client, addresses));
            }
        });
        Self { address, up, open }
    }

    fn cut(&self) {
        self.up.store(false, Ordering::SeqCst);
        for stream in self.open.lock().expect("trava").drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    fn restore(&self) {
        self.up.store(true, Ordering::SeqCst);
    }
}

/// `(public, proxy)`: endereços de mesmo tamanho a trocar nas respostas; vazio nos pedidos.
fn forward(mut from: TcpStream, mut to: TcpStream, (public, proxy): (String, String)) {
    let requests = public.is_empty();
    let mut buffer = [0; 16 * 1024];
    while let Ok(read @ 1..) = from.read(&mut buffer) {
        // O `.well-known` do provedor apontaria para o endereço real, contornando o repassador.
        if requests && buffer[..read].starts_with(b"GET /.well-known/") {
            let _ =
                from.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            break;
        }
        if !requests {
            // O login anuncia o endereço público do servidor; a porta tem o mesmo tamanho.
            while let Some(at) = buffer[..read].windows(public.len()).position(|w| w == public.as_bytes()) {
                buffer[at..at + proxy.len()].copy_from_slice(proxy.as_bytes());
            }
        }
        if to.write_all(&buffer[..read]).is_err() {
            break;
        }
    }
    let _ = from.shutdown(Shutdown::Both);
    let _ = to.shutdown(Shutdown::Both);
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn messages_written_offline_are_sent_later() {
    let proxy = Proxy::start(std::env::var("SALVE_E2E").expect("defina SALVE_E2E=localhost:18008"));
    let server: Arc<str> = proxy.address.as_str().into();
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
    let room = device.room(Command::CreateGroup { name: "Fila".into(), avatar: None, invite: Vec::new() });
    device.wait("grupo", |state| state.room(&room).map(|_| ()));
    device.ok(Command::OpenTimeline(room.clone()));
    device.ok(Command::SendText {
        room: room.clone(),
        text: "antes".into(),
        mentions: Default::default(),
        reply_to: None,
    });
    device.wait("enviada", |state| {
        matches!(state.text(&room, "antes")?.delivery, Delivery::Sent).then_some(())
    });

    proxy.cut();
    device.wait("sem conexão", |state| (state.connection == Some(Connection::Offline)).then_some(()));
    device.ok(Command::SendText {
        room: room.clone(),
        text: "no escuro".into(),
        mentions: Default::default(),
        reply_to: None,
    });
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

    proxy.restore();
    device.online();
    device.wait("entregue", |state| {
        matches!(state.text(&room, "no escuro")?.delivery, Delivery::Sent).then_some(())
    });
    device.assert_one_reply_each();
}
