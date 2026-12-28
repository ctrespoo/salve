//! Browser OAuth with a `127.0.0.1` callback against the MAS instance started by `infra/dev/up.ps1 -Mas`.
#![cfg(windows)]
#![allow(dead_code)]

mod support;

use salve_api::*;
use support::{Device, data_dir};

#[test]
#[ignore = "requires infra/dev -Mas, Node and playwright-core"]
fn register_in_the_browser_and_restore() {
    let server: std::sync::Arc<str> =
        std::env::var("SALVE_E2E_OAUTH").expect("set SALVE_E2E_OAUTH=localhost:18009").into();
    let user = format!("web{}", std::time::UNIX_EPOCH.elapsed().expect("clock").as_secs());
    let dir = data_dir("oauth");
    let mut device = Device::start("navegador", &dir);
    let Outcome::Provider(provider) = device.ok(Command::DiscoverProvider { server: server.clone() }) else {
        panic!("expected the provider")
    };
    assert!(provider.browser);
    assert_eq!(provider.registration, Registration::Browser);

    let cancelled = device.send(Command::SignInWithBrowser { server: server.clone(), register: false });
    device.wait("page", |state| {
        matches!(state.session, Some(SessionState::WaitingBrowser { .. })).then_some(())
    });
    device.ok(Command::CancelSignIn);
    let failure = device.result(cancelled).expect_err("canceled");
    assert_eq!(failure.kind, FailureKind::Cancelled);
    device.state.session = None;

    let pending = device.send(Command::SignInWithBrowser { server, register: true });
    let url = device.wait("page", |state| match &state.session {
        Some(SessionState::WaitingBrowser { url }) => Some(url.clone()),
        _ => None,
    });
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../infra/dev/mas-login.mjs");
    let status = std::process::Command::new("node").args([script, &url, &user]).status();
    assert!(status.is_ok_and(|status| status.success()), "browser script failed");
    device.result(pending).expect("sign in");
    let account = device.signed_in();
    assert!(account.user_id.as_str().contains(&user), "{account:?}");
    assert!(matches!(account.management, AccountManagement::Provider { url: Some(_) }), "{account:?}");
    device.online();
    let decline = device.call(Command::SignOutDevice { device: DeviceId::new("OTHER"), password: None });
    assert_eq!(decline.unwrap_err().kind, FailureKind::ManageAtProvider);
    device.assert_one_reply_each();
    drop(device);
    std::thread::sleep(std::time::Duration::from_secs(2));
    let mut device = Device::start("navegador (reaberto)", &dir);
    assert_eq!(device.signed_in().user_id, account.user_id);
    device.online();
    device.ok(Command::SignOut);
}
