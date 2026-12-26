//! Entrada OAuth pelo navegador (retorno em `127.0.0.1`) contra o MAS de `infra/dev -Mas`.
#![cfg(windows)]
#![allow(dead_code)]

mod support;

use salve_api::*;
use support::{Device, data_dir};

#[test]
#[ignore = "precisa de infra/dev -Mas, Node e puppeteer-core"]
fn register_in_the_browser_and_restore() {
    let server: std::sync::Arc<str> =
        std::env::var("SALVE_E2E_OAUTH").expect("defina SALVE_E2E_OAUTH=localhost:18009").into();
    let user = format!("web{}", std::time::UNIX_EPOCH.elapsed().expect("relógio").as_secs());
    let dir = data_dir("oauth");
    let mut device = Device::start("navegador", &dir);
    let Outcome::Provider(provider) = device.ok(Command::DiscoverProvider { server: server.clone() }) else {
        panic!("esperava o provedor")
    };
    assert!(provider.browser);
    assert_eq!(provider.registration, Registration::Browser);

    let cancelled = device.send(Command::SignInWithBrowser { server: server.clone(), register: false });
    device.wait("página", |state| {
        matches!(state.session, Some(SessionState::WaitingBrowser { .. })).then_some(())
    });
    device.ok(Command::CancelSignIn);
    let failure = device.result(cancelled).expect_err("cancelada");
    assert_eq!(failure.kind, FailureKind::Cancelled);
    device.state.session = None;

    let pending = device.send(Command::SignInWithBrowser { server, register: true });
    let url = device.wait("página", |state| match &state.session {
        Some(SessionState::WaitingBrowser { url }) => Some(url.clone()),
        _ => None,
    });
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../infra/dev/mas-login.mjs");
    let status = std::process::Command::new("node").args([script, &url, &user]).status();
    assert!(status.is_ok_and(|status| status.success()), "o roteiro do navegador falhou");
    device.result(pending).expect("entrada");
    let account = device.signed_in();
    assert!(account.user_id.as_str().contains(&user), "{account:?}");
    assert!(account.manage_url.is_some(), "{account:?}");
    device.online();

    device.assert_one_reply_each();
    drop(device);
    std::thread::sleep(std::time::Duration::from_secs(2));
    let mut device = Device::start("navegador (reaberto)", &dir);
    assert_eq!(device.signed_in().user_id, account.user_id);
    device.online();
    device.ok(Command::SignOut);
}
