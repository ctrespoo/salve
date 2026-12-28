//! Sign out a disposable secondary session on a local homeserver.
#![cfg(windows)]

mod support;

use salve_api::*;
use support::{PASSWORD, Raw, register};

fn revoke(id: &DeviceId, password: Option<&str>) -> Command {
    Command::SignOutDevice { device: id.clone(), password: password.map(Secret::new) }
}

#[test]
#[ignore = "requires infra/dev"]
fn revoke_a_second_session_and_keep_the_current_one() {
    let nonce = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
    let user = format!("sessions{nonce}");
    let (mut main, account) = register("devices", &user);
    assert_eq!(account.management, AccountManagement::InApp);
    let other = Raw::login(&user);
    let info = other.get("/account/whoami");
    let target = DeviceId::new(info["device_id"].as_str().unwrap());
    assert_ne!(target, account.device_id);

    main.ok(Command::RefreshSecurity);
    main.wait("secondary device listed", |s| {
        let entries = &s.security.as_ref()?.devices;
        entries.iter().any(|d| !d.current && d.id == target).then_some(())
    });
    assert_eq!(main.call(revoke(&account.device_id, None)).unwrap_err().kind, FailureKind::PermissionDenied);
    let missing = DeviceId::new("UNKNOWNDEVICE");
    assert_eq!(main.call(revoke(&missing, None)).unwrap_err().kind, FailureKind::NotFound);
    assert_eq!(main.call(revoke(&target, Some(PASSWORD))).unwrap_err().kind, FailureKind::NotFound);
    match main.ok(revoke(&target, None)) {
        Outcome::DevicePasswordRequired(id) => {
            assert_eq!(id, target);
            assert_eq!(main.call(revoke(&missing, Some(PASSWORD))).unwrap_err().kind, FailureKind::NotFound);
            assert_eq!(other.get("/account/whoami")["device_id"], target.as_str());
            assert_eq!(main.ok(revoke(&target, Some(PASSWORD))), Outcome::Done);
        }
        // A homeserver can waive UIAA for recently authenticated sessions.
        Outcome::Done => (),
        _ => panic!("unexpected sign-out response"),
    }
    main.wait("only the current session remains", |s| {
        let entries = &s.security.as_ref()?.devices;
        (entries.len() == 1 && entries[0].current && entries[0].id == account.device_id).then_some(())
    });
    assert_eq!(other.get("/account/whoami")["errcode"], "M_UNKNOWN_TOKEN");
    main.ok(Command::RenameDevice { device: account.device_id, name: "Still connected".into() });
    main.assert_one_reply_each();
}
