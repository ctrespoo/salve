//! Exercise the offline send queue by cutting the connection to Synapse, sending a message and confirming
//! delivery after reconnection. Set `SALVE_E2E=localhost:18008`.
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

/// Disconnect the client at a local proxy so that other tests can keep using Synapse.
struct Proxy {
    address: String,
    up: Arc<AtomicBool>,
    open: Arc<Mutex<Vec<TcpStream>>>,
}

impl Proxy {
    fn start(target: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("available port");
        let address = format!("localhost:{}", listener.local_addr().expect("address").port());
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
        for stream in self.open.lock().expect("lock").drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    fn restore(&self) {
        self.up.store(true, Ordering::SeqCst);
    }
}

/// `(public, proxy)` holds equal-length addresses to swap in responses. Empty for requests.
fn forward(mut from: TcpStream, mut to: TcpStream, (public, proxy): (String, String)) {
    let requests = public.is_empty();
    let mut buffer = [0; 16 * 1024];
    while let Ok(read @ 1..) = from.read(&mut buffer) {
        // The provider’s `.well-known` would point clients to the real address and bypass the proxy.
        if requests && buffer[..read].starts_with(b"GET /.well-known/") {
            let _ =
                from.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            break;
        }
        if !requests {
            // Login returns the public address. Both port strings have the same length.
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
#[ignore = "requires infra/dev"]
fn messages_written_offline_are_sent_later() {
    let proxy = Proxy::start(std::env::var("SALVE_E2E").expect("set SALVE_E2E=localhost:18008"));
    let server: Arc<str> = proxy.address.as_str().into();
    let user = format!("offline{}", std::time::UNIX_EPOCH.elapsed().expect("clock").as_secs());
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
    device.ok(Command::SetDisplayName("Lia Alves".into()));
    let room = device.room(Command::CreateGroup { name: "Fila".into(), avatar: None, invite: Vec::new() });
    device.wait("group", |state| state.room(&room).map(|_| ()));
    device.ok(Command::OpenTimeline(room.clone()));
    device.ok(Command::SendText {
        room: room.clone(),
        text: "antes".into(),
        mentions: Default::default(),
        reply_to: None,
    });
    device.wait("sent", |state| matches!(state.text(&room, "antes")?.delivery, Delivery::Sent).then_some(()));

    proxy.cut();
    device.wait("disconnected", |state| (state.connection == Some(Connection::Offline)).then_some(()));
    device.ok(Command::SendText {
        room: room.clone(),
        text: "in the dark".into(),
        mentions: Default::default(),
        reply_to: None,
    });
    let queued = device
        .wait("queued", |state| state.text(&room, "in the dark").filter(|m| m.delivery == Delivery::Queued));

    // Reopen offline and verify the device retained the account and pending message.
    device.assert_one_reply_each();
    drop(device);
    std::thread::sleep(std::time::Duration::from_secs(2));
    let mut device = Device::start("offline (reaberto)", &dir);
    assert_eq!(device.signed_in().display_name.as_ref(), "Lia Alves");
    device.wait("room offline", |state| state.room(&room).map(|_| ()));
    device.ok(Command::OpenTimeline(room.clone()));
    device.wait("pending after reopening", |state| state.text(&room, "in the dark").map(|_| ()));
    assert_eq!(queued.delivery, Delivery::Queued);

    proxy.restore();
    device.online();
    device.wait("delivered", |state| {
        matches!(state.text(&room, "in the dark")?.delivery, Delivery::Sent).then_some(())
    });
    device.assert_one_reply_each();
}
