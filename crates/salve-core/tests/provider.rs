//! Provider failures against a minimal local HTTP server. Runs without `infra/dev`.
#![cfg(windows)]

mod support;

use salve_api::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Arc,
        mpsc::{Receiver, channel},
    },
    time::{Duration, Instant},
};
use support::{Device, data_dir};

/// Return `features` from `versions` and a 404 for unknown paths. `/login` answers with the status in
/// `login`. Without one it hangs, and the receiver reports each attempt.
fn provider(features: &'static str, login: Option<&'static str>) -> (Arc<str>, Receiver<()>) {
    let (reached, attempts) = channel();
    let listener = TcpListener::bind("127.0.0.1:0").expect("available port");
    let address = listener.local_addr().expect("address");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let reached = reached.clone();
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut buffer = [0; 4096];
                while let Ok(read @ 1..) = stream.read(&mut buffer) {
                    let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
                    let path = request.split_whitespace().nth(1).unwrap_or_default();
                    let failing = login.filter(|_| path.ends_with("/login"));
                    if failing.is_none() && path.ends_with("/login") {
                        let _ = reached.send(());
                        std::thread::sleep(Duration::from_secs(60));
                        return;
                    }
                    let (status, body) = if let Some(status) = failing {
                        (status, r#"{"errcode":"M_UNKNOWN","error":"?"}"#.to_owned())
                    } else if path.starts_with("/_matrix/client/versions") {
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
    (address.to_string().into(), attempts)
}

#[test]
fn a_provider_without_sliding_sync_is_unsupported() {
    let mut device = Device::start("no sliding sync", &data_dir("unsupported"));
    let (server, _) = provider("{}", None);
    let failure = device.call(Command::DiscoverProvider { server }).expect_err("missing MSC4186");
    assert_eq!(failure.kind, FailureKind::ProviderUnsupported, "{failure}");
    device.assert_one_reply_each();
}

#[test]
fn a_failing_login_endpoint_is_not_taken_for_an_unsupported_provider() {
    let mut device = Device::start("login unavailable", &data_dir("login-unavailable"));
    let (server, _) = provider(r#"{"org.matrix.simplified_msc3575":true}"#, Some("503 Service Unavailable"));
    let failure = device.call(Command::DiscoverProvider { server }).expect_err("unavailable");
    assert_eq!(failure.kind, FailureKind::ServerUnavailable, "{failure}");
    device.assert_one_reply_each();
}

/// Cancel once `ready` returns and require the directory of local databases to stay empty.
fn cancel_sign_in(name: &'static str, ready: impl FnOnce(&mut Device, &Receiver<()>)) {
    let dir = data_dir(name);
    let mut device = Device::start(name, &dir);
    let (server, attempts) = provider(r#"{"org.matrix.simplified_msc3575":true}"#, None);
    let pending = device.send(Command::SignInWithPassword {
        server,
        user: "ana".into(),
        password: Secret::new("irrelevant"),
    });
    ready(&mut device, &attempts);
    device.ok(Command::CancelSignIn);
    let failure = device.result(pending).expect_err("canceled");
    assert_eq!(failure.kind, FailureKind::Cancelled, "{failure}");
    // An interrupted database call may recreate the directory, so wait until it stays empty.
    let stores = dir.path().join("stores");
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut empty_since = None;
    while empty_since.is_none_or(|since: Instant| since.elapsed() < Duration::from_millis(500)) {
        assert!(Instant::now() < deadline, "canceled sign-in left a database on disk");
        let empty = std::fs::read_dir(&stores).map_or(0, Iterator::count) == 0;
        empty_since = if empty { empty_since.or_else(|| Some(Instant::now())) } else { None };
        std::thread::sleep(Duration::from_millis(20));
    }
    device.assert_one_reply_each();
}

#[test]
fn a_sign_in_cancelled_at_once_leaves_no_local_database() {
    cancel_sign_in("cancel", |device, _| {
        device.wait("joining", |state| matches!(state.session, Some(SessionState::SigningIn)).then_some(()));
    });
}

#[test]
fn a_sign_in_cancelled_with_an_open_database_leaves_nothing_behind() {
    cancel_sign_in("cancel-open", |_, attempts| {
        attempts.recv_timeout(Duration::from_secs(120)).expect("sign-in reached the provider");
    });
}
