//! Falhas de provedor contra um servidor HTTP mínimo na própria máquina (sem infra/dev).
#![cfg(windows)]
#![allow(dead_code)]

mod support;

use salve_api::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::Arc,
};
use support::{Device, data_dir};

/// Responde `versions` com `features`; o que não conhece é 404, e `/login` nunca responde.
fn provider(features: &'static str) -> Arc<str> {
    let listener = TcpListener::bind("127.0.0.1:0").expect("porta livre");
    let address = listener.local_addr().expect("endereço");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut buffer = [0; 4096];
                while let Ok(read @ 1..) = stream.read(&mut buffer) {
                    let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
                    let path = request.split_whitespace().nth(1).unwrap_or_default();
                    if path.ends_with("/login") {
                        std::thread::sleep(std::time::Duration::from_secs(60));
                        return;
                    }
                    let (status, body) = if path.starts_with("/_matrix/client/versions") {
                        ("200 OK", format!(r#"{{"versions":["v1.11"],"unstable_features":{features}}}"#))
                    } else {
                        ("404 Not Found", r#"{"errcode":"M_UNRECOGNIZED","error":"?"}"#.to_owned())
                    };
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    if stream.write_all(response.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    address.to_string().into()
}

#[test]
fn a_provider_without_sliding_sync_is_unsupported() {
    let mut device = Device::start("sem sliding sync", &data_dir("unsupported"));
    let server = provider("{}");
    let failure = device.call(Command::DiscoverProvider { server }).expect_err("sem MSC4186");
    assert_eq!(failure.kind, FailureKind::ProviderUnsupported, "{failure}");
    device.assert_one_reply_each();
}

#[test]
fn a_cancelled_sign_in_leaves_no_local_database() {
    let dir = data_dir("cancel");
    let mut device = Device::start("cancelado", &dir);
    let server = provider(r#"{"org.matrix.simplified_msc3575":true}"#);
    let pending = device.send(Command::SignInWithPassword {
        server,
        user: "ana".into(),
        password: Secret::new("irrelevante"),
    });
    device.wait("entrando", |state| matches!(state.session, Some(SessionState::SigningIn)).then_some(()));
    std::thread::sleep(std::time::Duration::from_secs(2));
    device.ok(Command::CancelSignIn);
    let failure = device.result(pending).expect_err("cancelada");
    assert_eq!(failure.kind, FailureKind::Cancelled, "{failure}");
    let left = std::fs::read_dir(dir.join("stores")).map_or(0, Iterator::count);
    assert_eq!(left, 0, "o banco da entrada cancelada ficou no disco");
    device.assert_one_reply_each();
}
