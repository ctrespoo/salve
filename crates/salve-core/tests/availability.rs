//! Presence as observed by an independent Matrix account and after a restart.
#![cfg(windows)]
mod support;

use salve_api::*;
use support::{Device, data_dir, register, register_at};

fn set(mode: Availability, message: &str) -> Command {
    Command::SetPresence { mode, status: (!message.is_empty()).then(|| message.into()) }
}

#[test]
#[ignore = "requires infra/dev"]
fn status_in_direct_profile_and_hidden_mode_after_restart() {
    let tag = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let dir = data_dir("presence");
    let (mut ana, first) = register_at("availability", &format!("available{tag}"), &dir);
    let (mut bia, second) = register("contact", &format!("guest{tag}"));
    let room = ana.room(Command::StartDirect(second.user_id.clone()));
    bia.wait("invitation", |state| state.room(&room).map(|_| ()));
    bia.ok(Command::Join(room.clone()));
    bia.wait("presence active", |s| (s.own_presence.as_ref()?.observed == Presence::Online).then_some(()));
    let status = "Café break ☕";
    assert!(ana.call(set(Availability::Invisible, status)).is_err());
    assert!(ana.call(set(Availability::Away, "A\nB")).is_err());
    ana.ok(set(Availability::Away, status));
    let profile = |client: &mut Device| {
        let Outcome::Profile(value) = client.ok(Command::LoadProfile(first.user_id.clone())) else {
            panic!("expected a user profile")
        };
        value
    };
    let active = profile(&mut bia);
    assert_eq!(active.presence, Presence::Away);
    assert_eq!(active.status.as_deref(), Some(status));
    bia.wait("status visible without typing", |s| match &s.room(&room)?.kind {
        RoomKind::Direct { presence: Presence::Away, status: note, .. }
            if note.as_deref() == Some(status) =>
        {
            Some(())
        }
        _ => None,
    });
    ana.ok(set(Availability::Invisible, ""));
    let hidden = profile(&mut bia);
    assert_eq!(hidden.presence, Presence::Offline);
    assert!(hidden.status.is_none());
    ana.assert_one_reply_each();
    drop(ana);
    let mut next = Device::start("availability restart", &dir);
    assert_eq!(next.signed_in().user_id, first.user_id);
    next.online();
    next.wait("restore invisible", |s| {
        let own = s.own_presence.as_ref()?;
        (own.mode == Availability::Invisible && own.observed == Presence::Offline).then_some(())
    });
    next.wait("contacts still visible in invisible mode", |s| match &s.room(&room)?.kind {
        RoomKind::Direct { presence: Presence::Online, .. } => Some(()),
        _ => None,
    });
    let Outcome::Profile(contact) = next.ok(Command::LoadProfile(second.user_id)) else {
        panic!("expected the contact profile");
    };
    assert_eq!(contact.presence, Presence::Online);
    assert_eq!(profile(&mut bia).presence, Presence::Offline);
    next.ok(set(Availability::Online, ""));
    let visible = profile(&mut bia);
    assert_eq!(visible.presence, Presence::Online);
    assert_eq!(visible.status, None);
    next.ok(set(Availability::Busy, "Working"));
    let ordinary = profile(&mut bia);
    assert_eq!(ordinary.presence, Presence::Online);
    assert_eq!(ordinary.status.as_deref(), Some("Working"));
    let own = next.state.own_presence.as_ref().unwrap();
    assert_eq!((own.mode, own.observed), (Availability::Busy, Presence::Online));
    assert!(next.state.signals.is_empty() && bia.state.signals.is_empty());
    next.assert_one_reply_each();
    let path = dir.path().to_owned();
    drop(dir);
    assert!(path.is_dir());
    drop(next);
    assert!(!path.exists(), "the last test device left its profile on disk");
    bia.assert_one_reply_each();
}
